//! Surface syntax tree.

use crate::diag::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Concat => "++",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeExpr {
    pub kind: TypeExprKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum TypeExprKind {
    Named(String, Vec<TypeExpr>),
    List(Box<TypeExpr>),
    Unit,
}

#[derive(Clone, Debug)]
pub struct VariantDecl {
    pub name: String,
    pub name_span: Span,
    pub fields: Vec<TypeExpr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TypeDecl {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub variants: Vec<VariantDecl>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum PatternKind {
    Wildcard,
    Name(String),
    Int(i64),
    Bool(bool),
    Str(String),
    Unit,
    Ctor { name: String, args: Vec<Pattern> },
    List(Vec<Pattern>),
}

#[derive(Clone, Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    /// `pattern when guard => body`; the guard is evaluated after the pattern
    /// binds its variables. `None` means an unguarded arm.
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(i64),
    Bool(bool),
    Str(String),
    Unit,
    Var(String),
    List(Vec<Expr>),
    /// Parenthesized sequence: evaluate each, yield the last value.
    Seq(Vec<Expr>),
    Lambda {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Let {
        name: String,
        value: Box<Expr>,
        body: Box<Expr>,
    },
    If {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    Unary {
        op: UnOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
}

#[derive(Clone, Debug)]
pub enum Item {
    Def {
        name: String,
        name_span: Span,
        expr: Expr,
    },
    Expr(Expr),
    /// `use "path"` — resolved and removed by the module loader before type checking.
    Use {
        path: String,
        /// `use "path" as alias;` — when set, the target's names are exposed
        /// under `alias.name` instead of being flattened unqualified.
        alias: Option<String>,
        span: Span,
    },
    Type(TypeDecl),
}

#[derive(Clone, Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

/// Iteratively find an expression whose AST path length exceeds `max_depth`.
/// Iterative on purpose: the check itself must not overflow the stack on a
/// pathologically deep tree.
pub fn ast_depth_violation(program: &Program, max_depth: usize) -> Option<Span> {
    let mut stack: Vec<(&Expr, usize)> = Vec::new();
    for item in &program.items {
        let e = match item {
            Item::Def { expr, .. } => expr,
            Item::Expr(e) => e,
            Item::Use { .. } | Item::Type(_) => continue,
        };
        stack.push((e, 1));
    }
    while let Some((e, depth)) = stack.pop() {
        if depth > max_depth {
            return Some(e.span);
        }
        let nd = depth + 1;
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Bool(_)
            | ExprKind::Str(_)
            | ExprKind::Unit
            | ExprKind::Var(_) => {}
            ExprKind::List(xs) | ExprKind::Seq(xs) => {
                for x in xs {
                    stack.push((x, nd));
                }
            }
            ExprKind::Lambda { body, .. } => stack.push((body, nd)),
            ExprKind::Call { callee, args } => {
                stack.push((callee, nd));
                for a in args {
                    stack.push((a, nd));
                }
            }
            ExprKind::Let { value, body, .. } => {
                stack.push((value, nd));
                stack.push((body, nd));
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                stack.push((cond, nd));
                stack.push((then_branch, nd));
                stack.push((else_branch, nd));
            }
            ExprKind::Unary { operand, .. } => stack.push((operand, nd)),
            ExprKind::Binary { lhs, rhs, .. } => {
                stack.push((lhs, nd));
                stack.push((rhs, nd));
            }
            ExprKind::Match { scrutinee, arms } => {
                stack.push((scrutinee, nd));
                for arm in arms {
                    stack.push((&arm.body, nd));
                    if let Some(guard) = &arm.guard {
                        stack.push((guard, nd));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
/// Structural equality that ignores spans. Used by formatter round-trip tests.
pub fn expr_eq(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Int(x), ExprKind::Int(y)) => x == y,
        (ExprKind::Bool(x), ExprKind::Bool(y)) => x == y,
        (ExprKind::Str(x), ExprKind::Str(y)) => x == y,
        (ExprKind::Unit, ExprKind::Unit) => true,
        (ExprKind::Var(x), ExprKind::Var(y)) => x == y,
        (ExprKind::List(xs), ExprKind::List(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| expr_eq(x, y))
        }
        (ExprKind::Seq(xs), ExprKind::Seq(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| expr_eq(x, y))
        }
        (
            ExprKind::Lambda {
                params: p1,
                body: b1,
            },
            ExprKind::Lambda {
                params: p2,
                body: b2,
            },
        ) => {
            p1.len() == p2.len()
                && p1.iter().zip(p2).all(|(x, y)| x.name == y.name)
                && expr_eq(b1, b2)
        }
        (
            ExprKind::Call {
                callee: c1,
                args: a1,
            },
            ExprKind::Call {
                callee: c2,
                args: a2,
            },
        ) => {
            expr_eq(c1, c2) && a1.len() == a2.len() && a1.iter().zip(a2).all(|(x, y)| expr_eq(x, y))
        }
        (
            ExprKind::Let {
                name: n1,
                value: v1,
                body: b1,
                ..
            },
            ExprKind::Let {
                name: n2,
                value: v2,
                body: b2,
                ..
            },
        ) => n1 == n2 && expr_eq(v1, v2) && expr_eq(b1, b2),
        (
            ExprKind::If {
                cond: c1,
                then_branch: t1,
                else_branch: e1,
            },
            ExprKind::If {
                cond: c2,
                then_branch: t2,
                else_branch: e2,
            },
        ) => expr_eq(c1, c2) && expr_eq(t1, t2) && expr_eq(e1, e2),
        (
            ExprKind::Unary {
                op: o1,
                operand: x1,
            },
            ExprKind::Unary {
                op: o2,
                operand: x2,
            },
        ) => o1 == o2 && expr_eq(x1, x2),
        (
            ExprKind::Binary {
                op: o1,
                lhs: l1,
                rhs: r1,
            },
            ExprKind::Binary {
                op: o2,
                lhs: l2,
                rhs: r2,
            },
        ) => o1 == o2 && expr_eq(l1, l2) && expr_eq(r1, r2),
        _ => false,
    }
}

#[cfg(test)]
pub fn items_eq(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (x, y) {
            (
                Item::Def {
                    name: n1, expr: e1, ..
                },
                Item::Def {
                    name: n2, expr: e2, ..
                },
            ) => n1 == n2 && expr_eq(e1, e2),
            (Item::Expr(e1), Item::Expr(e2)) => expr_eq(e1, e2),
            (
                Item::Use {
                    path: p1,
                    alias: a1,
                    ..
                },
                Item::Use {
                    path: p2,
                    alias: a2,
                    ..
                },
            ) => p1 == p2 && a1 == a2,
            _ => false,
        })
}
