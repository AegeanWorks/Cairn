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

fn run_status(source: &str, name: &str, optimise: bool) -> (Option<i32>, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let binary = root.join("rust/target/debug/cairn-rs").with_extension("exe");
    let folder = std::env::temp_dir().join(format!("cairn-array-bounds-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}-{}.crn", if optimise { "opt" } else { "raw" }));
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary);
    command.arg("run").arg(&path);
    if !optimise {
        command.arg("--no-optimize");
    }
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_file(&path);
    (output.status.code(), String::from_utf8_lossy(&output.stdout).into_owned())
}

fn assert_traps(source: &str, name: &str) {
    for optimise in [false, true] {
        let (code, stdout) = run_status(source, name, optimise);
        assert_eq!(
            code,
            Some(3),
            "{name} (optimise={optimise}) must trap with exit 3, stdout={stdout:?}"
        );
    }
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

#[test]
fn the_element_carry_dies_when_the_first_body_statement_clobbers_rax() {
    // The while condition ends with `a[j] > 4`, so the loop entry puts the
    // element in rax - but the body's first statement is `j * 100`, whose
    // imul overwrites rax. The later same-element store must reload, not
    // trust the stale carry: with a correct reload every element stays 9,
    // and the two loops print 27 and 45. With a stale carry the stores
    // would write the products instead.
    assert_both(
        "fn main() -> i64 { var a: [8]i64 = [9; 8]; var j: i64 = 2; \
         while j >= 0 && a[j] > 4 { var q: i64 = j * 100; a[j] = a[j]; j = j - 1; } \
         var b: [8]i64 = [7; 8]; var k: i64 = 3; \
         while k >= 0 && b[k] > 4 { var u: i64 = k * 100; var w: i64 = u + 5; b[k] = b[k]; k = k - 1; } \
         print(a[0] + a[1] + a[2]); print(b[0] + b[1] + b[2] + b[3]); return 0; }",
        "carry_clobber",
        "27 28",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_on_a_local_array_load_and_store() {
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [10, 20, 30]; var i: i64 = 3; print(1); print(a[i]); return 0; }",
        "local_load",
    );
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [10, 20, 30]; var i: i64 = 3; a[i] = 7; print(a[0]); return 0; }",
        "local_store",
    );
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [10, 20, 30]; var i: i64 = 0 - 1; print(a[i]); return 0; }",
        "local_negative",
    );
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [10, 20, 30]; var s: i64 = 0; var i: i64 = 3; s = s + a[i]; print(s); return 0; }",
        "local_sum_fast_path",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_on_compact_arrays() {
    assert_traps(
        "fn main() -> i64 { var b: [3]u8 = [1, 2, 3]; var i: i64 = 3; print(b[i] as i64); return 0; }",
        "compact_u8_load",
    );
    assert_traps(
        "fn main() -> i64 { var b: [3]u8 = [1, 2, 3]; var i: i64 = 3; b[i] = 7; print(b[0] as i64); return 0; }",
        "compact_u8_store",
    );
    assert_traps(
        "fn main() -> i64 { var b: [3]u32 = [1, 2, 3]; var i: i64 = 3; print(b[i] as i64); return 0; }",
        "compact_u32_load",
    );
    assert_traps(
        "fn main() -> i64 { var b: [3]u32 = [1, 2, 3]; var i: i64 = 3; b[i] = 7; print(b[0] as i64); return 0; }",
        "compact_u32_store",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_on_a_float_array() {
    assert_traps(
        "fn main() -> i64 { var f: [3]f64 = [1.0, 2.0, 3.0]; var i: i64 = 3; print_float(f[i]); return 0; }",
        "float_load",
    );
    assert_traps(
        "fn main() -> i64 { var f: [3]f64 = [1.0, 2.0, 3.0]; var i: i64 = 3; f[i] = 4.0; print_float(f[0]); return 0; }",
        "float_store",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_on_a_reference_array() {
    assert_traps(
        "fn at(a: [3]i64, i: i64) -> i64 { return a[i]; } fn main() -> i64 { var x: [3]i64 = [1, 2, 3]; var i: i64 = 3; print(at(x, i)); return 0; }",
        "reference_load",
    );
    assert_traps(
        "fn put(a: [3]i64, i: i64) -> i64 { a[i] = 9; return 0; } fn main() -> i64 { var x: [3]i64 = [1, 2, 3]; var i: i64 = 3; put(x, i); return 0; }",
        "reference_store",
    );
    assert_traps(
        "fn at(a: [3]i64, i: i64) -> i64 { return a[i + 1]; } fn main() -> i64 { var x: [3]i64 = [1, 2, 3]; var i: i64 = 2; print(at(x, i)); return 0; }",
        "reference_computed_load",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_on_a_constant_table() {
    assert_traps(
        "const T: [3]i64 = [10, 20, 30]; fn main() -> i64 { var i: i64 = 3; print(T[i]); return 0; }",
        "const_table",
    );
    assert_traps(
        "const T: [3]i64 = [10, 20, 30]; fn main() -> i64 { var i: i64 = 0 - 1; print(T[i]); return 0; }",
        "const_table_negative",
    );
}

#[test]
fn a_dynamic_out_of_range_index_traps_in_conditions_and_folded_literals() {
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [5, 5, 5]; var i: i64 = 3; if a[i] == 5 { print(1); } return 0; }",
        "compare_fast_path",
    );
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [1, 2, 3]; print(a[1 + 2]); return 0; }",
        "folded_literal",
    );
    assert_traps(
        "fn main() -> i64 { var a: [3]i64 = [1, 2, 3]; print(a[0 - 1]); return 0; }",
        "folded_negative",
    );
}

#[test]
fn the_vector_rmw_loop_refuses_an_out_of_range_or_negative_index() {
    assert_traps(
        "fn main() -> i64 { var a: [4]i64 = [1, 2, 3, 4]; var c: i64 = 1; var i: i64 = 0; while i < 6 { a[i] = a[i] + c; i = i + 1; } print(a[0]); return 0; }",
        "rmw_bound_past_size",
    );
    assert_traps(
        "fn main() -> i64 { var a: [4]i64 = [1, 2, 3, 4]; var c: i64 = 1; var i: i64 = 0 - 1; while i < 4 { a[i] = a[i] + c; i = i + 1; } print(a[0]); return 0; }",
        "rmw_negative_start",
    );
}

#[test]
fn the_packed_float_pair_refuses_an_out_of_range_or_negative_index() {
    assert_traps(
        "fn main() -> i64 { var f: [4]f64 = [1.0, 2.0, 3.0, 4.0]; var c: f64 = 0.5; var i: i64 = 0 - 1; while i < 0 { f[i] = f[i] + c; f[i + 1] = f[i + 1] + c; i = i + 1; } return 0; }",
        "packed_pair_negative",
    );
}
