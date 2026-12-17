//! Stack bytecode virtual machine.
//!
//! Determinism: execution is driven only by the module, `argv`, `stdin`, and
//! the filesystem. A step budget and a call-depth budget bound execution.

use std::io::{Read, Write};
use std::rc::Rc;

use crate::adt::{
    CTOR_ERR, CTOR_JARR, CTOR_JBOOL, CTOR_JFIELD, CTOR_JNULL, CTOR_JNUM, CTOR_JOBJ, CTOR_JSTR,
    CTOR_NONE, CTOR_OK, CTOR_SOME,
};
use crate::builtins::Builtin;
use crate::bytecode::{Constant, CtorMeta, FnProto, MAX_ARGC, MAX_LIST_LEN, Module, Op};
use crate::diag::{Diag, Span};
use crate::format::quote_str;
use crate::json::Json;

pub const HOST_DEPTH_LIMIT: usize = 128;
pub const MAX_TRACE: usize = 32;
pub const DEFAULT_MAX_STEPS: u64 = 100_000_000;
pub const DEFAULT_MAX_DEPTH: usize = 10_000;

fn adt_value(ctor: u32, fields: Vec<Value>) -> Value {
    Value {
        kind: ValueKind::Adt(Rc::new(AdtValue { ctor, fields })),
    }
}

fn json_to_value(j: &Json) -> Value {
    match j {
        Json::Null => adt_value(CTOR_JNULL, vec![]),
        Json::Bool(b) => adt_value(CTOR_JBOOL, vec![Value::bool(*b)]),
        Json::Num(n) => adt_value(CTOR_JNUM, vec![Value::int(*n)]),
        Json::Str(s) => adt_value(CTOR_JSTR, vec![Value::str(s.clone())]),
        Json::Arr(xs) => adt_value(
            CTOR_JARR,
            vec![Value::list(xs.iter().map(json_to_value).collect())],
        ),
        Json::Obj(fields) => adt_value(
            CTOR_JOBJ,
            vec![Value::list(
                fields
                    .iter()
                    .map(|(k, v)| {
                        adt_value(CTOR_JFIELD, vec![Value::str(k.clone()), json_to_value(v)])
                    })
                    .collect(),
            )],
        ),
    }
}

fn value_to_json(v: &Value, loc: Span) -> Result<Json, Diag> {
    fn convert(v: &Value, loc: Span, depth: usize) -> Result<Json, Diag> {
        if depth > 256 {
            return Err(Diag::new(
                "E0413",
                "jsonStringify: JSON nesting exceeds limit 256",
                loc,
            ));
        }
        let err = || malformed("jsonStringify expected a Json value", loc);
        let ValueKind::Adt(a) = &v.kind else {
            return Err(err());
        };
        match a.ctor {
            CTOR_JNULL => Ok(Json::Null),
            CTOR_JBOOL => match a.fields.as_slice() {
                [
                    Value {
                        kind: ValueKind::Bool(b),
                    },
                ] => Ok(Json::Bool(*b)),
                _ => Err(err()),
            },
            CTOR_JNUM => match a.fields.as_slice() {
                [
                    Value {
                        kind: ValueKind::Int(n),
                    },
                ] => Ok(Json::Num(*n)),
                _ => Err(err()),
            },
            CTOR_JSTR => match a.fields.as_slice() {
                [
                    Value {
                        kind: ValueKind::Str(s),
                    },
                ] => Ok(Json::Str((**s).clone())),
                _ => Err(err()),
            },
            CTOR_JARR => match a.fields.as_slice() {
                [
                    Value {
                        kind: ValueKind::List(xs),
                    },
                ] => {
                    let mut out = Vec::with_capacity(xs.len());
                    for x in xs.iter() {
                        out.push(convert(x, loc, depth + 1)?);
                    }
                    Ok(Json::Arr(out))
                }
                _ => Err(err()),
            },
            CTOR_JOBJ => match a.fields.as_slice() {
                [
                    Value {
                        kind: ValueKind::List(fields),
                    },
                ] => {
                    let mut out = Vec::with_capacity(fields.len());
                    for field in fields.iter() {
                        let ValueKind::Adt(f) = &field.kind else {
                            return Err(err());
                        };
                        if f.ctor != CTOR_JFIELD {
                            return Err(err());
                        }
                        let [
                            Value {
                                kind: ValueKind::Str(key),
                            },
                            value,
                        ] = f.fields.as_slice()
                        else {
                            return Err(err());
                        };
                        out.push(((**key).clone(), convert(value, loc, depth + 1)?));
                    }
                    Ok(Json::Obj(out))
                }
                _ => Err(err()),
            },
            _ => Err(err()),
        }
    }
    convert(v, loc, 0)
}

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
    Adt(Rc<AdtValue>),
    Ctor(u32),
    Closure(Rc<Closure>),
    Builtin(Builtin),
}

