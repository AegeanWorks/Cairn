//! M6b: opt-in trap backtraces with `--debug-info` (ADR-747).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-backtrace-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_with(name: &str, file_name: &str, source: &str, flags: &[&str]) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join(file_name);
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary());
    command.arg("run");
    for flag in flags {
        command.arg(flag);
    }
    command.arg(&path);
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

const NESTED: &str = "fn level3(x: i64) -> i64 {\n    var a: [3]i64 = [1, 2, 3];\n    return a[x];\n}\nfn level2(x: i64) -> i64 {\n    return level3(x);\n}\nfn level1(x: i64) -> i64 {\n    return level2(x);\n}\nfn main() -> i64 {\n    print(level1(5));\n    return 0;\n}\n";

const NESTED_BACKTRACE: &str = "cairn: runtime error at nested.crn:3: index out of range\n  at level3 (nested.crn:1)\n  at level2 (nested.crn:5)\n  at level1 (nested.crn:8)\n  at main (nested.crn:11)\n";

// ADR-747: --debug-info records a shadow call stack and a trap prints frames.
#[test]
fn a_trap_in_a_debug_info_run_prints_the_call_stack() {
    for flags in [vec!["--debug-info"], vec!["--debug-info", "--no-optimize"]] {
        let name = format!("nested-{}", flags.len());
        let (code, stdout, stderr) = run_with(&name, "nested.crn", NESTED, &flags);
        assert_eq!(code, Some(3), "exit code flags={flags:?} stderr={stderr:?}");
        assert_eq!(stdout, "", "nothing printed before the trap");
        assert_eq!(stderr, NESTED_BACKTRACE, "backtrace flags={flags:?}");
    }
}

#[test]
fn a_callee_with_a_local_array_runs_in_default_builds() {
    // A callee with a local fixed array must not be inlined: before ADR-747
    // the inline copy lowered the array against the caller frame and crashed.
    let source = "fn pick(i: i64) -> i64 {\n    var a: [3]i64 = [10, 20, 30];\n    return a[i];\n}\nfn main() -> i64 {\n    print(pick(2));\n    return 0;\n}\n";
    for flags in [vec![], vec!["--debug-info"]] {
        let (code, stdout, stderr) = run_with("local-array", "local.crn", source, &flags);
        assert_eq!(code, Some(0), "flags={flags:?} stderr={stderr:?}");
        assert_eq!(stdout, "30\n", "flags={flags:?}");
    }
    let trapping = "fn pick(i: i64) -> i64 {\n    var a: [3]i64 = [10, 20, 30];\n    return a[i];\n}\nfn main() -> i64 {\n    print(pick(7));\n    return 0;\n}\n";
    let (code, _stdout, stderr) = run_with("local-array-trap", "local.crn", trapping, &[]);
    assert_eq!(code, Some(3), "stderr={stderr:?}");
    assert_eq!(stderr, "cairn: runtime error at local.crn:3: index out of range\n");
}

#[test]
fn a_default_run_prints_no_call_stack() {
    let (code, _stdout, stderr) = run_with("default", "nested.crn", NESTED, &[]);
    assert_eq!(code, Some(3));
    assert_eq!(stderr, "cairn: runtime error at nested.crn:3: index out of range\n");
}

#[test]
fn a_clean_debug_info_run_prints_nothing_extra() {
    let source = "fn add(a: i64, b: i64) -> i64 {\n    return a + b;\n}\nfn main() -> i64 {\n    print(add(40, 2));\n    return 0;\n}\n";
    let (code, stdout, stderr) = run_with("clean", "clean.crn", source, &["--debug-info"]);
    assert_eq!(code, Some(0), "stderr={stderr:?}");
    assert_eq!(stdout, "42\n");
    assert_eq!(stderr, "");
}

#[test]
fn a_recursive_trap_lists_every_frame() {
    let source = "fn down(n: i64) -> i64 {\n    if n == 0 {\n        var a: [2]i64 = [1, 2];\n        var i: i64 = 9;\n        return a[i];\n    }\n    return down(n - 1);\n}\nfn main() -> i64 {\n    return down(2);\n}\n";
    let expected = "cairn: runtime error at rec.crn:5: index out of range\n  at down (rec.crn:1)\n  at down (rec.crn:1)\n  at down (rec.crn:1)\n  at main (rec.crn:9)\n";
    let (code, _stdout, stderr) = run_with("recursive", "rec.crn", source, &["--debug-info"]);
    assert_eq!(code, Some(3), "stderr={stderr:?}");
    assert_eq!(stderr, expected);
}

#[test]
fn build_debug_info_embeds_the_backtrace() {
    let folder = scratch("build");
    let source_path = folder.join("built.crn");
    let exe = folder.join(if cfg!(windows) { "built.exe" } else { "built" });
    std::fs::write(&source_path, NESTED).unwrap();
    let build = std::process::Command::new(binary())
        .arg("build").arg("--debug-info").arg(&source_path).arg("-o").arg(&exe)
        .output().expect("build the Rust binary before running this test");
    assert!(build.status.success(), "build failed: {}", String::from_utf8_lossy(&build.stderr));
    let run = std::process::Command::new(&exe).output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(run.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&run.stderr), NESTED_BACKTRACE.replace("nested.crn", "built.crn"));
}

