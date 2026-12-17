//! Machine-readable language reference, builtin docs, and error-code registry.

use crate::builtins::Builtin;
use crate::bytecode::{MAX_ARGC, MAX_LIST_LEN, MAX_LOCALS};
use crate::diag::json_escape;
use crate::modules::{MAX_IMPORT_DEPTH, MAX_MODULES, MAX_SOURCE_BYTES, MAX_TOTAL_SOURCE_BYTES};
use crate::parser::{MAX_AST_DEPTH, MAX_PARSE_DEPTH};
use crate::types::MAX_TYPE_DEPTH;
use crate::vm::{DEFAULT_MAX_DEPTH, DEFAULT_MAX_STEPS, HOST_DEPTH_LIMIT, MAX_TRACE};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const GRAMMAR: &str = r#"program  = [ item { ";" item } [ ";" ] ]
item     = use_item | type_decl | IDENT "=" expr
         | IDENT "(" IDENT { "," IDENT } ")" "=" expr
         | expr
use_item = "use" STRING [ "as" IDENT ]
type_decl= "type" IDENT [ "(" IDENT { "," IDENT } ")" ] "=" variant { "|" variant }
variant  = IDENT [ "(" type_expr { "," type_expr } ")" ]
type_expr= qname [ "(" type_expr { "," type_expr } ")" ] | "[" type_expr "]" | "()"
qname    = IDENT { "." IDENT }
expr     = ternary
ternary  = or [ "?" expr ":" expr ]
or       = and { "||" and }
and      = eq { "&&" eq }
eq       = rel { ( "==" | "!=" ) rel }
rel      = add { ( "<" | "<=" | ">" | ">=" ) add }
add      = mul { ( "+" | "-" | "++" ) mul }
mul      = unary { ( "*" | "/" | "%" ) unary }
unary    = ( "-" | "!" ) unary | postfix
postfix  = primary { "(" [ expr { "," expr } ] ")" }
primary  = INT | STRING | "true" | "false" | qname | "()" | block | "[" [ expr { "," expr } ] "]" | lambda | let | match
block    = "(" expr { ";" expr } [ ";" ] ")"
lambda   = "\" IDENT { "," IDENT } "." expr
let      = "let" IDENT "=" expr ";" expr
match    = "match" expr "{" arm { ";" arm } [ ";" ] "}"
arm      = pattern { "|" pattern } [ "when" expr ] "=>" expr
pattern  = "_" | qname | INT | STRING | "true" | "false" | "()" | qname "(" pattern { "," pattern } ")" | "[" [ pattern { "," pattern } ] "]"
"#;

pub const SOURCE_NOTES: &str = "Source is UTF-8. ASCII whitespace and newlines are insignificant; `#` starts a comment to end of line. `;` separates top-level items, arms and let values. Top-level `use \"path\";` imports another module (resolved relative to the importing file, optional `.k0` suffix; paths starting `std/` name embedded modules). Plain `use` flattens names unqualified; `use \"path\" as Ns;` exposes that module's flattened scope as qualified `Ns.name` and hides its unqualified names. Qualified names compose across nested aliases (`Ns.Sub.name`); each source module is loaded once, while namespaced copies are generated per alias and cycles are errors. There is no privacy/export marker yet. `(a;b;c)` is a block: evaluate left to right, discard all but the last value, yield the last. All binary and call operators are left-associative. A lambda or let body extends as far right as possible; parenthesize it when used as an operand. Integer literals are decimal digits that fit in i64; there are no float literals. Strings use double quotes, escapes \\n \\r \\t \\0 \\\\ \\\" and \\u{HEX}; raw newlines inside strings are allowed.";

