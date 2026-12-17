mod adt;
mod aot;
mod ast;
mod builtins;
mod bytecode;
mod compiler;
mod diag;
mod format;
mod json;
mod lexer;
mod modules;
mod parser;
mod spec;
mod types;
mod vm;

use std::path::PathBuf;

use diag::{Source, diag_error_json, diag_json, json_escape, render_diag};
use vm::{RunOptions, ValueKind};

// A closed stdout/stderr pipe must not turn a successful command into a Rust
// panic. These local macros shadow the prelude print macros in this binary and
// ignore write errors; the places where a write error is meaningful (VM
// `print`, and printing the final value) report E0411 explicitly.
macro_rules! print {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stdout(), $($arg)*);
    }};
}
macro_rules! println {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}
macro_rules! eprint {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stderr(), $($arg)*);
    }};
}
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

fn main() {
    let mut args: Vec<String> = Vec::new();
    for (i, arg) in std::env::args_os().skip(1).enumerate() {
        match arg.into_string() {
            Ok(s) => args.push(s),
            Err(os) => {
                eprintln!("k0: argument {} is not valid UTF-8: {:?}", i + 1, os);
                std::process::exit(2);
            }
        }
    }
    std::process::exit(dispatch(&args));
}

fn dispatch(args: &[String]) -> i32 {
    let Some(cmd) = args.first() else {
        print!("{}", help_text());
        return 0;
    };
    let rest = &args[1..];
    match cmd.as_str() {
        "run" => cmd_run(rest, false),
        "eval" => cmd_run(rest, true),
        "check" => cmd_check(rest),
        "types" => cmd_types(rest),
        "test" => cmd_test(rest),
        "fmt" | "format" => cmd_fmt(rest),
        "compile" | "build" => cmd_compile(rest),
        "aot" => cmd_aot(rest),
        "dis" | "disasm" => cmd_dis(rest),
        "spec" => cmd_spec(rest),
        "explain" => cmd_explain(rest),
        "version" | "--version" | "-V" => {
            println!("k0 {}", spec::VERSION);
            0
        }
        "help" | "--help" | "-h" => {
            print!("{}", help_text());
            0
        }
        other => {
            eprintln!("k0: unknown command `{other}`\n");
            print!("{}", help_text());
            2
        }
    }
}

fn help_text() -> String {
    format!(
        "k0 {} — a minimal language for AI\n\n\
USAGE\n  \
k0 run [--json] [--max-steps N] [--max-depth N] <FILE.k0|FILE.k0c> [-- ARGS...]\n  \
k0 eval [--json] [--max-steps N] [--max-depth N] <SOURCE> [-- ARGS...]\n  \
k0 check [--json] <FILE.k0>\n  \
k0 types <FILE.k0>\n  \
k0 test [--json] [--filter S] [--max-steps N] [--max-depth N] <FILE_OR_DIR>...\n  \
k0 fmt [-w] <FILE.k0>\n  \
k0 compile [-o OUT.k0c] <FILE.k0>\n  \
  k0 aot [-o OUT.c] <FILE.k0>      (experimental pure-numeric C backend)\n  \
k0 dis <FILE.k0|FILE.k0c>\n  \
k0 spec [--json]\n  \
k0 explain [CODE]\n  \
k0 version\n\n\
EXIT\n  \
0 ok; 1 runtime error; 2 syntax, type, compile, CLI, or I/O error.\n\n\
NOTES\n  \
· --json prints machine-readable diagnostics on stdout; normal errors go to stderr.\n  \
· Use `k0 spec` for the complete language reference, `k0 explain` for error codes.\n  \
· Program arguments belong after `--`; stdin is read with readAll().\n  \
· `k0 test` runs .k0 files (directories recursive); --json captures per-test stdout/stderr; --filter matches path substrings.\n  \
· Source is UTF-8; .k0c files are compiled bytecode and run without recompiling.\n",
        spec::VERSION
    )
}

fn usage_error(msg: &str) -> i32 {
    eprintln!("k0: {msg}");
    eprintln!("run `k0 help` for usage.");
    2
}

