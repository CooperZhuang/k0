//! K0 bytecode module, binary encoding, validation, and disassembly.

use crate::builtins::Builtin;
use crate::diag::{Diag, Source, Span};

pub const BYTECODE_VERSION: u32 = 4;
pub const MAGIC: &[u8; 4] = b"K0BC";
pub const MAX_LIST_LEN: usize = 1_000_000;
pub const MAX_ARGC: u32 = 1024;
pub const MAX_LOCALS: u32 = 65_535;
pub const MAX_CAPTURES: u32 = 65_535;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Const(u32),
    LoadLocal(u32),
    LoadCapture(u32),
    LoadGlobal(u32),
    DefineGlobal(u32),
    MakeClosure(u32),
    Call(u32),
    TailCall(u32),
    Jump(u32),
    JumpIfFalse(u32),
    Return,
    Pop,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Concat,
    Neg,
    Not,
    MakeList(u32),
    SetLocal(u32),
    TestCtor(u32),
    GetField(u32),
    MatchFail,
    ListLenEq(u32),
    GetIndex(u32),
}

impl Op {
    pub fn tag(&self) -> u8 {
        match self {
            Op::Const(_) => 0,
            Op::LoadLocal(_) => 1,
            Op::LoadCapture(_) => 2,
            Op::LoadGlobal(_) => 3,
            Op::DefineGlobal(_) => 4,
            Op::MakeClosure(_) => 5,
            Op::Call(_) => 6,
            Op::TailCall(_) => 7,
            Op::Jump(_) => 8,
            Op::JumpIfFalse(_) => 9,
            Op::Return => 10,
            Op::Pop => 11,
            Op::Add => 12,
            Op::Sub => 13,
            Op::Mul => 14,
            Op::Div => 15,
            Op::Mod => 16,
            Op::Eq => 17,
            Op::Ne => 18,
            Op::Lt => 19,
            Op::Le => 20,
            Op::Gt => 21,
            Op::Ge => 22,
            Op::Concat => 23,
            Op::Neg => 24,
            Op::Not => 25,
            Op::MakeList(_) => 26,
            Op::SetLocal(_) => 27,
            Op::TestCtor(_) => 28,
            Op::GetField(_) => 29,
            Op::MatchFail => 30,
            Op::ListLenEq(_) => 31,
            Op::GetIndex(_) => 32,
        }
    }

    pub fn operand(&self) -> Option<u32> {
        match self {
            Op::Const(x)
            | Op::LoadLocal(x)
            | Op::LoadCapture(x)
            | Op::LoadGlobal(x)
            | Op::DefineGlobal(x)
            | Op::MakeClosure(x)
            | Op::Call(x)
            | Op::TailCall(x)
            | Op::Jump(x)
            | Op::JumpIfFalse(x)
            | Op::MakeList(x)
            | Op::SetLocal(x)
            | Op::TestCtor(x)
            | Op::GetField(x)
            | Op::ListLenEq(x)
            | Op::GetIndex(x) => Some(*x),
            _ => None,
        }
    }

