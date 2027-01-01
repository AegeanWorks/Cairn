//! M6a: OS threads over function values (ADR-746).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-threads-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, source: &str, optimize: bool) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("program.crn");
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

fn assert_both(name: &str, source: &str, expected: &str) {
    for optimize in [true, false] {
        let (code, stdout, stderr) =
            run_output(&format!("{name}-{optimize}"), source, optimize);
        assert_eq!(code, Some(0), "{name} (optimize={optimize}) stderr: {stderr}");
        assert_eq!(stdout, expected, "{name} (optimize={optimize})");
    }
}

fn first_error_code(source: &str) -> String {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].code.clone(),
    }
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

const COUNTER_WORKER: &str = "fn worker(ptr: i64) -> i64 {\n\
    let counter: []u8 = slice_from(ptr, 8);\n\
    var i: i64 = 0;\n\
    while i < 250 {\n\
        atomic_add(counter, 0, 1);\n\
        i = i + 1;\n\
    }\n\
    return 0;\n\
}\n";

// ADR-746: the M6 gate - a thread test with a shared atomic counter.
#[test]
fn threads_increment_a_shared_atomic_counter() {
    let source = format!("{COUNTER_WORKER}\
        fn main() -> i64 {{\n\
            let counter: []u8 = heap_alloc(8);\n\
            let h1: i64 = thread_spawn(worker, slice_data(counter));\n\
            let h2: i64 = thread_spawn(worker, slice_data(counter));\n\
            let h3: i64 = thread_spawn(worker, slice_data(counter));\n\
            let h4: i64 = thread_spawn(worker, slice_data(counter));\n\
            thread_join(h1);\n\
            thread_join(h2);\n\
            thread_join(h3);\n\
            thread_join(h4);\n\
            print(atomic_load(counter, 0));\n\
            heap_free(counter);\n\
            return 0;\n\
        }}\n");
    assert_both("counter", &source, "1000\n");
}

#[test]
fn thread_join_returns_the_entry_result() {
    let source = "fn plus_five(x: i64) -> i64 { return x + 5; }\n\
        fn main() -> i64 {\n\
            let h: i64 = thread_spawn(plus_five, 37);\n\
            print(thread_join(h));\n\
            return 0;\n\
        }\n";
    assert_both("result", source, "42\n");
}

#[test]
fn a_function_binding_can_be_a_thread_entry() {
    let source = "fn triple(x: i64) -> i64 { return x * 3; }\n\
        fn main() -> i64 {\n\
            let f: fn(i64) -> i64 = triple;\n\
            let h: i64 = thread_spawn(f, 7);\n\
            print(thread_join(h));\n\
            return 0;\n\
        }\n";
    assert_both("binding", source, "21\n");
}

#[test]
fn thread_join_of_an_invalid_handle_answers_minus_one() {
    let source = "fn main() -> i64 {\n\
        print(thread_join(0));\n\
        return 0;\n\
    }\n";
    assert_both("invalid", source, "-1\n");
}

#[test]
fn thread_spawn_requires_a_fn_i64_to_i64_entry() {
    let two_params = "fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
        fn main() -> i64 {\n\
            let h: i64 = thread_spawn(add, 1);\n\
            print(h);\n\
            return 0;\n\
        }\n";
    assert_eq!(first_error_code(two_params), "E3049");
    let not_a_function = "fn main() -> i64 {\n\
        let h: i64 = thread_spawn(5, 1);\n\
        print(h);\n\
        return 0;\n\
    }\n";
    assert_eq!(first_error_code(not_a_function), "E3049");
    let float_entry = "fn weigh(x: i64) -> f64 { return x as f64; }\n\
        fn main() -> i64 {\n\
            let h: i64 = thread_spawn(weigh, 1);\n\
            print(h);\n\
            return 0;\n\
        }\n";
    assert_eq!(first_error_code(float_entry), "E3049");
}

#[test]
fn a_linux_thread_test_passes_under_wsl() {
    if !wsl_ready() {
        eprintln!("no WSL on this host: the Linux thread check is skipped");
        return;
    }
    let source = format!("{COUNTER_WORKER}\
        fn plus_five(x: i64) -> i64 {{ return x + 5; }}\n\
        fn main() -> i64 {{\n\
            let counter: []u8 = heap_alloc(8);\n\
            let h1: i64 = thread_spawn(worker, slice_data(counter));\n\
            let h2: i64 = thread_spawn(worker, slice_data(counter));\n\
            let j1: i64 = thread_join(h1);\n\
            let j2: i64 = thread_join(h2);\n\
            print(atomic_load(counter, 0));\n\
            print(j1 + j2);\n\
            let h3: i64 = thread_spawn(plus_five, 37);\n\
            print(thread_join(h3));\n\
            heap_free(counter);\n\
            return 0;\n\
        }}\n");
    let folder = scratch("linux");
    let file = folder.join("linux.crn");
    std::fs::write(&file, source).unwrap();
    let out = folder.join("linux.elf");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&file).arg("--target").arg("linux").arg("-o").arg(&out)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success(), "linux thread build failed");
    let target = format!("/tmp/cairn-threads-{}", std::process::id());
    let probe = folder.join("probe.sh");
    std::fs::write(&probe, format!(
        "cp {} {target}\nchmod +x {target}\n{target}\necho \"rc=$?\"\n",
        wsl_path(&out)
    )).unwrap();
    let run = std::process::Command::new("wsl").arg("sh").arg(&wsl_path(&probe)).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "500\n0\n42\nrc=0\n",
        "Linux threads under WSL"
    );
    let _ = std::fs::remove_dir_all(&folder);
}
