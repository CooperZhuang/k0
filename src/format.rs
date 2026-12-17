//! Canonical source formatter.
//!
//! Canonical K0 is one line with no optional whitespace. Whitespace is only
//! emitted where two word tokens would otherwise merge (after `let`).
//! The formatter is semantics-preserving and idempotent.

use crate::ast::*;

pub fn quote_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn format_program(p: &Program) -> String {
    let mut pr = Printer::default();
    for (i, item) in p.items.iter().enumerate() {
        if i > 0 {
            pr.tok(";");
        }
        match item {
            Item::Def { name, expr, .. } => {
                pr.tok(name);
                match &expr.kind {
                    ExprKind::Lambda { params, body } if !params.is_empty() => {
                        pr.tok("(");
                        for (j, param) in params.iter().enumerate() {
                            if j > 0 {
                                pr.tok(",");
                            }
                            pr.tok(&param.name);
                        }
                        pr.tok(")=");
                        pr.expr(body);
                    }
                    _ => {
                        pr.tok("=");
                        pr.expr(expr);
                    }
                }
            }
            Item::Expr(e) => pr.expr(e),
            Item::Use { path, alias, .. } => {
                pr.tok("use");
                let quoted = quote_str(path);
                pr.tok(&quoted);
                if let Some(alias) = alias {
                    pr.tok("as");
                    pr.tok(alias);
                }
            }
            Item::Type(td) => {
                pr.type_decl(td);
            }
        }
    }
    pr.out
}

#[derive(Default)]
struct Printer {
    out: String,
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

impl Printer {
    fn tok(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let first = s.chars().next().unwrap();
        if let Some(last) = self.out.chars().last()
            && is_word_char(last)
            && is_word_char(first)
        {
            self.out.push(' ');
        }
        self.out.push_str(s);
    }

    fn paren(&mut self, expr: &Expr) {
        self.tok("(");
        self.expr(expr);
        self.tok(")");
    }

    /// Precedence of a printed expression, assuming it appears in a context
    /// where right-extending forms (If/Lambda/Let) are already parenthesized.
    fn prec(e: &Expr) -> u8 {
        match &e.kind {
            ExprKind::If { .. } => 1,
            ExprKind::Lambda { .. } | ExprKind::Let { .. } => 0,
            ExprKind::Binary { op, .. } => match op {
                BinOp::Or => 2,
                BinOp::And => 3,
                BinOp::Eq | BinOp::Ne => 4,
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 5,
                BinOp::Add | BinOp::Sub | BinOp::Concat => 6,
                BinOp::Mul | BinOp::Div | BinOp::Mod => 7,
            },
            ExprKind::Unary { .. } => 8,
            ExprKind::Call { .. } => 9,
            _ => 10,
        }
    }

    fn binary_op_prec(op: BinOp) -> u8 {
        match op {
            BinOp::Or => 2,
            BinOp::And => 3,
            BinOp::Eq | BinOp::Ne => 4,
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 5,
            BinOp::Add | BinOp::Sub | BinOp::Concat => 6,
            BinOp::Mul | BinOp::Div | BinOp::Mod => 7,
        }
    }

    fn is_right_extending(e: &Expr) -> bool {
        matches!(
            e.kind,
            ExprKind::If { .. } | ExprKind::Lambda { .. } | ExprKind::Let { .. }
        )
    }

