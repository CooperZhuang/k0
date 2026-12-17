//! The fixed K0 builtin vocabulary: names, types, arities, and docs.
//! Runtime implementations live in `vm.rs`.

use crate::types::{Scheme, Ty, fun_t, list_t, scheme_to_string};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Show,
    Len,
    Slen,
    Chars,
    Nth,
    Push,
    Concat,
    Range,
    Reverse,
    Slice,
    Map,
    Filter,
    Fold,
    Split,
    Join,
    ToInt,
    ReadAll,
    Argv,
    ReadFile,
    WriteFile,
    Error,
    TryToInt,
    TryReadFile,
    TryWriteFile,
    Get,
    Eprint,
    GetEnv,
}

impl Builtin {
    pub const ALL: [Builtin; 28] = [
        Builtin::Print,
        Builtin::Show,
        Builtin::Len,
        Builtin::Slen,
        Builtin::Chars,
        Builtin::Nth,
        Builtin::Push,
        Builtin::Concat,
        Builtin::Range,
        Builtin::Reverse,
        Builtin::Slice,
        Builtin::Map,
        Builtin::Filter,
        Builtin::Fold,
        Builtin::Split,
        Builtin::Join,
        Builtin::ToInt,
        Builtin::ReadAll,
        Builtin::Argv,
        Builtin::ReadFile,
        Builtin::WriteFile,
        Builtin::Error,
        Builtin::TryToInt,
        Builtin::TryReadFile,
        Builtin::TryWriteFile,
        Builtin::Get,
        Builtin::Eprint,
        Builtin::GetEnv,
    ];

    pub fn id(self) -> u8 {
        self as u8
    }

    pub fn from_id(id: u8) -> Option<Builtin> {
        Builtin::ALL.iter().copied().find(|b| b.id() == id)
    }

    pub fn by_name(name: &str) -> Option<Builtin> {
        Builtin::ALL.iter().copied().find(|b| b.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Builtin::Print => "print",
            Builtin::Show => "show",
            Builtin::Len => "len",
            Builtin::Slen => "slen",
            Builtin::Chars => "chars",
            Builtin::Nth => "nth",
            Builtin::Push => "push",
            Builtin::Concat => "concat",
            Builtin::Range => "range",
            Builtin::Reverse => "reverse",
            Builtin::Slice => "slice",
            Builtin::Map => "map",
            Builtin::Filter => "filter",
            Builtin::Fold => "fold",
            Builtin::Split => "split",
            Builtin::Join => "join",
            Builtin::ToInt => "toInt",
            Builtin::ReadAll => "readAll",
            Builtin::Argv => "argv",
            Builtin::ReadFile => "readFile",
            Builtin::WriteFile => "writeFile",
            Builtin::Error => "error",
            Builtin::TryToInt => "tryToInt",
            Builtin::TryReadFile => "tryReadFile",
            Builtin::TryWriteFile => "tryWriteFile",
            Builtin::Get => "get",
            Builtin::Eprint => "eprint",
            Builtin::GetEnv => "getEnv",
        }
    }

