//! Float (f64) coverage: literals, arithmetic, comparisons in both value and
//! branch positions, casts, float parameters by position, float returns, and
//! the fixed six-decimal printer. The expected outputs are derived by hand
//! from SPEC's IEEE-754 semantics, not from the compiler under test, so the
//! check is differential: the compiled executable must reproduce them in both
//! the optimised and `--no-optimize` pipelines.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() {
        return base;
    }
    base.with_extension("exe")
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-f64-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run(source: &str, name: &str, optimise: bool) -> String {
    let folder = scratch(name);
    let file = folder.join("program.crn");
    std::fs::write(&file, source).unwrap();
    let exe = folder.join("program.exe");
    let mut command = std::process::Command::new(binary());
    command.arg("build").arg(&file).arg("-o").arg(&exe);
    if !optimise {
        command.arg("--no-optimize");
    }
    let built = command.output().expect("build the Rust binary before running this test");
    assert!(built.status.success(),
            "{} did not compile: {}{}", name,
            String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let output = std::process::Command::new(&exe).output().unwrap();
    assert!(output.status.success(), "{} exited with {:?}: {}", name,
            output.status.code(), String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    text
}

fn run_both(source: &str, name: &str, expected: &str) {
    assert_eq!(run(source, name, true), expected, "optimised pipeline");
    assert_eq!(run(source, name, false), expected, "no-optimize pipeline");
}

#[test]
fn float_arithmetic_casts_and_the_printer_agree() {
    let source = r#"fn scale(v: f64, k: f64) -> f64 {
    return v * k;
}

fn main() -> i64 {
    let a: f64 = 1.5;
    let b: f64 = 4.25e1;
    print_float(a + b);
    print_float(b - a);
    print_float(a * b);
    print_float(b / a / a);
    print_float(scale(a, 1e1));
    print_float(-a);
    let c: i64 = b as i64;
    print(c);
    let d: f64 = c as f64 / 1e2;
    print_float(d);
    return 0;
}
"#;
    // 1.5 + 42.5 = 44; 42.5 - 1.5 = 41; 1.5 * 42.5 = 63.75;
    // 42.5 / 1.5 / 1.5 = 18.888... (the printer rounds at six decimals);
    // scale(1.5, 10) = 15; -1.5; 42 truncated from 42.5; 42 / 100 = 0.42.
    run_both(source, "arith",
             "44.000000\n41.000000\n63.750000\n18.888889\n15.000000\n-1.500000\n42\n0.420000\n");
}

#[test]
fn float_comparisons_in_values_and_branches_agree() {
    let source = r#"fn main() -> i64 {
    let x: f64 = 2.5;
    let y: f64 = 7.5;
    print(x < y);
    print(y < x);
    print(x <= x);
    print(x > y);
    print(y > x);
    print(y >= y);
    print(x == y);
    print(x != y);
    print(x == 2.5);
    if y > x {
        print(10);
    }
    if x > y {
        print(20);
    }
    if !(x == y) {
        print(30);
    }
    var i: i64 = 0;
    var acc: f64 = 0.0;
    while i < 3 {
        acc = acc + 0.5;
        i = i + 1;
    }
    print_float(acc);
    var t: f64 = 1.0;
    while t < 10.0 {
        t = t * 3.0;
    }
    print_float(t);
    return 0;
}
"#;
    run_both(source, "compare",
             "1\n0\n1\n0\n1\n1\n0\n1\n1\n10\n30\n1.500000\n27.000000\n");
}

#[test]
fn float_arguments_travel_by_position_and_float_returns_land_in_xmm0() {
    let source = r#"fn mix(a: i64, f: f64, b: i64, g: f64) -> f64 {
    return f * a as f64 + g * b as f64;
}

fn five() -> f64 {
    return 5.5;
}

fn many(a: f64, b: f64, c: f64, d: f64, e: f64) -> f64 {
    return a + b + c + d + e;
}

fn main() -> i64 {
    print_float(mix(2, 1.5, 3, 2.0));
    print_float(five() + 0.5);
    print_float(many(1.0, 2.0, 3.0, 4.0, 5.0));
    return 0;
}
"#;
    // mix: 1.5*2 + 2.0*3 = 9; five() + 0.5 = 6; many: 1+2+3+4+5 = 15 with
    // the fifth argument passing on the stack.
    run_both(source, "params", "9.000000\n6.000000\n15.000000\n");
}

