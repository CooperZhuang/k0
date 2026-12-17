//! Recursive-descent / precedence-climbing parser.
//!
//! Program ::= Item (";" Item)* ";"?
//! Item    ::= IDENT "=" Expr
//!           | IDENT "(" IDENT ("," IDENT)* ")" "=" Expr
//!           | Expr

use std::collections::HashSet;

use crate::ast::*;
use crate::diag::{Diag, Span};
use crate::lexer::{Tok, Token, lex};

// These limits keep every recursive pass (parse → infer → compile → format)
// well inside the smallest default thread stack, including debug builds.
pub const MAX_PARSE_DEPTH: usize = 256;
pub const MAX_AST_DEPTH: usize = 256;

pub fn parse(src: &str) -> Result<Program, Diag> {
    let tokens = lex(src)?;
    let mut p = Parser {
        tokens,
        pos: 0,
        depth: 0,
    };
    let program = p.parse_program()?;
    if let Some(span) = ast_depth_violation(&program, MAX_AST_DEPTH) {
        return Err(Diag::new(
            "E0301",
            format!("program is nested too deeply (AST depth limit {MAX_AST_DEPTH})"),
            span,
        ));
    }
    Ok(program)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn tok(&self) -> &Tok {
        &self.tokens[self.pos].kind
    }

    fn tok_at(&self, i: usize) -> &Tok {
        let idx = i.min(self.tokens.len() - 1);
        &self.tokens[idx].kind
    }

    fn span(&self) -> Span {
        self.tokens[self.pos].span
    }

    fn span_at(&self, i: usize) -> Span {
        let idx = i.min(self.tokens.len() - 1);
        self.tokens[idx].span
    }

    fn bump(&mut self) -> Token {
        let t = self.tokens[self.pos].clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, kind: &Tok) -> Option<Token> {
        if self.tok() == kind {
            Some(self.bump())
        } else {
            None
        }
    }

    fn expected(&self, what: &str) -> Diag {
        let t = &self.tokens[self.pos];
        if t.kind == Tok::Eof {
            Diag::new(
                "E0102",
                format!("unexpected end of input: expected {what}"),
                t.span,
            )
        } else {
            Diag::new(
                "E0101",
                format!("expected {what}, found {}", t.kind.describe()),
                t.span,
            )
        }
    }

    fn expect(&mut self, kind: &Tok, what: &str) -> Result<Token, Diag> {
        if self.tok() == kind {
            Ok(self.bump())
        } else {
            Err(self.expected(what))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), Diag> {
        match self.tok().clone() {
            Tok::Ident(name) => {
                let sp = self.span();
                self.bump();
                Ok((name, sp))
            }
            _ => Err(self.expected(what)),
        }
    }

    fn make_lambda(&self, params: Vec<Param>, body: Expr, start: usize) -> Result<Expr, Diag> {
        let mut seen = HashSet::new();
        for p in &params {
            if !seen.insert(p.name.clone()) {
                return Err(Diag::new(
                    "E0207",
                    format!("duplicate parameter `{}`", p.name),
                    p.span,
                ));
            }
        }
        let span = Span::new(start, body.span.end);
        Ok(Expr {
            kind: ExprKind::Lambda {
                params,
                body: Box::new(body),
            },
            span,
        })
    }

    fn parse_program(&mut self) -> Result<Program, Diag> {
        let mut items = Vec::new();
        if self.tok() == &Tok::Eof {
            return Ok(Program { items });
        }
        loop {
            items.push(self.parse_item()?);
            if self.eat(&Tok::Semi).is_some() {
                if self.tok() == &Tok::Eof {
                    break;
                }
                continue;
            }
            if self.tok() == &Tok::Eof {
                break;
            }
            return Err(self.expected("`;` between items or end of input"));
        }
        Ok(Program { items })
    }

    fn is_fn_def_header(&self) -> bool {
        // pos already points at IDENT
        if !matches!(self.tok(), Tok::Ident(_)) {
            return false;
        }
        let mut i = self.pos + 2;
        if !matches!(self.tok_at(i), Tok::Ident(_)) {
            return false;
        }
        i += 1;
        while matches!(self.tok_at(i), Tok::Comma) {
            i += 1;
            if !matches!(self.tok_at(i), Tok::Ident(_)) {
                return false;
            }
            i += 1;
        }
        matches!(self.tok_at(i), Tok::RParen) && matches!(self.tok_at(i + 1), Tok::Equals)
    }

    fn parse_item(&mut self) -> Result<Item, Diag> {
        // use "path" (no semicolon here; the program loop consumes item separators)
        if matches!(self.tok(), Tok::Use) {
            let kw = self.bump();
            return match self.tok().clone() {
                Tok::Str(path) => {
                    let mut end = self.span().end;
                    self.bump();
                    let mut alias = None;
                    if self.eat(&Tok::As).is_some() {
                        let (name, nspan) = self.expect_ident("namespace alias after `as`")?;
                        if name == "_" {
                            return Err(Diag::new(
                                "E0207",
                                "namespace alias `_` is not allowed",
                                nspan,
                            ));
                        }
                        end = nspan.end;
                        alias = Some(name);
                    }
                    Ok(Item::Use {
                        path,
                        alias,
                        span: Span::new(kw.span.start, end),
                    })
                }
                _ => Err(self.expected("quoted module path after `use`")),
            };
        }
        if matches!(self.tok(), Tok::Type) {
            return self.parse_type_decl();
        }
        // name = expr
        if matches!(self.tok(), Tok::Ident(_)) && matches!(self.tok_at(self.pos + 1), Tok::Equals) {
            let (name, name_span) = self.expect_ident("definition name")?;
            self.bump(); // '='
            let expr = self.parse_expr()?;
            return Ok(Item::Def {
                name,
                name_span,
                expr,
            });
        }
        // name(p1,p2) = expr
        if matches!(self.tok(), Tok::Ident(_)) && matches!(self.tok_at(self.pos + 1), Tok::LParen) {
            if self.is_fn_def_header() {
                let (name, name_span) = self.expect_ident("definition name")?;
                self.bump(); // '('
                let mut params = Vec::new();
                if matches!(self.tok(), Tok::RParen) {
                    return Err(Diag::new(
                        "E0104",
                        "function definitions need at least one parameter; use `name=expr` for a value",
                        self.span(),
                    ));
                }
                let (pname, pspan) = self.expect_ident("parameter name")?;
                params.push(Param {
                    name: pname,
                    span: pspan,
                });
                while self.eat(&Tok::Comma).is_some() {
                    let (pname, pspan) = self.expect_ident("parameter name after `,`")?;
                    params.push(Param {
                        name: pname,
                        span: pspan,
                    });
                }
                self.expect(&Tok::RParen, "`)` after parameters")?;
                self.expect(&Tok::Equals, "`=` in function definition")?;
                let body = self.parse_expr()?;
                let lambda = self.make_lambda(params, body, name_span.start)?;
                return Ok(Item::Def {
                    name,
                    name_span,
                    expr: lambda,
                });
            }
            // Give a targeted message for `f() = expr`.
            if matches!(self.tok_at(self.pos + 2), Tok::RParen)
                && matches!(self.tok_at(self.pos + 3), Tok::Equals)
            {
                return Err(Diag::new(
                    "E0104",
                    "function definitions need at least one parameter; use `name=expr` for a value",
                    self.span_at(self.pos + 2),
                ));
            }
        }
        let expr = self.parse_expr()?;
        Ok(Item::Expr(expr))
    }

    fn parse_expr(&mut self) -> Result<Expr, Diag> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(Diag::new(
                "E0301",
                format!("program is nested too deeply (parser nesting limit {MAX_PARSE_DEPTH})"),
                self.span(),
            ));
        }
        self.depth += 1;
        let result = self.parse_ternary();
        self.depth -= 1;
        result
    }

    fn parse_ternary(&mut self) -> Result<Expr, Diag> {
        let cond = self.parse_binary(1)?;
        if matches!(self.tok(), Tok::Question) {
            self.bump();
            let then_branch = self.parse_expr()?;
            if !matches!(self.tok(), Tok::Colon) {
                return Err(self.expected("`:` in ternary expression"));
            }
            self.bump();
            let else_branch = self.parse_expr()?;
            let span = Span::new(cond.span.start, else_branch.span.end);
            return Ok(Expr {
                kind: ExprKind::If {
                    cond: Box::new(cond),
                    then_branch: Box::new(then_branch),
                    else_branch: Box::new(else_branch),
                },
                span,
            });
        }
        Ok(cond)
    }

    fn binop(tok: &Tok) -> Option<(BinOp, u8)> {
        Some(match tok {
            Tok::OrOr => (BinOp::Or, 1),
            Tok::AndAnd => (BinOp::And, 2),
            Tok::EqEq => (BinOp::Eq, 3),
            Tok::NotEq => (BinOp::Ne, 3),
            Tok::Lt => (BinOp::Lt, 4),
            Tok::Le => (BinOp::Le, 4),
            Tok::Gt => (BinOp::Gt, 4),
            Tok::Ge => (BinOp::Ge, 4),
            Tok::Plus => (BinOp::Add, 5),
            Tok::Minus => (BinOp::Sub, 5),
            Tok::PlusPlus => (BinOp::Concat, 5),
            Tok::Star => (BinOp::Mul, 6),
            Tok::Slash => (BinOp::Div, 6),
            Tok::Percent => (BinOp::Mod, 6),
            _ => return None,
        })
    }

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr, Diag> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = Parser::binop(self.tok()) {
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.parse_binary(prec + 1)?;
            let span = Span::merge(lhs.span, rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diag> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(Diag::new(
                "E0301",
                format!("program is nested too deeply (parser nesting limit {MAX_PARSE_DEPTH})"),
                self.span(),
            ));
        }
        self.depth += 1;
        let result = self.parse_unary_inner();
        self.depth -= 1;
        result
    }

    fn parse_unary_inner(&mut self) -> Result<Expr, Diag> {
        let op = match self.tok() {
            Tok::Minus => Some(UnOp::Neg),
            Tok::Bang => Some(UnOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            let start = self.span();
            self.bump();
            let operand = self.parse_unary()?;
            let span = Span::new(start.start, operand.span.end);
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op,
                    operand: Box::new(operand),
                },
                span,
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diag> {
        let mut expr = self.parse_primary()?;
        while matches!(self.tok(), Tok::LParen) {
            let lparen = self.bump().span;
            let mut args = Vec::new();
            if !matches!(self.tok(), Tok::RParen) {
                loop {
                    args.push(self.parse_expr()?);
                    if self.eat(&Tok::Comma).is_some() {
                        continue;
                    }
                    break;
                }
            }
            let rparen = self.expect(&Tok::RParen, "`)` after call arguments")?;
            let span = Span::new(expr.span.start, rparen.span.end);
            let _ = lparen;
            expr = Expr {
                kind: ExprKind::Call {
                    callee: Box::new(expr),
                    args,
                },
                span,
            };
        }
        Ok(expr)
    }

    fn parse_type_decl(&mut self) -> Result<Item, Diag> {
        let kw = self.bump(); // type
        let (name, name_span) = self.expect_ident("type name after `type`")?;
        let mut params = Vec::new();
        if self.eat(&Tok::LParen).is_some() {
            if matches!(self.tok(), Tok::RParen) {
                return Err(self.expected("type parameter name after `(`"));
            }
            loop {
                let (pname, pspan) = self.expect_ident("type parameter name")?;
                params.push(Param {
                    name: pname,
                    span: pspan,
                });
                if self.eat(&Tok::Comma).is_some() {
                    continue;
                }
                break;
            }
            self.expect(&Tok::RParen, "`)` after type parameters")?;
        }
        self.expect(&Tok::Equals, "`=` in type declaration")?;
        let mut variants = Vec::new();
        loop {
            let (vname, vspan) = self.expect_ident("constructor name after `=` or `|`")?;
            let mut fields = Vec::new();
            if self.eat(&Tok::LParen).is_some() {
                if matches!(self.tok(), Tok::RParen) {
                    return Err(self.expected("field type inside `(`"));
                }
                loop {
                    fields.push(self.parse_type_expr()?);
                    if self.eat(&Tok::Comma).is_some() {
                        continue;
                    }
                    break;
                }
                self.expect(&Tok::RParen, "`)` after constructor fields")?;
            }
            let end = self.tokens[self.pos - 1].span.end;
            variants.push(VariantDecl {
                name: vname,
                name_span: vspan,
                fields,
                span: Span::new(vspan.start, end),
            });
            if self.eat(&Tok::Pipe).is_some() {
                continue;
            }
            break;
        }
        let end = self.tokens[self.pos - 1].span.end;
        Ok(Item::Type(TypeDecl {
            name,
            name_span,
            params,
            variants,
            span: Span::new(kw.span.start, end),
        }))
    }

    fn parse_type_expr(&mut self) -> Result<TypeExpr, Diag> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(Diag::new(
                "E0301",
                format!("program is nested too deeply (parser nesting limit {MAX_PARSE_DEPTH})"),
                self.span(),
            ));
        }
        self.depth += 1;
        let result = self.parse_type_expr_inner();
        self.depth -= 1;
        result
    }

    fn parse_type_expr_inner(&mut self) -> Result<TypeExpr, Diag> {
        let token = self.tokens[self.pos].clone();
        let span = token.span;
        match token.kind {
            Tok::LBracket => {
                self.bump();
                let inner = self.parse_type_expr()?;
                let rb = self.expect(&Tok::RBracket, "`]` after list type")?;
                Ok(TypeExpr {
                    kind: TypeExprKind::List(Box::new(inner)),
                    span: Span::new(span.start, rb.span.end),
                })
            }
            Tok::LParen => {
                self.bump();
                let rp = self.expect(&Tok::RParen, "`)` of unit type `()`")?;
                Ok(TypeExpr {
                    kind: TypeExprKind::Unit,
                    span: Span::new(span.start, rp.span.end),
                })
            }
            Tok::Ident(mut name) => {
                self.bump();
                let mut name_end = span.end;
                while self.eat(&Tok::Dot).is_some() {
                    let (part, pspan) = self.expect_ident("type name after `.`")?;
                    name.push('.');
                    name.push_str(&part);
                    name_end = pspan.end;
                }
                let mut args = Vec::new();
                let end = if self.eat(&Tok::LParen).is_some() {
                    if matches!(self.tok(), Tok::RParen) {
                        return Err(self.expected("type argument inside `(`"));
                    }
                    loop {
                        args.push(self.parse_type_expr()?);
                        if self.eat(&Tok::Comma).is_some() {
                            continue;
                        }
                        break;
                    }
                    self.expect(&Tok::RParen, "`)` after type arguments")?
                        .span
                        .end
                } else {
                    name_end
                };
                Ok(TypeExpr {
                    kind: TypeExprKind::Named(name, args),
                    span: Span::new(span.start, end),
                })
            }
            _ => Err(self.expected("a type")),
        }
    }

    fn parse_match(&mut self) -> Result<Expr, Diag> {
        let kw = self.bump(); // match
        let scrutinee = self.parse_expr()?;
        self.expect(&Tok::LBrace, "`{` after match expression")?;
        if matches!(self.tok(), Tok::RBrace) {
            return Err(Diag::new(
                "E0101",
                "match needs at least one arm",
                self.span(),
            ));
        }
        let mut arms = Vec::new();
        loop {
            // Arm-level or-patterns: `A | B => body` is desugared into one arm
            // per alternative (with the same guard/body). Patterns inside a
            // constructor/list alternative do not accept `|` yet.
            let mut patterns = Vec::new();
            loop {
                patterns.push(self.parse_pattern()?);
                if self.eat(&Tok::Pipe).is_some() {
                    continue;
                }
                break;
            }
            let guard = if self.eat(&Tok::When).is_some() {
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(&Tok::FatArrow, "`=>` after match pattern")?;
            let body = self.parse_expr()?;
            for pattern in patterns {
                arms.push(MatchArm {
                    pattern,
                    guard: guard.clone(),
                    body: body.clone(),
                });
            }
            if self.eat(&Tok::Semi).is_some() {
                if matches!(self.tok(), Tok::RBrace) {
                    break;
                }
                continue;
            }
            break;
        }
        let rb = self.expect(&Tok::RBrace, "`}` after match arms")?;
        Ok(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: Span::new(kw.span.start, rb.span.end),
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diag> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(Diag::new(
                "E0301",
                format!("program is nested too deeply (parser nesting limit {MAX_PARSE_DEPTH})"),
                self.span(),
            ));
        }
        self.depth += 1;
        let result = self.parse_pattern_inner();
        self.depth -= 1;
        result
    }

    fn parse_pattern_inner(&mut self) -> Result<Pattern, Diag> {
        let token = self.tokens[self.pos].clone();
        let span = token.span;
        match token.kind {
            Tok::Int(n) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Int(n),
                    span,
                })
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Str(s),
                    span,
                })
            }
            Tok::True => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Bool(true),
                    span,
                })
            }
            Tok::False => {
                self.bump();
                Ok(Pattern {
                    kind: PatternKind::Bool(false),
                    span,
                })
            }
            Tok::LParen => {
                self.bump();
                let rp = self.expect(&Tok::RParen, "`)` of unit pattern `()`")?;
                Ok(Pattern {
                    kind: PatternKind::Unit,
                    span: Span::new(span.start, rp.span.end),
                })
            }
            Tok::LBracket => {
                self.bump();
                if let Some(rb) = self.eat(&Tok::RBracket) {
                    return Ok(Pattern {
                        kind: PatternKind::List(Vec::new()),
                        span: Span::new(span.start, rb.span.end),
                    });
                }
                let mut items = Vec::new();
                loop {
                    items.push(self.parse_pattern()?);
                    if self.eat(&Tok::Comma).is_some() {
                        continue;
                    }
                    break;
                }
                let rb = self.expect(&Tok::RBracket, "`]` after list pattern")?;
                Ok(Pattern {
                    kind: PatternKind::List(items),
                    span: Span::new(span.start, rb.span.end),
                })
            }
            Tok::Ident(mut name) => {
                self.bump();
                let mut name_end = span.end;
                while self.eat(&Tok::Dot).is_some() {
                    let (part, pspan) = self.expect_ident("constructor name after `.`")?;
                    name.push('.');
                    name.push_str(&part);
                    name_end = pspan.end;
                }
                if self.eat(&Tok::LParen).is_some() {
                    if matches!(self.tok(), Tok::RParen) {
                        return Err(self.expected("pattern inside `(`"));
                    }
                    let mut args = Vec::new();
                    loop {
                        args.push(self.parse_pattern()?);
                        if self.eat(&Tok::Comma).is_some() {
                            continue;
                        }
                        break;
                    }
                    let rp = self.expect(&Tok::RParen, "`)` after constructor pattern")?;
                    Ok(Pattern {
                        kind: PatternKind::Ctor { name, args },
                        span: Span::new(span.start, rp.span.end),
                    })
                } else {
                    let kind = if name == "_" {
                        PatternKind::Wildcard
                    } else {
                        PatternKind::Name(name)
                    };
                    Ok(Pattern {
                        kind,
                        span: Span::new(span.start, name_end),
                    })
                }
            }
            _ => Err(self.expected("a pattern")),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, Diag> {
        let token = self.tokens[self.pos].clone();
        let span = token.span;
        match token.kind {
            Tok::Int(n) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Int(n),
                    span,
                })
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Str(s),
                    span,
                })
            }
            Tok::True => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(true),
                    span,
                })
            }
            Tok::False => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(false),
                    span,
                })
            }
            Tok::Ident(mut name) => {
                let mut end = span.end;
                self.bump();
                while self.eat(&Tok::Dot).is_some() {
                    let (part, pspan) = self.expect_ident("name after `.`")?;
                    name.push('.');
                    name.push_str(&part);
                    end = pspan.end;
                }
                Ok(Expr {
                    kind: ExprKind::Var(name),
                    span: Span::new(span.start, end),
                })
            }
            Tok::LParen => {
                self.bump();
                if let Some(rp) = self.eat(&Tok::RParen) {
                    return Ok(Expr {
                        kind: ExprKind::Unit,
                        span: Span::new(span.start, rp.span.end),
                    });
                }
                let inner = self.parse_expr()?;
                if matches!(self.tok(), Tok::Semi) {
                    let mut elems = vec![inner];
                    while self.eat(&Tok::Semi).is_some() {
                        if matches!(self.tok(), Tok::RParen) {
                            break;
                        }
                        elems.push(self.parse_expr()?);
                    }
                    let rp = self.expect(&Tok::RParen, "`)` to close block")?;
                    if elems.len() == 1 {
                        return Ok(elems.pop().unwrap());
                    }
                    return Ok(Expr {
                        kind: ExprKind::Seq(elems),
                        span: Span::new(span.start, rp.span.end),
                    });
                }
                self.expect(&Tok::RParen, "`)` to close parenthesized expression")?;
                Ok(inner)
            }
            Tok::LBracket => {
                self.bump();
                let mut elems = Vec::new();
                if !matches!(self.tok(), Tok::RBracket) {
                    loop {
                        elems.push(self.parse_expr()?);
                        if self.eat(&Tok::Comma).is_some() {
                            continue;
                        }
                        break;
                    }
                }
                let rb = self.expect(&Tok::RBracket, "`]` after list elements")?;
                Ok(Expr {
                    kind: ExprKind::List(elems),
                    span: Span::new(span.start, rb.span.end),
                })
            }
            Tok::Backslash => {
                self.bump();
                let mut params = Vec::new();
                if !matches!(self.tok(), Tok::Ident(_)) {
                    return Err(self.expected("parameter name after `\\`"));
                }
                let (name, pspan) = self.expect_ident("parameter name")?;
                params.push(Param { name, span: pspan });
                while self.eat(&Tok::Comma).is_some() {
                    let (name, pspan) = self.expect_ident("parameter name after `,`")?;
                    params.push(Param { name, span: pspan });
                }
                self.expect(&Tok::Dot, "`.` after lambda parameters")?;
                let body = self.parse_expr()?;
                self.make_lambda(params, body, span.start)
            }
            Tok::Let => {
                self.bump();
                let (name, _name_span) = self.expect_ident("name after `let`")?;
                self.expect(&Tok::Equals, "`=` after let binding name")?;
                let value = self.parse_expr()?;
                self.expect(&Tok::Semi, "`;` after let binding value")?;
                let body = self.parse_expr()?;
                let span = Span::new(span.start, body.span.end);
                Ok(Expr {
                    kind: ExprKind::Let {
                        name,
                        value: Box::new(value),
                        body: Box::new(body),
                    },
                    span,
                })
            }
            Tok::Match => self.parse_match(),
            _ => Err(self.expected("an expression")),
        }
    }
}