fn report_error(d: &diag::Diag, source: Option<&Source>, json: bool, code: i32) -> i32 {
    if json {
        println!("{}", diag_json(d, source));
    } else {
        eprint!("{}", render_diag(d, source));
    }
    code
}

fn split_double_dash(args: &[String]) -> (&[String], Vec<String>) {
    match args.iter().position(|a| a == "--") {
        Some(i) => (&args[..i], args[i + 1..].to_vec()),
        None => (args, Vec::new()),
    }
}

fn has_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "--help" || a == "-h")
}

fn compile_loaded(loaded: &modules::Loaded) -> Result<bytecode::Module, diag::Diag> {
    types::check_program(&loaded.program)?;
    let sources: Vec<(String, String)> = loaded
        .source
        .files
        .iter()
        .map(|f| (f.name.clone(), f.text.clone()))
        .collect();
    let module = compiler::compile_with_sources(&loaded.program, sources)?;
    bytecode::validate(&module)?;
    Ok(module)
}

fn read_source_file(path: &str, json: bool) -> Result<String, i32> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) => Err(report_error(
            &diag::Diag::bare("E0411", format!("cannot read `{path}`: {e}")),
            None,
            json,
            2,
        )),
    }
}

fn write_stdout_line(text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

fn is_bytecode_path(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".k0c")
}

struct RunCli {
    target: String,
    json: bool,
    max_steps: u64,
    max_depth: usize,
}

fn parse_nonneg(v: &str, flag: &str) -> Result<u64, String> {
    v.parse::<u64>()
        .map_err(|_| format!("invalid {flag} value `{v}`: expected a non-negative integer"))
}

fn parse_run_cli(cli: &[String], eval: bool) -> Result<RunCli, String> {
    let mut target: Option<String> = None;
    let mut json = false;
    let mut max_steps = vm::DEFAULT_MAX_STEPS;
    let mut max_depth = vm::DEFAULT_MAX_DEPTH;
    let mut i = 0usize;
    while i < cli.len() {
        let a = &cli[i];
        if a == "--json" {
            json = true;
        } else if a == "--max-steps" {
            i += 1;
            let v = cli
                .get(i)
                .ok_or_else(|| "--max-steps needs a value".to_string())?;
            max_steps = parse_nonneg(v, "--max-steps")?;
        } else if let Some(v) = a.strip_prefix("--max-steps=") {
            max_steps = parse_nonneg(v, "--max-steps")?;
        } else if a == "--max-depth" {
            i += 1;
            let v = cli
                .get(i)
                .ok_or_else(|| "--max-depth needs a value".to_string())?;
            max_depth = parse_nonneg(v, "--max-depth")? as usize;
        } else if let Some(v) = a.strip_prefix("--max-depth=") {
            max_depth = parse_nonneg(v, "--max-depth")? as usize;
        } else if a.starts_with('-') && a != "-" {
            // An eval source can itself start with a unary minus. All real
            // options use `--` (except -h, already handled as help); accept a
            // single-dash token as the source when it is the first positional.
            if eval && target.is_none() && !a.starts_with("--") {
                target = Some(a.clone());
            } else {
                return Err(format!("unknown option `{a}`"));
            }
        } else if target.is_some() {
            return Err(format!(
                "unexpected argument `{a}` (pass program arguments after `--`)"
            ));
        } else {
            target = Some(a.clone());
        }
        i += 1;
    }
    Ok(RunCli {
        target: target.ok_or_else(|| "missing input".to_string())?,
        json,
        max_steps,
        max_depth,
    })
}

