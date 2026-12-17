//! Compiles a type-checked AST to a self-contained K0 bytecode module.

use std::collections::HashMap;

use crate::ast::*;
use crate::builtins::Builtin;
use crate::bytecode::{
    Constant, CtorMeta, FnProto, MAX_ARGC, MAX_CAPTURES, MAX_LIST_LEN, MAX_LOCALS, Module, Op,
};
use crate::diag::{Diag, Span};

const MAX_CODE: usize = 1_000_000;
const MAX_CONSTANTS: usize = 1_000_000;
const MAX_PROTOS: usize = 1_000_000;
const MAX_GLOBALS: usize = 1_000_000;

#[cfg(test)]
pub fn compile(program: &Program, source_name: &str, source: &str) -> Result<Module, Diag> {
    compile_with_sources(program, vec![(source_name.to_string(), source.to_string())])
}

/// Compile a flat program whose spans are global offsets into the concatenation
/// of `sources` (in this order). Used by the multi-file loader and by `compile`.
pub fn compile_with_sources(
    program: &Program,
    sources: Vec<(String, String)>,
) -> Result<Module, Diag> {
    let layout = crate::adt::collect(program)?;
    let mut ctor_slots: Vec<Option<CtorMeta>> =
        (0..layout.ctor_arity.len()).map(|_| None).collect();
    for adt in &layout.adts {
        for v in &adt.variants {
            ctor_slots[v.ctor.id as usize] = Some(CtorMeta {
                name: v.ctor.name.clone(),
                arity: v.ctor.arity,
            });
        }
    }
    if ctor_slots.iter().any(|x| x.is_none()) {
        return Err(Diag::bare(
            "E0301",
            "internal compiler error: missing constructor metadata".to_string(),
        ));
    }
    let ctor_meta: Vec<CtorMeta> = ctor_slots.into_iter().flatten().collect();
    let mut c = Compiler {
        constants: Vec::new(),
        const_map: HashMap::new(),
        protos: Vec::new(),
        globals: HashMap::new(),
        global_names: Vec::new(),
        ctors_by_name: layout.ctor_by_name,
        ctor_arities: layout.ctor_arity,
        ctors_meta: ctor_meta,
        fns: Vec::new(),
    };
    c.protos.push(None); // main = proto 0
    c.fns.push(FnScope {
        name: "<main>".to_string(),
        arity: 0,
        code: Vec::new(),
        locations: Vec::new(),
        scopes: Vec::new(),
        next_local: 0,
        captures: Vec::new(),
    });
    c.compile_program(program)?;
    let main_last_span = match program.items.last() {
        Some(Item::Def { expr, .. }) => expr.span,
        Some(Item::Expr(e)) => e.span,
        Some(Item::Use { span, .. }) => *span,
        Some(Item::Type(td)) => td.span,
        None => Span::zero(),
    };
    let has_value = matches!(program.items.last(), Some(Item::Expr(_)));
    if !has_value {
        let cunit = c.add_const(Constant::Unit)?;
        c.emit(Op::Const(cunit), main_last_span)?;
    }
    c.emit(Op::Return, main_last_span)?;
    let main_scope = c.fns.pop().expect("main scope");
    let main_proto = FnProto {
        name: main_scope.name,
        arity: main_scope.arity,
        num_locals: main_scope.next_local,
        num_captures: 0,
        code: main_scope.code,
        locations: main_scope.locations,
    };
    c.protos[0] = Some(main_proto);
    let mut protos = Vec::with_capacity(c.protos.len());
    for (i, p) in c.protos.into_iter().enumerate() {
        match p {
            Some(p) => protos.push(p),
            None => {
                return Err(Diag::bare(
                    "E0301",
                    format!("internal compiler error: function prototype {i} was not finished"),
                ));
            }
        }
    }
    Ok(Module {
        sources,
        constants: c.constants,
        protos,
        ctors: c.ctors_meta,
        globals: c.global_names,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureSrc {
    Local(u32),
    Upvalue(u32),
}

#[derive(Clone, Copy, Debug)]
enum Access {
    Local(u32),
    Capture(u32),
    Global(u32),
    Builtin(u8),
    Ctor(u32),
}

struct FnScope {
    name: String,
    arity: u32,
    code: Vec<Op>,
    locations: Vec<Span>,
    scopes: Vec<HashMap<String, u32>>,
    next_local: u32,
    captures: Vec<CaptureSrc>,
}

impl FnScope {
    fn lookup_local(&self, name: &str) -> Option<u32> {
        for scope in self.scopes.iter().rev() {
            if let Some(&slot) = scope.get(name) {
                return Some(slot);
            }
        }
        None
    }
}

struct Compiler {
    constants: Vec<Constant>,
    const_map: HashMap<Constant, u32>,
    protos: Vec<Option<FnProto>>,
    globals: HashMap<String, u32>,
    global_names: Vec<String>,
    ctors_by_name: HashMap<String, u32>,
    ctor_arities: Vec<u32>,
    ctors_meta: Vec<CtorMeta>,
    fns: Vec<FnScope>,
}

impl Compiler {
    fn too_large(&self, what: impl Into<String>, span: Span) -> Diag {
        Diag::new("E0301", format!("program too large: {}", what.into()), span)
    }

    fn add_const(&mut self, c: Constant) -> Result<u32, Diag> {
        if let Some(&i) = self.const_map.get(&c) {
            return Ok(i);
        }
        if self.constants.len() >= MAX_CONSTANTS {
            return Err(self.too_large("too many constants", Span::zero()));
        }
        let i = self.constants.len() as u32;
        self.constants.push(c.clone());
        self.const_map.insert(c, i);
        Ok(i)
    }

    fn emit(&mut self, op: Op, span: Span) -> Result<usize, Diag> {
        let f = self.fns.last_mut().expect("current function");
        if f.code.len() >= MAX_CODE {
            let msg = format!(
                "function `{}` has more than {MAX_CODE} instructions",
                f.name
            );
            return Err(Diag::new(
                "E0301",
                format!("program too large: {msg}"),
                span,
            ));
        }
        f.code.push(op);
        f.locations.push(span);
        Ok(f.code.len() - 1)
    }

    fn current_level(&self) -> usize {
        self.fns.len() - 1
    }

    fn code_len_at(&self, level: usize) -> usize {
        self.fns[level].code.len()
    }

    fn patch_jump(
        &mut self,
        level: usize,
        idx: usize,
        target: usize,
        span: Span,
    ) -> Result<(), Diag> {
        if target > u32::MAX as usize {
            return Err(self.too_large("jump target does not fit in bytecode", span));
        }
        let f = &mut self.fns[level];
        match f.code[idx] {
            Op::Jump(_) => f.code[idx] = Op::Jump(target as u32),
            Op::JumpIfFalse(_) => f.code[idx] = Op::JumpIfFalse(target as u32),
            _ => unreachable!("patch_jump on non-jump opcode"),
        }
        Ok(())
    }

    fn alloc_local(&mut self, span: Span) -> Result<u32, Diag> {
        let f = self.fns.last_mut().expect("current function");
        let slot = f.next_local;
        if slot >= MAX_LOCALS {
            return Err(Diag::new(
                "E0301",
                format!(
                    "program too large: function `{}` needs more than {MAX_LOCALS} locals",
                    f.name
                ),
                span,
            ));
        }
        f.next_local += 1;
        Ok(slot)
    }

    fn add_capture(&mut self, level: usize, src: CaptureSrc) -> u32 {
        let f = &mut self.fns[level];
        if let Some(i) = f.captures.iter().position(|x| *x == src) {
            return i as u32;
        }
        let i = f.captures.len() as u32;
        f.captures.push(src);
        i
    }

    fn resolve(&mut self, level: usize, name: &str) -> Option<Access> {
        if let Some(slot) = self.fns[level].lookup_local(name) {
            return Some(Access::Local(slot));
        }
        if level == 0 {
            if let Some(&g) = self.globals.get(name) {
                return Some(Access::Global(g));
            }
            if let Some(&c) = self.ctors_by_name.get(name) {
                return Some(Access::Ctor(c));
            }
            return Builtin::by_name(name).map(|b| Access::Builtin(b.id()));
        }
        match self.resolve(level - 1, name)? {
            Access::Local(slot) => {
                let idx = self.add_capture(level, CaptureSrc::Local(slot));
                Some(Access::Capture(idx))
            }
            Access::Capture(idx) => {
                let idx = self.add_capture(level, CaptureSrc::Upvalue(idx));
                Some(Access::Capture(idx))
            }
            Access::Global(g) => Some(Access::Global(g)),
            Access::Builtin(b) => Some(Access::Builtin(b)),
            Access::Ctor(c) => Some(Access::Ctor(c)),
        }
    }

    fn emit_capture_loads(&mut self, caps: &[CaptureSrc], span: Span) -> Result<(), Diag> {
        for cap in caps {
            match *cap {
                CaptureSrc::Local(slot) => self.emit(Op::LoadLocal(slot), span)?,
                CaptureSrc::Upvalue(idx) => self.emit(Op::LoadCapture(idx), span)?,
            };
        }
        Ok(())
    }

    fn alloc_global(&mut self, name: &str, span: Span) -> Result<u32, Diag> {
        if self.globals.contains_key(name) || Builtin::by_name(name).is_some() {
            return Err(Diag::new(
                "E0206",
                format!("`{name}` is already defined"),
                span,
            ));
        }
        if self.global_names.len() >= MAX_GLOBALS {
            return Err(self.too_large("too many globals", span));
        }
        let slot = self.global_names.len() as u32;
        self.global_names.push(name.to_string());
        self.globals.insert(name.to_string(), slot);
        Ok(slot)
    }

    fn compile_lambda(
        &mut self,
        params: &[Param],
        body: &Expr,
        name: &str,
        span: Span,
    ) -> Result<(u32, Vec<CaptureSrc>), Diag> {
        if params.len() as u32 > MAX_ARGC {
            return Err(self.too_large(
                format!("function has more than {MAX_ARGC} parameters"),
                span,
            ));
        }
        let proto_id = self.protos.len() as u32;
        if self.protos.len() >= MAX_PROTOS {
            return Err(self.too_large("too many functions", span));
        }
        self.protos.push(None);
        let mut param_scope = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            param_scope.insert(p.name.clone(), i as u32);
        }
        self.fns.push(FnScope {
            name: name.to_string(),
            arity: params.len() as u32,
            code: Vec::new(),
            locations: Vec::new(),
            scopes: vec![param_scope],
            next_local: params.len() as u32,
            captures: Vec::new(),
        });
        let result = self.compile_expr(body, true);
        if let Err(e) = result {
            self.fns.pop();
            return Err(e);
        }
        self.emit(Op::Return, body.span)?;
        let scope = self.fns.pop().expect("lambda scope");
        if scope.captures.len() as u32 > MAX_CAPTURES {
            return Err(Diag::new(
                "E0301",
                format!(
                    "program too large: function `{}` closes over more than {MAX_CAPTURES} values",
                    scope.name
                ),
                span,
            ));
        }
        let proto = FnProto {
            name: scope.name,
            arity: scope.arity,
            num_locals: scope.next_local,
            num_captures: scope.captures.len() as u32,
            code: scope.code,
            locations: scope.locations,
        };
        self.protos[proto_id as usize] = Some(proto);
        Ok((proto_id, scope.captures))
    }

    fn compile_program(&mut self, program: &Program) -> Result<(), Diag> {
        let n = program.items.len();
        for (i, item) in program.items.iter().enumerate() {
            let is_last = i + 1 == n;
            match item {
                Item::Def {
                    name,
                    name_span,
                    expr,
                } => {
                    let slot = self.alloc_global(name, *name_span)?;
                    if let ExprKind::Lambda { params, body } = &expr.kind {
                        let (pid, caps) = self.compile_lambda(params, body, name, expr.span)?;
                        self.emit_capture_loads(&caps, expr.span)?;
                        self.emit(Op::MakeClosure(pid), expr.span)?;
                    } else {
                        self.compile_expr(expr, false)?;
                    }
                    self.emit(Op::DefineGlobal(slot), expr.span)?;
                }
                Item::Expr(e) => {
                    self.compile_expr(e, false)?;
                    if !is_last {
                        self.emit(Op::Pop, e.span)?;
                    }
                }
                Item::Use { .. } => {
                    // Resolved and stripped by the module loader.
                }
                Item::Type(_) => {
                    // Type declarations are compile-time metadata only.
                }
            }
        }
        Ok(())
    }

    fn compile_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        tail: bool,
        span: Span,
    ) -> Result<(), Diag> {
        let cand = self.alloc_local(span)?;
        self.compile_expr(scrutinee, false)?;
        self.emit(Op::SetLocal(cand), scrutinee.span)?;
        let level = self.current_level();
        let mut end_jumps = Vec::new();
        for arm in arms {
            let mut fail_jumps = Vec::new();
            let mut vars = HashMap::new();
            self.compile_pattern(&arm.pattern, cand, &mut fail_jumps, &mut vars)?;
            self.fns.last_mut().unwrap().scopes.push(vars);
            let body_result = (|| -> Result<(), Diag> {
                if let Some(guard) = &arm.guard {
                    self.compile_expr(guard, false)?;
                    let jump = self.emit(Op::JumpIfFalse(0), guard.span)?;
                    fail_jumps.push(jump);
                }
                self.compile_expr(&arm.body, tail)
            })();
            self.fns.last_mut().unwrap().scopes.pop();
            body_result?;
            let j = self.emit(Op::Jump(0), span)?;
            end_jumps.push(j);
            let next = self.code_len_at(level);
            for f in fail_jumps {
                self.patch_jump(level, f, next, span)?;
            }
        }
        self.emit(Op::MatchFail, span)?;
        let end = self.code_len_at(level);
        for j in end_jumps {
            self.patch_jump(level, j, end, span)?;
        }
        Ok(())
    }

    fn compile_pattern_literal(
        &mut self,
        cand: u32,
        constant: Constant,
        span: Span,
        fail_jumps: &mut Vec<usize>,
    ) -> Result<(), Diag> {
        let c = self.add_const(constant)?;
        self.emit(Op::LoadLocal(cand), span)?;
        self.emit(Op::Const(c), span)?;
        self.emit(Op::Eq, span)?;
        let j = self.emit(Op::JumpIfFalse(0), span)?;
        fail_jumps.push(j);
        Ok(())
    }

    fn compile_pattern(
        &mut self,
        pat: &Pattern,
        cand: u32,
        fail_jumps: &mut Vec<usize>,
        vars: &mut HashMap<String, u32>,
    ) -> Result<(), Diag> {
        let span = pat.span;
        match &pat.kind {
            PatternKind::Wildcard => Ok(()),
            PatternKind::Name(name) => {
                if let Some(&cid) = self.ctors_by_name.get(name) {
                    let arity = self.ctor_arities.get(cid as usize).copied().unwrap_or(0);
                    if arity != 0 {
                        return Err(Diag::new(
                            "E0204",
                            format!(
                                "constructor `{name}` expects {arity} pattern argument(s), got 0"
                            ),
                            span,
                        ));
                    }
                    self.emit(Op::LoadLocal(cand), span)?;
                    self.emit(Op::TestCtor(cid), span)?;
                    let j = self.emit(Op::JumpIfFalse(0), span)?;
                    fail_jumps.push(j);
                    Ok(())
                } else {
                    let slot = self.alloc_local(span)?;
                    self.emit(Op::LoadLocal(cand), span)?;
                    self.emit(Op::SetLocal(slot), span)?;
                    if vars.insert(name.clone(), slot).is_some() {
                        return Err(Diag::new(
                            "E0207",
                            format!("duplicate binding `{name}` in pattern"),
                            span,
                        ));
                    }
                    Ok(())
                }
            }
            PatternKind::Int(n) => {
                self.compile_pattern_literal(cand, Constant::Int(*n), span, fail_jumps)
            }
            PatternKind::Bool(b) => {
                self.compile_pattern_literal(cand, Constant::Bool(*b), span, fail_jumps)
            }
            PatternKind::Str(s) => {
                self.compile_pattern_literal(cand, Constant::Str(s.clone()), span, fail_jumps)
            }
            PatternKind::Unit => {
                self.compile_pattern_literal(cand, Constant::Unit, span, fail_jumps)
            }
            PatternKind::List(items) => {
                self.emit(Op::LoadLocal(cand), span)?;
                self.emit(Op::ListLenEq(items.len() as u32), span)?;
                let j = self.emit(Op::JumpIfFalse(0), span)?;
                fail_jumps.push(j);
                for (i, sub) in items.iter().enumerate() {
                    let slot = self.alloc_local(sub.span)?;
                    self.emit(Op::LoadLocal(cand), span)?;
                    self.emit(Op::GetIndex(i as u32), span)?;
                    self.emit(Op::SetLocal(slot), span)?;
                    self.compile_pattern(sub, slot, fail_jumps, vars)?;
                }
                Ok(())
            }
            PatternKind::Ctor { name, args } => {
                let Some(&cid) = self.ctors_by_name.get(name) else {
                    return Err(Diag::new(
                        "E0212",
                        format!("`{name}` is not a constructor"),
                        span,
                    ));
                };
                let arity = self.ctor_arities.get(cid as usize).copied().unwrap_or(0) as usize;
                if args.len() != arity {
                    return Err(Diag::new(
                        "E0204",
                        format!(
                            "constructor `{name}` expects {arity} pattern argument(s), got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                self.emit(Op::LoadLocal(cand), span)?;
                self.emit(Op::TestCtor(cid), span)?;
                let j = self.emit(Op::JumpIfFalse(0), span)?;
                fail_jumps.push(j);
                for (i, sub) in args.iter().enumerate() {
                    let slot = self.alloc_local(sub.span)?;
                    self.emit(Op::LoadLocal(cand), span)?;
                    self.emit(Op::GetField(i as u32), span)?;
                    self.emit(Op::SetLocal(slot), span)?;
                    self.compile_pattern(sub, slot, fail_jumps, vars)?;
                }
                Ok(())
            }
        }
    }

    fn compile_expr(&mut self, e: &Expr, tail: bool) -> Result<(), Diag> {
        let span = e.span;
        match &e.kind {
            ExprKind::Int(n) => {
                let c = self.add_const(Constant::Int(*n))?;
                self.emit(Op::Const(c), span)?;
            }
            ExprKind::Bool(b) => {
                let c = self.add_const(Constant::Bool(*b))?;
                self.emit(Op::Const(c), span)?;
            }
            ExprKind::Str(s) => {
                let c = self.add_const(Constant::Str(s.clone()))?;
                self.emit(Op::Const(c), span)?;
            }
            ExprKind::Unit => {
                let c = self.add_const(Constant::Unit)?;
                self.emit(Op::Const(c), span)?;
            }
            ExprKind::Var(name) => {
                let level = self.current_level();
                let access = self
                    .resolve(level, name)
                    .ok_or_else(|| Diag::new("E0201", format!("unbound name `{name}`"), span))?;
                match access {
                    Access::Local(slot) => {
                        self.emit(Op::LoadLocal(slot), span)?;
                    }
                    Access::Capture(idx) => {
                        self.emit(Op::LoadCapture(idx), span)?;
                    }
                    Access::Global(g) => {
                        self.emit(Op::LoadGlobal(g), span)?;
                    }
                    Access::Builtin(id) => {
                        let c = self.add_const(Constant::Builtin(id))?;
                        self.emit(Op::Const(c), span)?;
                    }
                    Access::Ctor(id) => {
                        let c = self.add_const(Constant::Ctor(id))?;
                        self.emit(Op::Const(c), span)?;
                    }
                }
            }
            ExprKind::List(items) => {
                if items.len() > MAX_LIST_LEN {
                    return Err(self.too_large(
                        format!("list literal has more than {MAX_LIST_LEN} elements"),
                        span,
                    ));
                }
                for it in items {
                    self.compile_expr(it, false)?;
                }
                self.emit(Op::MakeList(items.len() as u32), span)?;
            }
            ExprKind::Seq(items) => {
                for (i, it) in items.iter().enumerate() {
                    let last = i + 1 == items.len();
                    self.compile_expr(it, last && tail)?;
                    if !last {
                        self.emit(Op::Pop, it.span)?;
                    }
                }
            }
            ExprKind::Lambda { params, body } => {
                let (pid, caps) = self.compile_lambda(params, body, "<lambda>", span)?;
                self.emit_capture_loads(&caps, span)?;
                self.emit(Op::MakeClosure(pid), span)?;
            }
            ExprKind::Call { callee, args } => {
                if args.len() as u32 > MAX_ARGC {
                    return Err(
                        self.too_large(format!("call has more than {MAX_ARGC} arguments"), span)
                    );
                }
                self.compile_expr(callee, false)?;
                for a in args {
                    self.compile_expr(a, false)?;
                }
                let op = if tail {
                    Op::TailCall(args.len() as u32)
                } else {
                    Op::Call(args.len() as u32)
                };
                self.emit(op, span)?;
            }
            ExprKind::Let {
                name, value, body, ..
            } => {
                let slot = self.alloc_local(span)?;
                self.compile_expr(value, false)?;
                self.emit(Op::SetLocal(slot), value.span)?;
                let mut m = HashMap::new();
                m.insert(name.clone(), slot);
                self.fns.last_mut().unwrap().scopes.push(m);
                let result = self.compile_expr(body, tail);
                self.fns.last_mut().unwrap().scopes.pop();
                result?;
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.compile_expr(cond, false)?;
                let level = self.current_level();
                let jfalse = self.emit(Op::JumpIfFalse(0), cond.span)?;
                self.compile_expr(then_branch, tail)?;
                let jend = self.emit(Op::Jump(0), span)?;
                let else_target = self.code_len_at(level);
                self.patch_jump(level, jfalse, else_target, span)?;
                self.compile_expr(else_branch, tail)?;
                let end_target = self.code_len_at(level);
                self.patch_jump(level, jend, end_target, span)?;
            }
            ExprKind::Match { scrutinee, arms } => {
                self.compile_match(scrutinee, arms, tail, span)?;
            }
            ExprKind::Unary { op, operand } => {
                self.compile_expr(operand, false)?;
                self.emit(
                    match op {
                        UnOp::Neg => Op::Neg,
                        UnOp::Not => Op::Not,
                    },
                    span,
                )?;
            }
            ExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And => {
                    self.compile_expr(lhs, false)?;
                    let level = self.current_level();
                    let jfalse = self.emit(Op::JumpIfFalse(0), lhs.span)?;
                    self.compile_expr(rhs, tail)?;
                    let jend = self.emit(Op::Jump(0), span)?;
                    let false_target = self.code_len_at(level);
                    self.patch_jump(level, jfalse, false_target, span)?;
                    let c = self.add_const(Constant::Bool(false))?;
                    self.emit(Op::Const(c), span)?;
                    let end_target = self.code_len_at(level);
                    self.patch_jump(level, jend, end_target, span)?;
                }
                BinOp::Or => {
                    self.compile_expr(lhs, false)?;
                    let level = self.current_level();
                    let jrhs = self.emit(Op::JumpIfFalse(0), lhs.span)?;
                    let c = self.add_const(Constant::Bool(true))?;
                    self.emit(Op::Const(c), span)?;
                    let jend = self.emit(Op::Jump(0), span)?;
                    let rhs_target = self.code_len_at(level);
                    self.patch_jump(level, jrhs, rhs_target, span)?;
                    self.compile_expr(rhs, tail)?;
                    let end_target = self.code_len_at(level);
                    self.patch_jump(level, jend, end_target, span)?;
                }
                _ => {
                    self.compile_expr(lhs, false)?;
                    self.compile_expr(rhs, false)?;
                    let op = match op {
                        BinOp::Add => Op::Add,
                        BinOp::Sub => Op::Sub,
                        BinOp::Mul => Op::Mul,
                        BinOp::Div => Op::Div,
                        BinOp::Mod => Op::Mod,
                        BinOp::Concat => Op::Concat,
                        BinOp::Eq => Op::Eq,
                        BinOp::Ne => Op::Ne,
                        BinOp::Lt => Op::Lt,
                        BinOp::Le => Op::Le,
                        BinOp::Gt => Op::Gt,
                        BinOp::Ge => Op::Ge,
                        BinOp::And | BinOp::Or => unreachable!(),
                    };
                    self.emit(op, span)?;
                }
            },
        }
        Ok(())
    }
}