pub const TYPE_NOTES: &str = "Int = signed 64-bit integer. Bool = true/false. Str = immutable Unicode text. [T] = list. (T1,...,Tn) -> R = n-ary function (no currying, no partial application). () = Unit. A named ADT is declared at top level as `type Name(a,...) = Variant(fields) | ...`; constructors are values and patterns, and may be used as first-class functions when they take fields. A plain `use` makes the target's names visible unqualified; `use \"path\" as Ns;` makes them visible only as `Ns.name` (types too, e.g. `Ns.Color` in a type declaration). The prelude defines `Option(a) = Some(a) | None`, `Result(a,e) = Ok(a) | Err(e)`, and the JSON data type `Json = JNull | JBool(Bool) | JNum(Int) | JStr(Str) | JArr([Json]) | JObj([JField])` with `JField = JField(Str, Json)`. Types are inferred with Hindley-Milner let-polymorphism; type declarations have implicitly quantified parameters and source has no type annotations on values. Top-level definitions are checked in order, may call themselves, and cannot see later definitions. Local let bindings and lambda parameters may shadow; top-level values, builtins and constructor names share one namespace and cannot be redefined. Types live in a separate namespace.";

pub const SEMANTICS_NOTES: &[&str] = &[
    "Everything is an expression. `c?a:b` evaluates only the selected branch; && and || short-circuit.",
    "Values (lists, strings, closures, ADT values) are immutable. Lambdas capture free variables by value.",
    "Top-level definitions execute in source order; lambdas become closures. Type declarations and `use` items produce no runtime value. If the last item is an expression, its value is the module result, printed by `k0 run` unless it is (). Otherwise the result is ().",
    "Modules: `use \"path\";` inserts the target's flattened definitions unqualified; `use \"path\" as Ns;` inserts renamed copies reachable only through qualified identifiers `Ns.name` (patterns/types too, nested aliases compose as `Ns.Sub.name`). A namespace exposes every name visible in the target's flattened scope (its own definitions and imports); there is still no private export marker. A module body is loaded once but may have multiple namespaced copies. Alias collisions (same alias pointing at different modules in one flattened scope) are E0206.",
    "`let x=v;e` evaluates v once, binds x (not recursively), then evaluates e.",
    "`(a;b;c)` is a block: each expression runs left to right and only the last value is kept. A let body is one expression, so write `let x=...;(step1;step2;result)` when the binding is needed by several steps. A block in tail position passes the tail position to its last expression.",
    "Tail calls in a function body (including through ?: branches and the final position of let, &&, ||) reuse the current frame: use them for loops.",
    "`match e { p => body; ... }` tries arms in order, binds pattern variables only in that arm's guard/body, and evaluates the first matching arm. Constructors match by name/tag and recursively match fields; literals match by value; a bare identifier is a nullary constructor or a fresh variable binding. `p when cond => body` checks the Bool guard after binding; a false guard falls through to the next arm and guarded arms do not count toward exhaustiveness. `[p1,...,pn]` is an exact-length list pattern (no rest/cons pattern yet). Arm-level `p1 | p2 => body` is accepted and desugared by the parser into multiple arms (formatting expands it); `|` inside nested patterns is not accepted. Matching is conservatively checked at compile time (E0213) and can still fail at runtime with E0414 when nested patterns are refutable; add `_ => ...` as a catch-all.",
    "`/` truncates toward zero and `%` has the sign of the dividend. Integer overflow and division by zero are checked runtime errors.",
    "`++` concatenates Str. `==` and `!=` compare all non-function values structurally; comparing functions or constructors is a runtime error.",
    "Builtins and constructors are first-class values. `map`, `filter`, and `fold` invoke a function value; their callback calls consume steps and share the step budget. Fallible builtins `tryToInt`, `tryReadFile`, `tryWriteFile`, and safe `get` return `Result`/`Option` values instead of aborting.",
    "`argv()` returns the arguments after `--`; `readAll()` reads all of stdin once; I/O builtins report OS failures as E0411; `tryReadFile`/`tryWriteFile` report them as `Err(message)`. `getEnv(name)` returns `Option(Str)`. `eprint` writes to stderr.",
    "Exit status: 0 success, 1 runtime error, 2 syntax/type/compile/CLI/I/O error.",
    "`--json` prints one JSON diagnostic on stdout (with a trace for runtime errors) instead of human text on stderr. Spans from imported files carry the file path.",
    "`k0 compile f.k0 -o f.k0c` writes a self-contained module (all loaded sources, constants, prototypes, constructor table, debug locations). `k0 run f.k0c` executes it without the original imported files.",
    "`k0 test [--json] [--filter SUBSTR] [--max-steps N] [--max-depth N] <FILE_OR_DIR>...` compiles and runs `.k0` files (directories recursive), prints `ok`/`FAIL` per file plus a summary, and exits 1 if any fail. `--json` captures each test's stdout/stderr and emits one JSON report; `--filter` selects paths containing SUBSTR; the budgets apply per file. The embedded `std/test` module provides `assert(cond,msg)` and `assertEq(actual,expected,msg)`; a failing assertion aborts that test with E0412. Embedded modules: std/list, std/str, std/test, std/map, std/path, std/option, std/result, std/json. std/map is an association-list map (O(n) get/put); std/json wrappers cover the prelude Json type and builtins `jsonParse`/`jsonStringify`.",
];