fn cmd_run(rest: &[String], eval: bool) -> i32 {
    let (cli, prog_args) = split_double_dash(rest);
    if has_help(cli) {
        print!("{}", help_text());
        return 0;
    }
    let parsed = match parse_run_cli(cli, eval) {
        Ok(p) => p,
        Err(e) => {
            return usage_error(&format!("{}{}", if eval { "eval: " } else { "run: " }, e));
        }
    };

    let (module, source) = if eval {
        let loaded = match modules::load("<eval>", &parsed.target) {
            Ok(l) => l,
            Err(e) => return report_error(&e.diag, Some(&e.source), parsed.json, 2),
        };
        match compile_loaded(&loaded) {
            Ok(m) => (m, loaded.source),
            Err(d) => return report_error(&d, Some(&loaded.source), parsed.json, 2),
        }
    } else if is_bytecode_path(&parsed.target) {
        let bytes = match std::fs::read(&parsed.target) {
            Ok(b) => b,
            Err(e) => {
                return report_error(
                    &diag::Diag::bare("E0411", format!("cannot read `{}`: {e}", parsed.target)),
                    None,
                    parsed.json,
                    2,
                );
            }
        };
        let module = match bytecode::Module::deserialize(&bytes) {
            Ok(m) => m,
            Err(d) => return report_error(&d, None, parsed.json, 2),
        };
        let src = Source::from_files(module.sources.clone());
        (module, src)
    } else {
        let text = match read_source_file(&parsed.target, parsed.json) {
            Ok(t) => t,
            Err(c) => return c,
        };
        let loaded = match modules::load(&parsed.target, &text) {
            Ok(l) => l,
            Err(e) => return report_error(&e.diag, Some(&e.source), parsed.json, 2),
        };
        match compile_loaded(&loaded) {
            Ok(m) => (m, loaded.source),
            Err(d) => return report_error(&d, Some(&loaded.source), parsed.json, 2),
        }
    };

    let opts = RunOptions {
        max_steps: parsed.max_steps,
        max_depth: parsed.max_depth,
        args: prog_args,
        capture: false,
    };
    match vm::run(&module, opts) {
        Ok(v) => {
            if !matches!(v.kind, ValueKind::Unit) {
                let text = vm::show_value(&v, &module.ctors).unwrap_or_else(|_| "<fn>".to_string());
                if let Err(e) = write_stdout_line(&text) {
                    return report_error(
                        &diag::Diag::new(
                            "E0411",
                            format!("I/O error while writing to stdout: {e}"),
                            diag::Span::zero(),
                        ),
                        None,
                        false,
                        1,
                    );
                }
            }
            0
        }
        Err(d) => report_error(&d, Some(&source), parsed.json, 1),
    }
}

fn cmd_check(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    let mut json = false;
    let mut file: Option<String> = None;
    for a in rest {
        if a == "--json" {
            json = true;
        } else if a.starts_with('-') && a != "-" {
            return usage_error(&format!("check: unknown option `{a}`"));
        } else if file.is_some() {
            return usage_error("check: expected exactly one file");
        } else {
            file = Some(a.clone());
        }
    }
    let Some(file) = file else {
        return usage_error("check: missing <FILE.k0>");
    };
    let text = match read_source_file(&file, json) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let loaded = match modules::load(&file, &text) {
        Ok(l) => l,
        Err(e) => return report_error(&e.diag, Some(&e.source), json, 2),
    };
    let src = loaded.source;
    match types::check_program(&loaded.program) {
        Ok(report) => {
            if json {
                let mut s = String::from("{\"ok\":true,\"defs\":[");
                for (i, (name, ty)) in report.defs.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    s.push_str(&format!(
                        "{{\"name\":{},\"type\":{}}}",
                        json_escape(name),
                        json_escape(ty)
                    ));
                }
                s.push_str(&format!("],\"result\":{}}}", json_escape(&report.result)));
                println!("{s}");
            } else {
                println!("ok");
            }
            0
        }
        Err(d) => report_error(&d, Some(&src), json, 2),
    }
}

fn cmd_types(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    if rest.len() != 1 {
        return usage_error("types: expected exactly one file");
    }
    let file = &rest[0];
    let text = match read_source_file(file, false) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let loaded = match modules::load(file, &text) {
        Ok(l) => l,
        Err(e) => return report_error(&e.diag, Some(&e.source), false, 2),
    };
    let src = loaded.source;
    match types::check_program(&loaded.program) {
        Ok(report) => {
            for (name, ty) in &report.defs {
                println!("{name} : {ty}");
            }
            println!("result : {}", report.result);
            0
        }
        Err(d) => report_error(&d, Some(&src), false, 2),
    }
}

