//! M6a: atomic operations over checked slices (ADR-745).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-atomics-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, file_name: &str, source: &str, optimize: bool) -> (Option<i32>, String, String) {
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

fn assert_both(name: &str, source: &str, expected: &str) {
    for optimize in [true, false] {
        let (code, stdout, stderr) =
            run_output(&format!("{name}-{optimize}"), "atomics.crn", source, optimize);
        assert_eq!(code, Some(0), "{name} (optimize={optimize}) stderr: {stderr}");
        assert_eq!(stdout, expected, "{name} (optimize={optimize})");
    }
}

fn assert_trap(name: &str, file_name: &str, source: &str, expected_stderr: &str) {
    for optimize in [true, false] {
        let (code, _stdout, stderr) =
            run_output(&format!("{name}-{optimize}"), file_name, source, optimize);
        assert_eq!(code, Some(3), "{name} (optimize={optimize}) must exit 3, stderr={stderr:?}");
        assert_eq!(stderr, expected_stderr, "{name} (optimize={optimize}) stderr");
    }
}

fn first_error_code(source: &str) -> String {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].code.clone(),
    }
}

// ADR-745: atomic_add is a fetch-add returning the previous value.
#[test]
fn atomic_add_returns_the_previous_value() {
    let source = "fn main() -> i64 {\n\
        let c: []u8 = heap_alloc(8);\n\
        print(atomic_add(c, 0, 5));\n\
        print(atomic_add(c, 0, 7));\n\
        print(atomic_load(c, 0));\n\
        heap_free(c);\n\
        return 0;\n\
    }\n";
    assert_both("atomic-add", source, "0\n5\n12\n");
}

#[test]
fn atomic_store_load_and_swap_round_trip() {
    let source = "fn main() -> i64 {\n\
        let s: []u8 = heap_alloc(8);\n\
        atomic_store(s, 0, 41);\n\
        print(atomic_load(s, 0));\n\
        print(atomic_swap(s, 0, 99));\n\
        print(atomic_load(s, 0));\n\
        heap_free(s);\n\
        return 0;\n\
    }\n";
    assert_both("atomic-swap", source, "41\n41\n99\n");
}

#[test]
fn atomic_cas_swaps_only_on_a_match() {
    let source = "fn main() -> i64 {\n\
        let s: []u8 = heap_alloc(16);\n\
        atomic_store(s, 8, 10);\n\
        print(atomic_cas(s, 8, 10, 20));\n\
        print(atomic_load(s, 8));\n\
        print(atomic_cas(s, 8, 10, 30));\n\
        print(atomic_load(s, 8));\n\
        heap_free(s);\n\
        return 0;\n\
    }\n";
    assert_both("atomic-cas", source, "10\n20\n20\n20\n");
}

#[test]
fn atomics_work_through_a_sub_slice_view() {
    let source = "fn main() -> i64 {\n\
        let c: []u8 = heap_alloc(16);\n\
        let hi: []u8 = slice_from(slice_data(c) + 8, 8);\n\
        atomic_store(hi, 0, 7);\n\
        print(atomic_load(c, 8));\n\
        heap_free(c);\n\
        return 0;\n\
    }\n";
    assert_both("atomic-view", source, "7\n");
}

#[test]
fn an_atomic_offset_out_of_range_traps() {
    let source = "fn main() -> i64 {\n\
        let c: []u8 = heap_alloc(8);\n\
        print(atomic_load(c, 8));\n\
        return 0;\n\
    }\n";
    assert_trap(
        "atomic-range",
        "atomics.crn",
        source,
        "cairn: runtime error at atomics.crn:3: slice out of range\n",
    );
}

#[test]
fn an_unaligned_atomic_offset_traps() {
    let source = "fn main() -> i64 {\n\
        let c: []u8 = heap_alloc(16);\n\
        print(atomic_add(c, 4, 1));\n\
        return 0;\n\
    }\n";
    assert_trap(
        "atomic-align",
        "atomics.crn",
        source,
        "cairn: runtime error at atomics.crn:3: unaligned atomic access\n",
    );
}

#[test]
fn a_non_slice_atomic_first_argument_is_e3020() {
    let source = "fn main() -> i64 {\n\
        print(atomic_load(5, 0));\n\
        return 0;\n\
    }\n";
    assert_eq!(first_error_code(source), "E3020");
}