pub fn limits_line() -> String {
    format!(
        "max list length {MAX_LIST_LEN}; max parameters/call arguments {MAX_ARGC}; max locals {MAX_LOCALS}; max AST depth {MAX_AST_DEPTH}; max parser recursion {MAX_PARSE_DEPTH}; max inferred type depth {MAX_TYPE_DEPTH}; max import nesting {MAX_IMPORT_DEPTH}; max source bytes {MAX_SOURCE_BYTES}; max total source bytes {MAX_TOTAL_SOURCE_BYTES}; max modules {MAX_MODULES}; max trace entries {MAX_TRACE}; max host callback depth {HOST_DEPTH_LIMIT}; default max steps {DEFAULT_MAX_STEPS} (--max-steps); default max depth {DEFAULT_MAX_DEPTH} frames (--max-depth)."
    )
}

pub struct ErrorDoc {
    pub code: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
}

pub const ERRORS: &[ErrorDoc] = &[
    ErrorDoc {
        code: "E0001",
        title: "unexpected character",
        detail: "Only ASCII identifiers, ASCII whitespace, `#` comments, and the listed punctuation are valid outside strings. This character cannot start a token. Single `&` is not an operator; use `&&`.",
    },
    ErrorDoc {
        code: "E0002",
        title: "unterminated string literal",
        detail: "A string starts with a double quote and must end with an unescaped double quote. A trailing backslash before end of input also reports this error.",
    },
    ErrorDoc {
        code: "E0003",
        title: "invalid escape sequence",
        detail: "String escapes are \\n \\r \\t \\0 \\\\ \\\" and \\u{HEX}. A unicode escape takes 1-6 hex digits and a valid Unicode scalar value.",
    },
    ErrorDoc {
        code: "E0004",
        title: "invalid integer literal",
        detail: "Integer literals are decimal digits only and must fit in a signed 64-bit integer. K0 has no floating-point literals. Digits cannot be followed by identifier characters.",
    },
    ErrorDoc {
        code: "E0101",
        title: "unexpected token",
        detail: "The parser found a token that cannot appear at that position. Check commas, brackets, parentheses, and operator placement.",
    },
    ErrorDoc {
        code: "E0102",
        title: "unexpected end of input",
        detail: "The construct at this point is still expecting tokens: an operand, a closing bracket, or a `;`.",
    },
    ErrorDoc {
        code: "E0104",
        title: "empty parameter list",
        detail: "A function definition uses an empty parameter list (`f()=...`). Define a value as `name=expr`; builtin zero-argument functions are called as `name()`. An anonymous lambda always needs at least one name after `\\` (`\\x.body`); a missing name there is an ordinary syntax error (E0101).",
    },
    ErrorDoc {
        code: "E0201",
        title: "unbound name",
        detail: "No local, parameter, top-level definition, builtin, or constructor has this name. Names are case-sensitive. A definition can refer only to earlier top-level names and to itself; prelude constructors Some/None/Ok/Err and declared constructors are visible throughout the flattened module.",
    },
    ErrorDoc {
        code: "E0202",
        title: "type mismatch",
        detail: "Type inference found incompatible types at this point. K0 has no implicit conversion between Int, Str, Bool, lists, functions, and named ADTs; ADTs with different names or type argument counts are distinct types.",
    },
    ErrorDoc {
        code: "E0203",
        title: "infinite type",
        detail: "Unifying types would make a type variable contain itself (the occurs check). This usually comes from applying a value to itself or from a recursive definition with an inconsistent use.",
    },
    ErrorDoc {
        code: "E0204",
        title: "wrong argument count",
        detail: "A call passed a different number of arguments than the callee's function type accepts, or a constructor pattern listed the wrong number of fields. K0 functions are not curried and have no optional arguments.",
    },
    ErrorDoc {
        code: "E0205",
        title: "value is not callable",
        detail: "The expression before `(` has a type other than a function, so it cannot accept arguments.",
    },
    ErrorDoc {
        code: "E0206",
        title: "name is already defined",
        detail: "Top-level definitions are unique; builtin names and constructor names cannot be redefined at the top level. Type declarations are unique, cannot reuse builtin type names or prelude Option/Result, and constructor names are globally unique and cannot collide with builtin value names. Local let bindings and lambda parameters may shadow names.",
    },
    ErrorDoc {
        code: "E0207",
        title: "duplicate parameter",
        detail: "A function, lambda, or type declaration lists the same parameter name more than once, or a pattern binds the same variable twice. Commas separate parameters; use distinct names.",
    },
    ErrorDoc {
        code: "E0210",
        title: "unknown type",
        detail: "A field type in a `type` declaration names a type that is neither a builtin type, a type parameter of that declaration, nor a declared ADT. Type names are case-sensitive. The prelude provides `Option(a)` and `Result(a,e)`.",
    },
    ErrorDoc {
        code: "E0211",
        title: "wrong number of type arguments",
        detail: "A type constructor was applied to the wrong number of type arguments (or a type parameter/builtin type was given arguments). Check the `type Name(a,...)` parameter list.",
    },
    ErrorDoc {
        code: "E0212",
        title: "invalid pattern constructor",
        detail: "A pattern applied arguments to a name that is not a declared constructor, or a constructor that needs no arguments. Nullary constructors are written without parentheses. Use a plain variable name for a fresh binding.",
    },
    ErrorDoc {
        code: "E0213",
        title: "non-exhaustive match",
        detail: "The match has no catch-all arm and does not visibly cover every Bool value or every constructor of the scrutinee ADT. Add a variable/`_` arm or the missing constructors. Nested refutable patterns (for example `Some(1)` without a fallback) are not checked for full coverage and can still fail at runtime with E0414.",
    },
    ErrorDoc {
        code: "E0301",
        title: "program too large",
        detail: "The compiler/type checker/loader hit a fixed implementation limit: instructions, locals, constants, functions, parameters, call arguments, AST depth 256, parser recursion counter 256, inferred type depth 1024, one source file larger than 16 MiB, total loaded source larger than 64 MiB, or more than 1024 modules. Split the program, flatten deeply nested expressions/types, or reduce the source/import graph.",
    },
    ErrorDoc {
        code: "E0401",
        title: "division by zero",
        detail: "The right operand of `/` or `%` evaluated to zero. Integer division truncates toward zero; remainder has the sign of the dividend.",
    },
    ErrorDoc {
        code: "E0402",
        title: "integer overflow",
        detail: "Integer arithmetic is checked signed 64-bit. Overflow, negating i64::MIN, and i64::MIN / -1 abort with this error instead of wrapping.",
    },
    ErrorDoc {
        code: "E0403",
        title: "step budget exhausted",
        detail: "The VM executes a deterministic number of bytecode steps. Raise --max-steps or make the program do less work. Higher-order builtin loops are also counted per callback.",
    },
    ErrorDoc {
        code: "E0404",
        title: "call depth limit exceeded",
        detail: "Too many active function frames, or too many nested higher-order builtin calls. Raise --max-depth or rewrite the recursion as a tail call: calls in tail position reuse the current frame.",
    },
    ErrorDoc {
        code: "E0405",
        title: "index out of bounds",
        detail: "`nth` needs 0 <= i < len(xs). `slice` needs 0 <= start <= end <= len(xs). Negative indices are errors, not offsets from the end.",
    },
    ErrorDoc {
        code: "E0406",
        title: "invalid integer conversion",
        detail: "`toInt` accepts an optional leading + or - followed by decimal digits, with no whitespace or other characters, within the i64 range.",
    },
    ErrorDoc {
        code: "E0407",
        title: "equality on functions",
        detail: "`==` and `!=` compare Int, Bool, Str, Unit, and lists structurally. Closures and builtin functions have no equality; comparing them at runtime is an error.",
    },
    ErrorDoc {
        code: "E0408",
        title: "cannot show function",
        detail: "`print` and `show` need a printable value; closures and builtins are not printable. The CLI's final-result display instead falls back to `<fn>` for any value it cannot show (a function, or a list containing a function).",
    },
    ErrorDoc {
        code: "E0409",
        title: "global read before initialization",
        detail: "A top-level value definition refers to itself before its value exists. Only functions (lambdas) can be recursive definitions; a value like `x=x+1` reports this.",
    },
    ErrorDoc {
        code: "E0410",
        title: "invalid builtin argument",
        detail: "The builtin received an argument it rejects even though the type is right, for example an empty separator passed to `split`.",
    },
    ErrorDoc {
        code: "E0414",
        title: "non-exhaustive match",
        detail: "No arm of a `match` expression matched the runtime value. Add a catch-all `_ => ...` arm or cover every constructor of the scrutinee type. Pattern matching is checked dynamically, so this is a runtime error.",
    },
    ErrorDoc {
        code: "E0411",
        title: "I/O error",
        detail: "A filesystem or standard-stream operation failed (missing file, permissions, invalid UTF-8, closed pipe). The original OS error is included in the message. Prefer `tryReadFile`/`tryWriteFile` (Result) when the failure is recoverable.",
    },
    ErrorDoc {
        code: "E0412",
        title: "user error",
        detail: "The program called `error(msg)`. This is an intentional runtime failure with a custom message and a normal stack trace.",
    },
    ErrorDoc {
        code: "E0413",
        title: "resource limit",
        detail: "A runtime list-producing builtin would exceed the list-length limit: range, chars, split, push, concat, or map. The limit is deterministic and checked before allocation. A larger list literal is rejected earlier at compile time with E0301, and an oversized MakeList in bytecode fails validation with E0503.",
    },
    ErrorDoc {
        code: "E0498",
        title: "invalid bytecode at runtime",
        detail: "Structurally valid bytecode violated a runtime invariant (stack underflow, non-function call, wrong operand type). Well-typed source programs never trigger this; it indicates crafted or mismatched bytecode.",
    },
    ErrorDoc {
        code: "E0501",
        title: "not a K0 bytecode file",
        detail: "A .k0c file must start with the four ASCII bytes K0BC. The file is not K0 bytecode, or its header is corrupted.",
    },
    ErrorDoc {
        code: "E0502",
        title: "unsupported bytecode version",
        detail: "The file has a K0BC header but its format version differs from this compiler's version. Recompile the .k0 source with this `k0`.",
    },
    ErrorDoc {
        code: "E0503",
        title: "malformed bytecode",
        detail: "The .k0c structure failed validation: truncated data, bad counts, unknown opcodes, out-of-range indices or jumps, bad locations, or trailing bytes. Recompile from source; do not edit binary artifacts.",
    },
    ErrorDoc {
        code: "E0504",
        title: "unsupported AOT subset",
        detail: "`k0 aot` is an experimental AOT-to-C prototype for the pure numeric subset only: top-level function definitions, Int/Bool parameters, Int/Bool literals, direct top-level calls, arithmetic/comparison/boolean operators, unary -/!, ?: and a final Int expression. Plain flat numeric modules are expanded by the loader and accepted if they contain only such definitions; namespace-qualified names containing dots, type declarations, lists, strings, ADTs, match, let, closures and builtins are rejected (E0504). Self tail calls (including tail-position &&/||) become a C loop; calls to other functions compile as ordinary C calls, without cross-function tail-call optimization.",
    },
    ErrorDoc {
        code: "E0601",
        title: "module not found",
        detail: "A `use \"path\";` import could not be resolved relative to the importing file, or the file could not be read as UTF-8. Filesystem imports are relative to the importing file; the `.k0` suffix may be omitted.",
    },
    ErrorDoc {
        code: "E0602",
        title: "import cycle",
        detail: "The import graph contains a cycle. A module cannot transitively import itself; the diagnostic lists the cycle. Remove one of the imports.",
    },
    ErrorDoc {
        code: "E0603",
        title: "import nesting too deep",
        detail: "Imports are nested more than 64 modules deep from the entry file. This is a fixed implementation limit; flatten the import graph.",
    },
    ErrorDoc {
        code: "E0604",
        title: "unknown standard module",
        detail: "A `use \"std/...\";` path does not match any standard module embedded in this build. Check the spelling; `std/` is reserved for embedded modules and is not read from the filesystem.",
    },
];