fn collect_test_files(path: &std::path::Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for e in entries {
            collect_test_files(&e, out)?;
        }
    } else if path.extension().and_then(|s| s.to_str()) == Some("k0") {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn cmd_test(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    if rest.is_empty() {
        return usage_error("test: expected at least one FILE or directory");
    }
    let mut json = false;
    let mut filter: Option<String> = None;
    let mut max_steps = vm::DEFAULT_MAX_STEPS;
    let mut max_depth = vm::DEFAULT_MAX_DEPTH;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut i = 0usize;
    while i < rest.len() {
        let a = &rest[i];
        if a == "--json" {
            json = true;
        } else if a == "--filter" || a == "--max-steps" || a == "--max-depth" {
            i += 1;
            let Some(v) = rest.get(i) else {
                return usage_error(&format!("test: {a} needs a value"));
            };
            match a.as_str() {
                "--filter" => filter = Some(v.clone()),
                "--max-steps" => match parse_nonneg(v, "--max-steps") {
                    Ok(n) => max_steps = n,
                    Err(e) => return usage_error(&format!("test: {e}")),
                },
                _ => match parse_nonneg(v, "--max-depth") {
                    Ok(n) => max_depth = n as usize,
                    Err(e) => return usage_error(&format!("test: {e}")),
                },
            }
        } else if let Some(v) = a.strip_prefix("--filter=") {
            filter = Some(v.to_string());
        } else if let Some(v) = a.strip_prefix("--max-steps=") {
            match parse_nonneg(v, "--max-steps") {
                Ok(n) => max_steps = n,
                Err(e) => return usage_error(&format!("test: {e}")),
            }
        } else if let Some(v) = a.strip_prefix("--max-depth=") {
            match parse_nonneg(v, "--max-depth") {
                Ok(n) => max_depth = n as usize,
                Err(e) => return usage_error(&format!("test: {e}")),
            }
        } else if a.starts_with('-') && a != "-" {
            return usage_error(&format!("test: unknown option `{a}`"));
        } else {
            let p = std::path::Path::new(a);
            if !p.exists() {
                return usage_error(&format!("test: `{a}` does not exist"));
            }
            if let Err(e) = collect_test_files(p, &mut files) {
                return usage_error(&format!("test: cannot inspect `{a}`: {e}"));
            }
        }
        i += 1;
    }
    files.sort();
    files.dedup();
    if let Some(f) = &filter {
        files.retain(|p| p.to_string_lossy().contains(f.as_str()));
    }
    if files.is_empty() {
        if json {
            println!("{{\"ok\":false,\"passed\":0,\"failed\":0,\"tests\":[]}}");
        } else {
            eprintln!("k0 test: no matching .k0 files");
        }
        return 2;
    }
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut reports: Vec<String> = Vec::new();
    for path in &files {
        let display = path.to_string_lossy().to_string();
        let mut out_bytes: Vec<u8> = Vec::new();
        let mut err_bytes: Vec<u8> = Vec::new();
        let mut error_obj: Option<String> = None;
        let mut rendered: Option<String> = None;
        let mut ok = false;
        let text = match std::fs::read_to_string(path) {
            Ok(t) => Some(t),
            Err(e) => {
                let d = diag::Diag::bare("E0411", format!("cannot read `{display}`: {e}"));
                rendered = Some(render_diag(&d, None));
                error_obj = Some(diag_error_json(&d, None));
                None
            }
        };
        if let Some(text) = text {
            match modules::load(&display, &text) {
                Err(e) => {
                    rendered = Some(render_diag(&e.diag, Some(&e.source)));
                    error_obj = Some(diag_error_json(&e.diag, Some(&e.source)));
                }
                Ok(loaded) => match compile_loaded(&loaded) {
                    Err(d) => {
                        rendered = Some(render_diag(&d, Some(&loaded.source)));
                        error_obj = Some(diag_error_json(&d, Some(&loaded.source)));
                    }
                    Ok(module) => {
                        let opts = RunOptions {
                            max_steps,
                            max_depth,
                            args: Vec::new(),
                            capture: json,
                        };
                        let (result, out, err) = vm::run_captured(&module, opts);
                        out_bytes = out;
                        err_bytes = err;
                        match result {
                            Ok(_) => ok = true,
                            Err(d) => {
                                rendered = Some(render_diag(&d, Some(&loaded.source)));
                                error_obj = Some(diag_error_json(&d, Some(&loaded.source)));
                            }
                        }
                    }
                },
            }
        }
        if ok {
            passed += 1;
        } else {
            failed += 1;
        }
        if json {
            let mut entry = format!(
                "{{\"file\":{},\"ok\":{},\"stdout\":{},\"stderr\":{}",
                json_escape(&display),
                if ok { "true" } else { "false" },
                json_escape(&String::from_utf8_lossy(&out_bytes)),
                json_escape(&String::from_utf8_lossy(&err_bytes))
            );
            if let Some(e) = &error_obj {
                entry.push_str(&format!(",\"error\":{e}"));
            }
            entry.push('}');
            reports.push(entry);
        } else if ok {
            println!("ok   {display}");
        } else {
            println!("FAIL {display}");
            if let Some(r) = &rendered {
                eprint!("{r}");
            }
        }
    }
    if json {
        println!(
            "{{\"ok\":{},\"passed\":{},\"failed\":{},\"tests\":[{}]}}",
            if failed == 0 { "true" } else { "false" },
            passed,
            failed,
            reports.join(",")
        );
    } else {
        println!("{passed} passed, {failed} failed");
    }
    if failed > 0 { 1 } else { 0 }
}

fn cmd_fmt(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    let mut write = false;
    let mut file: Option<String> = None;
    for a in rest {
        if a == "-w" || a == "--write" {
            write = true;
        } else if a.starts_with('-') && a != "-" {
            return usage_error(&format!("fmt: unknown option `{a}`"));
        } else if file.is_some() {
            return usage_error("fmt: expected exactly one file");
        } else {
            file = Some(a.clone());
        }
    }
    let Some(file) = file else {
        return usage_error("fmt: missing <FILE.k0>");
    };
    let text = match read_source_file(&file, false) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let src = Source::new(file.clone(), text.clone());
    let program = match parser::parse(&text) {
        Ok(p) => p,
        Err(d) => return report_error(&d, Some(&src), false, 2),
    };
    let formatted = format::format_program(&program);
    if write {
        let content = if formatted.is_empty() {
            String::new()
        } else {
            format!("{formatted}\n")
        };
        if let Err(e) = std::fs::write(&file, content) {
            eprintln!("k0: cannot write `{file}`: {e}");
            return 2;
        }
    } else {
        println!("{formatted}");
    }
    0
}

fn cmd_compile(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    let mut out: Option<String> = None;
    let mut file: Option<String> = None;
    let mut i = 0usize;
    while i < rest.len() {
        let a = &rest[i];
        if a == "-o" || a == "--output" {
            i += 1;
            let Some(v) = rest.get(i) else {
                return usage_error("compile: -o needs a path");
            };
            out = Some(v.clone());
        } else if let Some(v) = a.strip_prefix("-o") {
            if v.is_empty() {
                return usage_error("compile: -o needs a path");
            }
            out = Some(v.to_string());
        } else if a.starts_with('-') && a != "-" {
            return usage_error(&format!("compile: unknown option `{a}`"));
        } else if file.is_some() {
            return usage_error("compile: expected exactly one input file");
        } else {
            file = Some(a.clone());
        }
        i += 1;
    }
    let Some(file) = file else {
        return usage_error("compile: missing <FILE.k0>");
    };
    let text = match read_source_file(&file, false) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let loaded = match modules::load(&file, &text) {
        Ok(l) => l,
        Err(e) => return report_error(&e.diag, Some(&e.source), false, 2),
    };
    let module = match compile_loaded(&loaded) {
        Ok(m) => m,
        Err(d) => return report_error(&d, Some(&loaded.source), false, 2),
    };
    let out = out.unwrap_or_else(|| {
        let mut p = PathBuf::from(&file);
        p.set_extension("k0c");
        p.to_string_lossy().to_string()
    });
    let bytes = module.serialize();
    if let Err(e) = std::fs::write(&out, &bytes) {
        eprintln!("k0: cannot write `{out}`: {e}");
        return 2;
    }
    println!("{out}");
    0
}

fn cmd_aot(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    let mut out: Option<String> = None;
    let mut file: Option<String> = None;
    let mut i = 0usize;
    while i < rest.len() {
        let a = &rest[i];
        if a == "-o" || a == "--output" {
            i += 1;
            let Some(v) = rest.get(i) else {
                return usage_error("aot: -o needs a path");
            };
            out = Some(v.clone());
        } else if let Some(v) = a.strip_prefix("-o") {
            if v.is_empty() {
                return usage_error("aot: -o needs a path");
            }
            out = Some(v.to_string());
        } else if a.starts_with('-') && a != "-" {
            return usage_error(&format!("aot: unknown option `{a}`"));
        } else if file.is_some() {
            return usage_error("aot: expected exactly one input file");
        } else {
            file = Some(a.clone());
        }
        i += 1;
    }
    let Some(file) = file else {
        return usage_error("aot: missing <FILE.k0>");
    };
    let text = match read_source_file(&file, false) {
        Ok(t) => t,
        Err(c) => return c,
    };
    let loaded = match modules::load(&file, &text) {
        Ok(l) => l,
        Err(e) => return report_error(&e.diag, Some(&e.source), false, 2),
    };
    let c_text = match aot::emit_c(&loaded.program) {
        Ok(c) => c,
        Err(d) => return report_error(&d, Some(&loaded.source), false, 2),
    };
    let out = out.unwrap_or_else(|| {
        let mut p = PathBuf::from(&file);
        p.set_extension("c");
        p.to_string_lossy().to_string()
    });
    if let Err(e) = std::fs::write(&out, c_text) {
        eprintln!("k0: cannot write `{out}`: {e}");
        return 2;
    }
    println!("{out}");
    0
}

fn load_dis_module(path: &str) -> Result<bytecode::Module, Box<(diag::Diag, Option<Source>)>> {
    if is_bytecode_path(path) {
        let bytes = std::fs::read(path).map_err(|e| {
            Box::new((
                diag::Diag::bare("E0411", format!("cannot read bytecode `{path}`: {e}")),
                None,
            ))
        })?;
        let m = bytecode::Module::deserialize(&bytes).map_err(|d| Box::new((d, None)))?;
        Ok(m)
    } else {
        let text = std::fs::read_to_string(path).map_err(|e| {
            Box::new((
                diag::Diag::bare("E0411", format!("cannot read `{path}`: {e}")),
                None,
            ))
        })?;
        let loaded = modules::load(path, &text).map_err(|e| Box::new((e.diag, Some(e.source))))?;
        match compile_loaded(&loaded) {
            Ok(m) => Ok(m),
            Err(d) => Err(Box::new((d, Some(loaded.source)))),
        }
    }
}

fn cmd_dis(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    if rest.len() != 1 {
        return usage_error("dis: expected exactly one file");
    }
    match load_dis_module(&rest[0]) {
        Ok(m) => {
            print!("{}", bytecode::disassemble(&m));
            0
        }
        Err(boxed) => {
            let (d, source) = *boxed;
            report_error(&d, source.as_ref(), false, 2)
        }
    }
}

fn cmd_spec(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    let mut json = false;
    for a in rest {
        if a == "--json" {
            json = true;
        } else {
            return usage_error(&format!("spec: unknown argument `{a}`"));
        }
    }
    if json {
        println!("{}", spec::spec_json());
    } else {
        print!("{}", spec::spec_text());
    }
    0
}

fn cmd_explain(rest: &[String]) -> i32 {
    if has_help(rest) {
        print!("{}", help_text());
        return 0;
    }
    match rest.len() {
        0 => {
            print!("{}", spec::explain_all());
            0
        }
        1 => match spec::explain(&rest[0]) {
            Some(text) => {
                print!("{text}");
                0
            }
            None => {
                eprintln!(
                    "k0 explain: unknown error code `{}` (run `k0 explain` to list codes)",
                    rest[0]
                );
                2
            }
        },
        _ => usage_error("explain: expected zero or one error code"),
    }
}
