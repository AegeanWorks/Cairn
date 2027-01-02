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

fn listing(source: &str, name: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let binary = root.join("rust/target/debug/cairn-rs").with_extension("exe");
    let folder = std::env::temp_dir().join(format!("cairn-array-elide-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.crn"));
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary)
        .arg("listing")
        .arg(&path)
        .output()
        .expect("build the Rust binary before running this test");
    let _ = std::fs::remove_file(&path);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

// ADR-733: a counted loop (`while i < N` with i seeded to a non-negative
// literal and only raised by literal steps) proves every `a[i]` read inside
// the body in bounds, so the runtime check is elided and no `bounds.ok` label
// is emitted for it. Both the optimised and the unoptimised builds elide.
#[test]
fn a_counted_loop_over_its_array_elides_the_bounds_checks() {
    let source = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 0;\n\
        var total: i64 = 0;\n\
        while i < 8 { a[i] = i + 1; i = i + 1; }\n\
        i = 0;\n\
        while i < 8 { total = total + a[i]; i = i + 1; }\n\
        print(total);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "elided-counted-loop", true), "36");
    assert_eq!(run(source, "elided-counted-loop-raw", false), "36");
    let text = listing(source, "elided-counted-loop-listing");
    assert!(
        !text.contains("bounds.ok."),
        "a counted loop over the array must elide its bounds checks:\n{text}"
    );
}

// After loop lowering a `for i in 0..N` body is the same counted while shape
// with an `i = i + 1` step, so the same proof applies.
#[test]
fn a_counted_for_loop_elides_its_bounds_check() {
    let source = "fn main() -> i64 {\n\
        var a: [10]i64 = [0; 10];\n\
        for i in 0..10 { a[i] = i * 2; }\n\
        var total: i64 = 0;\n\
        for j in 1..10 { total = total + a[j]; }\n\
        print(total);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "elided-for-loop", true), "90");
    assert_eq!(run(source, "elided-for-loop-raw", false), "90");
    let text = listing(source, "elided-for-loop-listing");
    assert!(
        !text.contains("bounds.ok."),
        "a counted for loop over the array must elide its bounds checks:\n{text}"
    );
}

// The proof refuses anything that could let the index leave `[0, N)`:
// a bound past the array, a negative seed, a negative or non-literal step,
// or a branch that assigns the counter something other than a raise.
#[test]
fn an_unproven_counted_loop_keeps_its_bounds_check() {
    let past_the_array = "fn main() -> i64 { var a: [4]i64 = [0; 4]; var i: i64 = 0; while i < 8 { a[i] = i; i = i + 1; } return 0; }";
    assert_traps(past_the_array, "counted_past_size");
    let text = listing(past_the_array, "counted-past-size-listing");
    assert!(text.contains("bounds.ok."), "a bound past the array keeps its check:\n{text}");

    let negative_seed = "fn main() -> i64 { var a: [4]i64 = [0; 4]; var i: i64 = 0 - 1; while i < 4 { a[i] = 0; i = i + 1; } return 0; }";
    assert_traps(negative_seed, "counted_negative_seed");
    let text = listing(negative_seed, "counted-negative-seed-listing");
    assert!(text.contains("bounds.ok."), "a negative seed keeps its check:\n{text}");

    let negative_step = "fn main() -> i64 { var a: [4]i64 = [0; 4]; var i: i64 = 2; while i < 4 { a[i] = 0; i = i + 0 - 1; } return 0; }";
    assert_traps(negative_step, "counted_negative_step");
    let text = listing(negative_step, "counted-negative-step-listing");
    assert!(text.contains("bounds.ok."), "a negative step keeps its check:\n{text}");

    let variable_step = "fn main() -> i64 { var a: [8]i64 = [0; 8]; var i: i64 = 0; var step: i64 = 1; while i < 8 { a[i] = 1; i = i + step; } print(1); return 0; }";
    assert_eq!(run(variable_step, "counted_variable_step", true), "1");
    let text = listing(variable_step, "counted-variable-step-listing");
    assert!(text.contains("bounds.ok."), "a non-literal step keeps its check:\n{text}");

    let branch_reset = "fn main() -> i64 {\n\
        var a: [4]i64 = [0; 4];\n\
        var i: i64 = 0;\n\
        var n: i64 = 0;\n\
        while i < 4 {\n\
            a[i] = 1;\n\
            if n == 0 { i = 0 - 1; n = 1; } else { i = i + 1; }\n\
        }\n\
        return 0;\n\
    }";
    assert_traps(branch_reset, "counted_branch_reset");
    let text = listing(branch_reset, "counted-branch-reset-listing");
    assert!(text.contains("bounds.ok."), "a branch resetting the counter keeps its check:\n{text}");
}

