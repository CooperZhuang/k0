use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_k0");

#[derive(Debug)]
struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn k0(args: &[&str]) -> Out {
    let output = Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("spawn k0");
    Out {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn k0_stdin(args: &[&str], input: &[u8]) -> Out {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn k0");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input)
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait k0");
    Out {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Tmp {
    dir: PathBuf,
}

impl Tmp {
    fn new() -> Tmp {
        let dir = std::env::temp_dir().join(format!(
            "k0-it-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Tmp { dir }
    }
    fn file(&self, name: &str, content: &str) -> String {
        let p = self.dir.join(name);
        fs::write(&p, content).expect("write temp file");
        p.to_string_lossy().to_string()
    }
    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().to_string()
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// ---------- a tiny strict JSON reader for validating compiler output ----------

#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    fn bool(&self) -> Option<bool> {
        match self {
            J::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn arr(&self) -> Option<&[J]> {
        match self {
            J::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
}

struct JP<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> JP<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn val(&mut self) -> Result<J, String> {
        self.ws();
        let c = *self.b.get(self.i).ok_or("unexpected end")?;
        match c {
            b'n' => {
                self.lit(b"null")?;
                Ok(J::Null)
            }
            b't' => {
                self.lit(b"true")?;
                Ok(J::Bool(true))
            }
            b'f' => {
                self.lit(b"false")?;
                Ok(J::Bool(false))
            }
            b'"' => Ok(J::Str(self.string()?)),
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(J::Arr(a));
                }
                loop {
                    a.push(self.val()?);
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        _ => return Err("bad array".into()),
                    }
                }
                Ok(J::Arr(a))
            }
            b'{' => {
                self.i += 1;
                let mut o = Vec::new();
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(J::Obj(o));
                }
                loop {
                    self.ws();
                    if self.peek() != Some(b'"') {
                        return Err("object key must be string".into());
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.peek() != Some(b':') {
                        return Err("expected :".into());
                    }
                    self.i += 1;
                    let v = self.val()?;
                    o.push((k, v));
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            break;
                        }
                        _ => return Err("bad object".into()),
                    }
                }
                Ok(J::Obj(o))
            }
            b'-' | b'0'..=b'9' => {
                let start = self.i;
                if self.peek() == Some(b'-') {
                    self.i += 1;
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
                if self.peek() == Some(b'.') {
                    self.i += 1;
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.i += 1;
                    }
                }
                if matches!(self.peek(), Some(b'e') | Some(b'E')) {
                    self.i += 1;
                    if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                        self.i += 1;
                    }
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.i += 1;
                    }
                }
                let s = std::str::from_utf8(&self.b[start..self.i]).unwrap();
                s.parse::<f64>()
                    .map(J::Num)
                    .map_err(|_| "bad number".to_string())
            }
            _ => Err(format!("unexpected JSON byte {c:?} at {}", self.i)),
        }
    }
    fn lit(&mut self, want: &[u8]) -> Result<(), String> {
        if self.b[self.i..].starts_with(want) {
            self.i += want.len();
            Ok(())
        } else {
            Err("bad literal".into())
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err("expected string".into());
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let c = *self.b.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(
                                self.b.get(self.i..self.i + 4).ok_or("short \\u")?,
                            )
                            .map_err(|_| "bad \\u")?;
                            let cp = u32::from_str_radix(hex, 16).map_err(|_| "bad \\u")?;
                            self.i += 4;
                            out.push(char::from_u32(cp).ok_or("bad code point")?);
                        }
                        _ => return Err("unknown escape".into()),
                    }
                }
                c if c < 0x20 => return Err("raw control char in JSON string".into()),
                c if c < 0x80 => out.push(c as char),
                _ => {
                    // Copy a full UTF-8 sequence starting at this byte.
                    let start = self.i - 1;
                    let mut end = self.i;
                    while end < self.b.len() && (self.b[end] & 0xC0) == 0x80 {
                        end += 1;
                    }
                    let s = std::str::from_utf8(&self.b[start..end]).map_err(|_| "bad utf8")?;
                    out.push_str(s);
                    self.i = end;
                }
            }
        }
    }
}

fn parse_json(s: &str) -> J {
    let mut p = JP {
        b: s.as_bytes(),
        i: 0,
    };
    let v = p.val().unwrap_or_else(|e| panic!("invalid JSON: {e}\n{s}"));
    p.ws();
    assert_eq!(p.i, p.b.len(), "trailing bytes after JSON: {s}");
    v
}

fn json_out(o: &Out) -> J {
    assert_eq!(
        o.stderr, "",
        "JSON diagnostics should not write stderr: {:?}",
        o.stderr
    );
    assert!(o.stdout.ends_with('\n'), "missing newline: {:?}", o.stdout);
    parse_json(&o.stdout)
}

fn err_code(o: &Out) -> String {
    let j = json_out(o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(false));
    j.get("error")
        .and_then(|e| e.get("code"))
        .and_then(J::str)
        .unwrap_or_else(|| panic!("no error code in {j:?}"))
        .to_string()
}