#[test]
fn sema_refuses_every_uncast_bridge_between_i64_and_f64() {
    use cairn_rs::diagnostics::DiagnosticError;
    fn first_code(source: &str) -> String {
        match cairn_rs::sema::analyze_source(source, "<source>") {
            Err(DiagnosticError { diagnostics }) => diagnostics[0].code.clone(),
            Ok(_) => panic!("'{}' should have been refused", source),
        }
    }
    // A float initializer does not fill an i64, in either direction.
    assert_eq!(first_code("fn main() -> i64 { let x: i64 = 1.5; return 0; }"), "E3020");
    assert_eq!(first_code("fn main() -> i64 { let x: f64 = 1; return 0; }"), "E3020");
    // Mixed arithmetic without a cast.
    assert_eq!(first_code("fn main() -> i64 { let x: f64 = 1.5 + 1; return 0; }"), "E3019");
    // An operator without an f64 form.
    assert_eq!(first_code("fn main() -> i64 { let x: f64 = 1.5 & 2.0; return 0; }"), "E3019");
    // A float used as a condition.
    assert_eq!(first_code("fn main() -> i64 { if 1.5 { return 1; } return 0; }"), "E3020");
    // A float array is legal (ADR: f64 element arrays); its element type is
    // strict, so an uncast i64 element is refused in either direction.
    assert_eq!(first_code("fn main() -> i64 { let a: [2]f64 = [1, 2.0]; return 0; }"), "E3020");
    assert_eq!(first_code("fn main() -> i64 { let a: [2]i64 = [1.0, 2.0]; return 0; }"), "E3020");
    // A float range refuses the counted loop.
    assert_eq!(
        first_code("fn main() -> i64 { var t: f64 = 0.0; for i in 0.5..2.5 { t = t + 1.0; } return 0; }"),
        "E3020"
    );
    // Assignment against the slot's declared type.
    assert_eq!(
        first_code("fn main() -> i64 { var x: f64 = 1.0; x = 2; return 0; }"),
        "E3020"
    );
    assert_eq!(
        first_code("fn main() -> i64 { var x: i64 = 1; x = 2.5; return 0; }"),
        "E3020"
    );
    // A float argument against an i64 parameter, and the reverse.
    assert_eq!(
        first_code("fn f(a: i64) -> i64 { return a; } fn main() -> i64 { return f(1.5); }"),
        "E3020"
    );
    assert_eq!(
        first_code("fn f(a: f64) -> f64 { return a; } fn main() -> i64 { print_float(f(1)); return 0; }"),
        "E3020"
    );
    // print_float wants an f64.
    assert_eq!(
        first_code("fn main() -> i64 { print_float(3); return 0; }"),
        "E3020"
    );
    // The float intrinsics want an f64; f64_bits likewise, but
    // f64_from_bits is the bridge the other way and wants an i64.
    assert_eq!(first_code("fn main() -> i64 { print_float(sqrt(3)); return 0; }"), "E3020");
    assert_eq!(first_code("fn main() -> i64 { print(f64_bits(3)); return 0; }"), "E3020");
    assert_eq!(first_code("fn main() -> i64 { print_float(f64_from_bits(1.5)); return 0; }"), "E3020");
    // A float return against an i64 signature, and the reverse.
    assert_eq!(first_code("fn f() -> i64 { return 1.5; } fn main() -> i64 { return 0; }"), "E3020");
    assert_eq!(
        first_code("fn f() -> f64 { return 1; } fn main() -> i64 { return 0; }"),
        "E3020"
    );
}

#[test]
fn float_comparisons_survive_register_pressure_without_clobbering_rcx() {
    // A float comparison's ordered combine once wrote its parity scratch to
    // cl, corrupting an outer integer operation's left operand parked in rcx
    // whenever enough live variables pushed the parking onto rcx. Eleven
    // live integer variables reproduce that pressure; every combine arm
    // (ordered `<`, `<=`, `==` and unordered `!=`) reads as an operand.
    let source = r#"fn main() -> i64 {
    var v0: i64 = 0;
    var v1: i64 = 3543275296254761624;
    var v2: i64 = 0;
    var v3: i64 = 0;
    var v4: i64 = 2;
    var v5: i64 = 2147483649;
    var v6: i64 = 2;
    var v7: i64 = 9;
    var v8: i64 = 1395734960153118298;
    var k0: i64 = 6;
    var k1: i64 = 4178344577966583059;
    var f0: f64 = 7.00;
    v2 = (0 <= (0.00 < 0.00));
    v3 = (0 < (0.00 == 0.00));
    v4 = (5 == (0.00 != 0.00));
    v5 = (0 != (0.00 <= 0.00));
    print(v0);
    print(v1);
    print(v2);
    print(v3);
    print(v4);
    print(v5);
    return 0;
}
"#;
    run_both(source, "pressure", "0\n3543275296254761624\n1\n1\n0\n1\n");
}

#[test]
fn f64_array_elements_round_trip_in_both_pipelines() {
    // A local [N]f64 array: literal init, a dynamic-index read, an element
    // store, a reference-parameter store visible to the caller, and an i64
    // bridge cast. Expected outputs are derived by hand from the SPEC's
    // IEEE-754 semantics, not from the compiler under test.
    let source = r#"fn touch(values: [4]f64, position: i64, factor: f64) -> f64 {
    values[position] = values[position] * factor;
    return values[position];
}

fn main() -> i64 {
    var a: [4]f64 = [1.5, 2.25, 3.125, -4.0];
    print_float(touch(a, 3, 2.0));
    print_float(a[3]);
    var i: i64 = 0;
    var acc: f64 = 0.0;
    while i < 4 {
        acc = acc + a[i];
        i = i + 1;
    }
    print_float(acc);
    return 0;
}
"#;
    run_both(source, "f64_array", "-8.000000\n-8.000000\n-1.125000\n");
}

