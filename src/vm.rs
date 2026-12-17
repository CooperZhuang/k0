//! Stack bytecode virtual machine.
//!
//! Determinism: execution is driven only by the module, `argv`, `stdin`, and
//! the filesystem. A step budget and a call-depth budget bound execution.

use std::io::{Read, Write};
use std::rc::Rc;

use crate::builtins::Builtin;
use crate::bytecode::{Constant, MAX_ARGC, MAX_LIST_LEN, Module, Op};
use crate::diag::{Diag, Span};
use crate::format::quote_str;

pub const HOST_DEPTH_LIMIT: usize = 128;
pub const MAX_TRACE: usize = 32;
pub const DEFAULT_MAX_STEPS: u64 = 100_000_000;
pub const DEFAULT_MAX_DEPTH: usize = 10_000;

#[derive(Clone)]
pub struct Value {
    pub kind: ValueKind,
}

#[derive(Clone)]
pub enum ValueKind {
    Unit,
    Int(i64),
    Bool(bool),
    Str(Rc<String>),
    List(Rc<Vec<Value>>),
    Closure(Rc<Closure>),
    Builtin(Builtin),
}

#[derive(Clone)]
pub struct Closure {
    pub proto: u32,
    pub captures: Rc<Vec<Value>>,
}

impl Value {
    pub fn unit() -> Value {
        Value {
            kind: ValueKind::Unit,
        }
    }
    pub fn int(n: i64) -> Value {
        Value {
            kind: ValueKind::Int(n),
        }
    }
    pub fn bool(b: bool) -> Value {
        Value {
            kind: ValueKind::Bool(b),
        }
    }
    pub fn str(s: impl Into<String>) -> Value {
        Value {
            kind: ValueKind::Str(Rc::new(s.into())),
        }
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value {
            kind: ValueKind::List(Rc::new(v)),
        }
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.kind {
            ValueKind::Unit => write!(f, "()"),
            ValueKind::Int(n) => write!(f, "{n}"),
            ValueKind::Bool(b) => write!(f, "{b}"),
            ValueKind::Str(s) => write!(f, "{:?}", s),
            ValueKind::List(xs) => write!(f, "{xs:?}"),
            ValueKind::Closure(_) => write!(f, "<fn>"),
            ValueKind::Builtin(b) => write!(f, "<builtin {}>", b.name()),
        }
    }
}

pub struct RunOptions {
    pub max_steps: u64,
    pub max_depth: usize,
    pub args: Vec<String>,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            max_steps: DEFAULT_MAX_STEPS,
            max_depth: DEFAULT_MAX_DEPTH,
            args: Vec::new(),
        }
    }
}

pub fn run(module: &Module, opts: RunOptions) -> Result<Value, Diag> {
    let main = &module.protos[0];
    let mut vm = Vm::new(module, opts);
    let mut stack: Vec<Value> = std::iter::repeat_with(Value::unit)
        .take(main.num_locals as usize)
        .collect();
    let closure = Rc::new(Closure {
        proto: 0,
        captures: Rc::new(Vec::new()),
    });
    let mut frames = vec![Frame {
        closure,
        ip: 0,
        base: 0,
        nlocals: main.num_locals as usize,
    }];
    vm.run_frames(&mut stack, &mut frames)
}

/// Render a value in K0 literal-ish form. Fails for function values.
pub fn show_value(v: &Value) -> Result<String, ()> {
    match &v.kind {
        ValueKind::Unit => Ok("()".to_string()),
        ValueKind::Int(n) => Ok(n.to_string()),
        ValueKind::Bool(b) => Ok(b.to_string()),
        ValueKind::Str(s) => Ok(quote_str(s)),
        ValueKind::List(xs) => {
            let mut parts = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                parts.push(show_value(x)?);
            }
            Ok(format!("[{}]", parts.join(", ")))
        }
        ValueKind::Closure(_) | ValueKind::Builtin(_) => Err(()),
    }
}

fn value_type_name(v: &Value) -> &'static str {
    match &v.kind {
        ValueKind::Unit => "()",
        ValueKind::Int(_) => "Int",
        ValueKind::Bool(_) => "Bool",
        ValueKind::Str(_) => "Str",
        ValueKind::List(_) => "List",
        ValueKind::Closure(_) | ValueKind::Builtin(_) => "function",
    }
}

