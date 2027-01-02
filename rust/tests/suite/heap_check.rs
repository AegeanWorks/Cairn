//! The `--check-heap` guarded heap and the `heap_free` origin lint (ADR-754).
//!
//! With the flag, a heap violation traps through the named-trap reporter with a
//! distinct kind (`double free`, `heap block corrupted`, `heap use after free`);
//! without it, nothing changes for well-behaved programs. The lint is always on
//! and warns when a `heap_free` argument provably cannot trace to a `heap_alloc`
//! in the same function; a warning never fails a build.

use cairn_rs::cli;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-heap-check-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// Run a program through `cairn-rs run` and answer its exit code, stdout and
/// stderr. `check_heap` adds the guarded-heap flag.
fn run_program(name: &str, file_name: &str, source: &str, optimize: bool, check_heap: bool) -> (Option<i32>, String, String) {
    let folder = scratch(&format!("{name}-{optimize}-{check_heap}"));
    let path = folder.join(file_name);
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary());
    command.arg("run").arg(&path);
    if check_heap {
        command.arg("--check-heap");
    }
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

fn assert_heap_trap(name: &str, file_name: &str, source: &str, kind: &str) {
    for optimize in [true, false] {
        let (code, _stdout, stderr) = run_program(name, file_name, source, optimize, true);
        assert_eq!(code, Some(3), "{name} (optimize={optimize}) must exit 3, stderr={stderr:?}");
        assert!(
            stderr.starts_with("cairn: runtime error at ") && stderr.contains(&format!(": {kind}\n")),
            "{name} (optimize={optimize}) must name the trap kind {kind:?}, stderr={stderr:?}"
        );
    }
}

fn check_envelope(source: &str, name: &str) -> String {
    let folder = scratch(name);
    let path = folder.join(format!("{name}.crn"));
    std::fs::write(&path, source).unwrap();
    let (report, ok) = cli::check_json(&source.to_string(), path.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&folder);
    assert!(ok, "{name} must stay ok: a warning never fails a build, report={report}");
    report
}

const ROUNDTRIP: &str = "fn main() -> i64 {\n\
    \x20   var h: []u8 = heap_alloc(8);\n\
    \x20   mem_set(h, 42, 8);\n\
    \x20   let n: i64 = heap_free(h);\n\
    \x20   print(n);\n\
    \x20   return 0;\n\
    }\n";

#[test]
fn a_double_free_traps_with_its_kind() {
    let source = "fn main() -> i64 {\n\
        \x20   var h: []u8 = heap_alloc(8);\n\
        \x20   heap_free(h);\n\
        \x20   return heap_free(h);\n\
        }\n";
    assert_heap_trap("double-free", "double_free.crn", source, "double free");
}

#[test]
fn a_smashed_canary_traps_as_a_corrupted_block() {
    // A view with a forged length reaches past the block and smashes the
    // trailing canary; the free then refuses the block.
    let source = "fn main() -> i64 {\n\
        \x20   var h: []u8 = heap_alloc(8);\n\
        \x20   var bad: []u8 = slice_from(slice_data(h), 16);\n\
        \x20   mem_set(bad, 1, 16);\n\
        \x20   return heap_free(h);\n\
        }\n";
    assert_heap_trap("canary", "canary.crn", source, "heap block corrupted");
}

#[test]
fn a_foreign_free_traps_as_a_corrupted_block() {
    let source = "fn main() -> i64 {\n\
        \x20   var b: Buf = buf_new(64);\n\
        \x20   buf_push(b, 7);\n\
        \x20   return heap_free(buf_view(b));\n\
        }\n";
    assert_heap_trap("foreign", "foreign.crn", source, "heap block corrupted");
}

#[test]
fn a_write_after_free_traps_as_use_after_free() {
    let source = "fn main() -> i64 {\n\
        \x20   var h: []u8 = heap_alloc(8);\n\
        \x20   heap_free(h);\n\
        \x20   mem_set(h, 1, 8);\n\
        \x20   return 0;\n\
        }\n";
    assert_heap_trap("uaf-write", "uaf_write.crn", source, "heap use after free");
}