#[derive(Clone)]
pub struct AdtValue {
    pub ctor: u32,
    pub fields: Vec<Value>,
}

#[derive(Clone)]
pub struct Closure {
    pub proto: Rc<FnProto>,
    pub captures: Rc<Vec<Value>>,
}

/// Deeply nested ADT values form Rc chains. The derived recursive `Drop` of
/// `Vec<Value>` would overflow the host stack while releasing such a chain
/// (e.g. a 20,000-deep `Nat` built by a fold), even when the program itself
/// stayed within every VM budget. `AdtValue` releases unique containers with
/// an explicit work stack; shared Rcs are merely decremented and the last
/// owner performs the iterative teardown. Ordinary scalar `Value`s keep the
/// compiler-generated default drop path.
fn needs_deep_drop(kind: &ValueKind) -> bool {
    match kind {
        ValueKind::List(xs) => Rc::strong_count(xs) == 1,
        ValueKind::Adt(a) => Rc::strong_count(a) == 1,
        ValueKind::Closure(c) => Rc::strong_count(c) == 1 && Rc::strong_count(&c.captures) == 1,
        _ => false,
    }
}

fn queue_value_kind(mut value: Value, stack: &mut Vec<ValueKind>) {
    let kind = std::mem::replace(&mut value.kind, ValueKind::Unit);
    if needs_deep_drop(&kind) {
        stack.push(kind);
    }
}

