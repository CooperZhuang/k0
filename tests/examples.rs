use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_k0");
const MANIFEST: &str = env!("CARGO_MANIFEST_DIR");

struct Out {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
}

fn run(args: &[&str], stdin: &[u8]) -> Out {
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
        .write_all(stdin)
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait k0");
    Out {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

#[test]
fn every_example_runs_from_source_and_bytecode_and_is_canonical() {
    let dir = Path::new(MANIFEST).join("examples");
    let tmp = std::env::temp_dir().join(format!("k0-examples-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.ok()?.path();
            if p.extension().and_then(|s| s.to_str()) == Some("k0") {
                Some(p.file_stem().unwrap().to_string_lossy().to_string())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    assert!(names.len() >= 7, "examples missing: {names:?}");

    for name in &names {
        let src_path = dir.join(format!("{name}.k0"));
        let src = fs::read_to_string(&src_path).unwrap();
        let expected = fs::read(dir.join(format!("{name}.out")))
            .unwrap_or_else(|_| panic!("missing examples/{name}.out"));
        let stdin = fs::read(dir.join(format!("{name}.in"))).unwrap_or_default();
        let src_str = src_path.to_string_lossy().to_string();

        // Source execution.
        let o = run(&["run", &src_str], &stdin);
        assert_eq!(o.code, 0, "example {name} failed:\n{}", o.stderr);
        assert_eq!(o.stdout, expected, "example {name} wrote the wrong output");
        assert_eq!(o.stderr, "", "example {name} printed a diagnostic");

        // Static checks succeed.
        let o = run(&["check", &src_str], &[]);
        assert_eq!(o.code, 0, "check failed for {name}:\n{}", o.stderr);
        let o = run(&["types", &src_str], &[]);
        assert_eq!(o.code, 0, "types failed for {name}:\n{}", o.stderr);
        let types = String::from_utf8_lossy(&o.stdout);
        assert!(types.contains(" : "), "no type signatures for {name}");
        assert!(types.starts_with("result : ") || types.contains('\n'));

        // The file is already in canonical form and fmt is idempotent.
        let o = run(&["fmt", &src_str], &[]);
        assert_eq!(o.code, 0, "fmt failed for {name}:\n{}", o.stderr);
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            src,
            "examples/{name}.k0 is not canonical; run `k0 fmt -w`"
        );

        // Compile once, then execute the bytecode without recompiling.
        let bc: PathBuf = tmp.join(format!("{name}.k0c"));
        let bc_str = bc.to_string_lossy().to_string();
        let o = run(&["compile", "-o", &bc_str, &src_str], &[]);
        assert_eq!(o.code, 0, "compile failed for {name}:\n{}", o.stderr);
        let o = run(&["run", &bc_str], &stdin);
        assert_eq!(o.code, 0, "bytecode run failed for {name}:\n{}", o.stderr);
        assert_eq!(o.stdout, expected, "bytecode output differs for {name}");
        assert_eq!(o.stderr, "");
    }
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn example_directory_is_stripped_of_unused_outputs() {
    let dir = Path::new(MANIFEST).join("examples");
    for entry in fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
        assert!(
            matches!(ext, "k0" | "out" | "in"),
            "unexpected file in examples/: {}",
            p.display()
        );
    }
}
