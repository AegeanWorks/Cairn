//! End-to-end value tests for element stores and counted-loop rewrites.
//!
//! Each program is run both optimised and with `--no-optimize`; both must print
//! the value worked out by hand. These shapes used to store every element into
//! one slot, or start an induction variable at the wrong value.
use std::path::Path;

fn run(source: &str, name: &str, optimise: bool) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let binary = root.join("rust/target/debug/cairn-rs").with_extension("exe");
    let folder = std::env::temp_dir().join(format!("cairn-array-store-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.crn"));
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary);
    command.arg("run").arg(&path);
    if !optimise {
        command.arg("--no-optimize");
    }
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_file(&path);
    String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn assert_both(source: &str, name: &str, expected: &str) {
    assert_eq!(run(source, name, false), expected, "{name} without optimisation");
    assert_eq!(run(source, name, true), expected, "{name} optimised");
}

#[test]
fn a_register_value_stored_at_a_different_register_index_lands_at_that_index() {
    assert_both(
        "fn main() -> i64 { var c: [8]i64 = [0; 8]; var i: i64 = 0; \
         while i < 8 { var x: i64 = i * 3; c[i] = x; i = i + 1; } \
         print(c[1]); print(c[7]); return 0; }",
        "register_value",
        "3 21",
    );
}

#[test]
fn a_scaled_index_value_stored_in_a_counted_loop_fills_every_element() {
    assert_both(
        "fn main() -> i64 { var c: [8]i64 = [0; 8]; var i: i64 = 0; \
         while i < 8 { c[i] = i * 3; i = i + 1; } \
         print(c[1]); print(c[2]); print(c[7]); return 0; }",
        "scaled_value",
        "3 6 21",
    );
}

#[test]
fn an_induction_term_starts_from_the_counter_value_at_loop_entry() {
    // 5*3 + 6*3 + 7*3 = 54
    assert_both(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 5; \
         while i < 8 { t = t + i * 3; i = i + 1; } print(t); return 0; }",
        "nonzero_start",
        "54",
    );
}

#[test]
fn a_literal_too_wide_for_an_immediate_is_stored_at_its_index() {
    assert_both(
        "fn main() -> i64 { var c: [4]i64 = [0; 4]; var i: i64 = 0; \
         while i < 4 { c[i] = 4294967296; i = i + 1; } \
         print(c[0] + c[3]); return 0; }",
        "wide_literal",
        "8589934592",
    );
}