#[test]
fn eval_values_and_result_printing() {
    let o = k0(&["eval", "1+2*3"]);
    assert_eq!(
        (o.code, o.stdout.as_str()),
        (0, "7\n"),
        "stderr: {}",
        o.stderr
    );
    let o = k0(&["eval", r#"print("hi");[1,2,3]"#]);
    assert_eq!(o.stdout, "hi\n[1, 2, 3]\n");
    let o = k0(&["eval", r#"print("hi")"#]);
    assert_eq!(o.stdout, "hi\n"); // Unit result is not printed.
    let o = k0(&["eval", r#""hi""#]);
    assert_eq!(o.stdout, "\"hi\"\n");
    let o = k0(&["eval", "()"]);
    assert_eq!((o.code, o.stdout.as_str()), (0, ""));
    let o = k0(&["eval", ""]);
    assert_eq!((o.code, o.stdout.as_str(), o.stderr.as_str()), (0, "", ""));
    let o = k0(&["eval", "true"]);
    assert_eq!(o.stdout, "true\n");
    let o = k0(&["eval", "fact(n)=n<2?1:n*fact(n-1);fact(10)"]);
    assert_eq!(o.stdout, "3628800\n");
    // A source expression may start with unary minus even though options use
    // leading dashes too.
    let o = k0(&["eval", "-1"]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "-1\n"));
    let o = k0(&["eval", "-1+2"]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "1\n"));
    let o = k0(&["eval", "--definitely-not-an-option"]);
    assert_eq!(o.code, 2);
}

#[test]
fn newlines_are_whitespace_and_semicolons_separate_items() {
    let o = k0(&["eval", "x=1;\ny=2;\nx+y"]);
    assert_eq!(o.stdout, "3\n");
    let o = k0(&["eval", "x=1\ny=2\nx+y"]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("E0101"), "{}", o.stderr);
    assert!(o.stderr.contains("expected `;`"), "{}", o.stderr);
}

#[test]
fn check_plain_and_json() {
    let t = Tmp::new();
    let f = t.file("defs.k0", "id(x)=x;compose(f,g)=\\x.f(g(x));const(x,y)=x");
    let o = k0(&["check", &f]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout, "ok\n");
    let o = k0(&["check", "--json", &f]);
    assert_eq!(o.code, 0);
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(true));
    let defs = j.get("defs").and_then(J::arr).unwrap();
    assert_eq!(defs.len(), 3);
    assert_eq!(defs[0].get("name").and_then(J::str), Some("id"));
    assert_eq!(defs[0].get("type").and_then(J::str), Some("a -> a"));
    assert_eq!(
        defs[1].get("type").and_then(J::str),
        Some("((a -> b), (c -> a)) -> c -> b")
    );
    assert_eq!(j.get("result").and_then(J::str), Some("()"));

    let bad = t.file("bad.k0", "x=1;\ny=2+true");
    let o = k0(&["check", "--json", &bad]);
    assert_eq!(o.code, 2);
    let j = json_out(&o);
    let e = j.get("error").unwrap();
    assert_eq!(e.get("code").and_then(J::str), Some("E0202"));
    assert_eq!(e.get("line").and_then(J::num), Some(2.0));
    let msg = e.get("message").and_then(J::str).unwrap();
    assert!(msg.contains("expected Int, found Bool"), "{msg}");
    // Human diagnostics go to stderr and carry a source excerpt.
    let o = k0(&["check", &bad]);
    assert_eq!(o.code, 2);
    assert_eq!(o.stdout, "");
    assert!(o.stderr.contains("error[E0202]"), "{}", o.stderr);
    assert!(o.stderr.contains("2 | y=2+true"), "{}", o.stderr);
}

#[test]
fn types_command_prints_signatures() {
    let t = Tmp::new();
    let f = t.file(
        "t.k0",
        "id(x)=x;compose(f,g)=\\x.f(g(x));m=map;go(x)=x+1;go(1)",
    );
    let o = k0(&["types", &f]);
    assert_eq!(o.code, 0);
    assert_eq!(
        o.stdout,
        "id : a -> a\ncompose : ((a -> b), (c -> a)) -> c -> b\nm : ((a -> b), [a]) -> [b]\ngo : Int -> Int\nresult : Int\n"
    );
    let bad = t.file("bad.k0", "x=nope");
    let o = k0(&["types", &bad]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("E0201"), "{}", o.stderr);
}

#[test]
fn fmt_prints_and_writes_canonical_form() {
    let t = Tmp::new();
    let f = t.file(
        "f.k0",
        "# comment\nfib(n) = n < 2 ? n : fib(n-1) + fib(n-2);\nfib(10)\n",
    );
    let o = k0(&["fmt", &f]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout, "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(10)\n");
    assert!(fs::read_to_string(&f).unwrap().starts_with("# comment"));
    let o = k0(&["fmt", "-w", &f]);
    assert_eq!((o.code, o.stdout.as_str()), (0, ""));
    assert_eq!(
        fs::read_to_string(&f).unwrap(),
        "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(10)\n"
    );
    let o = k0(&["fmt", &f]);
    assert_eq!(o.stdout, "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(10)\n");
    let bad = t.file("bad.k0", "x=(");
    let o = k0(&["fmt", &bad]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("E0102"), "{}", o.stderr);
}

#[test]
fn compile_and_run_bytecode_without_recompiling() {
    let t = Tmp::new();
    let src = r#"sum(n,a)=n==0?a:sum(n-1,a+n);sum(1000,0)"#;
    let f = t.file("sum.k0", src);
    let out = t.path("sum.k0c");
    let o = k0(&["compile", "-o", &out, &f]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout.trim(), out);
    assert!(Path::new(&out).exists());
    let bytes = fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"K0BC"));
    let a = k0(&["run", &f]);
    let b = k0(&["run", &out]);
    assert_eq!(a.code, 0);
    assert_eq!(b.code, 0);
    assert_eq!(a.stdout, "500500\n");
    assert_eq!(b.stdout, a.stdout);
    let d = k0(&["dis", &out]);
    assert_eq!(d.code, 0);
    assert!(d.stdout.contains("proto 0 <main>"), "{}", d.stdout);
    assert!(d.stdout.contains("TailCall"), "{}", d.stdout);
    assert!(d.stdout.contains("MakeClosure"), "{}", d.stdout);
    // Default output path replaces the extension.
    let o = k0(&["compile", &f]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert!(t.path("sum.k0c").ends_with("sum.k0c"));
    assert!(Path::new(&t.path("sum.k0c")).exists());
    // dis accepts source too.
    let d = k0(&["dis", &f]);
    assert_eq!(d.code, 0);
    assert!(d.stdout.contains("Return"));
}

#[test]
fn corrupt_bytecode_is_rejected_with_stable_codes() {
    let t = Tmp::new();
    let f = t.file("x.k0", "f(x)=x+1;f(41)");
    let out = t.path("x.k0c");
    let o = k0(&["compile", "-o", &out, &f]);
    assert_eq!(o.code, 0);
    let good = fs::read(&out).unwrap();

    let bad_magic = t.dir.join("magic.k0c");
    let mut b = good.clone();
    b[0] = b'X';
    fs::write(&bad_magic, &b).unwrap();
    let o = k0(&["run", "--json", bad_magic.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0501");
    let o = k0(&["dis", bad_magic.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("E0501"), "{}", o.stderr);

    let bad_version = t.dir.join("version.k0c");
    let mut b = good.clone();
    b[4..8].copy_from_slice(&99u32.to_le_bytes());
    fs::write(&bad_version, &b).unwrap();
    let o = k0(&["run", "--json", bad_version.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0502");

    let truncated = t.dir.join("truncated.k0c");
    fs::write(&truncated, &good[..good.len() / 2]).unwrap();
    let o = k0(&["run", "--json", truncated.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0503");
    assert!(o.stderr.is_empty());
    let o = k0(&["run", truncated.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("malformed bytecode"), "{}", o.stderr);
    // A missing bytecode file is a normal I/O error, not a panic.
    let o = k0(&["run", t.path("nope.k0c").as_str()]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("cannot read"), "{}", o.stderr);
}

#[test]
fn runtime_json_error_has_span_and_trace() {
    let t = Tmp::new();
    // h(n)+0 is not in tail position, so the g frame must remain on the trace.
    let f = t.file("boom.k0", "h(n)=10/(n-n);g(n)=n==0?h(n)+0:g(n-1);g(2)");
    let o = k0(&["run", "--json", &f]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stderr, "");
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(false));
    let e = j.get("error").unwrap();
    assert_eq!(e.get("code").and_then(J::str), Some("E0401"));
    assert_eq!(e.get("line").and_then(J::num), Some(1.0));
    assert!(e.get("col").and_then(J::num).unwrap() >= 1.0);
    let trace = e.get("trace").and_then(J::arr).unwrap();
    assert!(trace.len() >= 3, "{trace:?}");
    assert_eq!(trace[0].get("function").and_then(J::str), Some("h"));
    assert_eq!(trace[1].get("function").and_then(J::str), Some("g"));
    assert_eq!(
        trace.last().unwrap().get("function").and_then(J::str),
        Some("<main>")
    );
    assert!(trace[0].get("line").and_then(J::num).is_some());

    let o = k0(&["run", &f]);
    assert_eq!(o.code, 1);
    assert_eq!(o.stdout, "");
    assert!(o.stderr.contains("error[E0401]"), "{}", o.stderr);
    assert!(o.stderr.contains("at h"), "{}", o.stderr);
    assert!(o.stderr.contains("at <main>"), "{}", o.stderr);
}

#[test]
fn static_error_codes() {
    let cases: &[(&str, &str)] = &[
        ("1+\"x\"", "E0202"),
        ("nope", "E0201"),
        ("f(x)=x;f(1,2)", "E0204"),
        ("(\\x.x(x))(\\x.x)", "E0203"),
        ("1(2)", "E0205"),
        ("len=5;len", "E0206"),
        ("f(x,x)=x", "E0207"),
        ("1.5", "E0004"),
        ("\"abc", "E0002"),
        ("\"\\q\"", "E0003"),
        ("1 & 2", "E0001"),
        ("中", "E0001"),
        ("1+中", "E0001"),
        ("😀", "E0001"),
        ("+中", "E0001"),
        ("\\中", "E0001"),
        ("é", "E0001"),
        ("$", "E0001"),
        ("f()=1", "E0104"),
        ("let x=1", "E0102"),
        ("(1", "E0102"),
        ("[1,]", "E0101"),
        ("1 2", "E0101"),
    ];
    for (src, want) in cases {
        let o = k0(&["eval", "--json", src]);
        assert_eq!(
            o.code, 2,
            "source {src:?} stdout {:?} stderr {:?}",
            o.stdout, o.stderr
        );
        assert_eq!(err_code(&o), *want, "source {src:?}");
    }
    // The same diagnostic in human form has a stable code and nonzero span info.
    let o = k0(&["eval", "1+\"x\""]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("error[E0202]"), "{}", o.stderr);
    assert!(o.stderr.contains("--> <eval>:1:3"), "{}", o.stderr);
}

#[test]
fn io_failures_are_diagnostics_not_panics() {
    // Missing inputs use the same JSON diagnostic channel as language errors
    // when --json is requested.
    let missing = "/no/such/k0-cli-test-file.k0";
    let o = k0(&["run", "--json", missing]);
    assert_eq!(o.code, 2);
    assert_eq!(o.stderr, "");
    assert_eq!(err_code(&o), "E0411");
    let j = json_out(&o);
    assert!(
        j.get("error")
            .and_then(|e| e.get("message"))
            .and_then(J::str)
            .unwrap()
            .contains("cannot read")
    );
    let o = k0(&["check", "--json", missing]);
    assert_eq!(o.code, 2);
    assert_eq!(o.stderr, "");
    assert_eq!(err_code(&o), "E0411");
    let o = k0(&["run", missing]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("E0411"), "{}", o.stderr);
    assert!(!o.stderr.contains("panicked"), "{}", o.stderr);

    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::io::Read;
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::process::ExitStatusExt;

        // Non-UTF-8 argv must be a clean usage error, not a Rust panic.
        let out = Command::new(BIN)
            .args([
                OsString::from("eval"),
                OsString::from("argv()"),
                OsString::from("--"),
            ])
            .arg(OsString::from_vec(vec![0xff]))
            .output()
            .expect("spawn k0 with non-UTF-8 arg");
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("not valid UTF-8"), "{err}");
        assert!(!err.contains("panicked"), "{err}");

        // Closing stdout early while a large final result is being written
        // yields E0411 (exit 1), not a `println!` panic/abort.
        let mut child = Command::new(BIN)
            .args(["eval", "range(0,1000000)"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn k0");
        let mut pipe = child.stdout.take().unwrap();
        let mut first = [0u8; 16];
        pipe.read_exact(&mut first).expect("read result prefix");
        drop(pipe);
        let out = child.wait_with_output().expect("wait k0");
        assert_eq!(out.status.signal(), None, "k0 was killed by a signal");
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("E0411"), "{err}");
        assert!(!err.contains("panicked"), "{err}");

        // The VM builtin `print` also reports the OS error instead of panicking.
        let mut child = Command::new(BIN)
            .args(["eval", "fold(\\a,x.(print(x);a),(),range(0,200000))"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn k0 printing");
        let mut pipe = child.stdout.take().unwrap();
        let mut first = [0u8; 16];
        pipe.read_exact(&mut first).expect("read print prefix");
        drop(pipe);
        let out = child.wait_with_output().expect("wait k0 printing");
        assert_eq!(out.status.signal(), None, "k0 was killed by a signal");
        assert_eq!(out.status.code(), Some(1));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("E0411"), "{err}");
        assert!(err.contains("Broken pipe"), "{err}");
        assert!(!err.contains("panicked"), "{err}");

        // Informational output ignores a vanished reader rather than panicking.
        let mut child = Command::new(BIN)
            .arg("spec")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn k0 spec");
        let mut pipe = child.stdout.take().unwrap();
        let mut first = [0u8; 32];
        pipe.read_exact(&mut first).expect("read spec prefix");
        drop(pipe);
        let out = child.wait_with_output().expect("wait k0 spec");
        assert_eq!(out.status.signal(), None, "k0 spec was killed by a signal");
        assert_eq!(out.status.code(), Some(0));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

#[test]
fn runtime_error_codes() {
    let cases: &[(&str, &str)] = &[
        ("1/0", "E0401"),
        ("9223372036854775807+1", "E0402"),
        ("nth([1,2],3)", "E0405"),
        ("slice([1,2],0,3)", "E0405"),
        ("toInt(\"12x\")", "E0406"),
        ("(\\x.x)==(\\x.x)", "E0407"),
        ("print(\\x.x)", "E0408"),
        ("x=x+1;x", "E0409"),
        ("split(\"a\",\"\")", "E0410"),
        ("readFile(\"/no/such/k0-file-xyz\")", "E0411"),
        ("error(\"boom\")", "E0412"),
        ("range(0,1000001)", "E0413"),
        ("let a=-9223372036854775807-1;a%-1", "E0402"),
        ("let a=-9223372036854775807-1;-a", "E0402"),
        ("fold(\\a,x.a+x,0,range(0,2000001))", "E0413"),
        ("length([1])", "E0201"),
    ];
    for (src, want) in cases {
        let o = k0(&["eval", "--json", src]);
        let expected_exit = if want.starts_with("E02") { 2 } else { 1 };
        assert_eq!(
            o.code, expected_exit,
            "source {src:?} stdout {:?} stderr {:?}",
            o.stdout, o.stderr
        );
        assert_eq!(err_code(&o), *want, "source {src:?}");
    }
}

#[test]
fn limits_are_enforced_and_configurable() {
    // A tail-recursive loop must not grow the call stack.
    let o = k0(&[
        "eval",
        "--max-depth",
        "4",
        "sum(n,a)=n==0?a:sum(n-1,a+n);sum(1000,0)",
    ]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "500500\n");
    // Non-tail recursion does grow frames and is bounded.
    let o = k0(&[
        "eval",
        "--json",
        "--max-depth",
        "5",
        "f(n)=n==0?0:1+f(n-1);f(100)",
    ]);
    assert_eq!(o.code, 1);
    assert_eq!(err_code(&o), "E0404");
    // Step budget is deterministic and applies to higher-order builtin loops.
    let o = k0(&[
        "eval",
        "--json",
        "--max-steps",
        "50",
        "sum(n,a)=n==0?a:sum(n-1,a+n);sum(1000,0)",
    ]);
    assert_eq!(o.code, 1);
    assert_eq!(err_code(&o), "E0403");
    let o = k0(&[
        "eval",
        "--json",
        "--max-steps",
        "50",
        "fold(\\a,x.a+x,0,range(0,1000))",
    ]);
    assert_eq!(o.code, 1);
    assert_eq!(err_code(&o), "E0403");
    // Raising the budget allows the same program to finish.
    let o = k0(&[
        "eval",
        "--max-steps",
        "1000000",
        "--max-depth",
        "500",
        "f(n)=n==0?0:1+f(n-1);f(100)",
    ]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "100\n");
    // Bad CLI numbers are usage errors, not diagnostics from the language.
    let o = k0(&["eval", "--max-steps", "nope", "1"]);
    assert_eq!(o.code, 2);
    assert!(!o.stderr.is_empty());
}

#[test]
fn short_circuit_and_ternary_do_not_evaluate_unused_branches() {
    for (src, want) in [
        ("false&&(1/0==0)", "false\n"),
        ("true||(1/0==0)", "true\n"),
        ("true?1:1/0", "1\n"),
        ("false?1/0:2", "2\n"),
        ("1<2&&3<4", "true\n"),
        ("1>2||3<4", "true\n"),
    ] {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "{src}: {}", o.stderr);
        assert_eq!(o.stdout, want, "{src}");
    }
}

#[test]
fn closures_multiarg_and_shadowing() {
    for (src, want) in [
        ("add(a)=\\b.\\c.a+b+c;add(1)(2)(3)", "6\n"),
        ("let x=1;let f=\\y.x+y;let x=100;f(2)", "3\n"),
        ("let x=1;let x=x+1;x", "2\n"),
        ("twice(f,x)=f(f(x));twice(\\x.x*2,5)", "20\n"),
        (
            "compose(f,g)=\\x.f(g(x));compose(\\x.x+1,\\x.x*2)(5)",
            "11\n",
        ),
        ("k(a,b)=a*100+b;k(1,2)", "102\n"),
        ("let len=5;len", "5\n"),
        ("let id=\\x.x;[id(1),id(2)]", "[1, 2]\n"),
        (
            "let id=\\x.x;[show(id(1)),id(\"a\"),show(id(true))]",
            "[\"1\", \"a\", \"true\"]\n",
        ),
    ] {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src} stderr {}", o.stderr);
        assert_eq!(o.stdout, want, "src {src}");
    }
    // Top-level definitions are visible only to later definitions.
    let o = k0(&["eval", "--json", "f(x)=g(x);g(x)=x"]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0201");
    // Functions cannot be redefined at top level, but locals may shadow.
    let o = k0(&["eval", "--json", "map=1"]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0206");
}

#[test]
fn blocks_sequence_effects_and_scope() {
    for (src, want) in [
        ("(print(\"a\");print(\"b\");42)", "a\nb\n42\n"),
        ("let x=2;(print(x);x*3)", "2\n6\n"),
        ("(1;\"x\";true)", "true\n"),
        ("(1;2;)", "2\n"),
        ("print((print(1);2))", "1\n2\n"),
        ("(let x=2;x+1)", "3\n"),
        ("let x=1;(x;let y=2;x+y)", "3\n"),
        ("f(n,a)=n==0?a:(print(n);f(n-1,a+n));f(3,0)", "3\n2\n1\n6\n"),
    ] {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src} stderr {}", o.stderr);
        assert_eq!(o.stdout, want, "src {src}");
    }
    // A let body is exactly one expression; a following top-level item is not
    // in its scope. A block is the way to give the binding several steps.
    let o = k0(&["eval", "--json", "let x=1;x;x"]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0201");
    // Blocks are values and can be used wherever an expression is expected.
    let o = k0(&["eval", "1+(\"a\";2)"]);
    assert_eq!(o.stdout, "3\n");
    let o = k0(&["eval", "--json", "(print(1);\"x\")+1"]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0202");
}

#[test]
fn modules_import_files_and_embedded_std() {
    let t = Tmp::new();
    let lib = t.dir.join("lib");
    fs::create_dir_all(&lib).unwrap();
    fs::write(lib.join("math.k0"), "square(x)=x*x;\n").unwrap();
    fs::write(
        lib.join("more.k0"),
        "use \"math.k0\";\nplusOne(x)=square(x)+1;\n",
    )
    .unwrap();
    let main = t.file(
        "main.k0",
        "use \"lib/more.k0\";\nuse \"lib/math\";\nprint(plusOne(4));\nprint(square(3))",
    );
    let o = k0(&["run", &main]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "17\n9\n");

    let o = k0(&["check", "--json", &main]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    let j = json_out(&o);
    let names: Vec<&str> = j
        .get("defs")
        .and_then(J::arr)
        .unwrap()
        .iter()
        .map(|d| d.get("name").and_then(J::str).unwrap())
        .collect();
    assert!(names.contains(&"square"));
    assert!(names.contains(&"plusOne"));
    assert_eq!(j.get("result").and_then(J::str), Some("()"));

    // The formatter keeps and canonicalizes use items without loading them.
    let f = t.file("fmt.k0", "use   \"lib/math.k0\" ;\n x = 1 ; x");
    let o = k0(&["fmt", &f]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "use\"lib/math.k0\";x=1;x\n");

    // A compiled .k0c embeds all loaded sources and is self-contained.
    let out = t.path("main.k0c");
    let o = k0(&["compile", "-o", &out, &main]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    fs::remove_dir_all(&lib).unwrap();
    let o = k0(&["run", &out]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "17\n9\n");

    // Embedded standard modules: both `std/list` and `std/list.k0` spellings.
    let s = t.file(
        "stduse.k0",
        "use \"std/list.k0\";\nuse \"std/str\";\nprint(take(2,[1,2,3]));\nprint(words(\"a  b c\"));\nprint(any(\\x.x>2,[1,2,3]));\nprint(all(\\x.x>0,[1,2,3]));\nprint(drop(1,[1,2,3]));\nprint(last([4,5]))",
    );
    let o = k0(&["run", &s]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(
        o.stdout,
        "[1, 2]\n[\"a\", \"b\", \"c\"]\ntrue\ntrue\n[2, 3]\n5\n"
    );
    for (src, want) in [
        (
            "use \"std/list\";sortInts([5,1,4,1,3])",
            "[1, 1, 3, 4, 5]\n",
        ),
        (
            "use \"std/list\";sortBy(\\x,y.slen(x)<slen(y),[\"aaa\",\"a\",\"aa\"])",
            "[\"a\", \"aa\", \"aaa\"]\n",
        ),
        ("use \"std/list\";sum([2,3,4])", "9\n"),
        ("use \"std/list\";takeWhile(\\x.x<3,[1,2,3,1])", "[1, 2]\n"),
        ("use \"std/list\";dropWhile(\\x.x<3,[1,2,3,1])", "[3, 1]\n"),
        ("use \"std/str\";trim(\"  hi \\t\\n\")", "\"hi\"\n"),
        ("use \"std/str\";trimStart(\"  hi \")", "\"hi \"\n"),
        ("use \"std/str\";trimEnd(\"  hi \")", "\"  hi\"\n"),
        ("use \"std/str\";lines(\"a\\nb\")", "[\"a\", \"b\"]\n"),
    ] {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src:?} stderr {:?}", o.stderr);
        assert_eq!(o.stdout, want, "src {src:?}");
    }
}

#[test]
fn module_errors_and_multi_file_diagnostics() {
    let t = Tmp::new();
    // Cycle A -> B -> A.
    let a = t.file("a.k0", "use \"b.k0\";\na(x)=x;\n");
    t.file("b.k0", "use \"a.k0\";\nb(x)=x;\n");
    let o = k0(&["check", "--json", &a]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0602");
    let j = json_out(&o);
    assert!(j.get("error").unwrap().get("file").is_some());
    assert!(
        j.get("error")
            .unwrap()
            .get("message")
            .and_then(J::str)
            .unwrap()
            .contains("import cycle")
    );

    let missing = t.file("missing.k0", "use \"nope.k0\";\n1\n");
    let o = k0(&["check", "--json", &missing]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0601");
    let j = json_out(&o);
    let e = j.get("error").unwrap();
    assert_eq!(e.get("file").and_then(J::str), Some(missing.as_str()));
    assert_eq!(e.get("line").and_then(J::num), Some(1.0));

    let unknown = t.file("unknown.k0", "use \"std/nope\";\n1\n");
    let o = k0(&["check", "--json", &unknown]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0604");

    // Duplicate exported names are diagnosed at the second definition's file.
    t.file("one.k0", "x=1;\n");
    t.file("two.k0", "x=2;\n");
    let dup = t.file("dup.k0", "use \"one.k0\";\nuse \"two.k0\";\n1\n");
    let o = k0(&["check", "--json", &dup]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0206");
    let j = json_out(&o);
    let file = j
        .get("error")
        .and_then(|e| e.get("file"))
        .and_then(J::str)
        .unwrap();
    assert!(file.ends_with("two.k0"), "{file}");

    // Type errors in an imported module point at that module's source, not the
    // entry file.
    t.file("broken.k0", "broken(x)=x+true;\n");
    let usebroken = t.file("usebroken.k0", "use \"broken.k0\";\nbroken(1)\n");
    let o = k0(&["run", "--json", &usebroken]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0202");
    let j = json_out(&o);
    let e = j.get("error").unwrap();
    assert!(
        e.get("file")
            .and_then(J::str)
            .unwrap()
            .ends_with("broken.k0")
    );
    assert_eq!(e.get("line").and_then(J::num), Some(1.0));

    // An empty module has a zero-length source file; diagnostics in the next
    // imported file must still point at that file (duplicate base offsets).
    t.file("empty.k0", "");
    t.file("afterempty.k0", "afterbad(x)=x+true;\n");
    let useempty = t.file(
        "useempty.k0",
        "use \"empty.k0\";\nuse \"afterempty.k0\";\nafterbad(1)\n",
    );
    let o = k0(&["run", "--json", &useempty]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0202");
    let j = json_out(&o);
    let e = j.get("error").unwrap();
    assert!(
        e.get("file")
            .and_then(J::str)
            .unwrap()
            .ends_with("afterempty.k0"),
        "{:?}",
        e.get("file")
    );
    assert_eq!(e.get("line").and_then(J::num), Some(1.0));

    // Missing .k0 extension is accepted for filesystem imports but imports
    // are relative to the importing module, not to the process CWD.
    let sub = t.dir.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("util.k0"), "helper(x)=x+10;\n").unwrap();
    fs::write(sub.join("mid.k0"), "use \"util\";\nmid(x)=helper(x)+1;\n").unwrap();
    let rel = t.file("rel.k0", "use \"sub/mid\";\nmid(5)\n");
    let o = k0(&["run", &rel]);
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "16\n");

    // Import nesting is bounded with a diagnostic (no Rust stack overflow).
    let chain = t.dir.join("chain");
    fs::create_dir_all(&chain).unwrap();
    for i in 0..70 {
        let body = if i == 69 {
            "leaf(x)=x;\n".to_string()
        } else {
            format!("use \"c{}.k0\";\n", i + 1)
        };
        fs::write(chain.join(format!("c{i}.k0")), body).unwrap();
    }
    let deep = chain.join("c0.k0");
    let o = k0(&["check", "--json", deep.to_str().unwrap()]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0603");
}

#[test]
fn adts_patterns_and_match_errors() {
    let ok_cases: &[(&str, &str)] = &[
        ("x=Some(3);match x{Some(v)=>v;None=>0}", "3\n"),
        ("match Ok(5){Ok(v)=>v*2;Err(e)=>0}", "10\n"),
        ("map(Some,[1,2,3])", "[Some(1), Some(2), Some(3)]\n"),
        (
            "type Tree(a)=Leaf(a)|Node(Tree(a),Tree(a));sumTree(t)=match t{Leaf(n)=>n;Node(l,r)=>sumTree(l)+sumTree(r)};sumTree(Node(Leaf(1),Node(Leaf(2),Leaf(3))))",
            "6\n",
        ),
        (
            "match Some(Some(3)){Some(Some(x))=>x;Some(None)=>0;None=>0}",
            "3\n",
        ),
        (
            "type Color=Red|Green|Blue;num(c)=match c{Red=>1;Green=>2;Blue=>3};[num(Red),num(Green)]",
            "[1, 2]\n",
        ),
        (
            "type Expr=Num(Int)|Neg(Expr);eval(e)=match e{Num(n)=>n;Neg(x)=>0-eval(x)};eval(Neg(Num(3)))",
            "-3\n",
        ),
        ("f(x)=match Some(1){Some(x)=>x;None=>0};f(9)", "1\n"),
        ("match true{true=>1;false=>0}", "1\n"),
        ("match (){()=>7}", "7\n"),
        ("match \"a\"{\"a\"=>1;_=>0}", "1\n"),
        ("print(Some(1))", "Some(1)\n"),
        ("show(None)", "\"None\"\n"),
        ("Some(1)==Some(1)", "true\n"),
        ("Some(1)==Some(2)", "false\n"),
        ("match Some(2){Some(1)=>1;Some(_)=>2;None=>0}", "2\n"),
        ("match 5{_ when 5<3=>1;_=>2}", "2\n"),
        (
            "match Some(3){Some(x) when x>2=>1;Some(x)=>2;None=>0}",
            "1\n",
        ),
        (
            "match Some(1){Some(x) when x>2=>1;Some(x)=>2;None=>0}",
            "2\n",
        ),
        ("match [1,2]{[]=>0;[x]=>x;[a,b]=>a+b;_=>-1}", "3\n"),
        ("match [1]{[2]=>0;_=>9}", "9\n"),
        ("match [1]{[x,y]=>x;_=>0}", "0\n"),
        (
            "type Color=Red|Green|Blue;match Green{Red|Blue=>1;Green=>2}",
            "2\n",
        ),
    ];
    for (src, want) in ok_cases {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src:?} stderr {:?}", o.stderr);
        assert_eq!(o.stdout, *want, "src {src:?}");
    }

    // Static constructor/type errors and the conservative exhaustiveness check.
    let err_cases: &[(&str, &str)] = &[
        ("match Some(1){None=>0}", "E0213"),
        ("match true{true=>1}", "E0213"),
        ("match 3{1=>1}", "E0213"),
        ("type T=A|A;1", "E0206"),
        ("type T=Some(Int);1", "E0206"),
        ("type T=A(B(a));1", "E0210"),
        ("type T=A(Option);1", "E0211"),
        ("type T=A(Int);type T=B;1", "E0206"),
        ("type T=A;A=1", "E0206"),
        (
            "type Pair=Pair(Int,Int);match Pair(1,2){Pair(x,x)=>x}",
            "E0207",
        ),
        ("match Some(1){Some(x,y)=>x;None=>0}", "E0204"),
        ("match 1{Some(x)=>x;_=>0}", "E0202"),
        ("f(x)=match x{foo(y)=>y;_=>0};f(1)", "E0212"),
        ("match Some(1){Some(x)=>x+true;None=>0}", "E0202"),
        ("match Some(1){Some(x) when x>0=>1;None=>0}", "E0213"),
        ("match Some(1){Some(x) when x=>1;None=>0}", "E0202"),
        ("match 1{[]=>1;_=>2}", "E0202"),
    ];
    for (src, want) in err_cases {
        let o = k0(&["eval", "--json", src]);
        assert_eq!(o.code, 2, "src {src:?} stdout {:?}", o.stdout);
        assert_eq!(err_code(&o), *want, "src {src:?}");
    }
    // Deep recursive ADT values must not overflow the Rust stack in Drop,
    // show, or structural equality (all three use explicit work stacks).
    let deep_nat = "type Nat=Z|S(Nat);let n=fold(\\a,x.S(a),Z,range(0,20000));";
    let o = k0(&["eval", &format!("{deep_nat}0")]);
    assert_eq!(o.code, 0, "deep drop stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "0\n");
    let o = k0(&["eval", &format!("{deep_nat}slen(show(n))")]);
    assert_eq!(o.code, 0, "deep show stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "60001\n");
    let o = k0(&[
        "eval",
        &format!("{deep_nat}let m=fold(\\a,x.S(a),Z,range(0,20000));n==m"),
    ]);
    assert_eq!(o.code, 0, "deep eq stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "true\n");
    let o = k0(&[
        "eval",
        &format!("{deep_nat}let m=fold(\\a,x.S(a),Z,range(0,19999));n==m"),
    ]);
    assert_eq!(o.code, 0, "deep neq stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "false\n");

    // A local let may alias the monomorphic placeholder of a top-level
    // recursive definition; that alias must not be generalized (polymorphic
    // recursion must be rejected, not accepted and then rejected by the VM).
    let o = k0(&["eval", "--json", "f(x)=let g=f;x==0?0:(g(0)?1:2);f(1)"]);
    assert_eq!(o.code, 2, "stdout {:?}", o.stdout);
    assert_eq!(err_code(&o), "E0202");

    // A constructor field list is bounded like function arguments; compiler
    // and validator share MAX_ARGC.
    let fields = (0..1025)
        .map(|i| format!("f{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let big = format!("type Big=C({fields});1");
    let o = k0(&["eval", "--json", &big]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0301");

    // Nested refutable patterns are not statically proven exhaustive; a miss
    // is the runtime E0414.
    let o = k0(&["eval", "--json", "match Some(2){Some(1)=>1;None=>0}"]);
    assert_eq!(o.code, 1);
    assert_eq!(err_code(&o), "E0414");

    // Inferred signatures mention ADTs.
    let t = Tmp::new();
    let f = t.file(
        "adt_types.k0",
        "type Tree(a)=Leaf(a)|Node(Tree(a),Tree(a));\nsumTree(t)=match t{Leaf(n)=>n;Node(l,r)=>sumTree(l)+sumTree(r)};\nmk(x)=Some(x);\n",
    );
    let o = k0(&["types", &f]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(
        o.stdout.contains("sumTree : Tree(Int) -> Int"),
        "{}",
        o.stdout
    );
    assert!(o.stdout.contains("mk : a -> Option(a)"), "{}", o.stdout);

    // ADTs cross module boundaries (imports are flattened before type check).
    let dir = t.dir.join("shapes");
    fs::create_dir_all(&dir).unwrap();
    let shape = dir.join("shape.k0");
    fs::write(
        &shape,
        "type Shape=Circle(Int)|Rect(Int,Int);\narea(s)=match s{Circle(r)=>3*r*r;Rect(w,h)=>w*h};\n",
    )
    .unwrap();
    let main = t.file("main.k0", "use \"shapes/shape\";\nprint(area(Rect(2,3)))\n");
    let o = k0(&["run", &main]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(o.stdout, "6\n");

    // ADTs survive bytecode serialization and execution.
    let out = t.path("adt.k0c");
    let o = k0(&["compile", "-o", &out, &main]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    fs::remove_dir_all(&dir).unwrap();
    let o = k0(&["run", &out]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(o.stdout, "6\n");
    let d = k0(&["dis", &out]);
    assert_eq!(d.code, 0);
    assert!(d.stdout.contains("TestCtor"), "{}", d.stdout);
    assert!(d.stdout.contains("GetField"), "{}", d.stdout);
    assert!(d.stdout.contains("ctors:"), "{}", d.stdout);

    // List patterns and guards must survive bytecode round-trip (v4 opcodes).
    let listpat = t.file(
        "listpat.k0",
        "f(xs)=match xs{[]=>0;[x]=>x;[x,y] when x<y=>x+y;[_,y]=>y;_=>-1};[f([]),f([7]),f([2,3]),f([9,1]),f([1,2,3])]\n",
    );
    let out2 = t.path("listpat.k0c");
    let o = k0(&["compile", "-o", &out2, &listpat]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    let o = k0(&["run", &out2]);
    assert_eq!(o.code, 0, "list pattern bytecode stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "[0, 7, 5, 1, -1]\n");
    let d = k0(&["dis", &out2]);
    assert_eq!(d.code, 0);
    assert!(d.stdout.contains("ListLenEq"), "{}", d.stdout);
    assert!(d.stdout.contains("GetIndex"), "{}", d.stdout);
}

#[test]
fn aot_numeric_subset_prototype() {
    let t = Tmp::new();
    let src = t.file("fib.k0", "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(12)\n");
    let cf = t.path("fib.c");
    let o = k0(&["aot", "-o", &cf, &src]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    let c = fs::read_to_string(&cf).unwrap();
    assert!(c.contains("static int64_t k0_fn_fib"), "{}", c);
    assert!(c.contains("int main(void)"));
    assert!(c.contains("k0_add("));

    for bad in ["print(\"hi\")\n", "[1]\n", "type T=A;1\n"] {
        let f = t.file("unsupported.k0", bad);
        let o = k0(&["aot", &f]);
        assert_eq!(o.code, 2, "source {bad:?}");
        assert!(o.stderr.contains("E0504"), "{}", o.stderr);
    }

    // A user function named `add` must not collide with the generated helper.
    let add_src = t.file("add.k0", "add(a,b)=a+b;add(1,2)\n");
    let add_c = t.path("add.c");
    let o = k0(&["aot", "-o", &add_c, &add_src]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    let add_text = fs::read_to_string(&add_c).unwrap();
    assert!(
        add_text.contains("static int64_t k0_fn_add"),
        "{}",
        add_text
    );

    // Tail-position && / || must lower self tail calls, not rely on C TCO.
    let or_src = t.file("or_tail.k0", "f(n)=n==0||f(n-1);f(1000000)?1:0\n");
    let or_c = t.path("or_tail.c");
    let o = k0(&["aot", "-o", &or_c, &or_src]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    let or_text = fs::read_to_string(&or_c).unwrap();
    assert!(or_text.contains("goto k0_loop"), "{}", or_text);

    // Compile/run the generated C when a host C compiler is available. This
    // exercises the generated code on macOS/Linux CI; Windows may skip.
    if Command::new("cc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        let exe = t.path("fib_exe");
        let cc = Command::new("cc")
            .args(["-O2", "-o", exe.as_str(), cf.as_str()])
            .output()
            .unwrap();
        assert!(
            cc.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&cc.stderr)
        );
        let out = Command::new(&exe).output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "144\n");
        for (name, cfile, want) in [("add_exe", &add_c, "3\n"), ("or_exe", &or_c, "1\n")] {
            let exe2 = t.path(name);
            let cc = Command::new("cc")
                .args(["-O0", "-o", exe2.as_str(), cfile.as_str()])
                .output()
                .unwrap();
            assert!(
                cc.status.success(),
                "cc failed: {}",
                String::from_utf8_lossy(&cc.stderr)
            );
            let out = Command::new(&exe2).output().unwrap();
            assert_eq!(out.status.code(), Some(0), "{name}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{name}");
        }
    }
}

#[test]
fn fallible_builtins_and_system_helpers() {
    let cases: &[(&str, &str)] = &[
        ("match tryToInt(\"42\"){Ok(n)=>n+1;Err(e)=>0}", "43\n"),
        (
            "match tryToInt(\"x\"){Ok(n)=>false;Err(e)=>slen(e)>0}",
            "true\n",
        ),
        ("match get([10,20],1){Some(x)=>x;None=>0}", "20\n"),
        ("match get([10,20],5){Some(x)=>x;None=>-1}", "-1\n"),
        ("match get([10,20],-1){Some(x)=>x;None=>-2}", "-2\n"),
        (
            "match tryReadFile(\"/no/such/k0-file-xyz\"){Ok(s)=>false;Err(e)=>slen(e)>0}",
            "true\n",
        ),
        (
            "match tryWriteFile(\"/no/such/dir/k0-file-xyz\",\"x\"){Ok(u)=>false;Err(e)=>slen(e)>0}",
            "true\n",
        ),
    ];
    for (src, want) in cases {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src:?} stderr {:?}", o.stderr);
        assert_eq!(o.stdout, *want, "src {src:?}");
    }

    let t = Tmp::new();
    let path = t.path("fallible.txt");
    let prog = "let p=nth(argv(),0);match tryWriteFile(p,\"héllo\"){Ok(u)=>match tryReadFile(p){Ok(s)=>s;Err(e)=>e};Err(e)=>e}";
    let o = k0(&["eval", prog, "--", &path]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "\"héllo\"\n");
    assert_eq!(fs::read_to_string(&path).unwrap(), "héllo");

    let o = k0(&["eval", "eprint(\"oops\");print(\"out\")"]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "out\n");
    assert_eq!(o.stderr, "oops\n");

    let out = Command::new(BIN)
        .env("K0_TEST_ENV", "hello")
        .args([
            "eval",
            "match getEnv(\"K0_TEST_ENV\"){Some(v)=>v;None=>\"none\"}",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "\"hello\"\n");
    let out = Command::new(BIN)
        .env_remove("K0_TEST_ENV_MISSING")
        .args([
            "eval",
            "match getEnv(\"K0_TEST_ENV_MISSING\"){Some(v)=>v;None=>\"none\"}",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "\"none\"\n");
}

#[test]
fn module_namespaces_and_qualified_names() {
    let t = Tmp::new();
    let lib = t.file(
        "lib.k0",
        "foo(x)=x+1;\ntype Color=Red|Green;\npick(c)=match c{Red=>1;Green=>2};\n",
    );
    let _ = lib;
    let main = t.file(
        "main.k0",
        "use \"lib.k0\" as L;\nprint(L.foo(4));\nprint(L.pick(L.Green));\nsame(c)=match c{L.Red=>true;L.Green=>false};\nprint(show(same(L.Red)));\n",
    );
    let o = k0(&["run", &main]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "5\n2\ntrue\n");
    // fmt must print qualified names as `.` and remain runnable.
    let f = k0(&["fmt", &main]);
    assert_eq!(f.code, 0, "stderr {:?}", f.stderr);
    assert!(f.stdout.contains("L.foo("), "{}", f.stdout);
    let formatted = t.file("main_fmt.k0", &f.stdout);
    let o = k0(&["run", &formatted]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "5\n2\ntrue\n");
    let f2 = k0(&["fmt", &formatted]);
    assert_eq!(
        f2.stdout, f.stdout,
        "fmt is not idempotent for qualified names"
    );

    // Alias imports hide unqualified names.
    let unq = t.file("unq.k0", "use \"lib.k0\" as L;\nfoo(1)\n");
    let o = k0(&["check", "--json", &unq]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0201");

    // Flat import + alias import of the same module can coexist.
    let both = t.file(
        "both.k0",
        "use \"lib.k0\";\nuse \"lib.k0\" as L;\nprint(foo(1)+L.foo(2))\n",
    );
    let o = k0(&["run", &both]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "5\n");

    // A flat dependency inside a namespaced module is prefixed too.
    t.file("b.k0", "bfun(x)=x*2;\n");
    t.file("a.k0", "use \"b.k0\";\nafun(x)=bfun(x)+1;\n");
    let top = t.file(
        "top.k0",
        "use \"a.k0\" as A;\nprint(A.afun(3));\nprint(A.bfun(4))\n",
    );
    let o = k0(&["run", &top]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "7\n8\n");

    // Nested aliases compose (`A.B.bfun`).
    t.file("a2.k0", "use \"b.k0\" as B;\na2(x)=B.bfun(x)+10\n");
    let top2 = t.file(
        "top2.k0",
        "use \"a2.k0\" as A;\nprint(A.a2(1));\nprint(A.B.bfun(3))\n",
    );
    let o = k0(&["run", &top2]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "12\n6\n");

    // Qualified type names and constructors in declarations and patterns.
    let types = t.file(
        "types.k0",
        "use \"lib.k0\" as L;\ntype Box=Box(L.Color);\nboxed(c)=Box(c);\nunwrap(b)=match b{Box(L.Red)=>\"r\";Box(L.Green)=>\"g\"};\nunwrap(boxed(L.Green))\n",
    );
    let o = k0(&["run", &types]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "\"g\"\n");

    // Alias collisions for different modules are rejected with a span.
    t.file("other.k0", "foo(x)=x;\n");
    let conflict = t.file(
        "conflict.k0",
        "use \"lib.k0\" as L;\nuse \"other.k0\" as L;\nL.foo(1)\n",
    );
    let o = k0(&["check", "--json", &conflict]);
    assert_eq!(o.code, 2);
    assert_eq!(err_code(&o), "E0206");
    assert!(o.stdout.contains("namespace alias"), "{}", o.stdout);

    // Embedded std modules can be namespaced too.
    let stdns = t.file(
        "stdns.k0",
        "use \"std/map\" as M;\nM.mapSize(M.mapPut(M.emptyMap,\"a\",1))\n",
    );
    let o = k0(&["run", &stdns]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "1\n");
}

#[test]
fn stdlib_map_path_string_builtins_and_json() {
    let ok_cases: &[(&str, &str)] = &[
        (
            r#"use "std/map";let m=mapFromList([Entry("a",1),Entry("b",2),Entry("a",3)]);mapGet(m,"a")"#,
            "Some(3)\n",
        ),
        (
            r#"use "std/map";let m=mapFromList([Entry("a",1),Entry("b",2),Entry("a",3)]);mapSize(m)"#,
            "2\n",
        ),
        (
            r#"use "std/map";let m=mapFromList([Entry("a",1),Entry("b",2),Entry("a",3)]);mapKeys(m)"#,
            "[\"b\", \"a\"]\n",
        ),
        (
            r#"use "std/map";let m=mapFromList([Entry("a",1),Entry("b",2),Entry("a",3)]);mapValues(m)"#,
            "[2, 3]\n",
        ),
        (
            r#"use "std/map";let m=mapFromList([Entry("a",1),Entry("b",2),Entry("a",3)]);mapRemove(m,"b")"#,
            "Map([Entry(\"a\", 3)])\n",
        ),
        (
            r#"use "std/option";optionOr(optionMap(\x.x+1,Some(1)),0)"#,
            "2\n",
        ),
        (
            r#"use "std/result";resultAndThen(\x.Ok(x+1),Ok(4))"#,
            "Ok(5)\n",
        ),
        (r#"use "std/path";basename("/a/b.txt")"#, "\"b.txt\"\n"),
        (r#"use "std/path";dirname("/a/b.txt")"#, "\"/a\"\n"),
        (r#"use "std/path";extname("/a/b.txt")"#, "\".txt\"\n"),
        (r#"use "std/path";pathJoin("a/","/b")"#, "\"a/b\"\n"),
        (r#"replace("banana","na","X")"#, "\"baXX\"\n"),
        (r#"upper("héllo")"#, "\"HÉLLO\"\n"),
        (r#"lower("HÉLLO")"#, "\"héllo\"\n"),
        (r#"repeat("ab",3)"#, "\"ababab\"\n"),
        (r#"chr(65)"#, "\"A\"\n"),
        (r#"ord("é")"#, "233\n"),
        (
            r#"[startsWith("hello","he"),endsWith("hello","lo"),contains("hello","ell")]"#,
            "[true, true, true]\n",
        ),
        (
            r#"match jsonParse("42"){Ok(JNum(n))=>n;Ok(_)=>0;Err(e)=>0}"#,
            "42\n",
        ),
        (
            r#"match jsonParse("[1,]"){Ok(v)=>false;Err(e)=>true}"#,
            "true\n",
        ),
        (
            r#"match jsonParse("1.5"){Ok(v)=>false;Err(e)=>true}"#,
            "true\n",
        ),
        (
            r#"match jsonParse("01"){Ok(v)=>false;Err(e)=>true}"#,
            "true\n",
        ),
        (
            r#"use "std/json";match jsonParse("{\"a\":[10,20]}"){Ok(v)=>match jsonField(v,"a"){Some(JArr(xs))=>match jsonIndex(JArr(xs),1){Some(JNum(n))=>n;_=>0};_=>0};Err(e)=>0}"#,
            "20\n",
        ),
        (r#"match tryToInt("42"){Ok(n)=>n;Err(e)=>0}"#, "42\n"),
    ];
    for (src, want) in ok_cases {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src:?} stderr {:?}", o.stderr);
        assert_eq!(o.stdout, *want, "src {src:?}");
    }

    let json_print = r##"match jsonParse("{\"a\":[1,true,null],\"b\":\"hi\\n\"}"){Ok(v)=>print(jsonStringify(v));Err(e)=>print("ERR: "++e)}"##;
    let o = k0(&["eval", json_print]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "{\"a\":[1,true,null],\"b\":\"hi\\n\"}\n");

    let json_print = r##"match jsonParse("{\"x\":\"\\u0041\\u00e9\\ud83d\\ude00\"}"){Ok(v)=>print(jsonStringify(v));Err(e)=>print("ERR: "++e)}"##;
    let o = k0(&["eval", json_print]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "{\"x\":\"Aé😀\"}\n");

    let deep = format!(
        "match jsonParse(\"{}1{}\"){{Ok(v)=>false;Err(e)=>true}}",
        "[".repeat(300),
        "]".repeat(300)
    );
    let o = k0(&["eval", &deep]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "true\n");

    for src in [
        r#"chr(-1)"#,
        r#"chr(55296)"#,
        r#"ord("ab")"#,
        r#"replace("a","","x")"#,
    ] {
        let o = k0(&["eval", "--json", src]);
        assert_eq!(o.code, 1, "src {src:?}");
        assert_eq!(err_code(&o), "E0410", "src {src:?}");
    }
}

#[test]
fn stdlib_directory_helpers_roundtrip() {
    let t = Tmp::new();
    let dir = t.path("newdir");
    let prog = r#"use "std/path";
let d=nth(argv(),0);
match tryMakeDir(d){Ok(u)=>match tryWriteFile(pathJoin(d,"a.txt"),"hi"){Ok(u)=>match tryReadDir(d){Ok(xs)=>match tryRemoveFile(pathJoin(d,"a.txt")){Ok(u)=>match tryRemoveDir(d){Ok(u)=>print(show(xs));Err(e)=>print(e)};Err(e)=>print(e)};Err(e)=>print(e)};Err(e)=>print(e)};Err(e)=>print(e)}"#;
    let o = k0(&["eval", prog, "--", &dir]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "[\"a.txt\"]\n");
    assert!(
        !Path::new(&dir).exists(),
        "temporary directory was not removed"
    );

    let o = k0(&["eval", r#"exists("/no/such/k0-file-xyz")"#]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout, "false\n");
    let o = k0(&[
        "eval",
        r#"match tryCurrentDir(){Ok(p)=>slen(p)>0;Err(e)=>false}"#,
    ]);
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert_eq!(o.stdout, "true\n");
}

#[test]
fn test_runner_discovers_files_and_reports_results() {
    let t = Tmp::new();
    let suite = t.dir.join("suite");
    fs::create_dir_all(&suite).unwrap();
    let good = suite.join("a_test.k0");
    fs::write(
        &good,
        "use \"std/test\";\nuse \"std/list\";\nassertEq(sortInts([3,1,2]),[1,2,3],\"sort\");\nassertEq(sum([2,3,4]),9,\"sum\");\n",
    )
    .unwrap();
    let fails = suite.join("b_test.k0");
    fs::write(&fails, "use \"std/test\";\nassertEq(2+2,5,\"math\");\n").unwrap();
    let broken = suite.join("c_bad.k0");
    fs::write(&broken, "1+true\n").unwrap();
    fs::write(suite.join("notes.txt"), "ignored\n").unwrap();

    let suite_str = suite.to_string_lossy().to_string();
    let o = k0(&["test", &suite_str]);
    assert_eq!(o.code, 1, "stdout {:?} stderr {:?}", o.stdout, o.stderr);
    assert!(
        o.stdout.contains(&format!("ok   {}", good.display())),
        "{}",
        o.stdout
    );
    assert!(
        o.stdout.contains(&format!("FAIL {}", fails.display())),
        "{}",
        o.stdout
    );
    assert!(
        o.stdout.contains(&format!("FAIL {}", broken.display())),
        "{}",
        o.stdout
    );
    assert!(o.stdout.ends_with("1 passed, 2 failed\n"), "{}", o.stdout);
    assert!(o.stderr.contains("assertion failed: math"), "{}", o.stderr);
    assert!(o.stderr.contains("E0202"), "{}", o.stderr);
    assert!(o.stderr.contains("b_test.k0:2:1"), "{}", o.stderr);

    let good_str = good.to_string_lossy().to_string();
    let o = k0(&["test", &good_str]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(o.stdout.contains("ok   "), "{}", o.stdout);
    assert!(o.stdout.ends_with("1 passed, 0 failed\n"), "{}", o.stdout);
    assert_eq!(o.stderr, "");

    let o = k0(&["test", "/no/such/k0-suite"]);
    assert_eq!(o.code, 2);
    assert!(!o.stderr.is_empty());

    // JSON mode captures program output and includes structured errors.
    let o = k0(&["test", "--json", &good_str]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(true));
    assert_eq!(j.get("passed").and_then(J::num), Some(1.0));
    assert_eq!(j.get("failed").and_then(J::num), Some(0.0));
    let first = j.get("tests").and_then(J::arr).unwrap()[0].clone();
    assert_eq!(first.get("ok").and_then(J::bool), Some(true));
    assert_eq!(first.get("stdout").and_then(J::str), Some(""));
    assert_eq!(o.stderr, "");

    // Filtering by path substring; only a_test matches.
    let o = k0(&["test", "--filter", "a_test", &suite_str]);
    assert_eq!(o.code, 0, "stdout {} stderr {}", o.stdout, o.stderr);
    assert!(o.stdout.contains("a_test.k0"));
    assert!(!o.stdout.contains("b_test.k0"));
    assert!(o.stdout.ends_with("1 passed, 0 failed\n"));

    // Deterministic per-file step budget.
    let loop_file = t.file("loop.k0", "loop(x)=loop(x);loop(1)\n");
    let o = k0(&["test", "--json", "--max-steps", "1000", loop_file.as_str()]);
    assert_eq!(o.code, 1);
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(false));
    let e = j.get("tests").and_then(J::arr).unwrap()[0]
        .get("error")
        .unwrap()
        .clone();
    assert_eq!(e.get("code").and_then(J::str), Some("E0403"));

    // Zero files / no filter match still produce a single JSON object.
    let o = k0(&["test", "--json", "--filter", "nomatch-xyz", &suite_str]);
    assert_eq!(o.code, 2);
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(false));
    assert_eq!(j.get("tests").and_then(J::arr).unwrap().len(), 0);
    let o = k0(&["test"]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("expected at least one"));
}

#[test]
fn builtin_values_and_higher_order_functions() {
    let cases: &[(&str, &str)] = &[
        ("len([1,2])", "2\n"),
        ("slen(\"hé😀\")", "3\n"),
        ("chars(\"a😀\")", "[\"a\", \"😀\"]\n"),
        ("nth([10,20],1)", "20\n"),
        ("push([1],2)", "[1, 2]\n"),
        ("concat([1],[2,3])", "[1, 2, 3]\n"),
        ("range(2,5)", "[2, 3, 4]\n"),
        ("range(5,2)", "[]\n"),
        ("reverse([1,2,3])", "[3, 2, 1]\n"),
        ("slice([1,2,3,4],1,3)", "[2, 3]\n"),
        ("slice([1],1,1)", "[]\n"),
        ("map(\\x.x*x,[1,2,3])", "[1, 4, 9]\n"),
        ("filter(\\x.x>1,[1,2,3])", "[2, 3]\n"),
        ("fold(\\a,x.a+x,0,[1,2,3])", "6\n"),
        ("split(\"a,b,,c\",\",\")", "[\"a\", \"b\", \"\", \"c\"]\n"),
        ("join([\"a\",\"b\"],\"-\")", "\"a-b\"\n"),
        ("toInt(\"-42\")", "-42\n"),
        ("toInt(\"+7\")", "7\n"),
        ("show(\"x\\n\")", "\"\\\"x\\\\n\\\"\"\n"),
        ("show(())", "\"()\"\n"),
        ("print(show(\"x\\n\"))", "\"x\\n\"\n"),
        ("print(())", "()\n"),
        ("map(show,[1,2])", "[\"1\", \"2\"]\n"),
        ("let f=show;map(f,[true,false])", "[\"true\", \"false\"]\n"),
        ("print(\"raw\\nline\")", "raw\nline\n"),
        ("print(42)", "42\n"),
        ("print([1,2])", "[1, 2]\n"),
        ("argv()", "[]\n"),
        ("fold(\\a,x.a++x,\"\",[\"a\",\"b\",\"c\"])", "\"abc\"\n"),
        ("fold(\\a,x.push(a,x*x),[],range(1,4))", "[1, 4, 9]\n"),
    ];
    for (src, want) in cases {
        let o = k0(&["eval", src]);
        assert_eq!(o.code, 0, "src {src:?} stderr {:?}", o.stderr);
        assert_eq!(o.stdout, *want, "src {src:?}");
    }
}

#[test]
fn argv_stdin_and_file_io() {
    let t = Tmp::new();
    let argsf = t.file("args.k0", "print(join(argv(),\"|\"))");
    let o = k0(&["run", &argsf, "--", "a", "b c", ""]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(o.stdout, "a|b c|\n");
    let o = k0(&["run", &argsf]);
    assert_eq!(o.stdout, "\n");
    let o = k0(&["eval", "--", "1"]); // no source before --
    assert_eq!(o.code, 2);

    let readf = t.file(
        "read.k0",
        "let s=readAll();(print(slen(s));print(s);print(slen(readAll())))",
    );
    let o = k0_stdin(&["run", &readf], "hé\n".as_bytes());
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(o.stdout, "3\nhé\n\n3\n");
    let o = k0_stdin(&["eval", "readAll()"], b"abc");
    assert_eq!(o.code, 0, "stderr: {}", o.stderr);
    assert_eq!(o.stdout, "\"abc\"\n");

    let rw = t.file(
        "rw.k0",
        "let p=nth(argv(),0);(writeFile(p,\"héllo\\n\");print(readFile(p)))",
    );
    let target = t.path("out.txt");
    let o = k0(&["run", &rw, "--", &target]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(o.stdout, "héllo\n\n");
    assert_eq!(fs::read_to_string(&target).unwrap(), "héllo\n");

    // writeFile creates/truncates, and returns Unit.
    let w = t.file(
        "w.k0",
        "let p=nth(argv(),0);(print(writeFile(p,\"one\"));print(readFile(p)))",
    );
    let o = k0(&["run", &w, "--", &target]);
    assert_eq!(o.stdout, "()\none\n");
    assert_eq!(fs::read_to_string(&target).unwrap(), "one");
}

#[test]
fn empty_and_comment_only_programs() {
    let t = Tmp::new();
    let f = t.file("empty.k0", "");
    let o = k0(&["run", &f]);
    assert_eq!((o.code, o.stdout.as_str(), o.stderr.as_str()), (0, "", ""));
    let c = t.file("comment.k0", "# just a comment\n");
    let o = k0(&["run", &c]);
    assert_eq!((o.code, o.stdout.as_str()), (0, ""));
    let o = k0(&["check", "--json", &c]);
    let j = json_out(&o);
    assert_eq!(j.get("ok").and_then(J::bool), Some(true));
    assert_eq!(j.get("result").and_then(J::str), Some("()"));
    let o = k0(&["types", &c]);
    assert_eq!(o.stdout, "result : ()\n");
    let o = k0(&["eval", "  # c\n"]);
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout, "");
}

#[test]
fn spec_is_complete_and_json_is_machine_readable() {
    let o = k0(&["spec", "--json"]);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    let j = json_out(&o);
    assert_eq!(j.get("version").and_then(J::str), Some("0.3.1"));
    let grammar = j.get("grammar").and_then(J::str).unwrap();
    assert!(grammar.contains("program  ="));
    assert!(grammar.contains("lambda   ="));
    let builtins = j.get("builtins").and_then(J::arr).unwrap();
    let names: Vec<&str> = builtins
        .iter()
        .map(|b| b.get("name").and_then(J::str).unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "print",
            "show",
            "len",
            "slen",
            "chars",
            "nth",
            "push",
            "concat",
            "range",
            "reverse",
            "slice",
            "map",
            "filter",
            "fold",
            "split",
            "join",
            "toInt",
            "readAll",
            "argv",
            "readFile",
            "writeFile",
            "error",
            "tryToInt",
            "tryReadFile",
            "tryWriteFile",
            "get",
            "eprint",
            "getEnv",
            "replace",
            "startsWith",
            "endsWith",
            "contains",
            "upper",
            "lower",
            "repeat",
            "chr",
            "ord",
            "tryReadDir",
            "tryMakeDir",
            "tryRemoveFile",
            "tryRemoveDir",
            "tryCurrentDir",
            "exists",
            "jsonParse",
            "jsonStringify"
        ]
    );
    for b in builtins {
        assert!(!b.get("type").and_then(J::str).unwrap().is_empty());
        assert!(!b.get("doc").and_then(J::str).unwrap().is_empty());
    }
    let limits = j.get("limits").unwrap();
    assert_eq!(
        limits.get("max_list_len").and_then(J::num),
        Some(1_000_000.0)
    );
    assert_eq!(
        limits.get("default_max_steps").and_then(J::num),
        Some(100_000_000.0)
    );
    assert_eq!(
        limits.get("default_max_depth").and_then(J::num),
        Some(10_000.0)
    );
    assert_eq!(limits.get("max_ast_depth").and_then(J::num), Some(256.0));
    assert_eq!(limits.get("max_parse_depth").and_then(J::num), Some(256.0));
    assert_eq!(limits.get("max_type_depth").and_then(J::num), Some(1024.0));
    assert_eq!(
        limits.get("host_callback_depth").and_then(J::num),
        Some(128.0)
    );
    assert_eq!(limits.get("max_args").and_then(J::num), Some(1024.0));
    let errors = j.get("errors").and_then(J::arr).unwrap();
    assert!(errors.len() >= 30);

    let text = k0(&["spec"]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("GRAMMAR"));
    assert!(text.stdout.contains("LIMITS"));
    assert!(text.stdout.contains("  map : ((a -> b), [a]) -> [b]"));
    assert!(text.stdout.contains("max list length 1000000"));
    assert!(text.stdout.contains("max AST depth 256"));
    assert!(text.stdout.contains("max inferred type depth 1024"));
}

#[test]
fn explain_and_error_registry_cover_each_other() {
    let o = k0(&["explain", "E0401"]);
    assert_eq!(o.code, 0);
    assert!(o.stdout.contains("E0401  division by zero"), "{}", o.stdout);
    let o = k0(&["explain", "e0401"]);
    assert_eq!(o.code, 0);
    let o = k0(&["explain"]);
    assert_eq!(o.code, 0);
    let listed: Vec<&str> = o
        .stdout
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|c| c.starts_with('E'))
        .collect();
    assert!(listed.contains(&"E0202"));
    assert_eq!(listed.len(), 42);
    let o = k0(&["explain", "E9999"]);
    assert_eq!(o.code, 2);

    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut used = std::collections::BTreeSet::new();
    for entry in fs::read_dir(manifest.join("src")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        if p.file_name().and_then(|s| s.to_str()) == Some("spec.rs") {
            continue; // the registry itself
        }
        let text = fs::read_to_string(&p).unwrap();
        let b = text.as_bytes();
        let mut i = 0;
        while i + 4 < b.len() {
            if b[i] == b'E'
                && b[i + 1].is_ascii_digit()
                && b[i + 2].is_ascii_digit()
                && b[i + 3].is_ascii_digit()
                && b[i + 4].is_ascii_digit()
                && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
            {
                used.insert(String::from_utf8_lossy(&b[i..i + 5]).to_string());
                i += 5;
            } else {
                i += 1;
            }
        }
    }
    for code in &used {
        assert!(
            listed.contains(&code.as_str()),
            "error code {code} used but not in `k0 explain`"
        );
    }
    for code in &listed {
        assert!(
            used.contains(*code),
            "error code {code} documented but never emitted"
        );
    }
}