#[test]
fn f64_element_store_loops_pack_into_paired_lanes() {
    // The counted-loop duplication's chained copies, the float-pair
    // rotation's reorder, and the generator's packed fusion must all
    // compose: 3 passes of (a[i] += b[i]; b[i] *= 2) over 40 elements,
    // trip too large for the constant unroller, leave a[i] = 7 everywhere,
    // so the sum is 280. Both pipelines must agree with the hand value.
    let source = r#"fn main() -> i64 {
    var a: [40]f64 = [0.0; 40];
    var b: [40]f64 = [1.0; 40];
    var pass: i64 = 0;
    while pass < 3 {
        var i: i64 = 0;
        while i < 40 {
            a[i] = a[i] + b[i];
            b[i] = b[i] * 2.0;
            i = i + 1;
        }
        pass = pass + 1;
    }
    var sum: f64 = 0.0;
    var j: i64 = 0;
    while j < 40 {
        sum = sum + a[j];
        j = j + 1;
    }
    print(sum as i64);
    return 0;
}
"#;
    run_both(source, "f64_pack", "280\n");
}

#[test]
fn print_float_rounds_half_away_from_zero() {
    // Independent vectors: 1.2345678 -> 1.234568 (7th digit 8), 1.2345674 ->
    // 1.234567 (7th digit 4), 0.0000005 -> 0.000001 (exact half, away from
    // zero), -0.0000005 -> -0.000001, 42.5/1.5/1.5 = 18.888... -> 18.888889.
    let source = r#"fn main() -> i64 {
    print_float(1.2345678);
    print_float(1.2345674);
    print_float(0.0000005);
    print_float(-0.0000005);
    print_float(42.5 / 1.5 / 1.5);
    print_float(2.5);
    return 0;
}
"#;
    run_both(source, "rounding", "1.234568\n1.234567\n0.000001\n-0.000001\n18.888889\n2.500000\n");
}

#[test]
fn sqrt_floor_and_ceil_agree() {
    let source = r#"fn main() -> i64 {
    print_float(sqrt(144.0));
    print_float(sqrt(2.0));
    print_float(floor(1.9));
    print_float(floor(-1.1));
    print_float(ceil(1.1));
    print_float(ceil(-1.9));
    let r: f64 = sqrt(81.0) + floor(2.7);
    print_float(r);
    return 0;
}
"#;
    // sqrt(2) = 1.41421356... rounds to 1.414214 at six decimals.
    run_both(source, "sqrtfloor", "12.000000\n1.414214\n1.000000\n-2.000000\n2.000000\n-1.000000\n11.000000\n");
}

#[test]
fn f64_bits_and_from_bits_round_trip() {
    // IEEE-754 bit patterns derived independently (Python struct pack):
    // 1.5 -> 4609434218613702656, 1.0 -> 4607182418800017408,
    // 0.0 - 1.5 -> -4613937818241073152 (sign bit set). The literal -0.0 is
    // avoided: the optimiser folds it to 0.0 and drops the sign bit (a
    // pre-existing folding deviation, not part of the bits builtins).
    let source = r#"fn main() -> i64 {
    print(f64_bits(1.5));
    print(f64_bits(0.0 - 1.5));
    print_float(f64_from_bits(4607182418800017408));
    print(f64_bits(f64_from_bits(4609434218613702656)));
    let x: f64 = f64_from_bits(f64_bits(2.5));
    print_float(x);
    print_float(f64_from_bits(0));
    return 0;
}
"#;
    run_both(source, "bits", "4609434218613702656\n-4613937818241073152\n1.000000\n4609434218613702656\n2.500000\n0.000000\n");
}

#[test]
fn fabs_trunc_round_fmin_fmax_and_classify() {
    let source = r#"fn main() -> i64 {
    print_float(fabs(-3.25));
    print_float(fabs(4.5));
    print_float(ftrunc(2.9));
    print_float(ftrunc(-2.9));
    print_float(fround(2.5));
    print_float(fround(3.5));
    print_float(fround(-2.6));
    print_float(fmin(3.5, -1.25));
    print_float(fmax(3.5, -1.25));
    let nan: f64 = 0.0 / 0.0;
    let pinf: f64 = 1.0 / 0.0;
    let ninf: f64 = (0.0 - 1.0) / 0.0;
    print(is_nan(nan));
    print(is_nan(1.5));
    print(is_nan(pinf));
    print(is_inf(pinf));
    print(is_inf(ninf));
    print(is_inf(nan));
    print(is_inf(42.0));
    return 0;
}
"#;
    run_both(
        source,
        "float-stdlib",
        "3.250000\n4.500000\n2.000000\n-2.000000\n2.000000\n4.000000\n-3.000000\n-1.250000\n3.500000\n1\n0\n0\n1\n1\n0\n0\n",
    );
}