#[test]
fn run_json_with_debug_info_keeps_the_trap_object_and_the_stack() {
    let (code, stdout, stderr) = run_with("json", "nested.crn", NESTED, &["--debug-info", "--json"]);
    assert_eq!(code, Some(0), "run --json reports the program result in the envelope: stderr={stderr:?}");
    assert!(stdout.contains("\"returncode\": 3"), "{stdout}");
    assert!(stdout.contains("\"trap\": {"), "run --json --debug-info keeps the trap object: {stdout}");
    assert!(stdout.contains("\"file\": \"nested.crn\""), "{stdout}");
    assert!(stdout.contains("\"line\": 3"), "{stdout}");
    assert!(stdout.contains("\"kind\": \"index out of range\""), "{stdout}");
    assert!(stdout.contains("  at level3 (nested.crn:1)\\n"), "stderr field carries the backtrace: {stdout}");
    assert!(stdout.contains("  at main (nested.crn:11)\\n"), "{stdout}");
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
fn a_linux_debug_info_trap_prints_a_backtrace_under_wsl() {
    if !wsl_ready() {
        eprintln!("no WSL on this host: the Linux backtrace check is skipped");
        return;
    }
    let folder = scratch("linux");
    let file = folder.join("linux.crn");
    std::fs::write(&file, NESTED).unwrap();
    let out = folder.join("linux.elf");
    let status = std::process::Command::new(binary())
        .arg("build").arg("--debug-info").arg("--target").arg("linux")
        .arg(&file).arg("-o").arg(&out)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success(), "linux debug build failed");
    let probe = folder.join("probe.sh");
    std::fs::write(&probe, format!(
        "cp {} /tmp/cairn-backtrace\nchmod +x /tmp/cairn-backtrace\n/tmp/cairn-backtrace 2>/tmp/cairn-backtrace.err\necho \"rc=$?\"\ncat /tmp/cairn-backtrace.err\n",
        wsl_path(&out)
    )).unwrap();
    let run = std::process::Command::new("wsl").arg("sh").arg(&wsl_path(&probe)).output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        format!("rc=3\n{}", NESTED_BACKTRACE.replace("nested.crn", "linux.crn")),
        "Linux backtrace under WSL"
    );
}

#[test]
fn build_debug_info_writes_a_side_car_line_map() {
    // ADR-748: build --debug-info -o OUT writes OUT.cairn-debug, a JSON line
    // map ordered by code offset; a plain build writes no side-car.
    let folder = scratch("sidecar");
    let source_path = folder.join("map.crn");
    std::fs::write(&source_path, NESTED).unwrap();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let exe = folder.join(format!("map{suffix}"));
    let map = PathBuf::from(format!("{}.cairn-debug", exe.display()));
    let build = std::process::Command::new(binary())
        .arg("build").arg("--debug-info").arg(&source_path).arg("-o").arg(&exe)
        .output().expect("build the Rust binary before running this test");
    assert!(build.status.success(), "build failed: {}", String::from_utf8_lossy(&build.stderr));
    let text = std::fs::read_to_string(&map).expect("build --debug-info must write the side-car line map");
    assert!(text.contains("\"format\": \"cairn-debug-map/1\""), "{text}");
    assert!(text.contains("\"source\": "), "{text}");
    assert!(text.contains("map.crn"), "source names map.crn: {text}");
    assert!(text.contains("\"target\": \"windows\"") || text.contains("\"target\": \"linux\""), "{text}");
    for (name, line) in [("level3", 1), ("level2", 5), ("level1", 8), ("main", 11)] {
        let needle = format!("\"name\": \"{name}\", \"file\": \"map.crn\", \"line\": {line}, \"label\": \"fn.{name}\", \"offset\": ");
        assert!(text.contains(&needle), "missing entry for {name}: {text}");
    }
    let level3 = text.find("\"name\": \"level3\"").expect("level3 entry");
    let main = text.find("\"name\": \"main\"").expect("main entry");
    assert!(level3 < main, "entries are ordered by code offset: {text}");
    assert!(text.contains("\"size\": "), "{text}");
    let plain = folder.join(format!("plain{suffix}"));
    let plain_map = PathBuf::from(format!("{}.cairn-debug", plain.display()));
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source_path).arg("-o").arg(&plain)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    assert!(!plain_map.exists(), "a default build must not write a side-car map");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_debug_image_still_passes_verify() {
    // The line map is a side-car: the image itself keeps the V0004 contract.
    let folder = scratch("verify-debug");
    let source_path = folder.join("verify.crn");
    std::fs::write(&source_path, NESTED).unwrap();
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let exe = folder.join(format!("verify{suffix}"));
    let build = std::process::Command::new(binary())
        .arg("build").arg("--debug-info").arg(&source_path).arg("-o").arg(&exe)
        .output().expect("build the Rust binary before running this test");
    assert!(build.status.success(), "build failed: {}", String::from_utf8_lossy(&build.stderr));
    let verify = std::process::Command::new(binary())
        .arg("verify").arg(&exe).arg("--json").output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    let stdout = String::from_utf8_lossy(&verify.stdout).into_owned();
    assert!(verify.status.success(), "debug image must pass the verifier: {stdout}");
    assert!(stdout.contains("\"ok\": true"), "{stdout}");
    assert!(stdout.contains("\"problems\": []"), "{stdout}");
}