fn malformed(msg: impl Into<String>, loc: Span) -> Diag {
    Diag::new(
        "E0498",
        format!("invalid bytecode at runtime: {}", msg.into()),
        loc,
    )
}

fn pop(stack: &mut Vec<Value>, loc: Span, what: &str) -> Result<Value, Diag> {
    stack
        .pop()
        .ok_or_else(|| malformed(format!("stack underflow while evaluating `{what}`"), loc))
}

fn want_int(v: Value, what: &str, loc: Span) -> Result<i64, Diag> {
    match v.kind {
        ValueKind::Int(n) => Ok(n),
        other => Err(malformed(
            format!(
                "{what} expected Int, found {}",
                value_type_name(&Value { kind: other })
            ),
            loc,
        )),
    }
}

fn want_bool(v: Value, what: &str, loc: Span) -> Result<bool, Diag> {
    match v.kind {
        ValueKind::Bool(b) => Ok(b),
        other => Err(malformed(
            format!(
                "{what} expected Bool, found {}",
                value_type_name(&Value { kind: other })
            ),
            loc,
        )),
    }
}

fn want_str(v: Value, what: &str, loc: Span) -> Result<Rc<String>, Diag> {
    match v.kind {
        ValueKind::Str(s) => Ok(s),
        other => Err(malformed(
            format!(
                "{what} expected Str, found {}",
                value_type_name(&Value { kind: other })
            ),
            loc,
        )),
    }
}

fn want_list(v: Value, what: &str, loc: Span) -> Result<Rc<Vec<Value>>, Diag> {
    match v.kind {
        ValueKind::List(xs) => Ok(xs),
        other => Err(malformed(
            format!(
                "{what} expected List, found {}",
                value_type_name(&Value { kind: other })
            ),
            loc,
        )),
    }
}

