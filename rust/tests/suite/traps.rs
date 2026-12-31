//! M6b: named runtime traps report the source file and line (ADR-743).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-traps-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Run a program through `cairn-rs run` and answer its exit code, stdout and
/// stderr. `file_name` becomes the source file's basename, which is what a
/// trap message names.
fn run_program(name: &str, file_name: &str, source: &str, optimize: bool) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join(file_name);
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary());
    command.arg("run").arg(&path);
    if !optimize {
        command.arg("--no-optimize");
    }
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn assert_trap(name: &str, file_name: &str, source: &str, expected_stderr: &str) {
    for optimize in [true, false] {
        let (code, _stdout, stderr) = run_program(&format!("{name}-{optimize}"), file_name, source, optimize);
        assert_eq!(code, Some(3), "{name} (optimize={optimize}) must exit 3, stderr={stderr:?}");
        assert_eq!(stderr, expected_stderr, "{name} (optimize={optimize}) stderr");
    }
}

#[test]
fn a_bounds_trap_names_the_source_line() {
    let source = "fn main() -> i64 {\n\
        var a: [3]i64 = [10, 20, 30];\n\
        var i: i64 = 5;\n\
        print(a[i]);\n\
        return 0;\n\
    }\n";
    assert_trap(
        "bounds",
        "bounds.crn",
        source,
        "cairn: runtime error at bounds.crn:4: index out of range\n",
    );
}

#[test]
fn a_slice_trap_names_the_source_line() {
    let source = "fn main() -> i64 {\n\
        let s: []u8 = b\"ab\";\n\
        var i: i64 = 5;\n\
        print(s[i] as i64);\n\
        return 0;\n\
    }\n";
    assert_trap(
        "slice",
        "slice.crn",
        source,
        "cairn: runtime error at slice.crn:4: slice index out of range\n",
    );
}

#[test]
fn a_divide_trap_names_the_source_line() {
    let source = "fn main() -> i64 {\n\
        var z: i64 = 0;\n\
        let q: i64 = 100 / z;\n\
        print(q);\n\
        return 0;\n\
    }\n";
    assert_trap(
        "divide",
        "divide.crn",
        source,
        "cairn: runtime error at divide.crn:3: divide by zero\n",
    );
}

#[test]
fn an_arena_trap_names_the_source_line() {
    let source = "fn main() -> i64 {\n\
        let big: []u8 = arena_alloc(20000000);\n\
        print(slice_len(big));\n\
        return 0;\n\
    }\n";
    assert_trap(
        "arena",
        "arena.crn",
        source,
        "cairn: runtime error at arena.crn:2: arena exhausted\n",
    );
}

#[test]
fn a_trap_inside_a_helper_function_reports_the_statement_line() {
    let source = "fn pick(a: [4]i64, i: i64) -> i64 {\n\
        let v: i64 = a[i];\n\
        return v;\n\
    }\n\
    fn main() -> i64 {\n\
        var a: [4]i64 = [1, 2, 3, 4];\n\
        var i: i64 = 9;\n\
        print(pick(a, i));\n\
        return 0;\n\
    }\n";
    assert_trap(
        "helper",
        "helper.crn",
        source,
        "cairn: runtime error at helper.crn:2: index out of range\n",
    );
}

#[test]
fn a_trap_flushes_buffered_stdout_before_exiting() {
    let source = "fn main() -> i64 {\n\
        print(111);\n\
        var a: [2]i64 = [1, 2];\n\
        var i: i64 = 3;\n\
        print(a[i]);\n\
        return 0;\n\
    }\n";
    let (code, stdout, stderr) = run_program("flush", "flush.crn", source, true);
    assert_eq!(code, Some(3));
    assert_eq!(stdout, "111\n", "stdout buffered before the trap must be flushed");
    assert_eq!(stderr, "cairn: runtime error at flush.crn:5: index out of range\n");
}

#[test]
fn the_windows_syscall_trap_names_the_source_line() {
    // On the Windows target the syscall builtin traps (the numbers are the
    // Linux ABI); the message names the call's line (ADR-743).
    let source = "fn main() -> i64 {\n\
        let r: i64 = syscall(1, 1, 0, 0);\n\
        print(r);\n\
        return 0;\n\
    }\n";
    let (code, _stdout, stderr) = run_program("win-syscall", "win.crn", source, true);
    assert_eq!(code, Some(3));
    assert_eq!(
        stderr,
        "cairn: runtime error at win.crn:2: syscall is not available on the windows target\n"
    );
}

fn wsl_ready() -> bool {
    std::process::Command::new("wsl").arg("sh").arg("-c").arg("true")
        .output().map(|output| output.status.success()).unwrap_or(false)
}

fn wsl_path(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    let bytes = text.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), &text[2..])
    } else {
        text
    }
}

#[test]
fn a_linux_trap_names_the_source_line_under_wsl() {
    if !wsl_ready() {
        eprintln!("no WSL on this host: the Linux trap message check is skipped");
        return;
    }
    let source = "fn main() -> i64 {\n\
        var a: [3]i64 = [10, 20, 30];\n\
        var i: i64 = 5;\n\
        print(a[i]);\n\
        return 0;\n\
    }\n";
    let folder = scratch("linux");
    let file = folder.join("linux.crn");
    std::fs::write(&file, source).unwrap();
    let out = folder.join("linux.elf");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&file).arg("--target").arg("linux").arg("-o").arg(&out)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success(), "linux build failed");
    // The program's stderr is captured in a file so the message can be
    // compared alongside the exit code.
    let probe = folder.join("probe.sh");
    std::fs::write(&probe, format!(
        "cp {} /tmp/cairn-trap\nchmod +x /tmp/cairn-trap\n/tmp/cairn-trap 2>/tmp/cairn-trap.err\necho \"rc=$?\"\ncat /tmp/cairn-trap.err\n",
        wsl_path(&out)
    )).unwrap();
    let run = std::process::Command::new("wsl").arg("sh").arg(&wsl_path(&probe)).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "rc=3\ncairn: runtime error at linux.crn:4: index out of range\n",
        "Linux trap message and exit code"
    );
    let _ = std::fs::remove_dir_all(&folder);
}