pub fn find_error(code: &str) -> Option<&'static ErrorDoc> {
    let code = code.to_ascii_uppercase();
    ERRORS.iter().find(|e| e.code == code)
}

pub fn explain(code: &str) -> Option<String> {
    let e = find_error(code)?;
    Some(format!("{}  {}\n  {}\n", e.code, e.title, e.detail))
}

pub fn explain_all() -> String {
    let mut s = String::new();
    for e in ERRORS {
        s.push_str(&format!("{}  {}\n", e.code, e.title));
    }
    s
}

pub fn spec_text() -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "k0 {VERSION} — language reference\n\nK0 is a small statically typed expression language for machine authors.\n\nSOURCE\n{}\n\nGRAMMAR\n{}",
        SOURCE_NOTES, GRAMMAR
    ));
    s.push_str(&format!("\nTYPES\n{TYPE_NOTES}\n\nSEMANTICS\n"));
    for line in SEMANTICS_NOTES {
        s.push_str(&format!("- {line}\n"));
    }
    s.push_str(&format!("\nLIMITS\n{}\n\nBUILTINS\n", limits_line()));
    for b in Builtin::ALL {
        s.push_str(&format!(
            "  {} : {}\n      {}\n",
            b.name(),
            b.signature(),
            b.doc()
        ));
    }
    s.push_str("\nSee `k0 explain CODE` for diagnostics.\n");
    s
}