// The proof applies to `[N]T` parameters too: the reference array's bounds
// are known from the declared size.
#[test]
fn a_counted_loop_over_a_reference_array_elides_the_bounds_checks() {
    let source = "fn fill(a: [8]i64) -> i64 {\n\
        var i: i64 = 0;\n\
        while i < 8 { a[i] = i * 3; i = i + 1; }\n\
        return a[7];\n\
    }\n\
    fn main() -> i64 { var x: [8]i64 = [0; 8]; print(fill(x)); return 0; }";
    assert_eq!(run(source, "elided-ref-loop", true), "21");
    assert_eq!(run(source, "elided-ref-loop-raw", false), "21");
    let text = listing(source, "elided-ref-loop-listing");
    assert!(
        !text.contains("bounds.ok."),
        "a counted loop over a reference array must elide its bounds checks:\n{text}"
    );
}

// Nested counted loops keep both counters' proofs: the outer loop's counter
// is untouched by the inner one, and each inner loop seeds its own.
#[test]
fn nested_counted_loops_elide_both_bounds_checks() {
    let source = "fn main() -> i64 {\n\
        var a: [4]i64 = [0; 4];\n\
        var i: i64 = 0;\n\
        while i < 4 {\n\
            var j: i64 = 0;\n\
            while j < 4 { a[i] = a[i] + j; j = j + 1; }\n\
            i = i + 1;\n\
        }\n\
        print(a[0] + a[1] + a[2] + a[3]);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "elided-nested-loops", true), "24");
    assert_eq!(run(source, "elided-nested-loops-raw", false), "24");
    let text = listing(source, "elided-nested-loops-listing");
    assert!(
        !text.contains("bounds.ok."),
        "nested counted loops must elide their bounds checks:\n{text}"
    );
}

// An index expression shifted by a literal from a proven counter is itself
// proven: the counter's fact shifts with the literal (ADR-752). This
// deliberately reverses the shape the test name kept before ADR-752, where
// any computed index kept its runtime check.
#[test]
fn a_computed_index_inside_a_counted_loop_elides_its_check() {
    let source = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 0;\n\
        var total: i64 = 0;\n\
        while i < 7 { total = total + a[i + 1]; i = i + 1; }\n\
        print(total);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "counted-computed-index", true), "0");
    assert_eq!(run(source, "counted-computed-index-raw", false), "0");
    let text = listing(source, "counted-computed-index-listing");
    assert!(
        !text.contains("bounds.ok."),
        "a literal-shifted index from a proven counter must elide its check:\n{text}"
    );
}

// ADR-752: a guarded-decrement loop (`while j >= 0 && ...` where j is seeded
// from a proven slot minus a literal and only lowered by literal steps)
// proves the condition's later conjuncts and the body's `a[j]` and `a[j + K]`
// accesses in bounds, and the exit state (the guard fails at or after
// `lit - max_dec`, or the second conjunct fails with `j >= lit`) proves the
// post-loop `a[j + K]`, so the checks are elided.
#[test]
fn a_guarded_decrement_loop_elides_its_bounds_checks() {
    let source = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var seed: i64 = 12345;\n\
        for i in 0..8 {\n\
            seed = seed * 6364136223846793005 + 1442695040888963407;\n\
            a[i] = (seed >> 33) & 1023;\n\
        }\n\
        var total: i64 = 0;\n\
        for i in 1..8 {\n\
            var key: i64 = a[i];\n\
            var j: i64 = i - 1;\n\
            while j >= 0 && a[j] > key {\n\
                a[j + 1] = a[j];\n\
                j = j - 1;\n\
            }\n\
            a[j + 1] = key;\n\
            total = total + a[j + 1];\n\
        }\n\
        print(total);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "elided-guarded-loop", true), "3113");
    assert_eq!(run(source, "elided-guarded-loop-raw", false), "3113");
    let text = listing(source, "elided-guarded-loop-listing");
    assert!(
        !text.contains("bounds.ok."),
        "a guarded decrement loop over the array must elide its bounds checks:\n{text}"
    );
}