    /// Closed Hindley-Milner type scheme. Variables are local names 0,1,...
    /// quantified by `Scheme::vars`.
    pub fn scheme(self) -> Scheme {
        let a = Ty::Var(0);
        let b = Ty::Var(1);
        let sa = || list_t(a.clone());
        let sb = || list_t(b.clone());
        match self {
            Builtin::Print => Scheme::new(vec![0], fun_t(vec![a.clone()], Ty::Unit)),
            Builtin::Show => Scheme::new(vec![0], fun_t(vec![a.clone()], Ty::Str)),
            Builtin::Len => Scheme::new(vec![0], fun_t(vec![sa()], Ty::Int)),
            Builtin::Slen => Scheme::new(vec![], fun_t(vec![Ty::Str], Ty::Int)),
            Builtin::Chars => Scheme::new(vec![], fun_t(vec![Ty::Str], list_t(Ty::Str))),
            Builtin::Nth => Scheme::new(vec![0], fun_t(vec![sa(), Ty::Int], a.clone())),
            Builtin::Push => Scheme::new(vec![0], fun_t(vec![sa(), a.clone()], sa())),
            Builtin::Concat => Scheme::new(vec![0], fun_t(vec![sa(), sa()], sa())),
            Builtin::Range => Scheme::new(vec![], fun_t(vec![Ty::Int, Ty::Int], list_t(Ty::Int))),
            Builtin::Reverse => Scheme::new(vec![0], fun_t(vec![sa()], sa())),
            Builtin::Slice => Scheme::new(vec![0], fun_t(vec![sa(), Ty::Int, Ty::Int], sa())),
            Builtin::Map => Scheme::new(
                vec![0, 1],
                fun_t(vec![fun_t(vec![a.clone()], b.clone()), sa()], sb()),
            ),
            Builtin::Filter => Scheme::new(
                vec![0],
                fun_t(vec![fun_t(vec![a.clone()], Ty::Bool), sa()], sa()),
            ),
            Builtin::Fold => Scheme::new(
                vec![0, 1],
                fun_t(
                    vec![
                        fun_t(vec![b.clone(), a.clone()], b.clone()),
                        b.clone(),
                        sa(),
                    ],
                    b.clone(),
                ),
            ),
            Builtin::Split => Scheme::new(vec![], fun_t(vec![Ty::Str, Ty::Str], list_t(Ty::Str))),
            Builtin::Join => Scheme::new(vec![], fun_t(vec![list_t(Ty::Str), Ty::Str], Ty::Str)),
            Builtin::ToInt => Scheme::new(vec![], fun_t(vec![Ty::Str], Ty::Int)),
            Builtin::ReadAll => Scheme::new(vec![], fun_t(vec![], Ty::Str)),
            Builtin::Argv => Scheme::new(vec![], fun_t(vec![], list_t(Ty::Str))),
            Builtin::ReadFile => Scheme::new(vec![], fun_t(vec![Ty::Str], Ty::Str)),
            Builtin::WriteFile => Scheme::new(vec![], fun_t(vec![Ty::Str, Ty::Str], Ty::Unit)),
            Builtin::Error => Scheme::new(vec![0], fun_t(vec![Ty::Str], a.clone())),
            Builtin::TryToInt => Scheme::new(
                vec![],
                fun_t(
                    vec![Ty::Str],
                    Ty::Adt("Result".to_string(), vec![Ty::Int, Ty::Str]),
                ),
            ),
            Builtin::TryReadFile => Scheme::new(
                vec![],
                fun_t(
                    vec![Ty::Str],
                    Ty::Adt("Result".to_string(), vec![Ty::Str, Ty::Str]),
                ),
            ),
            Builtin::TryWriteFile => Scheme::new(
                vec![],
                fun_t(
                    vec![Ty::Str, Ty::Str],
                    Ty::Adt("Result".to_string(), vec![Ty::Unit, Ty::Str]),
                ),
            ),
            Builtin::Get => Scheme::new(
                vec![0],
                fun_t(
                    vec![sa(), Ty::Int],
                    Ty::Adt("Option".to_string(), vec![a.clone()]),
                ),
            ),
            Builtin::Eprint => Scheme::new(vec![0], fun_t(vec![a.clone()], Ty::Unit)),
            Builtin::GetEnv => Scheme::new(
                vec![],
                fun_t(vec![Ty::Str], Ty::Adt("Option".to_string(), vec![Ty::Str])),
            ),
        }
    }

    pub fn arity(self) -> usize {
        match self.scheme().ty {
            Ty::Fun(params, _) => params.len(),
            _ => 0,
        }
    }

    pub fn signature(self) -> String {
        scheme_to_string(&self.scheme())
    }

    pub fn doc(self) -> &'static str {
        match self {
            Builtin::Print => {
                "Write display form + newline to stdout. Str is written raw. Returns ()."
            }
            Builtin::Show => "Render a value as K0-style text. Str is quoted and escaped.",
            Builtin::Len => "Number of elements in a list.",
            Builtin::Slen => "Number of Unicode scalar values in a string.",
            Builtin::Chars => "List of one-character strings.",
            Builtin::Nth => "Element at 0-based index; out-of-range is a runtime error.",
            Builtin::Push => "New list with one element appended.",
            Builtin::Concat => "New list: xs followed by ys.",
            Builtin::Range => "Half-open integer list [a, a+1, ..., b-1]; empty if a>=b.",
            Builtin::Reverse => "New list in reverse order.",
            Builtin::Slice => "New list xs[a..b]; requires 0<=a<=b<=len(xs).",
            Builtin::Map => "Apply f to each element; preserves order.",
            Builtin::Filter => "Keep elements where predicate f returns true.",
            Builtin::Fold => "Left fold: start with z, then acc=f(acc,x) for each x in xs.",
            Builtin::Split => "Split s on a non-empty separator into a list of strings.",
            Builtin::Join => "Join strings with a separator.",
            Builtin::ToInt => "Parse a decimal integer: optional sign, digits; no whitespace.",
            Builtin::ReadAll => "Read all of stdin once as Str (cached; later calls repeat it).",
            Builtin::Argv => "Program arguments passed after `--` as a list of strings.",
            Builtin::ReadFile => "Read a UTF-8 file to Str. I/O failure is a runtime error.",
            Builtin::WriteFile => "Create/truncate a file and write Str bytes. Returns ().",
            Builtin::Error => "Abort with a user runtime error carrying the message.",
            Builtin::TryToInt => {
                "Try to parse an i64. Returns Ok(n) or Err(message); never aborts on bad input."
            }
            Builtin::TryReadFile => {
                "Read a UTF-8 file. Returns Ok(text) or Err(message) instead of aborting."
            }
            Builtin::TryWriteFile => {
                "Create/truncate a file. Returns Ok(()) or Err(message) instead of aborting."
            }
            Builtin::Get => "Safe list lookup: Some(element) if 0<=index<len(xs), otherwise None.",
            Builtin::Eprint => {
                "Like print, but writes the display form + newline to stderr and returns ()."
            }
            Builtin::GetEnv => {
                "Look up an environment variable: Some(value) or None when absent/non-unicode."
            }
        }
    }
}