fn drain_queued_kinds(mut stack: Vec<ValueKind>) {
    while let Some(kind) = stack.pop() {
        match kind {
            ValueKind::List(rc) => {
                if let Ok(mut xs) = Rc::try_unwrap(rc) {
                    for value in xs.drain(..) {
                        queue_value_kind(value, &mut stack);
                    }
                }
            }
            ValueKind::Adt(rc) => {
                if let Ok(mut adt) = Rc::try_unwrap(rc) {
                    for value in adt.fields.drain(..) {
                        queue_value_kind(value, &mut stack);
                    }
                }
            }
            ValueKind::Closure(rc) => {
                if let Ok(closure) = Rc::try_unwrap(rc)
                    && let Ok(mut captures) = Rc::try_unwrap(closure.captures)
                {
                    for value in captures.drain(..) {
                        queue_value_kind(value, &mut stack);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Drop for AdtValue {
    fn drop(&mut self) {
        // Fast path: no unique container among the direct fields, so the
        // normal field drop is already shallow and non-recursive.
        if self.fields.is_empty() || !self.fields.iter().any(|v| needs_deep_drop(&v.kind)) {
            return;
        }
        let mut stack = Vec::with_capacity(self.fields.len());
        for mut value in self.fields.drain(..) {
            let kind = std::mem::replace(&mut value.kind, ValueKind::Unit);
            if needs_deep_drop(&kind) {
                stack.push(kind);
            }
        }
        drain_queued_kinds(stack);
    }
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
            ValueKind::Adt(a) => write!(f, "<adt {}>", a.ctor),
            ValueKind::Ctor(id) => write!(f, "<ctor {id}>"),
            ValueKind::Closure(_) => write!(f, "<fn>"),
            ValueKind::Builtin(b) => write!(f, "<builtin {}>", b.name()),
        }
    }
}

pub struct RunOptions {
    pub max_steps: u64,
    pub max_depth: usize,
    pub args: Vec<String>,
    /// When true, `print`/`eprint` output is collected by `run_captured`
    /// instead of written to the process streams.
    pub capture: bool,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            max_steps: DEFAULT_MAX_STEPS,
            max_depth: DEFAULT_MAX_DEPTH,
            args: Vec::new(),
            capture: false,
        }
    }
}

pub fn run(module: &Module, opts: RunOptions) -> Result<Value, Diag> {
    run_captured(module, opts).0
}

/// Run the module and also return captured stdout/stderr bytes. Bytes are
/// returned even when execution fails, so a test runner can report partial
/// output alongside the diagnostic. With `capture=false` the byte buffers stay
/// empty and output goes directly to the process streams as before.
pub fn run_captured(module: &Module, opts: RunOptions) -> (Result<Value, Diag>, Vec<u8>, Vec<u8>) {
    let mut vm = Vm::new(module, opts);
    let result = vm.run_main();
    (result, vm.captured_stdout, vm.captured_stderr)
}

/// Render a value in K0 literal-ish form. Fails for function-like values.
/// Uses an explicit work stack so deeply nested ADT/list values do not recurse
/// on the Rust call stack.
pub fn show_value(v: &Value, ctors: &[CtorMeta]) -> Result<String, ()> {
    enum Work<'a> {
        Value(&'a Value),
        Lit(&'static str),
    }
    let mut out = String::new();
    let mut stack = vec![Work::Value(v)];
    while let Some(work) = stack.pop() {
        match work {
            Work::Lit(text) => out.push_str(text),
            Work::Value(value) => match &value.kind {
                ValueKind::Unit => out.push_str("()"),
                ValueKind::Int(n) => out.push_str(&n.to_string()),
                ValueKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                ValueKind::Str(s) => out.push_str(&quote_str(s)),
                ValueKind::List(xs) => {
                    out.push('[');
                    stack.push(Work::Lit("]"));
                    for (i, x) in xs.iter().enumerate().rev() {
                        stack.push(Work::Value(x));
                        if i > 0 {
                            stack.push(Work::Lit(", "));
                        }
                    }
                }
                ValueKind::Adt(a) => {
                    let name = ctors
                        .get(a.ctor as usize)
                        .map(|c| c.name.as_str())
                        .ok_or(())?;
                    out.push_str(name);
                    if !a.fields.is_empty() {
                        out.push('(');
                        stack.push(Work::Lit(")"));
                        for (i, x) in a.fields.iter().enumerate().rev() {
                            stack.push(Work::Value(x));
                            if i > 0 {
                                stack.push(Work::Lit(", "));
                            }
                        }
                    }
                }
                ValueKind::Closure(_) | ValueKind::Builtin(_) | ValueKind::Ctor(_) => {
                    return Err(());
                }
            },
        }
    }
    Ok(out)
}

fn value_type_name(v: &Value) -> &'static str {
    match &v.kind {
        ValueKind::Unit => "()",
        ValueKind::Int(_) => "Int",
        ValueKind::Bool(_) => "Bool",
        ValueKind::Str(_) => "Str",
        ValueKind::List(_) => "List",
        ValueKind::Adt(_) => "ADT",
        ValueKind::Closure(_) | ValueKind::Builtin(_) | ValueKind::Ctor(_) => "function",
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
    let mut stack: Vec<(&Value, &Value)> = vec![(a, b)];
    while let Some((a, b)) = stack.pop() {
        match (&a.kind, &b.kind) {
            (ValueKind::Unit, ValueKind::Unit) => {}
            (ValueKind::Int(x), ValueKind::Int(y)) if x == y => {}
            (ValueKind::Bool(x), ValueKind::Bool(y)) if x == y => {}
            (ValueKind::Str(x), ValueKind::Str(y)) if x == y => {}
            (ValueKind::List(xs), ValueKind::List(ys)) => {
                if xs.len() != ys.len() {
                    return Ok(false);
                }
                stack.extend(xs.iter().zip(ys.iter()));
            }
            (ValueKind::Adt(x), ValueKind::Adt(y)) => {
                if x.ctor != y.ctor || x.fields.len() != y.fields.len() {
                    return Ok(false);
                }
                stack.extend(x.fields.iter().zip(y.fields.iter()));
            }
            (ValueKind::Closure(_), _)
            | (ValueKind::Builtin(_), _)
            | (ValueKind::Ctor(_), _)
            | (_, ValueKind::Closure(_))
            | (_, ValueKind::Builtin(_))
            | (_, ValueKind::Ctor(_)) => {
                return Err(Diag::new(
                    "E0407",
                    "function values cannot be compared with `==` or `!=`",
                    loc,
                ));
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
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
    protos: Vec<Rc<FnProto>>,
    globals: Vec<Option<Value>>,
    steps: u64,
    max_steps: u64,
    max_depth: usize,
    args: Vec<String>,
    stdin_cache: Option<Rc<String>>,
    host_depth: usize,
    capture: bool,
    captured_stdout: Vec<u8>,
    captured_stderr: Vec<u8>,
}

impl<'m> Vm<'m> {
    fn new(module: &'m Module, opts: RunOptions) -> Vm<'m> {
        Vm {
            module,
            protos: module.protos.iter().cloned().map(Rc::new).collect(),
            globals: vec![None; module.globals.len()],
            steps: 0,
            max_steps: opts.max_steps,
            max_depth: opts.max_depth,
            args: opts.args,
            stdin_cache: None,
            host_depth: 0,
            capture: opts.capture,
            captured_stdout: Vec::new(),
            captured_stderr: Vec::new(),
        }
    }

    fn run_main(&mut self) -> Result<Value, Diag> {
        let main = Rc::clone(&self.protos[0]);
        let nlocals = main.num_locals as usize;
        let mut stack: Vec<Value> = std::iter::repeat_with(Value::unit).take(nlocals).collect();
        let closure = Rc::new(Closure {
            proto: main,
            captures: Rc::new(Vec::new()),
        });
        let mut frames = vec![Frame {
            closure,
            ip: 0,
            base: 0,
            nlocals,
        }];
        self.run_frames(&mut stack, &mut frames)
    }

    fn emit_stdout(&mut self, text: &str, loc: Span) -> Result<(), Diag> {
        if self.capture {
            self.captured_stdout.extend_from_slice(text.as_bytes());
            self.captured_stdout.push(b'\n');
            return Ok(());
        }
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
        Ok(())
    }

    fn emit_stderr(&mut self, text: &str, loc: Span) -> Result<(), Diag> {
        if self.capture {
            self.captured_stderr.extend_from_slice(text.as_bytes());
            self.captured_stderr.push(b'\n');
            return Ok(());
        }
        let stderr = std::io::stderr();
        let mut lock = stderr.lock();
        let written = lock
            .write_all(text.as_bytes())
            .and_then(|_| lock.write_all(b"\n"));
        if let Err(e) = written {
            return Err(Diag::new(
                "E0411",
                format!("I/O error while writing to stderr: {e}"),
                loc,
            ));
        }
        let _ = lock.flush();
        Ok(())
    }

    fn append_trace(&self, e: &mut Diag, frames: &[Frame]) {
        for frame in frames.iter().rev() {
            if e.trace.len() >= MAX_TRACE {
                break;
            }
            let proto = &frame.closure.proto;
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
        // The current frame lives in a local for the whole dispatch loop;
        // `frames` holds only callers. This avoids indexing the frame vector
        // and reloading its fields on every bytecode instruction.
        let mut current = frames.pop().expect("entry frame");
        let res = self.run_frames_inner(stack, frames, &mut current);
        self.host_depth -= 1;
        match res {
            Ok(v) => Ok(v),
            Err(mut e) => {
                frames.push(current); // restore it so the trace includes it
                self.append_trace(&mut e, frames);
                Err(e)
            }
        }
    }

    fn run_frames_inner(
        &mut self,
        stack: &mut Vec<Value>,
        frames: &mut Vec<Frame>,
        cur: &mut Frame,
    ) -> Result<Value, Diag> {
        loop {
            let ip = cur.ip;
            let (op, loc, code_len) = {
                let p = &cur.closure.proto;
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
            cur.ip = ip + 1;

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
                        Constant::Ctor(id) => {
                            let arity = match self.module.ctors.get(*id as usize) {
                                Some(c) => c.arity,
                                None => return Err(malformed("unknown constructor constant", loc)),
                            };
                            if arity == 0 {
                                Value {
                                    kind: ValueKind::Adt(Rc::new(AdtValue {
                                        ctor: *id,
                                        fields: Vec::new(),
                                    })),
                                }
                            } else {
                                Value {
                                    kind: ValueKind::Ctor(*id),
                                }
                            }
                        }
                    };
                    stack.push(v);
                }
                Op::LoadLocal(slot) => {
                    let f = &*cur;
                    let addr = f.base.saturating_add(slot as usize);
                    if slot as usize >= f.nlocals || addr >= stack.len() {
                        return Err(malformed("local slot out of range", loc));
                    }
                    let v = stack[addr].clone();
                    stack.push(v);
                }
                Op::SetLocal(slot) => {
                    let v = pop(stack, loc, "SetLocal")?;
                    let f = &*cur;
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
                    let f = &*cur;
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
                    let proto = match self.protos.get(pid as usize) {
                        Some(p) => Rc::clone(p),
                        None => return Err(malformed("prototype index out of range", loc)),
                    };
                    let ncap = proto.num_captures as usize;
                    if stack.len() < ncap {
                        return Err(malformed("not enough captures on stack", loc));
                    }
                    let start = stack.len() - ncap;
                    let captures: Vec<Value> = stack.split_off(start);
                    let cl = Rc::new(Closure {
                        proto,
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
                    // Fast call path: remove the callee in place and let the
                    // existing argument slots become the callee locals. The
                    // previous split_off-based implementation allocated a Vec
                    // on every call.
                    let callee_pos = stack.len() - argc - 1;
                    let callee = stack.remove(callee_pos);
                    match callee.kind {
                        ValueKind::Closure(cl) => {
                            let arity = cl.proto.arity as usize;
                            let nlocals = cl.proto.num_locals as usize;
                            if argc != arity {
                                let name = cl.proto.name.as_str();
                                return Err(malformed(
                                    format!(
                                        "function `{name}` expects {arity} argument(s), got {argc}"
                                    ),
                                    loc,
                                ));
                            }
                            if frames.len() + 1 >= self.max_depth {
                                return Err(Diag::new(
                                    "E0404",
                                    format!(
                                        "call depth limit exceeded ({} frames); raise it with --max-depth",
                                        self.max_depth
                                    ),
                                    loc,
                                ));
                            }
                            let base = callee_pos;
                            while stack.len() < base + nlocals {
                                stack.push(Value::unit());
                            }
                            let old = std::mem::replace(
                                cur,
                                Frame {
                                    closure: cl,
                                    ip: 0,
                                    base,
                                    nlocals,
                                },
                            );
                            frames.push(old);
                        }
                        ValueKind::Ctor(tag) => {
                            let arity = match self.module.ctors.get(tag as usize) {
                                Some(c) => c.arity as usize,
                                None => return Err(malformed("unknown constructor", loc)),
                            };
                            if argc != arity {
                                return Err(malformed(
                                    format!("constructor expects {arity} argument(s), got {argc}"),
                                    loc,
                                ));
                            }
                            let fields = stack.split_off(callee_pos);
                            stack.push(Value {
                                kind: ValueKind::Adt(Rc::new(AdtValue { ctor: tag, fields })),
                            });
                        }
                        ValueKind::Builtin(b) => {
                            let args = stack.split_off(callee_pos);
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
                    let callee_pos = stack.len() - argc - 1;
                    let callee = stack.remove(callee_pos);
                    match callee.kind {
                        ValueKind::Closure(cl) => {
                            let arity = cl.proto.arity as usize;
                            let nlocals = cl.proto.num_locals as usize;
                            if argc != arity {
                                let name = cl.proto.name.as_str();
                                return Err(malformed(
                                    format!(
                                        "function `{name}` expects {arity} argument(s), got {argc}"
                                    ),
                                    loc,
                                ));
                            }
                            let base = cur.base;
                            if callee_pos < base || base + argc > stack.len() {
                                return Err(malformed("tail-call stack underflow", loc));
                            }
                            // Move the arguments down onto this frame's local
                            // slots with swaps; no helper Vec is allocated.
                            for i in 0..argc {
                                stack.swap(base + i, callee_pos + i);
                            }
                            stack.truncate(base + argc);
                            while stack.len() < base + nlocals {
                                stack.push(Value::unit());
                            }
                            *cur = Frame {
                                closure: cl,
                                ip: 0,
                                base,
                                nlocals,
                            };
                        }
                        ValueKind::Ctor(tag) => {
                            let arity = match self.module.ctors.get(tag as usize) {
                                Some(c) => c.arity as usize,
                                None => return Err(malformed("unknown constructor", loc)),
                            };
                            if argc != arity {
                                return Err(malformed(
                                    format!("constructor expects {arity} argument(s), got {argc}"),
                                    loc,
                                ));
                            }
                            let fields = stack.split_off(callee_pos);
                            let r = Value {
                                kind: ValueKind::Adt(Rc::new(AdtValue { ctor: tag, fields })),
                            };
                            let base = cur.base;
                            stack.truncate(base);
                            match frames.pop() {
                                Some(caller) => {
                                    *cur = caller;
                                    stack.push(r);
                                }
                                None => return Ok(r),
                            }
                        }
                        ValueKind::Builtin(b) => {
                            let args = stack.split_off(callee_pos);
                            let r = self.call_builtin(b, args, loc)?;
                            let base = cur.base;
                            stack.truncate(base);
                            match frames.pop() {
                                Some(caller) => {
                                    *cur = caller;
                                    stack.push(r);
                                }
                                None => return Ok(r),
                            }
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
                    cur.ip = t;
                }
                Op::JumpIfFalse(target) => {
                    let cond = pop(stack, loc, "JumpIfFalse")?;
                    let b = want_bool(cond, "JumpIfFalse", loc)?;
                    if !b {
                        let t = target as usize;
                        if t >= code_len {
                            return Err(malformed("jump target out of range", loc));
                        }
                        cur.ip = t;
                    }
                }
                Op::Return => {
                    let result = pop(stack, loc, "Return")?;
                    stack.truncate(cur.base);
                    match frames.pop() {
                        Some(caller) => {
                            *cur = caller;
                            stack.push(result);
                        }
                        None => return Ok(result),
                    }
                }
                Op::TestCtor(id) => {
                    let v = pop(stack, loc, "TestCtor")?;
                    match &v.kind {
                        ValueKind::Adt(a) => stack.push(Value::bool(a.ctor == id)),
                        _ => return Err(malformed("TestCtor expected an ADT value", loc)),
                    }
                }
                Op::GetField(i) => {
                    let v = pop(stack, loc, "GetField")?;
                    match &v.kind {
                        ValueKind::Adt(a) => match a.fields.get(i as usize) {
                            Some(field) => stack.push(field.clone()),
                            None => return Err(malformed("field index out of range", loc)),
                        },
                        _ => return Err(malformed("GetField expected an ADT value", loc)),
                    }
                }
                Op::MatchFail => {
                    return Err(Diag::new("E0414", "no pattern arm matched the value", loc));
                }
                Op::ListLenEq(n) => {
                    let v = pop(stack, loc, "ListLenEq")?;
                    match &v.kind {
                        ValueKind::List(xs) => stack.push(Value::bool(xs.len() == n as usize)),
                        _ => return Err(malformed("ListLenEq expected a list value", loc)),
                    }
                }
                Op::GetIndex(i) => {
                    let v = pop(stack, loc, "GetIndex")?;
                    match &v.kind {
                        ValueKind::List(xs) => match xs.get(i as usize) {
                            Some(item) => stack.push(item.clone()),
                            None => return Err(malformed("list index out of range", loc)),
                        },
                        _ => return Err(malformed("GetIndex expected a list value", loc)),
                    }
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
                    _ => match show_value(&v, &self.module.ctors) {
                        Ok(s) => s,
                        Err(()) => {
                            return Err(Diag::new("E0408", "cannot print a function value", loc));
                        }
                    },
                };
                self.emit_stdout(&text, loc)?;
                Value::unit()
            }
            Builtin::Show => {
                let v = next("value")?;
                match show_value(&v, &self.module.ctors) {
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
                    out.push(self.apply_args(f.clone(), [x.clone()], loc)?);
                }
                Value::list(out)
            }
            Builtin::Filter => {
                let f = next("function")?;
                let xs = want_list(next("list")?, "filter", loc)?;
                let mut out = Vec::new();
                for x in xs.iter() {
                    let r = self.apply_args(f.clone(), [x.clone()], loc)?;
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
                    acc = self.apply_args(f.clone(), [acc, x.clone()], loc)?;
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
            Builtin::TryToInt => {
                let s = want_str(next("string")?, "tryToInt", loc)?;
                match s.parse::<i64>() {
                    Ok(n) => adt_value(CTOR_OK, vec![Value::int(n)]),
                    Err(_) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot parse integer from {}",
                            quote_str(&s)
                        ))],
                    ),
                }
            }
            Builtin::TryReadFile => {
                let path = want_str(next("path")?, "tryReadFile", loc)?;
                match std::fs::read_to_string(path.as_str()) {
                    Ok(s) => adt_value(CTOR_OK, vec![Value::str(s)]),
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot read file {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::TryWriteFile => {
                let path = want_str(next("path")?, "tryWriteFile", loc)?;
                let content = want_str(next("content")?, "tryWriteFile", loc)?;
                match std::fs::write(path.as_str(), content.as_bytes()) {
                    Ok(()) => adt_value(CTOR_OK, vec![Value::unit()]),
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot write file {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::Get => {
                let xs = want_list(next("list")?, "get", loc)?;
                let i = want_int(next("index")?, "get", loc)?;
                if i >= 0 && (i as usize) < xs.len() {
                    adt_value(CTOR_SOME, vec![xs[i as usize].clone()])
                } else {
                    adt_value(CTOR_NONE, vec![])
                }
            }
            Builtin::Eprint => {
                let v = next("value")?;
                let text = match &v.kind {
                    ValueKind::Str(s) => s.as_str().to_string(),
                    _ => match show_value(&v, &self.module.ctors) {
                        Ok(s) => s,
                        Err(()) => {
                            return Err(Diag::new("E0408", "cannot print a function value", loc));
                        }
                    },
                };
                self.emit_stderr(&text, loc)?;
                Value::unit()
            }
            Builtin::GetEnv => {
                let name = want_str(next("name")?, "getEnv", loc)?;
                match std::env::var(name.as_str()) {
                    Ok(v) => adt_value(CTOR_SOME, vec![Value::str(v)]),
                    Err(_) => adt_value(CTOR_NONE, vec![]),
                }
            }
            Builtin::Replace => {
                let s = want_str(next("string")?, "replace", loc)?;
                let from = want_str(next("from")?, "replace", loc)?;
                let to = want_str(next("to")?, "replace", loc)?;
                if from.is_empty() {
                    return Err(Diag::new(
                        "E0410",
                        "replace: the pattern to replace must be non-empty",
                        loc,
                    ));
                }
                Value::str(s.replace(from.as_str(), to.as_str()))
            }
            Builtin::StartsWith => {
                let s = want_str(next("string")?, "startsWith", loc)?;
                let prefix = want_str(next("prefix")?, "startsWith", loc)?;
                Value::bool(s.starts_with(prefix.as_str()))
            }
            Builtin::EndsWith => {
                let s = want_str(next("string")?, "endsWith", loc)?;
                let suffix = want_str(next("suffix")?, "endsWith", loc)?;
                Value::bool(s.ends_with(suffix.as_str()))
            }
            Builtin::Contains => {
                let s = want_str(next("string")?, "contains", loc)?;
                let needle = want_str(next("needle")?, "contains", loc)?;
                Value::bool(s.contains(needle.as_str()))
            }
            Builtin::Upper => {
                let s = want_str(next("string")?, "upper", loc)?;
                Value::str(s.to_uppercase())
            }
            Builtin::Lower => {
                let s = want_str(next("string")?, "lower", loc)?;
                Value::str(s.to_lowercase())
            }
            Builtin::Repeat => {
                let s = want_str(next("string")?, "repeat", loc)?;
                let n = want_int(next("count")?, "repeat", loc)?;
                if n <= 0 || s.is_empty() {
                    Value::str("")
                } else {
                    let count = n as usize;
                    if s.len().checked_mul(count).is_none() {
                        return Err(Diag::new(
                            "E0413",
                            "repeat: resulting string is too large",
                            loc,
                        ));
                    }
                    Value::str(s.repeat(count))
                }
            }
            Builtin::Chr => {
                let code = want_int(next("code")?, "chr", loc)?;
                let ch = if (0..=0x10FFFF).contains(&code) {
                    char::from_u32(code as u32)
                } else {
                    None
                };
                match ch {
                    Some(c) => Value::str(c.to_string()),
                    None => {
                        return Err(Diag::new(
                            "E0410",
                            format!("chr: {code} is not a valid Unicode scalar value"),
                            loc,
                        ));
                    }
                }
            }
            Builtin::Ord => {
                let s = want_str(next("string")?, "ord", loc)?;
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Value::int(c as u32 as i64),
                    _ => {
                        return Err(Diag::new(
                            "E0410",
                            "ord expects a string containing exactly one Unicode scalar value",
                            loc,
                        ));
                    }
                }
            }
            Builtin::TryReadDir => {
                let path = want_str(next("path")?, "tryReadDir", loc)?;
                match std::fs::read_dir(path.as_str()) {
                    Ok(entries) => {
                        let mut names = Vec::new();
                        for entry in entries {
                            let entry = match entry {
                                Ok(e) => e,
                                Err(e) => {
                                    return Ok(adt_value(
                                        CTOR_ERR,
                                        vec![Value::str(format!(
                                            "cannot read directory {}: {e}",
                                            quote_str(&path)
                                        ))],
                                    ));
                                }
                            };
                            match entry.file_name().into_string() {
                                Ok(name) => names.push(name),
                                Err(_) => {
                                    return Ok(adt_value(
                                        CTOR_ERR,
                                        vec![Value::str(format!(
                                            "directory {} contains a non-UTF-8 entry name",
                                            quote_str(&path)
                                        ))],
                                    ));
                                }
                            }
                        }
                        names.sort();
                        adt_value(
                            CTOR_OK,
                            vec![Value::list(names.into_iter().map(Value::str).collect())],
                        )
                    }
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot read directory {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::TryMakeDir => {
                let path = want_str(next("path")?, "tryMakeDir", loc)?;
                match std::fs::create_dir_all(path.as_str()) {
                    Ok(()) => adt_value(CTOR_OK, vec![Value::unit()]),
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot create directory {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::TryRemoveFile => {
                let path = want_str(next("path")?, "tryRemoveFile", loc)?;
                match std::fs::remove_file(path.as_str()) {
                    Ok(()) => adt_value(CTOR_OK, vec![Value::unit()]),
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot remove file {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::TryRemoveDir => {
                let path = want_str(next("path")?, "tryRemoveDir", loc)?;
                match std::fs::remove_dir(path.as_str()) {
                    Ok(()) => adt_value(CTOR_OK, vec![Value::unit()]),
                    Err(e) => adt_value(
                        CTOR_ERR,
                        vec![Value::str(format!(
                            "cannot remove directory {}: {e}",
                            quote_str(&path)
                        ))],
                    ),
                }
            }
            Builtin::TryCurrentDir => match std::env::current_dir() {
                Ok(p) => adt_value(CTOR_OK, vec![Value::str(p.to_string_lossy().into_owned())]),
                Err(e) => adt_value(
                    CTOR_ERR,
                    vec![Value::str(format!("cannot get current directory: {e}"))],
                ),
            },
            Builtin::Exists => {
                let path = want_str(next("path")?, "exists", loc)?;
                Value::bool(std::path::Path::new(path.as_str()).exists())
            }
            Builtin::JsonParse => {
                let text = want_str(next("JSON text")?, "jsonParse", loc)?;
                match crate::json::parse(text.as_str()) {
                    Ok(j) => adt_value(CTOR_OK, vec![json_to_value(&j)]),
                    Err(e) => adt_value(CTOR_ERR, vec![Value::str(e)]),
                }
            }
            Builtin::JsonStringify => {
                let v = next("Json value")?;
                let j = value_to_json(&v, loc)?;
                Value::str(crate::json::stringify(&j))
            }
        };
        Ok(result)
    }

    /// Invoke a function value with a fixed-size argument array. Closures get
    /// their VM stack filled directly (no per-callback Vec allocation); only
    /// the rarer builtin-as-a-value path converts the array to a Vec.
    fn apply_args<const N: usize>(
        &mut self,
        f: Value,
        args: [Value; N],
        loc: Span,
    ) -> Result<Value, Diag> {
        match f.kind {
            ValueKind::Closure(cl) => {
                let arity = cl.proto.arity as usize;
                let nlocals = cl.proto.num_locals as usize;
                if N != arity {
                    let name = cl.proto.name.as_str();
                    return Err(malformed(
                        format!("function `{name}` expects {arity} argument(s), got {N}"),
                        loc,
                    ));
                }
                let mut stack = Vec::with_capacity(nlocals.max(N));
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
            ValueKind::Ctor(tag) => {
                let arity = match self.module.ctors.get(tag as usize) {
                    Some(c) => c.arity as usize,
                    None => return Err(malformed("unknown constructor", loc)),
                };
                if N != arity {
                    return Err(malformed(
                        format!("constructor expects {arity} argument(s), got {N}"),
                        loc,
                    ));
                }
                let fields: Vec<Value> = args.into_iter().collect();
                Ok(Value {
                    kind: ValueKind::Adt(Rc::new(AdtValue { ctor: tag, fields })),
                })
            }
            ValueKind::Builtin(b) => self.call_builtin(b, Vec::from(args), loc),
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