// The proof refuses everything that could let the index leave the proven
// range: a missing guard, a guard that is not the first conjunct, a body
// that raises the counter or writes it twice, and a shift past the array.
#[test]
fn an_unproven_guarded_loop_keeps_its_bounds_checks() {
    let no_guard = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while a[j] > 0 { j = j - 1; }\n\
        return 0;\n\
    }";
    let text = listing(no_guard, "guarded-no-guard-listing");
    assert!(text.contains("bounds.ok."), "a missing guard keeps its check:\n{text}");

    let guard_not_first = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while a[j] > 0 && j >= 0 { j = j - 1; }\n\
        return 0;\n\
    }";
    let text = listing(guard_not_first, "guarded-not-first-listing");
    assert!(text.contains("bounds.ok."), "a guard that is not the first conjunct keeps its check:\n{text}");

    let raised_counter = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while j >= 0 && a[j] > 0 { a[j + 1] = a[j]; j = j + 1; }\n\
        return 0;\n\
    }";
    let text = listing(raised_counter, "guarded-raised-counter-listing");
    assert!(text.contains("bounds.ok."), "a body that raises the counter keeps its check:\n{text}");

    let extra_write = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while j >= 0 && a[j] > 0 { j = 5; a[j] = 0; }\n\
        return 0;\n\
    }";
    let text = listing(extra_write, "guarded-extra-write-listing");
    assert!(text.contains("bounds.ok."), "an extra counter write keeps its check:\n{text}");

    let nested_loop = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while j >= 0 && a[j] > 0 { while j > 0 { j = j - 1; } }\n\
        return 0;\n\
    }";
    let text = listing(nested_loop, "guarded-nested-loop-listing");
    assert!(text.contains("bounds.ok."), "a nested loop writing the counter keeps its check:\n{text}");

    let shift_past = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 1;\n\
        while j >= 0 && a[j + 9] > 0 { j = j - 1; }\n\
        return 0;\n\
    }";
    assert_traps(shift_past, "guarded_shift_past");
    let text = listing(shift_past, "guarded-shift-past-listing");
    assert!(text.contains("bounds.ok."), "a shift past the array keeps its check:\n{text}");
}

// The post-loop store's proof covers the zero-iteration exit too: when the
// guard fails on the first test, the counter keeps its entry value, and the
// exit fact is the union of both exit arms. The counter's seed rides the
// copy-subtract shape (`j = i - 9` from `i = 8`), so the entry fact carries
// the negative lower end the union needs.
#[test]
fn a_guarded_loop_exit_covers_the_zero_iteration() {
    let source = "fn main() -> i64 {\n\
        var a: [8]i64 = [0; 8];\n\
        var i: i64 = 8;\n\
        var j: i64 = i - 9;\n\
        while j >= 0 && a[j] > 0 { j = j - 1; }\n\
        a[j + 1] = 42;\n\
        print(a[0]);\n\
        return 0;\n\
    }";
    assert_eq!(run(source, "guarded-zero-iter", true), "42");
    assert_eq!(run(source, "guarded-zero-iter-raw", false), "42");
    let text = listing(source, "guarded-zero-iter-listing");
    assert!(
        !text.contains("bounds.ok."),
        "the zero-iteration exit must still prove the post-loop store:\n{text}"
    );
}