#[test]
fn a_read_after_free_traps_as_use_after_free() {
    let source = "fn main() -> i64 {\n\
        \x20   var h: []u8 = heap_alloc(8);\n\
        \x20   heap_free(h);\n\
        \x20   print(h[0]);\n\
        \x20   return 0;\n\
        }\n";
    assert_heap_trap("uaf-read", "uaf_read.crn", source, "heap use after free");
}

#[test]
fn an_evicted_quarantine_keeps_the_heap_clean() {
    // More allocations than the quarantine holds: the oldest blocks are really
    // freed (evicted), and the churn leaves a fresh round-trip working.
    let mut body = String::new();
    body.push_str("    for i in 0..200 {\n");
    body.push_str("        var h: []u8 = heap_alloc(24);\n");
    body.push_str("        mem_set(h, 1, 24);\n");
    body.push_str("        heap_free(h);\n");
    body.push_str("    }\n");
    let source = format!("fn main() -> i64 {{\n{body}    return 0;\n}}\n");
    for optimize in [true, false] {
        let (code, _stdout, stderr) = run_program("evict", "evict.crn", &source, optimize, true);
        assert_eq!(code, Some(0), "eviction churn (optimize={optimize}) must exit 0, stderr={stderr:?}");
    }
}

#[test]
fn the_roundtrip_prints_the_same_with_and_without_the_flag() {
    for optimize in [true, false] {
        let (plain_code, plain_stdout, plain_stderr) = run_program("roundtrip-plain", "roundtrip.crn", ROUNDTRIP, optimize, false);
        let (guarded_code, guarded_stdout, guarded_stderr) = run_program("roundtrip-guarded", "roundtrip.crn", ROUNDTRIP, optimize, true);
        assert_eq!(plain_code, Some(0), "plain roundtrip (optimize={optimize})");
        assert_eq!(guarded_code, Some(0), "guarded roundtrip (optimize={optimize}), stderr={guarded_stderr:?}");
        assert_eq!(plain_stdout, guarded_stdout, "the flag must not change the observable output");
        assert!(guarded_stderr.is_empty(), "a clean guarded run prints nothing, stderr={guarded_stderr:?}");
    }
}

#[test]
fn freeing_a_literal_handle_is_flagged() {
    let source = "fn main() -> i64 {\n    return heap_free(b\"text\");\n}\n";
    let report = check_envelope(source, "lint-literal");
    assert!(report.contains("E3053"), "freeing a byte literal must warn E3053, report={report}");
}

#[test]
fn freeing_a_view_slice_is_flagged() {
    let source = "fn main() -> i64 {\n\
        \x20   var b: Buf = buf_new(8);\n\
        \x20   var v: []u8 = buf_view(b);\n\
        \x20   return heap_free(v);\n\
        }\n";
    let report = check_envelope(source, "lint-view");
    assert!(report.contains("E3053"), "freeing a buffer view must warn E3053, report={report}");
}

#[test]
fn freeing_a_direct_alloc_is_not_flagged() {
    let source = "fn main() -> i64 {\n\
        \x20   var h: []u8 = heap_alloc(8);\n\
        \x20   return heap_free(h);\n\
        }\n";
    let report = check_envelope(source, "lint-alloc");
    assert!(!report.contains("E3053"), "freeing a direct alloc must not warn, report={report}");
}

#[test]
fn freeing_a_parameter_is_not_flagged() {
    let source = "fn release(s: []u8) -> i64 {\n    return heap_free(s);\n}\n\n\
        fn main() -> i64 {\n    return 0;\n}\n";
    let report = check_envelope(source, "lint-param");
    assert!(!report.contains("E3053"), "a parameter's origin is unknowable, report={report}");
}

#[test]
fn freeing_a_name_rebound_from_an_alloc_is_not_flagged() {
    let source = "fn main() -> i64 {\n\
        \x20   var b: Buf = buf_new(8);\n\
        \x20   var h: []u8 = buf_view(b);\n\
        \x20   h = heap_alloc(8);\n\
        \x20   return heap_free(h);\n\
        }\n";
    let report = check_envelope(source, "lint-rebind");
    assert!(!report.contains("E3053"), "the latest binding traces to heap_alloc, report={report}");
}