fn values_equal(a: &Value, b: &Value, loc: Span) -> Result<bool, Diag> {
    match (&a.kind, &b.kind) {
        (ValueKind::Unit, ValueKind::Unit) => Ok(true),
        (ValueKind::Int(x), ValueKind::Int(y)) => Ok(x == y),
        (ValueKind::Bool(x), ValueKind::Bool(y)) => Ok(x == y),
        (ValueKind::Str(x), ValueKind::Str(y)) => Ok(x == y),
        (ValueKind::List(xs), ValueKind::List(ys)) => {
            if xs.len() != ys.len() {
                return Ok(false);
            }
            for (x, y) in xs.iter().zip(ys.iter()) {
                if !values_equal(x, y, loc)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (ValueKind::Closure(_), _)
        | (ValueKind::Builtin(_), _)
        | (_, ValueKind::Closure(_))
        | (_, ValueKind::Builtin(_)) => Err(Diag::new(
            "E0407",
            "function values cannot be compared with `==` or `!=`",
            loc,
        )),
        _ => Ok(false),
    }
}

fn eval_binop(op: Op, a: Value, b: Value, loc: Span) -> Result<Value, Diag> {
    match op {
        Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod => {
            let sym = match op {
                Op::Add => "+",
                Op::Sub => "-",
                Op::Mul => "*",
                Op::Div => "/",
                _ => "%",
            };
            let x = want_int(a, &format!("`{sym}` left operand"), loc)?;
            let y = want_int(b, &format!("`{sym}` right operand"), loc)?;
            let value = match op {
                Op::Add => x.checked_add(y).ok_or_else(|| {
                    Diag::new(
                        "E0402",
                        format!("integer overflow in `{sym}` ({x} {sym} {y})"),
                        loc,
                    )
                })?,
                Op::Sub => x.checked_sub(y).ok_or_else(|| {
                    Diag::new(
                        "E0402",
                        format!("integer overflow in `{sym}` ({x} {sym} {y})"),
                        loc,
                    )
                })?,
                Op::Mul => x.checked_mul(y).ok_or_else(|| {
                    Diag::new(
                        "E0402",
                        format!("integer overflow in `{sym}` ({x} {sym} {y})"),
                        loc,
                    )
                })?,
                Op::Div => {
                    if y == 0 {
                        return Err(Diag::new("E0401", "division by zero in `/`", loc));
                    }
                    x.checked_div(y).ok_or_else(|| {
                        Diag::new("E0402", "integer overflow in `/` (i64::MIN / -1)", loc)
                    })?
                }
                Op::Mod => {
                    if y == 0 {
                        return Err(Diag::new("E0401", "division by zero in `%`", loc));
                    }
                    x.checked_rem(y).ok_or_else(|| {
                        Diag::new("E0402", "integer overflow in `%` (i64::MIN % -1)", loc)
                    })?
                }
                _ => unreachable!(),
            };
            Ok(Value::int(value))
        }
        Op::Concat => {
            let x = want_str(a, "`++` left operand", loc)?;
            let y = want_str(b, "`++` right operand", loc)?;
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(&x);
            s.push_str(&y);
            Ok(Value::str(s))
        }
        Op::Lt | Op::Le | Op::Gt | Op::Ge => {
            let x = want_int(a, "left comparison operand", loc)?;
            let y = want_int(b, "right comparison operand", loc)?;
            let r = match op {
                Op::Lt => x < y,
                Op::Le => x <= y,
                Op::Gt => x > y,
                _ => x >= y,
            };
            Ok(Value::bool(r))
        }
        Op::Eq | Op::Ne => {
            let eq = values_equal(&a, &b, loc)?;
            Ok(Value::bool(if op == Op::Eq { eq } else { !eq }))
        }
        _ => Err(malformed("unexpected opcode in binary dispatch", loc)),
    }
}

struct Frame {
    closure: Rc<Closure>,
    ip: usize,
    base: usize,
    nlocals: usize,
}

struct Vm<'m> {
    module: &'m Module,
    globals: Vec<Option<Value>>,
    steps: u64,
    max_steps: u64,
    max_depth: usize,
    args: Vec<String>,
    stdin_cache: Option<Rc<String>>,
    host_depth: usize,
}

impl<'m> Vm<'m> {
    fn new(module: &'m Module, opts: RunOptions) -> Vm<'m> {
        Vm {
            module,
            globals: vec![None; module.globals.len()],
            steps: 0,
            max_steps: opts.max_steps,
            max_depth: opts.max_depth,
            args: opts.args,
            stdin_cache: None,
            host_depth: 0,
        }
    }

    fn append_trace(&self, e: &mut Diag, frames: &[Frame]) {
        for frame in frames.iter().rev() {
            if e.trace.len() >= MAX_TRACE {
                break;
            }
            let proto = match self.module.protos.get(frame.closure.proto as usize) {
                Some(p) => p,
                None => continue,
            };
            let span = if frame.ip > 0 {
                proto.locations.get(frame.ip - 1).copied()
            } else {
                proto.locations.first().copied()
            };
            e.trace.push(crate::diag::Trace {
                function: proto.name.clone(),
                span,
            });
        }
    }

    fn run_frames(
        &mut self,
        stack: &mut Vec<Value>,
        frames: &mut Vec<Frame>,
    ) -> Result<Value, Diag> {
        if self.host_depth >= HOST_DEPTH_LIMIT {
            return Err(Diag::new(
                "E0404",
                "call depth limit exceeded in nested higher-order calls",
                Span::zero(),
            ));
        }
        self.host_depth += 1;
        let res = self.run_frames_inner(stack, frames);
        self.host_depth -= 1;
        match res {
            Ok(v) => Ok(v),
            Err(mut e) => {
                self.append_trace(&mut e, frames);
                Err(e)
            }
        }
    }

    fn run_frames_inner(
        &mut self,
        stack: &mut Vec<Value>,
        frames: &mut Vec<Frame>,
    ) -> Result<Value, Diag> {
        loop {
            let fidx = frames.len() - 1;
            let (ip, proto_id) = {
                let f = &frames[fidx];
                (f.ip, f.closure.proto as usize)
            };
            let (op, loc, code_len) = {
                let p = match self.module.protos.get(proto_id) {
                    Some(p) => p,
                    None => {
                        return Err(Diag::bare(
                            "E0498",
                            "invalid bytecode at runtime: bad function prototype",
                        ));
                    }
                };
                if ip >= p.code.len() {
                    return Err(Diag::bare(
                        "E0498",
                        format!(
                            "invalid bytecode at runtime: instruction pointer {ip} outside `{}`",
                            p.name
                        ),
                    ));
                }
                (p.code[ip], p.locations[ip], p.code.len())
            };
            self.steps = self.steps.saturating_add(1);
            if self.steps > self.max_steps {
                return Err(Diag::new(
                    "E0403",
                    format!(
                        "step limit exceeded ({} steps); raise it with --max-steps",
                        self.max_steps
                    ),
                    loc,
                ));
            }
            frames[fidx].ip = ip + 1;

            match op {
                Op::Const(idx) => {
                    let c = match self.module.constants.get(idx as usize) {
                        Some(c) => c,
                        None => return Err(malformed("constant index out of range", loc)),
                    };
                    let v = match c {
                        Constant::Unit => Value::unit(),
                        Constant::Int(n) => Value::int(*n),
                        Constant::Bool(b) => Value::bool(*b),
                        Constant::Str(s) => Value::str(s.clone()),
                        Constant::Builtin(id) => match Builtin::from_id(*id) {
                            Some(b) => Value {
                                kind: ValueKind::Builtin(b),
                            },
                            None => return Err(malformed("unknown builtin constant", loc)),
                        },
                    };
                    stack.push(v);
                }
                Op::LoadLocal(slot) => {
                    let f = &frames[fidx];
                    let addr = f.base.saturating_add(slot as usize);
                    if slot as usize >= f.nlocals || addr >= stack.len() {
                        return Err(malformed("local slot out of range", loc));
                    }
                    let v = stack[addr].clone();
                    stack.push(v);
                }
                Op::SetLocal(slot) => {
                    let v = pop(stack, loc, "SetLocal")?;
                    let f = &frames[fidx];
                    if slot as usize >= f.nlocals {
                        return Err(malformed("local slot out of range", loc));
                    }
                    let addr = f.base + slot as usize;
                    if addr >= stack.len() {
                        return Err(malformed("local slot below stack base", loc));
                    }
                    stack[addr] = v;
                }
                Op::LoadCapture(idx) => {
                    let f = &frames[fidx];
                    let v = match f.closure.captures.get(idx as usize) {
                        Some(v) => v.clone(),
                        None => return Err(malformed("capture index out of range", loc)),
                    };
                    stack.push(v);
                }
                Op::LoadGlobal(idx) => {
                    let slot = match self.globals.get(idx as usize) {
                        Some(s) => s,
                        None => return Err(malformed("global index out of range", loc)),
                    };
                    match slot {
                        Some(v) => stack.push(v.clone()),
                        None => {
                            let name = self
                                .module
                                .globals
                                .get(idx as usize)
                                .cloned()
                                .unwrap_or_else(|| format!("#{idx}"));
                            return Err(Diag::new(
                                "E0409",
                                format!(
                                    "global `{name}` was read before its value was initialized"
                                ),
                                loc,
                            ));
                        }
                    }
                }
                Op::DefineGlobal(idx) => {
                    let v = pop(stack, loc, "DefineGlobal")?;
                    let slot = match self.globals.get_mut(idx as usize) {
                        Some(s) => s,
                        None => return Err(malformed("global index out of range", loc)),
                    };
                    if slot.is_some() {
                        return Err(malformed("global defined more than once", loc));
                    }
                    *slot = Some(v);
                }
                Op::MakeClosure(pid) => {
                    let (ncap, name) = match self.module.protos.get(pid as usize) {
                        Some(p) => (p.num_captures as usize, p.name.clone()),
                        None => return Err(malformed("prototype index out of range", loc)),
                    };
                    let _ = name;
                    if stack.len() < ncap {
                        return Err(malformed("not enough captures on stack", loc));
                    }
                    let start = stack.len() - ncap;
                    let captures: Vec<Value> = stack.split_off(start);
                    let cl = Rc::new(Closure {
                        proto: pid,
                        captures: Rc::new(captures),
                    });
                    stack.push(Value {
                        kind: ValueKind::Closure(cl),
                    });
                }
                Op::MakeList(n) => {
                    let n = n as usize;
                    if n > MAX_LIST_LEN {
                        return Err(Diag::new(
                            "E0413",
                            format!("list length limit exceeded ({MAX_LIST_LEN})"),
                            loc,
                        ));
                    }
                    if stack.len() < n {
                        return Err(malformed("not enough list elements on stack", loc));
                    }
                    let start = stack.len() - n;
                    let elems = stack.split_off(start);
                    stack.push(Value::list(elems));
                }
                Op::Call(argc) => {
                    let argc = argc as usize;
                    if argc > MAX_ARGC as usize {
                        return Err(malformed("call has too many arguments", loc));
                    }
                    if stack.len() < argc + 1 {
                        return Err(malformed("not enough arguments on stack", loc));
                    }
                    let args = stack.split_off(stack.len() - argc);
                    let callee = pop(stack, loc, "Call")?;
                    match callee.kind {
                        ValueKind::Closure(cl) => {
                            let pid = cl.proto as usize;
                            let (arity, nlocals, name) = match self.module.protos.get(pid) {
                                Some(p) => {
                                    (p.arity as usize, p.num_locals as usize, p.name.clone())
                                }
                                None => {
                                    return Err(malformed("bad closure prototype", loc));
                                }
                            };
                            if args.len() != arity {
                                return Err(malformed(
                                    format!(
                                        "function `{name}` expects {arity} argument(s), got {}",
                                        args.len()
                                    ),
                                    loc,
                                ));
                            }
                            if frames.len() >= self.max_depth {
                                return Err(Diag::new(
                                    "E0404",
                                    format!(
                                        "call depth limit exceeded ({} frames); raise it with --max-depth",
                                        self.max_depth
                                    ),
                                    loc,
                                ));
                            }
                            let base = stack.len();
                            stack.extend(args);
                            while stack.len() < base + nlocals {
                                stack.push(Value::unit());
                            }
                            frames.push(Frame {
                                closure: cl,
                                ip: 0,
                                base,
                                nlocals,
                            });
                        }
                        ValueKind::Builtin(b) => {
                            let r = self.call_builtin(b, args, loc)?;
                            stack.push(r);
                        }
                        other => {
                            return Err(malformed(
                                format!(
                                    "attempted to call a non-function value ({})",
                                    value_type_name(&Value { kind: other })
                                ),
                                loc,
                            ));
                        }
                    }
                }
                Op::TailCall(argc) => {
                    let argc = argc as usize;
                    if argc > MAX_ARGC as usize {
                        return Err(malformed("tail call has too many arguments", loc));
                    }
                    if stack.len() < argc + 1 {
                        return Err(malformed(
                            "not enough arguments on stack for tail call",
                            loc,
                        ));
                    }
                    let args = stack.split_off(stack.len() - argc);
                    let callee = pop(stack, loc, "TailCall")?;
                    match callee.kind {
                        ValueKind::Closure(cl) => {
                            let pid = cl.proto as usize;
                            let (arity, nlocals, name) = match self.module.protos.get(pid) {
                                Some(p) => {
                                    (p.arity as usize, p.num_locals as usize, p.name.clone())
                                }
                                None => {
                                    return Err(malformed("bad closure prototype", loc));
                                }
                            };
                            if args.len() != arity {
                                return Err(malformed(
                                    format!(
                                        "function `{name}` expects {arity} argument(s), got {}",
                                        args.len()
                                    ),
                                    loc,
                                ));
                            }
                            let base = frames[fidx].base;
                            stack.truncate(base);
                            stack.extend(args);
                            while stack.len() < base + nlocals {
                                stack.push(Value::unit());
                            }
                            frames[fidx] = Frame {
                                closure: cl,
                                ip: 0,
                                base,
                                nlocals,
                            };
                        }
                        ValueKind::Builtin(b) => {
                            let r = self.call_builtin(b, args, loc)?;
                            let base = frames[fidx].base;
                            frames.pop();
                            stack.truncate(base);
                            if frames.is_empty() {
                                return Ok(r);
                            }
                            stack.push(r);
                        }
                        other => {
                            return Err(malformed(
                                format!(
                                    "attempted to tail-call a non-function value ({})",
                                    value_type_name(&Value { kind: other })
                                ),
                                loc,
                            ));
                        }
                    }
                }
                Op::Jump(target) => {
                    let t = target as usize;
                    if t >= code_len {
                        return Err(malformed("jump target out of range", loc));
                    }
                    frames[fidx].ip = t;
                }
                Op::JumpIfFalse(target) => {
                    let cond = pop(stack, loc, "JumpIfFalse")?;
                    let b = want_bool(cond, "JumpIfFalse", loc)?;
                    if !b {
                        let t = target as usize;
                        if t >= code_len {
                            return Err(malformed("jump target out of range", loc));
                        }
                        frames[fidx].ip = t;
                    }
                }
                Op::Return => {
                    let result = pop(stack, loc, "Return")?;
                    let f = frames.pop().expect("frame");
                    stack.truncate(f.base);
                    if frames.is_empty() {
                        return Ok(result);
                    }
                    stack.push(result);
                }
                Op::Pop => {
                    pop(stack, loc, "Pop")?;
                }
                Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Div
                | Op::Mod
                | Op::Eq
                | Op::Ne
                | Op::Lt
                | Op::Le
                | Op::Gt
                | Op::Ge
                | Op::Concat => {
                    let b = pop(stack, loc, "binary operator")?;
                    let a = pop(stack, loc, "binary operator")?;
                    let v = eval_binop(op, a, b, loc)?;
                    stack.push(v);
                }
                Op::Neg => {
                    let v = pop(stack, loc, "Neg")?;
                    let n = want_int(v, "`-`", loc)?;
                    match n.checked_neg() {
                        Some(r) => stack.push(Value::int(r)),
                        None => {
                            return Err(Diag::new(
                                "E0402",
                                "integer overflow in unary `-` (negating i64::MIN)",
                                loc,
                            ));
                        }
                    }
                }
                Op::Not => {
                    let v = pop(stack, loc, "Not")?;
                    let b = want_bool(v, "`!`", loc)?;
                    stack.push(Value::bool(!b));
                }
            }
        }
    }

    fn call_builtin(&mut self, b: Builtin, args: Vec<Value>, loc: Span) -> Result<Value, Diag> {
        if args.len() != b.arity() {
            return Err(malformed(
                format!(
                    "builtin `{}` expects {} argument(s), got {}",
                    b.name(),
                    b.arity(),
                    args.len()
                ),
                loc,
            ));
        }
        let name = b.name();
        let mut it = args.into_iter();
        let mut next = |marker: &str| -> Result<Value, Diag> {
            it.next().ok_or_else(|| {
                malformed(
                    format!("missing argument for builtin `{name}` ({marker})"),
                    loc,
                )
            })
        };
        let result = match b {
            Builtin::Print => {
                let v = next("value")?;
                let text = match &v.kind {
                    ValueKind::Str(s) => s.as_str().to_string(),
                    _ => match show_value(&v) {
                        Ok(s) => s,
                        Err(()) => {
                            return Err(Diag::new("E0408", "cannot print a function value", loc));
                        }
                    },
                };
                let stdout = std::io::stdout();
                let mut lock = stdout.lock();
                let written = lock
                    .write_all(text.as_bytes())
                    .and_then(|_| lock.write_all(b"\n"));
                if let Err(e) = written {
                    return Err(Diag::new(
                        "E0411",
                        format!("I/O error while writing to stdout: {e}"),
                        loc,
                    ));
                }
                let _ = lock.flush();
                Value::unit()
            }
            Builtin::Show => {
                let v = next("value")?;
                match show_value(&v) {
                    Ok(s) => Value::str(s),
                    Err(()) => {
                        return Err(Diag::new(
                            "E0408",
                            "cannot show a function value as text",
                            loc,
                        ));
                    }
                }
            }
            Builtin::Len => {
                let xs = want_list(next("list")?, "len", loc)?;
                Value::int(xs.len() as i64)
            }
            Builtin::Slen => {
                let s = want_str(next("string")?, "slen", loc)?;
                Value::int(s.chars().count() as i64)
            }
            Builtin::Chars => {
                let s = want_str(next("string")?, "chars", loc)?;
                let mut out = Vec::new();
                for ch in s.chars() {
                    if out.len() >= MAX_LIST_LEN {
                        return Err(list_limit(loc));
                    }
                    out.push(Value::str(ch.to_string()));
                }
                Value::list(out)
            }
            Builtin::Nth => {
                let xs = want_list(next("list")?, "nth", loc)?;
                let i = want_int(next("index")?, "nth", loc)?;
                if i < 0 || i as usize >= xs.len() {
                    return Err(Diag::new(
                        "E0405",
                        format!(
                            "index out of bounds: index {} for list of length {}",
                            i,
                            xs.len()
                        ),
                        loc,
                    ));
                }
                xs[i as usize].clone()
            }
            Builtin::Push => {
                let xs = want_list(next("list")?, "push", loc)?;
                let x = next("value")?;
                if xs.len() >= MAX_LIST_LEN {
                    return Err(list_limit(loc));
                }
                let mut out = Vec::with_capacity(xs.len() + 1);
                out.extend(xs.iter().cloned());
                out.push(x);
                Value::list(out)
            }
            Builtin::Concat => {
                let xs = want_list(next("list")?, "concat", loc)?;
                let ys = want_list(next("list")?, "concat", loc)?;
                if xs.len() + ys.len() > MAX_LIST_LEN {
                    return Err(list_limit(loc));
                }
                let mut out = Vec::with_capacity(xs.len() + ys.len());
                out.extend(xs.iter().cloned());
                out.extend(ys.iter().cloned());
                Value::list(out)
            }
            Builtin::Range => {
                let a = want_int(next("start")?, "range", loc)?;
                let b = want_int(next("end")?, "range", loc)?;
                let count: i128 = b as i128 - a as i128;
                if count <= 0 {
                    Value::list(Vec::new())
                } else {
                    if count > MAX_LIST_LEN as i128 {
                        return Err(Diag::new(
                            "E0413",
                            format!(
                                "list length limit exceeded: range({a},{b}) would create {count} elements (limit {MAX_LIST_LEN})"
                            ),
                            loc,
                        ));
                    }
                    let mut out = Vec::with_capacity(count as usize);
                    let mut v = a;
                    for _ in 0..count {
                        out.push(Value::int(v));
                        v = match v.checked_add(1) {
                            Some(n) => n,
                            None => return Err(list_limit(loc)),
                        };
                    }
                    Value::list(out)
                }
            }
            Builtin::Reverse => {
                let xs = want_list(next("list")?, "reverse", loc)?;
                Value::list(xs.iter().rev().cloned().collect())
            }
            Builtin::Slice => {
                let xs = want_list(next("list")?, "slice", loc)?;
                let i = want_int(next("start")?, "slice", loc)?;
                let j = want_int(next("end")?, "slice", loc)?;
                if i < 0 || j < 0 || i > j || j as usize > xs.len() {
                    return Err(Diag::new(
                        "E0405",
                        format!(
                            "slice bounds out of range: [{}, {}) for list of length {}",
                            i,
                            j,
                            xs.len()
                        ),
                        loc,
                    ));
                }
                Value::list(xs[i as usize..j as usize].to_vec())
            }
            Builtin::Map => {
                let f = next("function")?;
                let xs = want_list(next("list")?, "map", loc)?;
                let mut out = Vec::with_capacity(xs.len());
                for x in xs.iter() {
                    if out.len() >= MAX_LIST_LEN {
                        return Err(list_limit(loc));
                    }
                    out.push(self.apply(f.clone(), vec![x.clone()], loc)?);
                }
                Value::list(out)
            }
            Builtin::Filter => {
                let f = next("function")?;
                let xs = want_list(next("list")?, "filter", loc)?;
                let mut out = Vec::new();
                for x in xs.iter() {
                    let r = self.apply(f.clone(), vec![x.clone()], loc)?;
                    let keep = match r.kind {
                        ValueKind::Bool(b) => b,
                        other => {
                            return Err(malformed(
                                format!(
                                    "filter predicate returned {} instead of Bool",
                                    value_type_name(&Value { kind: other })
                                ),
                                loc,
                            ));
                        }
                    };
                    if keep {
                        out.push(x.clone());
                    }
                }
                Value::list(out)
            }
            Builtin::Fold => {
                let f = next("function")?;
                let mut acc = next("initial value")?;
                let xs = want_list(next("list")?, "fold", loc)?;
                for x in xs.iter() {
                    acc = self.apply(f.clone(), vec![acc, x.clone()], loc)?;
                }
                acc
            }
            Builtin::Split => {
                let s = want_str(next("string")?, "split", loc)?;
                let sep = want_str(next("separator")?, "split", loc)?;
                if sep.is_empty() {
                    return Err(Diag::new("E0410", "split separator must not be empty", loc));
                }
                let mut out = Vec::new();
                for part in s.split(sep.as_str()) {
                    if out.len() >= MAX_LIST_LEN {
                        return Err(list_limit(loc));
                    }
                    out.push(Value::str(part));
                }
                Value::list(out)
            }
            Builtin::Join => {
                let xs = want_list(next("list")?, "join", loc)?;
                let sep = want_str(next("separator")?, "join", loc)?;
                let mut out = String::new();
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(&sep);
                    }
                    let s = match &x.kind {
                        ValueKind::Str(s) => s,
                        other => {
                            return Err(malformed(
                                format!(
                                    "join expected a list of Str, found {}",
                                    value_type_name(&Value {
                                        kind: other.clone()
                                    })
                                ),
                                loc,
                            ));
                        }
                    };
                    out.push_str(s);
                }
                Value::str(out)
            }
            Builtin::ToInt => {
                let s = want_str(next("string")?, "toInt", loc)?;
                match s.parse::<i64>() {
                    Ok(n) => Value::int(n),
                    Err(_) => {
                        return Err(Diag::new(
                            "E0406",
                            format!("cannot parse integer from {}", quote_str(&s)),
                            loc,
                        ));
                    }
                }
            }
            Builtin::ReadAll => {
                if self.stdin_cache.is_none() {
                    let mut buf = String::new();
                    match std::io::stdin().read_to_string(&mut buf) {
                        Ok(_) => self.stdin_cache = Some(Rc::new(buf)),
                        Err(e) => {
                            return Err(Diag::new(
                                "E0411",
                                format!("I/O error while reading stdin: {e}"),
                                loc,
                            ));
                        }
                    }
                }
                Value {
                    kind: ValueKind::Str(self.stdin_cache.as_ref().unwrap().clone()),
                }
            }
            Builtin::Argv => {
                if self.args.len() > MAX_LIST_LEN {
                    return Err(list_limit(loc));
                }
                Value::list(self.args.iter().cloned().map(Value::str).collect())
            }
            Builtin::ReadFile => {
                let path = want_str(next("path")?, "readFile", loc)?;
                match std::fs::read_to_string(path.as_str()) {
                    Ok(s) => Value::str(s),
                    Err(e) => {
                        return Err(Diag::new(
                            "E0411",
                            format!("cannot read file {}: {e}", quote_str(&path)),
                            loc,
                        ));
                    }
                }
            }
            Builtin::WriteFile => {
                let path = want_str(next("path")?, "writeFile", loc)?;
                let content = want_str(next("content")?, "writeFile", loc)?;
                match std::fs::write(path.as_str(), content.as_bytes()) {
                    Ok(()) => Value::unit(),
                    Err(e) => {
                        return Err(Diag::new(
                            "E0411",
                            format!("cannot write file {}: {e}", quote_str(&path)),
                            loc,
                        ));
                    }
                }
            }
            Builtin::Error => {
                let msg = want_str(next("message")?, "error", loc)?;
                return Err(Diag::new("E0412", format!("error: {msg}"), loc));
            }
        };
        Ok(result)
    }

    fn apply(&mut self, f: Value, args: Vec<Value>, loc: Span) -> Result<Value, Diag> {
        match f.kind {
            ValueKind::Closure(cl) => {
                let pid = cl.proto as usize;
                let (arity, nlocals, name) = match self.module.protos.get(pid) {
                    Some(p) => (p.arity as usize, p.num_locals as usize, p.name.clone()),
                    None => return Err(malformed("bad closure prototype", loc)),
                };
                if args.len() != arity {
                    return Err(malformed(
                        format!(
                            "function `{name}` expects {arity} argument(s), got {}",
                            args.len()
                        ),
                        loc,
                    ));
                }
                let mut stack = Vec::with_capacity(nlocals.max(arity));
                stack.extend(args);
                while stack.len() < nlocals {
                    stack.push(Value::unit());
                }
                let mut frames = vec![Frame {
                    closure: cl,
                    ip: 0,
                    base: 0,
                    nlocals,
                }];
                self.run_frames(&mut stack, &mut frames)
            }
            ValueKind::Builtin(b) => self.call_builtin(b, args, loc),
            other => Err(malformed(
                format!(
                    "attempted to call a non-function value ({})",
                    value_type_name(&Value { kind: other })
                ),
                loc,
            )),
        }
    }
}

fn list_limit(loc: Span) -> Diag {
    Diag::new(
        "E0413",
        format!("list length limit exceeded (limit {MAX_LIST_LEN})"),
        loc,
    )
}