fn json_str_array(strings: &[&str]) -> String {
    let mut s = String::from("[");
    for (i, x) in strings.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&json_escape(x));
    }
    s.push(']');
    s
}

pub fn spec_json() -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "{{\"version\":{},\"source\":{},\"grammar\":{},\"types\":{},",
        json_escape(VERSION),
        json_escape(SOURCE_NOTES),
        json_escape(GRAMMAR),
        json_escape(TYPE_NOTES)
    ));
    s.push_str(&format!(
        "\"semantics\":{},\"limits\":{{\"max_list_len\":{},\"max_args\":{},\"max_locals\":{},\"max_ast_depth\":{},\"max_parse_depth\":{},\"max_type_depth\":{},\"max_import_depth\":{},\"max_source_bytes\":{},\"max_total_source_bytes\":{},\"max_modules\":{},\"max_trace\":{},\"host_callback_depth\":{},\"default_max_steps\":{},\"default_max_depth\":{}}},",
        json_str_array(SEMANTICS_NOTES),
        MAX_LIST_LEN,
        MAX_ARGC,
        MAX_LOCALS,
        MAX_AST_DEPTH,
        MAX_PARSE_DEPTH,
        MAX_TYPE_DEPTH,
        MAX_IMPORT_DEPTH,
        MAX_SOURCE_BYTES,
        MAX_TOTAL_SOURCE_BYTES,
        MAX_MODULES,
        MAX_TRACE,
        HOST_DEPTH_LIMIT,
        DEFAULT_MAX_STEPS,
        DEFAULT_MAX_DEPTH
    ));
    s.push_str("\"builtins\":[");
    for (i, b) in Builtin::ALL.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"name\":{},\"type\":{},\"doc\":{}}}",
            json_escape(b.name()),
            json_escape(&b.signature()),
            json_escape(b.doc())
        ));
    }
    s.push_str("],\"errors\":[");
    for (i, e) in ERRORS.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "{{\"code\":{},\"title\":{},\"detail\":{}}}",
            json_escape(e.code),
            json_escape(e.title),
            json_escape(e.detail)
        ));
    }
    s.push_str("]}");
    s
}