    pub fn from_parts(tag: u8, operand: Option<u32>) -> Option<Op> {
        fn need(tag: u8, operand: Option<u32>) -> Option<Op> {
            let x = operand?;
            Some(match tag {
                0 => Op::Const(x),
                1 => Op::LoadLocal(x),
                2 => Op::LoadCapture(x),
                3 => Op::LoadGlobal(x),
                4 => Op::DefineGlobal(x),
                5 => Op::MakeClosure(x),
                6 => Op::Call(x),
                7 => Op::TailCall(x),
                8 => Op::Jump(x),
                9 => Op::JumpIfFalse(x),
                26 => Op::MakeList(x),
                27 => Op::SetLocal(x),
                28 => Op::TestCtor(x),
                29 => Op::GetField(x),
                31 => Op::ListLenEq(x),
                32 => Op::GetIndex(x),
                _ => return None,
            })
        }
        if matches!(
            tag,
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 26 | 27 | 28 | 29 | 31 | 32
        ) {
            return need(tag, operand);
        }
        if operand.is_some() {
            return None;
        }
        Some(match tag {
            10 => Op::Return,
            11 => Op::Pop,
            12 => Op::Add,
            13 => Op::Sub,
            14 => Op::Mul,
            15 => Op::Div,
            16 => Op::Mod,
            17 => Op::Eq,
            18 => Op::Ne,
            19 => Op::Lt,
            20 => Op::Le,
            21 => Op::Gt,
            22 => Op::Ge,
            23 => Op::Concat,
            24 => Op::Neg,
            25 => Op::Not,
            30 => Op::MatchFail,
            _ => return None,
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Op::Const(_) => "Const",
            Op::LoadLocal(_) => "LoadLocal",
            Op::LoadCapture(_) => "LoadCapture",
            Op::LoadGlobal(_) => "LoadGlobal",
            Op::DefineGlobal(_) => "DefineGlobal",
            Op::MakeClosure(_) => "MakeClosure",
            Op::Call(_) => "Call",
            Op::TailCall(_) => "TailCall",
            Op::Jump(_) => "Jump",
            Op::JumpIfFalse(_) => "JumpIfFalse",
            Op::Return => "Return",
            Op::Pop => "Pop",
            Op::Add => "Add",
            Op::Sub => "Sub",
            Op::Mul => "Mul",
            Op::Div => "Div",
            Op::Mod => "Mod",
            Op::Eq => "Eq",
            Op::Ne => "Ne",
            Op::Lt => "Lt",
            Op::Le => "Le",
            Op::Gt => "Gt",
            Op::Ge => "Ge",
            Op::Concat => "Concat",
            Op::Neg => "Neg",
            Op::Not => "Not",
            Op::MakeList(_) => "MakeList",
            Op::SetLocal(_) => "SetLocal",
            Op::TestCtor(_) => "TestCtor",
            Op::GetField(_) => "GetField",
            Op::MatchFail => "MatchFail",
            Op::ListLenEq(_) => "ListLenEq",
            Op::GetIndex(_) => "GetIndex",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Constant {
    Unit,
    Int(i64),
    Bool(bool),
    Str(String),
    Builtin(u8),
    Ctor(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnProto {
    pub name: String,
    pub arity: u32,
    pub num_locals: u32,
    pub num_captures: u32,
    pub code: Vec<Op>,
    pub locations: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtorMeta {
    pub name: String,
    pub arity: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    /// All source files in load order. Spans in `locations` are global byte
    /// offsets into the concatenation of these files (no separators).
    pub sources: Vec<(String, String)>,
    pub constants: Vec<Constant>,
    pub protos: Vec<FnProto>,
    pub ctors: Vec<CtorMeta>,
    pub globals: Vec<String>,
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, s: &[u8]) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s);
}

impl Module {
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, BYTECODE_VERSION);
        put_u32(&mut out, self.sources.len() as u32);
        for (name, text) in &self.sources {
            put_bytes(&mut out, name.as_bytes());
            put_bytes(&mut out, text.as_bytes());
        }
        put_u32(&mut out, self.constants.len() as u32);
        for c in &self.constants {
            match c {
                Constant::Unit => out.push(0),
                Constant::Int(n) => {
                    out.push(1);
                    put_u64(&mut out, *n as u64);
                }
                Constant::Bool(b) => {
                    out.push(2);
                    out.push(if *b { 1 } else { 0 });
                }
                Constant::Str(s) => {
                    out.push(3);
                    put_bytes(&mut out, s.as_bytes());
                }
                Constant::Builtin(id) => {
                    out.push(4);
                    out.push(*id);
                }
                Constant::Ctor(id) => {
                    out.push(5);
                    put_u32(&mut out, *id);
                }
            }
        }
        put_u32(&mut out, self.protos.len() as u32);
        for p in &self.protos {
            put_bytes(&mut out, p.name.as_bytes());
            put_u32(&mut out, p.arity);
            put_u32(&mut out, p.num_locals);
            put_u32(&mut out, p.num_captures);
            put_u32(&mut out, p.code.len() as u32);
            for op in &p.code {
                out.push(op.tag());
                if let Some(x) = op.operand() {
                    put_u32(&mut out, x);
                }
            }
            put_u32(&mut out, p.locations.len() as u32);
            for sp in &p.locations {
                put_u32(&mut out, sp.start as u32);
                put_u32(&mut out, sp.end as u32);
            }
        }
        put_u32(&mut out, self.ctors.len() as u32);
        for c in &self.ctors {
            put_bytes(&mut out, c.name.as_bytes());
            put_u32(&mut out, c.arity);
        }
        put_u32(&mut out, self.globals.len() as u32);
        for g in &self.globals {
            put_bytes(&mut out, g.as_bytes());
        }
        out
    }

    #[cfg(test)]
    pub fn source_len(&self) -> usize {
        self.sources.iter().map(|(_, t)| t.len()).sum()
    }

    pub fn deserialize(data: &[u8]) -> Result<Module, Diag> {
        let mut rd = Reader::new(data);
        let magic = rd.take(4)?;
        if magic != MAGIC {
            return Err(Diag::bare(
                "E0501",
                "not a K0 bytecode file (bad magic; expected `K0BC`)",
            ));
        }
        let version = rd.u32()?;
        if version != BYTECODE_VERSION {
            return Err(Diag::bare(
                "E0502",
                format!(
                    "unsupported K0 bytecode version {version}; this build reads version {BYTECODE_VERSION}"
                ),
            ));
        }
        let nsrc = rd.u32()?;
        let mut sources = Vec::new();
        for _ in 0..nsrc {
            let name = rd.string()?;
            let text = rd.string()?;
            sources.push((name, text));
        }
        let nconsts = rd.u32()?;
        let mut constants = Vec::new();
        for _ in 0..nconsts {
            let tag = rd.u8()?;
            let c = match tag {
                0 => Constant::Unit,
                1 => Constant::Int(rd.i64()?),
                2 => match rd.u8()? {
                    0 => Constant::Bool(false),
                    1 => Constant::Bool(true),
                    b => {
                        return Err(rd.err(format!("malformed boolean constant byte 0x{b:02x}")));
                    }
                },
                3 => Constant::Str(rd.string()?),
                4 => Constant::Builtin(rd.u8()?),
                5 => Constant::Ctor(rd.u32()?),
                t => {
                    return Err(rd.err(format!("unknown constant tag {t}")));
                }
            };
            constants.push(c);
        }
        let nprotos = rd.u32()?;
        let mut protos: Vec<FnProto> = Vec::new();
        for _ in 0..nprotos {
            let name = rd.string()?;
            let arity = rd.u32()?;
            let num_locals = rd.u32()?;
            let num_captures = rd.u32()?;
            let ncode = rd.u32()?;
            let mut code = Vec::new();
            for _ in 0..ncode {
                let tag = rd.u8()?;
                let has_operand = matches!(
                    tag,
                    0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 26 | 27 | 28 | 29 | 31 | 32
                );
                let operand = if has_operand { Some(rd.u32()?) } else { None };
                match Op::from_parts(tag, operand) {
                    Some(op) => code.push(op),
                    None => {
                        return Err(rd.err(format!("unknown or malformed opcode tag {tag}")));
                    }
                }
            }
            let nloc = rd.u32()?;
            if nloc as usize != code.len() {
                return Err(rd.err(format!(
                    "function `{name}` has {} location(s) for {} instruction(s)",
                    nloc,
                    code.len()
                )));
            }
            let mut locations = Vec::new();
            for _ in 0..nloc {
                let start = rd.u32()? as usize;
                let end = rd.u32()? as usize;
                locations.push(Span { start, end });
            }
            protos.push(FnProto {
                name,
                arity,
                num_locals,
                num_captures,
                code,
                locations,
            });
        }
        let nctors = rd.u32()?;
        let mut ctors = Vec::new();
        for _ in 0..nctors {
            let name = rd.string()?;
            let arity = rd.u32()?;
            ctors.push(CtorMeta { name, arity });
        }
        let nglobals = rd.u32()?;
        let mut globals = Vec::new();
        for _ in 0..nglobals {
            globals.push(rd.string()?);
        }
        if rd.pos != data.len() {
            return Err(rd.err(format!(
                "{} trailing byte(s) after module",
                data.len() - rd.pos
            )));
        }
        let module = Module {
            sources,
            constants,
            protos,
            ctors,
            globals,
        };
        validate(&module)?;
        Ok(module)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }

    fn err(&self, msg: impl Into<String>) -> Diag {
        Diag::bare("E0503", format!("malformed bytecode: {}", msg.into()))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Diag> {
        if n > self.data.len().saturating_sub(self.pos) {
            return Err(self.err("unexpected end of file"));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, Diag> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, Diag> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Result<i64, Diag> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(i64::from_le_bytes(a))
    }

    fn string(&mut self) -> Result<String, Diag> {
        let n = self.u32()? as usize;
        let b = self.take(n)?;
        std::str::from_utf8(b)
            .map(|s| s.to_string())
            .map_err(|_| self.err("string is not valid UTF-8"))
    }
}

pub fn validate(m: &Module) -> Result<(), Diag> {
    let bad = |msg: String| Err(Diag::bare("E0503", format!("invalid bytecode: {msg}")));
    if m.protos.is_empty() {
        return bad("module has no functions".to_string());
    }
    let source_len: usize = m.sources.iter().map(|(_, t)| t.len()).sum();
    if m.sources.is_empty() {
        return bad("module has no source files".to_string());
    }
    let main = &m.protos[0];
    if main.arity != 0 || main.num_captures != 0 {
        return bad("main function must have arity 0 and no captures".to_string());
    }
    for (i, c) in m.constants.iter().enumerate() {
        if let Constant::Builtin(id) = c
            && Builtin::from_id(*id).is_none()
        {
            return bad(format!("constant {i} names unknown builtin {id}"));
        }
        if let Constant::Ctor(id) = c
            && *id as usize >= m.ctors.len()
        {
            return bad(format!("constant {i} names unknown constructor {id}"));
        }
        if let Constant::Str(s) = c
            && s.len() > 64 * 1024 * 1024
        {
            return bad(format!("constant {i} is unreasonably large"));
        }
    }
    if m.globals.len() > 1_000_000 {
        return bad("too many globals".to_string());
    }
    for (pi, p) in m.protos.iter().enumerate() {
        if p.arity > p.num_locals {
            return bad(format!(
                "function {pi} has arity {} but only {} locals",
                p.arity, p.num_locals
            ));
        }
        if p.num_locals > MAX_LOCALS || p.num_captures > MAX_CAPTURES {
            return bad(format!(
                "function {pi} has unreasonable local/capture count"
            ));
        }
        if p.arity > MAX_ARGC {
            return bad(format!("function {pi} has too many parameters"));
        }
        if p.code.is_empty() {
            return bad(format!("function {pi} has empty code"));
        }
        if p.locations.len() != p.code.len() {
            return bad(format!(
                "function {pi} has {} locations for {} instructions",
                p.locations.len(),
                p.code.len()
            ));
        }
        for sp in &p.locations {
            if sp.start > sp.end || sp.end > source_len {
                return bad(format!("function {pi} has a location outside the source"));
            }
        }
        if !matches!(p.code.last(), Some(Op::Return)) {
            return bad(format!("function {pi} does not end with Return"));
        }
        for (ci, op) in p.code.iter().enumerate() {
            let fail = |what: &str| -> Result<(), Diag> {
                Err(Diag::bare(
                    "E0503",
                    format!("invalid bytecode: function {pi} instruction {ci}: {what}"),
                ))
            };
            match *op {
                Op::Const(x) => {
                    if x as usize >= m.constants.len() {
                        fail("constant index out of range")?;
                    }
                }
                Op::LoadLocal(x) | Op::SetLocal(x) => {
                    if x >= p.num_locals {
                        fail("local index out of range")?;
                    }
                }
                Op::LoadCapture(x) => {
                    if x >= p.num_captures {
                        fail("capture index out of range")?;
                    }
                }
                Op::LoadGlobal(x) | Op::DefineGlobal(x) => {
                    if x as usize >= m.globals.len() {
                        fail("global index out of range")?;
                    }
                }
                Op::MakeClosure(x) => {
                    if x as usize >= m.protos.len() {
                        fail("function prototype index out of range")?;
                    }
                }
                Op::Call(x) | Op::TailCall(x) => {
                    if x > MAX_ARGC {
                        fail("call has too many arguments")?;
                    }
                }
                Op::Jump(t) | Op::JumpIfFalse(t) => {
                    if t as usize >= p.code.len() {
                        fail("jump target out of range")?;
                    }
                }
                Op::MakeList(x) if x as usize > MAX_LIST_LEN => {
                    fail("list literal has too many elements")?;
                }
                Op::TestCtor(x) => {
                    if x as usize >= m.ctors.len() {
                        fail("constructor id out of range")?;
                    }
                }
                Op::GetField(x) if x > MAX_ARGC => {
                    fail("field index out of range")?;
                }
                Op::ListLenEq(x) if x as usize > MAX_LIST_LEN => {
                    fail("list pattern length out of range")?;
                }
                Op::GetIndex(x) if x as usize > MAX_LIST_LEN => {
                    fail("list index out of range")?;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn const_text(c: &Constant) -> String {
    match c {
        Constant::Unit => "()".to_string(),
        Constant::Int(n) => n.to_string(),
        Constant::Bool(b) => b.to_string(),
        Constant::Str(s) => crate::format::quote_str(s),
        Constant::Builtin(id) => match Builtin::from_id(*id) {
            Some(b) => format!("<builtin {}>", b.name()),
            None => format!("<unknown builtin {id}>"),
        },
        Constant::Ctor(id) => format!("<ctor {id}>"),
    }
}

pub fn disassemble(m: &Module) -> String {
    let src = Source::from_files(m.sources.iter().cloned());
    let mut out = String::new();
    out.push_str("constants:\n");
    for (i, c) in m.constants.iter().enumerate() {
        out.push_str(&format!("  {i}: {}\n", const_text(c)));
    }
    out.push_str(&format!("globals: {}\n", m.globals.join(", ")));
    out.push_str("ctors:\n");
    for (i, c) in m.ctors.iter().enumerate() {
        out.push_str(&format!("  {i}: {} /{}\n", c.name, c.arity));
    }
    for (pi, p) in m.protos.iter().enumerate() {
        out.push_str(&format!(
            "proto {pi} {} arity={} locals={} captures={}\n",
            p.name, p.arity, p.num_locals, p.num_captures
        ));
        for (ci, op) in p.code.iter().enumerate() {
            let sp = p.locations.get(ci).copied().unwrap_or(Span::zero());
            let (l, c) = src.line_col(sp.start);
            let mut text = op.name().to_string();
            if let Some(x) = op.operand() {
                text.push_str(&format!(" {x}"));
            }
            let mut comment = String::new();
            match op {
                Op::Const(x) => {
                    if let Some(cn) = m.constants.get(*x as usize) {
                        comment = format!("  ; {}", const_text(cn));
                    }
                }
                Op::LoadGlobal(x) | Op::DefineGlobal(x) => {
                    if let Some(g) = m.globals.get(*x as usize) {
                        comment = format!("  ; {g}");
                    }
                }
                Op::MakeClosure(x) => {
                    if let Some(pr) = m.protos.get(*x as usize) {
                        comment = format!("  ; {}", pr.name);
                    }
                }
                _ => {}
            }
            out.push_str(&format!("  {ci:04}  {l:>3}:{c:<3} {}{}\n", text, comment));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler;
    use crate::parser;
    use crate::types;
    use crate::vm::{self, RunOptions, show_value};

    fn module_of(src: &str) -> Module {
        let program = parser::parse(src).expect("parse");
        types::check_program(&program).expect("typecheck");
        let m = compiler::compile(&program, "<test>", src).expect("compile");
        validate(&m).expect("validate");
        m
    }

    fn run_module(m: &Module) -> Result<String, Diag> {
        let v = vm::run(m, RunOptions::default())?;
        Ok(show_value(&v, &m.ctors).unwrap_or_else(|_| "<fn>".to_string()))
    }

    #[test]
    fn serialization_roundtrip_and_execution() {
        let cases: &[(&str, &str)] = &[
            ("fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(20)", "6765"),
            ("sum(n,a)=n==0?a:sum(n-1,a+n);sum(100000,0)", "5000050000"),
            (
                "let id=\\x.x;[show(id(1)),id(\"a\"),show(id(true))]",
                "[\"1\", \"a\", \"true\"]",
            ),
            ("add(a)=\\b.\\c.a+b+c;add(1)(2)(3)", "6"),
            ("[1,2,3];reverse([1,2,3])", "[3, 2, 1]"),
            (
                "qsort(xs)=len(xs)<2?xs:let p=nth(xs,0);let rest=slice(xs,1,len(xs));concat(concat(qsort(filter(\\x.x<p,rest)),filter(\\x.x==p,xs)),qsort(filter(\\x.x>p,rest)));qsort([5,3,9,1,5,2,8])",
                "[1, 2, 3, 5, 5, 8, 9]",
            ),
            ("let x=1;let f=\\y.x+y;let x=100;f(2)", "3"),
            ("true?1:2", "1"),
            ("()", "()"),
        ];
        for (src, expected) in cases {
            let m = module_of(src);
            let bytes = m.serialize();
            let m2 = Module::deserialize(&bytes).expect("deserialize");
            assert_eq!(m, m2, "module changed after roundtrip: {src}");
            assert_eq!(m.serialize(), bytes, "serialization is not deterministic");
            let got = run_module(&m).expect("run source module");
            let got2 = run_module(&m2).expect("run bytecode module");
            assert_eq!(got, *expected, "source result for {src}");
            assert_eq!(got2, *expected, "bytecode result for {src}");
            assert!(!disassemble(&m).is_empty());
        }
    }

    #[test]
    fn compile_is_deterministic() {
        let src = "f(x)=x+1;print(f(2))";
        let a = module_of(src);
        let b = module_of(src);
        assert_eq!(a, b);
        assert_eq!(a.serialize(), b.serialize());
    }

    #[test]
    fn deserialize_errors_have_codes() {
        let bytes = module_of("f(x)=x+1;f(2)").serialize();
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(Module::deserialize(&bad).unwrap_err().code, "E0501");
        let mut bad = bytes.clone();
        bad[4..8].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(Module::deserialize(&bad).unwrap_err().code, "E0502");
        for n in 0..bytes.len() {
            let r = Module::deserialize(&bytes[..n]);
            assert!(r.is_err(), "prefix of length {n} unexpectedly parsed");
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(Module::deserialize(&trailing).unwrap_err().code, "E0503");
    }

    #[test]
    fn deserialize_never_panics_on_mutated_bytes() {
        let bytes = module_of(
            "qsort(xs)=len(xs)<2?xs:let p=nth(xs,0);let rest=slice(xs,1,len(xs));concat(concat(qsort(filter(\\x.x<p,rest)),filter(\\x.x==p,xs)),qsort(filter(\\x.x>p,rest)));qsort([5,3,1])",
        )
        .serialize();
        for i in 0..bytes.len() {
            let mut b = bytes.clone();
            b[i] ^= 0x5a;
            if let Ok(m) = Module::deserialize(&b) {
                // Anything that passes validation must also be printable.
                let _ = disassemble(&m);
            }
        }
    }

    #[test]
    fn validation_rejects_corrupt_modules() {
        // Invalid constant index.
        let mut m = module_of("1+2");
        m.protos[0].code[0] = Op::Const(9999);
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // Invalid jump target.
        let mut m = module_of("1+2");
        m.protos[0].code[0] = Op::Jump(9999);
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // Missing final Return.
        let mut m = module_of("1+2");
        m.protos[0].code.pop();
        m.protos[0].locations.pop();
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // Location outside the embedded source.
        let mut m = module_of("1+2");
        m.protos[0].locations[0].end = m.source_len() + 1;
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // Unknown builtin id in the constant pool.
        let mut m = module_of("print(1)");
        let mut changed = false;
        for c in m.constants.iter_mut() {
            if let Constant::Builtin(id) = c {
                *id = 250;
                changed = true;
                break;
            }
        }
        assert!(changed);
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // No main prototype.
        let mut m = module_of("1");
        m.protos.clear();
        assert_eq!(validate(&m).unwrap_err().code, "E0503");

        // Local index beyond num_locals.
        let mut m = module_of("\\x.x");
        // Main code contains LoadLocal for captures? Instead corrupt all LoadLocal ops found.
        let mut target = None;
        for (pi, p) in m.protos.iter().enumerate() {
            for (ci, op) in p.code.iter().enumerate() {
                if matches!(op, Op::LoadLocal(_)) {
                    target = Some((pi, ci));
                }
            }
        }
        // The identity lambda captures nothing and its LoadLocal is inside the lambda proto.
        let (pi, ci) = target.expect("a LoadLocal instruction exists");
        m.protos[pi].code[ci] = Op::LoadLocal(99999);
        assert_eq!(validate(&m).unwrap_err().code, "E0503");
    }

    #[test]
    fn malformed_but_structurally_valid_programs_fail_at_runtime() {
        let mut m = module_of("1");
        let main = &mut m.protos[0];
        main.code = vec![Op::Const(0), Op::Call(0), Op::Return];
        main.locations = vec![Span::zero(); 3];
        validate(&m).expect("structurally valid");
        let e = vm::run(&m, RunOptions::default()).unwrap_err();
        assert_eq!(e.code, "E0498");

        let mut m = module_of("1");
        let main = &mut m.protos[0];
        main.code = vec![Op::Add, Op::Return];
        main.locations = vec![Span::zero(); 2];
        validate(&m).expect("structurally valid");
        let e = vm::run(&m, RunOptions::default()).unwrap_err();
        assert_eq!(e.code, "E0498");

        let mut m = module_of("1");
        let main = &mut m.protos[0];
        main.code = vec![Op::Call(0), Op::Return];
        main.locations = vec![Span::zero(); 2];
        validate(&m).expect("structurally valid");
        let e = vm::run(&m, RunOptions::default()).unwrap_err();
        assert_eq!(e.code, "E0498");
    }

    #[test]
    fn compiler_limits_are_diagnostics_not_panics() {
        let params: Vec<String> = (0..=MAX_ARGC).map(|i| format!("x{i}")).collect();
        let src = format!("f({})=x0;f", params.join(","));
        let program = parser::parse(&src).expect("parse large parameter list");
        types::check_program(&program).expect("typecheck large parameter list");
        let e = compiler::compile(&program, "<test>", &src).unwrap_err();
        assert_eq!(e.code, "E0301");

        let args: Vec<String> = (0..=MAX_ARGC).map(|_| "0".to_string()).collect();
        let src = format!("f(x)=x;f({})", args.join(","));
        let program = parser::parse(&src).expect("parse large call");
        // Skip type checking: this call is ill-typed anyway; the compiler must
        // reject it by its own arity limit before emitting anything.
        let e = compiler::compile(&program, "<test>", &src).unwrap_err();
        assert_eq!(e.code, "E0301");
    }
}