    fn binary_operand(&mut self, e: &Expr, op: BinOp, is_right: bool) {
        let pp = Self::binary_op_prec(op);
        let need = if Self::is_right_extending(e) {
            true
        } else if is_right {
            Self::prec(e) <= pp
        } else {
            Self::prec(e) < pp
        };
        if need {
            self.paren(e);
        } else {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Int(n) => self.tok(&n.to_string()),
            ExprKind::Bool(b) => self.tok(if *b { "true" } else { "false" }),
            ExprKind::Str(s) => {
                let q = quote_str(s);
                self.tok(&q);
            }
            ExprKind::Unit => self.tok("()"),
            ExprKind::Var(name) => self.tok(name),
            ExprKind::List(items) => {
                self.tok("[");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.tok(",");
                    }
                    self.expr(item);
                }
                self.tok("]");
            }
            ExprKind::Seq(items) => {
                self.tok("(");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.tok(";");
                    }
                    self.expr(item);
                }
                self.tok(")");
            }
            ExprKind::Lambda { params, body } => {
                self.tok("\\");
                for (i, p) in params.iter().enumerate() {
                    if i > 0 {
                        self.tok(",");
                    }
                    self.tok(&p.name);
                }
                self.tok(".");
                self.expr(body);
            }
            ExprKind::Call { callee, args } => {
                // Callee is in postfix position.
                if Self::is_right_extending(callee) || Self::prec(callee) < 9 {
                    self.paren(callee);
                } else {
                    self.expr(callee);
                }
                self.tok("(");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        self.tok(",");
                    }
                    self.expr(a);
                }
                self.tok(")");
            }
            ExprKind::Let {
                name, value, body, ..
            } => {
                self.tok("let");
                self.tok(name);
                self.tok("=");
                self.expr(value);
                self.tok(";");
                self.expr(body);
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                if Self::is_right_extending(cond) {
                    self.paren(cond);
                } else {
                    self.expr(cond);
                }
                self.tok("?");
                self.expr(then_branch);
                self.tok(":");
                self.expr(else_branch);
            }
            ExprKind::Unary { op, operand } => {
                self.tok(match op {
                    UnOp::Neg => "-",
                    UnOp::Not => "!",
                });
                if Self::is_right_extending(operand) || Self::prec(operand) < 8 {
                    self.paren(operand);
                } else {
                    self.expr(operand);
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.binary_operand(lhs, *op, false);
                self.tok(op.symbol());
                self.binary_operand(rhs, *op, true);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.tok("match");
                self.expr(scrutinee);
                self.tok("{");
                for (i, arm) in arms.iter().enumerate() {
                    if i > 0 {
                        self.tok(";");
                    }
                    self.pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.tok("when");
                        self.expr(guard);
                    }
                    self.tok("=>");
                    self.expr(&arm.body);
                }
                self.tok("}");
            }
        }
    }

    fn pattern(&mut self, pat: &Pattern) {
        match &pat.kind {
            PatternKind::Wildcard => self.tok("_"),
            PatternKind::Name(name) => self.tok(name),
            PatternKind::Int(n) => self.tok(&n.to_string()),
            PatternKind::Bool(b) => self.tok(if *b { "true" } else { "false" }),
            PatternKind::Str(s) => {
                let q = quote_str(s);
                self.tok(&q);
            }
            PatternKind::Unit => self.tok("()"),
            PatternKind::Ctor { name, args } => {
                self.tok(name);
                self.tok("(");
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        self.tok(",");
                    }
                    self.pattern(a);
                }
                self.tok(")");
            }
            PatternKind::List(items) => {
                self.tok("[");
                for (i, a) in items.iter().enumerate() {
                    if i > 0 {
                        self.tok(",");
                    }
                    self.pattern(a);
                }
                self.tok("]");
            }
        }
    }

    fn type_expr(&mut self, t: &TypeExpr) {
        match &t.kind {
            TypeExprKind::Named(name, args) => {
                self.tok(name);
                if !args.is_empty() {
                    self.tok("(");
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            self.tok(",");
                        }
                        self.type_expr(a);
                    }
                    self.tok(")");
                }
            }
            TypeExprKind::List(inner) => {
                self.tok("[");
                self.type_expr(inner);
                self.tok("]");
            }
            TypeExprKind::Unit => self.tok("()"),
        }
    }

    fn type_decl(&mut self, td: &TypeDecl) {
        self.tok("type");
        self.tok(&td.name);
        if !td.params.is_empty() {
            self.tok("(");
            for (i, p) in td.params.iter().enumerate() {
                if i > 0 {
                    self.tok(",");
                }
                self.tok(&p.name);
            }
            self.tok(")");
        }
        self.tok("=");
        for (i, v) in td.variants.iter().enumerate() {
            if i > 0 {
                self.tok("|");
            }
            self.tok(&v.name);
            if !v.fields.is_empty() {
                self.tok("(");
                for (j, f) in v.fields.iter().enumerate() {
                    if j > 0 {
                        self.tok(",");
                    }
                    self.type_expr(f);
                }
                self.tok(")");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::items_eq;
    use crate::diag::Span;
    use crate::parser::parse;

    fn canon(src: &str) -> String {
        format_program(&parse(src).expect("parse"))
    }

    #[test]
    fn canonical_forms() {
        assert_eq!(
            canon("fib(n) = n < 2 ? n : fib(n-1) + fib(n-2)"),
            "fib(n)=n<2?n:fib(n-1)+fib(n-2)"
        );
        assert_eq!(canon("let x = 1 ; x + 2"), "let x=1;x+2");
        assert_eq!(canon("\\x,y . x + y"), "\\x,y.x+y");
        assert_eq!(canon("a=1;b=2;a+b"), "a=1;b=2;a+b");
        assert_eq!(canon("a = (b + c) * d"), "a=(b+c)*d");
        assert_eq!(canon("f(x)\n = \n x"), "f(x)=x");
        assert_eq!(canon("[1, 2, 3]"), "[1,2,3]");
        assert_eq!(canon("(print(1); print(2); 3)"), "(print(1);print(2);3)");
        assert_eq!(canon("(1;)"), "1");
        assert_eq!(canon("let x=1;(x;x+1)"), "let x=1;(x;x+1)");
    }

    #[test]
    fn strings_are_escaped_canonically() {
        assert_eq!(canon(r#""a\nb""#), "\"a\\nb\"");
        assert_eq!(canon("\"a\\u{1F600}\""), "\"a😀\"");
        assert_eq!(canon("\"\\t\\r\\0\\\\\\\"\""), "\"\\t\\r\\u{0}\\\\\\\"\"");
        assert_eq!(
            parse(&canon("\"\\t\\r\\0\\\\\\\"\"")).unwrap().items.len(),
            1
        );
    }

    #[test]
    fn preserves_grouping() {
        for (src, want) in [
            ("a-(b-c)", "a-(b-c)"),
            ("a-b-c", "a-b-c"),
            ("(a-b)-c", "a-b-c"),
            ("a+(b+c)", "a+(b+c)"),
            ("a+(b*c)", "a+b*c"),
            ("(a?b:c)+1", "(a?b:c)+1"),
            ("1+(a?b:c)", "1+(a?b:c)"),
            ("!(a?b:c)", "!(a?b:c)"),
            ("(\\x.x)(1)", "(\\x.x)(1)"),
            ("(let x=1;x)+2", "(let x=1;x)+2"),
            ("1+(let x=2;x)", "1+(let x=2;x)"),
        ] {
            assert_eq!(canon(src), want, "source: {src}");
        }
        // `a-b-c` must stay left-associative after a round trip.
        let p = parse("a-b-c").unwrap();
        let q = parse(&format_program(&p)).unwrap();
        assert!(items_eq(&p.items, &q.items));
        assert_ne!(
            format_program(&parse("a-(b-c)").unwrap()),
            format_program(&parse("(a-b)-c").unwrap())
        );
    }

    #[test]
    fn comments_and_newlines_are_dropped() {
        let src = "# head\nf(x)=x+1 # tail\n; # mid\nf(2)";
        assert_eq!(canon(src), "f(x)=x+1;f(2)");
    }

    struct Gen(u64);

    impl Gen {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const VARS: &[&str] = &["x", "y", "z", "f", "g", "xs", "a", "b", "id"];
    const STRS: &[&str] = &[
        "",
        "a",
        "hi there",
        "line\nbreak",
        "tab\there",
        "quote\"back\\slash",
        "hé 😀",
        "nul\0end",
    ];

    fn node(kind: ExprKind) -> Expr {
        Expr {
            kind,
            span: Span::zero(),
        }
    }

    fn gen_expr(g: &mut Gen, depth: usize) -> Expr {
        let choice = if depth == 0 { g.below(5) } else { g.below(13) };
        match choice {
            0 => node(ExprKind::Int(g.below(1000) as i64)),
            1 => node(ExprKind::Bool(g.below(2) == 0)),
            2 => node(ExprKind::Str(STRS[g.below(STRS.len())].to_string())),
            3 => node(ExprKind::Unit),
            4 => node(ExprKind::Var(VARS[g.below(VARS.len())].to_string())),
            5 => {
                let n = g.below(4);
                let mut elems = Vec::new();
                for _ in 0..n {
                    elems.push(gen_expr(g, depth.saturating_sub(1)));
                }
                node(ExprKind::List(elems))
            }
            6 => {
                let n = 1 + g.below(2);
                let pool = ["x", "y", "z", "a", "b"];
                let mut params = Vec::new();
                for name in pool.iter().take(n) {
                    params.push(Param {
                        name: (*name).to_string(),
                        span: Span::zero(),
                    });
                }
                node(ExprKind::Lambda {
                    params,
                    body: Box::new(gen_expr(g, depth - 1)),
                })
            }
            7 => {
                let n = g.below(3);
                let mut args = Vec::new();
                for _ in 0..n {
                    args.push(gen_expr(g, depth - 1));
                }
                node(ExprKind::Call {
                    callee: Box::new(gen_expr(g, depth - 1)),
                    args,
                })
            }
            8 => {
                let pool = ["x", "y", "u", "len", "t"];
                let name = pool[g.below(pool.len())].to_string();
                node(ExprKind::Let {
                    name,
                    value: Box::new(gen_expr(g, depth - 1)),
                    body: Box::new(gen_expr(g, depth - 1)),
                })
            }
            9 => node(ExprKind::If {
                cond: Box::new(gen_expr(g, depth - 1)),
                then_branch: Box::new(gen_expr(g, depth - 1)),
                else_branch: Box::new(gen_expr(g, depth - 1)),
            }),
            10 => {
                let op = if g.below(2) == 0 {
                    UnOp::Neg
                } else {
                    UnOp::Not
                };
                node(ExprKind::Unary {
                    op,
                    operand: Box::new(gen_expr(g, depth - 1)),
                })
            }
            11 => {
                let ops = [
                    BinOp::Add,
                    BinOp::Sub,
                    BinOp::Mul,
                    BinOp::Div,
                    BinOp::Mod,
                    BinOp::Concat,
                    BinOp::Eq,
                    BinOp::Ne,
                    BinOp::Lt,
                    BinOp::Le,
                    BinOp::Gt,
                    BinOp::Ge,
                    BinOp::And,
                    BinOp::Or,
                ];
                node(ExprKind::Binary {
                    op: ops[g.below(ops.len())],
                    lhs: Box::new(gen_expr(g, depth - 1)),
                    rhs: Box::new(gen_expr(g, depth - 1)),
                })
            }
            _ => {
                // Parser only constructs Seq for two or more elements; a
                // one-element sequence is indistinguishable from grouping.
                let n = 2 + g.below(2);
                let mut elems = Vec::new();
                for _ in 0..n {
                    elems.push(gen_expr(g, depth - 1));
                }
                node(ExprKind::Seq(elems))
            }
        }
    }

    #[test]
    fn generated_ast_roundtrips_through_canonical_text() {
        let mut g = Gen(0x9E3779B97F4A7C15);
        for case in 0..2500 {
            let n = 1 + g.below(3);
            let mut items = Vec::new();
            for i in 0..n {
                let e = gen_expr(&mut g, 4);
                if i == n - 1 || g.below(2) == 0 {
                    items.push(Item::Expr(e));
                } else {
                    items.push(Item::Def {
                        name: format!("d{i}"),
                        name_span: Span::zero(),
                        expr: e,
                    });
                }
            }
            let prog = Program { items };
            let text1 = format_program(&prog);
            let parsed = match parse(&text1) {
                Ok(p) => p,
                Err(e) => panic!("case {case}: formatted text failed to parse: {e:?}\n{text1}"),
            };
            if !items_eq(&prog.items, &parsed.items) {
                panic!("case {case}: AST changed after format/parse\n{text1}");
            }
            let text2 = format_program(&parsed);
            assert_eq!(text1, text2, "case {case}: formatter not idempotent");
        }
    }
}
