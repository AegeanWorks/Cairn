//! The user-facing CLI surface: build, run, verify, listing and capabilities.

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

fn hello() -> PathBuf {
    root().join("examples").join("hello.crn")
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-cli-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn listing_normalizes_bom_and_mixed_line_endings() {
    let folder = scratch("normalized-source");
    let file = folder.join("input.crn");
    let listing = |source: &str| {
        std::fs::write(&file, source).unwrap();
        std::process::Command::new(binary()).arg("listing").arg(&file).arg("--json")
            .output().expect("build the Rust binary before running this test")
    };

    for (canonical, mixed) in [
        ("// header\nfn main() -> i64 {\n  return 0;\n}\n", "\u{feff}\u{feff}// header\r\nfn main() -> i64 {\r  return 0;\n}\r"),
        ("fn main() -> i64 {\n\n  @\n}\n", "fn main() -> i64 {\r\r\n  @\r}\n"),
        ("\nfn main() -> i64 { return 0; }", "\u{feff}\rfn main() -> i64 { return 0; }"),
    ] {
        let expected = listing(canonical);
        let actual = listing(mixed);
        assert_eq!(actual.status.code(), expected.status.code());
        assert_eq!(actual.stdout, expected.stdout);
        assert_eq!(actual.stderr, expected.stderr);
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn check_preserves_bom_diagnostics_and_normalizes_line_endings() {
    let folder = scratch("check-newlines");
    let file = folder.join("input.crn");
    let check = |source: &str| {
        std::fs::write(&file, source).unwrap();
        std::process::Command::new(binary()).arg("check").arg(&file).arg("--json")
            .output().expect("build the Rust binary before running this test")
    };
    for (canonical, mixed) in [
        ("fn main() -> i64 {\n  return 0;\n}\n", "fn main() -> i64 {\r\n  return 0;\r}\n"),
        ("fn main() -> i64 {\n\n  @\n}\n", "fn main() -> i64 {\r\r\n  @\r}\n"),
        ("\u{feff}fn main() -> i64 { return 0; }\n", "\u{feff}fn main() -> i64 { return 0; }\r\n"),
    ] {
        let expected = check(canonical);
        let actual = check(mixed);
        assert_eq!(actual.status.code(), expected.status.code());
        assert_eq!(actual.stdout, expected.stdout);
        assert_eq!(actual.stderr, expected.stderr);
    }
    let bom = check("\u{feff}fn main() -> i64 { return 0; }");
    assert_eq!(bom.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bom.stdout).contains("E1001"));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn legacy_buildexe_matches_build_for_normalized_sources_and_errors() {
    let folder = scratch("buildexe-source");
    let source = folder.join("input.crn");
    let output = folder.join("out.exe");
    for text in [
        "fn main() -> i64 { print(42); return 0; }\n",
        "\u{feff}// header\r\nfn main() -> i64 {\r print(42); return 0;\r}\n",
        "fn main() -> i64 { return missing; }\n",
    ] {
        std::fs::write(&source, text).unwrap();
        for optimise in [true, false] {
            let run = |legacy: bool| {
                let _ = std::fs::remove_file(&output);
                let mut cmd = std::process::Command::new(binary());
                if legacy {
                    cmd.arg("buildexe").arg(&source).arg(&output);
                } else {
                    cmd.arg("build").arg(&source).arg("-o").arg(&output);
                }
                if !optimise { cmd.arg("--no-optimize"); }
                let result = cmd.output().expect("build the Rust binary before running this test");
                (result.status.code(), result.stdout, result.stderr, std::fs::read(&output).ok())
            };
            assert_eq!(run(true), run(false));
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn build_writes_a_runnable_executable() {
    let folder = scratch("build");
    let exe = folder.join("hello.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(hello()).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success(), "build command failed");
    let image = std::fs::read(&exe).expect("build wrote no executable");
    assert_eq!(&image[..2], b"MZ", "not a PE image");
    let output = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "42\n");
    assert!(output.status.success());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn run_prints_the_program_output_and_forwards_the_exit_code() {
    let output = std::process::Command::new(binary())
        .arg("run").arg(hello())
        .output().expect("build the Rust binary before running this test");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "42\n");
    assert!(output.status.success());
}

#[test]
fn check_exits_1_on_failure_and_names_deep_nesting_e2006() {
    // ADR-003's exit contract: a compile failure exits 1. The check arm
    // once returned 0 even with "ok": false in the envelope, so an agent
    // branching on the exit code saw success for a broken program.
    let folder = scratch("check-exit");
    let bad = folder.join("bad.crn");
    std::fs::write(&bad, "fn main() -> i64 { return 0 }").unwrap();
    let status = std::process::Command::new(binary())
        .arg("check").arg(&bad)
        .status().unwrap();
    assert_eq!(status.code(), Some(1), "a failing check must exit 1");
    // Above the 12,000 nesting cap the rejection is E2006 with exit 1, not
    // a raw stack overflow.
    let deep = folder.join("deep.crn");
    std::fs::write(&deep, format!(
        "fn main() -> i64 {{ return {}1{}; }}",
        "(".repeat(12_500), ")".repeat(12_500))).unwrap();
    let output = std::process::Command::new(binary())
        .arg("check").arg(&deep)
        .output().unwrap();
    assert_eq!(output.status.code(), Some(1), "the capped check must exit 1");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("\"E2006\""), "envelope lacks E2006: {}",
            &text[..text.len().min(200)]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn run_reuses_a_content_addressed_cache_and_heals_a_corrupt_entry() {
    // The OS charges a freshly written exe a first-execution scan, so run
    // keeps compiled images in a hash-keyed cache instead of deleting them:
    // the second run of the same source executes the warm file, and a
    // truncated entry heals through a fresh write without changing a byte
    // of observable behavior.
    let folder = scratch("run-cache");
    let source = folder.join("hello.crn");
    std::fs::write(&source, "fn main() -> i64 {
    print(42);
    return 0;
}
").unwrap();
    // The run cache lives under the OS temp directory, which every test binary
    // on the machine shares. Give the child its own TEMP/TMP so corrupting an
    // entry here cannot race a concurrent test run of the same cache.
    let cache_root = folder.join("temp");
    std::fs::create_dir_all(&cache_root).unwrap();
    let run = || {
        let output = std::process::Command::new(binary())
            .arg("run").arg(&source)
            .env("TEMP", &cache_root)
            .env("TMP", &cache_root)
            .output().unwrap();
        (String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code())
    };
    assert_eq!(run(), ("42
".to_string(), Some(0)), "first run");
    let cache = cache_root.join("cairn-run-cache");
    let entries: Vec<_> = std::fs::read_dir(&cache).unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().extension().map(|e| e == "exe").unwrap_or(false))
        .collect();
    assert!(!entries.is_empty(), "the run cache holds no entry after a run");
    // A corrupt entry must heal, not serve a broken executable.
    std::fs::write(&entries[0].path(), b"MZ broken").unwrap();
    assert_eq!(run(), ("42
".to_string(), Some(0)), "run after corrupting the cache entry");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn verify_accepts_a_built_image() {
    let folder = scratch("verify");
    let exe = folder.join("hello.exe");
    assert!(std::process::Command::new(binary())
        .arg("build").arg(hello()).arg("-o").arg(&exe)
        .status().unwrap().success());
    let output = std::process::Command::new(binary())
        .arg("verify").arg(&exe)
        .output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("verified "), "unexpected verdict: {}", text);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn listing_names_the_entry_and_main_labels() {
    let output = std::process::Command::new(binary())
        .arg("listing").arg(hello())
        .output().expect("build the Rust binary before running this test");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("<cairn.entry>"), "listing has no entry label");
    assert!(text.contains("<fn.main>"), "listing has no main label");
}

#[test]
fn capabilities_publishes_the_manifest() {
    let output = std::process::Command::new(binary())
        .arg("capabilities")
        .output().expect("build the Rust binary before running this test");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("\"name\": \"cairn\""), "manifest has no name");
    assert!(text.contains("\"commands\""), "manifest has no command list");
}


/// Compile one inline program, returning its first diagnostic.
fn compile_error_of(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    match cairn_rs::parser::parse(source, "<source>")
        .and_then(|mut program| cairn_rs::sema::analyze(&mut program, "<source>")
            .map(|_| program))
    {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    }
}

/// Compile and run one inline program, returning its stdout.
fn run_source(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn run_captures_output_past_one_pipe_buffer() {
    // 70,000 'A' bytes: more than the 64 KiB pipe buffer that once made
    // run's poll loop wait for an exit the blocked child could never
    // reach, so the 30 s timeout killed a healthy program (found on the
    // hex_io twin's 400k-line output).
    let source = "fn main() -> i64 {\n    var i: i64 = 0;\n    while i < 70000 {\n        print_char(65);\n        i = i + 1;\n    }\n    return 0;\n}\n";
    let captured = run_source("big-output", source);
    assert_eq!(captured.len(), 70000, "captured {} bytes", captured.len());
    assert!(captured.bytes().all(|b| b == b'A'), "wrong bytes");
}

#[test]
fn check_accepts_deeply_nested_expressions() {
    // 10,000 nested parens: parse, analysis and code generation recurse
    // per nesting level, and the CLI once died with a raw stack overflow
    // (0xC00000FD, exit 3221225725, no diagnostic) around 500 in the
    // debug build and 1,590 in release before the body moved onto a
    // 64 MiB worker stack.
    let folder = scratch("deep-parens");
    let depth = 10_000;
    let path = folder.join("deep.crn");
    std::fs::write(&path, format!(
        "fn main() -> i64 {{\n    return {}1{};\n}}\n",
        "(".repeat(depth), ")".repeat(depth))).unwrap();
    let output = std::process::Command::new(binary())
        .arg("check").arg(&path).arg("--json")
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("\"ok\": true"),
        "deep nesting failed (rc {}): {}", output.status.code().unwrap_or(-1), &text[..text.len().min(120)]);
}

#[test]
fn an_indexed_store_with_an_expression_writes_the_element() {
    let folder = scratch("indexed-store");
    let source = folder.join("store.crn");
    std::fs::write(&source, "\
fn main() -> i64 {
    var a: [4]i64 = [0; 4];
    var i: i64 = 0;
    while i < 4 { a[i] = i + 10; i = i + 1; }
    var r: i64 = 0;
    while r < 3 {
        i = 0;
        while i < 4 { a[i] = a[i] + 1; i = i + 1; }
        r = r + 1;
    }
    print(a[0]);
    print(a[1]);
    print(a[2]);
    print(a[3]);
    return 0;
}
").unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(output.status.success(), "{}",
            String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "13\n14\n15\n16\n");
    let _ = std::fs::remove_dir_all(&folder);
}
/// The rotate count's own home can be the destination; loading rcx first must
/// keep the count even though the destination is overwritten afterwards.
#[test]
fn rotl_keeps_the_count_when_it_lives_in_the_destination() {
    let text = run_source("rotl-alias", "\
fn main() -> i64 {
    var x: i64 = 6;
    var k: i64 = 3;
    var i: i64 = 0;
    while i < 4 {
        x = rotl(x, k);
        k = k + 1;
        i = i + 1;
    }
    print(x);
    return 0;
}
");
    // rotl(6,3)=48, rotl(48,4)=768, rotl(768,5)=24576, rotl(24576,6)=1572864.
    assert_eq!(text.trim(), "1572864", "rotl lost its count when the count shared the target");
}

/// popcount into its own home, then into a fresh home, must both count correctly.
#[test]
fn popcount_targets_its_home_and_its_own_value() {
    let text = run_source("popcount-home", "\
fn main() -> i64 {
    var a: i64 = 255;
    var b: i64 = 0;
    b = popcount(a);
    print(b);
    a = popcount(a);
    print(a);
    b = popcount(a);
    print(b);
    return 0;
}
");
    // 255 has eight bits, so both first counts are 8; the next popcount of 8 is 1.
    assert_eq!(text.trim(), "8\n8\n1", "popcount produced the wrong counts");
}

/// mulhi is the signed high half of the full 128-bit product.
#[test]
fn mulhi_returns_the_signed_high_half() {
    let text = run_source("mulhi-high", "\
fn main() -> i64 {
    print(mulhi(4611686018427387904, 4));
    print(mulhi(-1, 1));
    print(mulhi(7, -3));
    print(mulhi(3, 5));
    return 0;
}
");
    assert_eq!(text.trim(), "1\n-1\n-1\n0", "mulhi produced the wrong high half");
}

/// abs returns the magnitude and wraps at i64::MIN like the machine NEG does.
#[test]
fn abs_returns_the_magnitude() {
    let text = run_source("abs-magnitude", "\
fn main() -> i64 {
    print(abs(-7));
    print(abs(7));
    print(abs(0));
    print(abs(-9223372036854775808));
    var x: i64 = -3;
    var total: i64 = 0;
    while x < 4 {
        total = total + abs(x);
        x = x + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "7\n7\n0\n-9223372036854775808\n12",
               "abs produced the wrong magnitude");
}

/// sign returns -1, 0 or 1 for a negative, zero or positive value.
#[test]
fn sign_returns_negative_zero_or_positive() {
    let text = run_source("sign-three-way", "\
fn main() -> i64 {
    print(sign(-5));
    print(sign(0));
    print(sign(5));
    print(sign(-9223372036854775808));
    var x: i64 = -2;
    var total: i64 = 0;
    while x < 3 {
        total = total * 10 + sign(x) + 2;
        x = x + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "-1\n0\n1\n-1\n11233",
               "sign produced the wrong three-way answer");
}

/// min picks the signed smaller of two values, including the i64 bounds.
#[test]
fn min_returns_the_signed_smaller() {
    let text = run_source("min-smaller", "\
fn main() -> i64 {
    print(min(3, 5));
    print(min(5, 3));
    print(min(-2, 2));
    print(min(2, -2));
    print(min(-9223372036854775808, 0));
    print(min(0, 9223372036854775807));
    var a: i64 = 9;
    var b: i64 = 4;
    var total: i64 = 0;
    while b > 0 {
        total = total + min(a, b);
        a = a - 2;
        b = b - 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "3\n3\n-2\n-2\n-9223372036854775808\n0\n10",
               "min produced the wrong smaller value");
}

/// max picks the signed larger of two values, including the i64 bounds.
#[test]
fn max_returns_the_signed_larger() {
    let text = run_source("max-larger", "\
fn main() -> i64 {
    print(max(3, 5));
    print(max(5, 3));
    print(max(-2, 2));
    print(max(2, -2));
    print(max(-9223372036854775808, 0));
    print(max(0, 9223372036854775807));
    var a: i64 = 1;
    var b: i64 = 4;
    var total: i64 = 0;
    while b > 0 {
        total = total + max(a, b);
        a = a + 2;
        b = b - 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "5\n5\n2\n2\n0\n9223372036854775807\n19",
               "max produced the wrong larger value");
}

/// clamp bounds a value on both sides and lets the outer bound win when lo > hi.
#[test]
fn clamp_bounds_both_sides() {
    let text = run_source("clamp-bounds", "\
fn main() -> i64 {
    print(clamp(-5, 0, 10));
    print(clamp(5, 0, 10));
    print(clamp(50, 0, 10));
    print(clamp(-9223372036854775808, -1, 1));
    print(clamp(9223372036854775807, -1, 1));
    print(clamp(7, 10, 0));
    var x: i64 = -3;
    var total: i64 = 0;
    while x < 4 {
        total = total + clamp(x, 0, 4);
        x = x + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "0\n5\n10\n-1\n1\n0\n6",
               "clamp produced the wrong bounded value");
}

/// pow is exponentiation by squaring with wrapping multiplies.
#[test]
fn pow_raises_to_integer_powers() {
    let text = run_source("pow-powers", "\
fn main() -> i64 {
    print(pow(2, 10));
    print(pow(2, 0));
    print(pow(0, 0));
    print(pow(0, 5));
    print(pow(-2, 3));
    print(pow(-2, 4));
    print(pow(3, -1));
    print(pow(2, 63));
    var e: i64 = 0;
    var total: i64 = 0;
    while e < 5 {
        total = total + pow(2, e);
        e = e + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "1024\n1\n1\n0\n-8\n16\n0\n-9223372036854775808\n31",
               "pow produced the wrong power");
}

/// gcd returns the non-negative greatest common divisor of the magnitudes.
#[test]
fn gcd_returns_the_greatest_common_divisor() {
    let text = run_source("gcd-divisor", "\
fn main() -> i64 {
    print(gcd(12, 18));
    print(gcd(18, 12));
    print(gcd(0, 5));
    print(gcd(5, 0));
    print(gcd(0, 0));
    print(gcd(-12, 18));
    print(gcd(-12, -18));
    print(gcd(-9223372036854775808, 0));
    var i: i64 = 1;
    var total: i64 = 0;
    while i < 7 {
        total = total + gcd(i, 12);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "6\n6\n5\n5\n0\n6\n6\n-9223372036854775808\n17",
               "gcd produced the wrong divisor");
}

/// str_eq compares NUL-terminated literals byte for byte.
#[test]
fn str_eq_compares_terminated_texts() {
    let text = run_source("str_eq-compare", "\
fn main() -> i64 {
    print(str_eq(\"abc\", \"abc\"));
    print(str_eq(\"abc\", \"abd\"));
    print(str_eq(\"\", \"\"));
    print(str_eq(\"\", \"a\"));
    print(str_eq(\"a\", \"ab\"));
    print(str_eq(\"ab\", \"a\"));
    print(str_eq(\"hello world\", \"hello world\"));
    var hits: i64 = 0;
    var i: i64 = 0;
    while i < 5 {
        if str_eq(\"node\", \"node\") {
            hits = hits + 1;
        }
        i = i + 1;
    }
    print(hits);
    return 0;
}
");
    assert_eq!(text.trim(), "1\n0\n1\n0\n0\n0\n1\n5",
               "str_eq produced the wrong answer");
}

/// lcm returns the non-negative least common multiple of the magnitudes.
#[test]
fn lcm_returns_the_least_common_multiple() {
    let text = run_source("lcm-multiple", "\
fn main() -> i64 {
    print(lcm(4, 6));
    print(lcm(6, 4));
    print(lcm(0, 5));
    print(lcm(5, 0));
    print(lcm(0, 0));
    print(lcm(-4, 6));
    print(lcm(-4, -6));
    print(lcm(-9223372036854775808, 0));
    print(lcm(-9223372036854775808, 1));
    var i: i64 = 1;
    var total: i64 = 0;
    while i < 7 {
        total = total + lcm(i, 6);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "12\n12\n0\n0\n0\n12\n12\n0\n-9223372036854775808\n66",
               "lcm produced the wrong multiple");
}

/// isqrt returns the floor of the integer square root.
#[test]
fn isqrt_returns_the_floor_square_root() {
    let text = run_source("isqrt-floor", "\
fn main() -> i64 {
    print(isqrt(0));
    print(isqrt(1));
    print(isqrt(2));
    print(isqrt(3));
    print(isqrt(4));
    print(isqrt(15));
    print(isqrt(16));
    print(isqrt(17));
    print(isqrt(1000000000000));
    print(isqrt(9223372036854775807));
    print(isqrt(8999999994000000000));
    print(isqrt(4503599761588224));
    print(isqrt(3037000499 * 3037000499 - 1));
    print(isqrt(-1));
    print(isqrt(-9223372036854775808));
    var i: i64 = 1;
    var total: i64 = 0;
    while i < 10 {
        total = total + isqrt(i);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "0\n1\n1\n1\n2\n3\n4\n4\n1000000\n3037000499\n2999999998\n67108864\n3037000498\n0\n0\n16",
               "isqrt produced the wrong root");
}

/// rotr rotates right, masking the count to six bits.
#[test]
fn rotr_rotates_right_and_masks_the_count() {
    let text = run_source("rotr-right", "\
fn main() -> i64 {
    print(rotr(1, 1));
    print(rotr(1, 4));
    print(rotr(6, 3));
    print(rotr(12345, 0));
    print(rotr(12345, 64));
    print(rotr(-1, 7));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 5 {
        total = total + rotr(1, i);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "-9223372036854775808\n1152921504606846976\n-4611686018427387904\n12345\n12345\n-1\n-1152921504606846975",
               "rotr produced the wrong rotation");
}

/// str_cmp orders NUL-terminated literals byte by byte.
#[test]
fn str_cmp_orders_terminated_texts() {
    let text = run_source("str_cmp-order", "\
fn main() -> i64 {
    print(str_cmp(\"abc\", \"abc\"));
    print(str_cmp(\"abc\", \"abd\"));
    print(str_cmp(\"abd\", \"abc\"));
    print(str_cmp(\"\", \"\"));
    print(str_cmp(\"\", \"a\"));
    print(str_cmp(\"a\", \"\"));
    print(str_cmp(\"a\", \"ab\"));
    print(str_cmp(\"ab\", \"a\"));
    print(str_cmp(\"A\", \"a\"));
    print(str_cmp(\"z\", \"a\"));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 3 {
        total = total + str_cmp(\"b\", \"a\");
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "0\n-1\n1\n0\n-1\n1\n-1\n1\n-1\n1\n3",
               "str_cmp produced the wrong order");
}

/// str_len measures a variable-held text with the inline repne walk; a
/// literal argument folds away, so the test must hold the text in a variable.
#[test]
fn str_len_measures_variable_texts() {
    let text = run_source("str-len-variable", "\
fn main() -> i64 {
    var s: i64 = \"the quick brown fox\";
    var empty: i64 = \"\";
    print(str_len(s));
    print(str_len(empty));
    var total: i64 = 0;
    var i: i64 = 0;
    while i < 3 {
        total = total + str_len(s);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "19\n0\n57",
               "str_len produced the wrong length");
}

/// str_eq and str_cmp save and restore the rdi home in push order: a live
/// variable homed in rdi must survive the calls untouched.
#[test]
fn str_compares_keep_rdi_homes_alive() {
    let text = run_source("str-eq-cmp-rdi", "\
fn main() -> i64 {
    var a: i64 = 1;
    var b: i64 = 2;
    var c: i64 = 3;
    var d: i64 = 4;
    var e: i64 = 5;
    var victim: i64 = 66;
    a = a + 1;
    b = b + 1;
    c = c + 1;
    d = d + 1;
    e = e + 1;
    var r: i64 = str_eq(\"x\", \"x\");
    print(victim);
    print(a);
    print(b);
    print(c);
    print(d);
    print(e);
    print(str_cmp(\"ab\", \"b\"));
    return 0;
}
");
    assert_eq!(text.trim(), "66\n2\n3\n4\n5\n6\n-1",
               "a home register was corrupted across a str_eq or str_cmp call");
}

/// Saturating arithmetic clamps at the i64 bounds instead of wrapping.
#[test]
fn saturating_arithmetic_clamps_at_the_bounds() {
    let text = run_source("saturating-bounds", "\
fn main() -> i64 {
    print(saturating_add(9223372036854775807, 1));
    print(saturating_add(-9223372036854775808, -1));
    print(saturating_add(2, 3));
    print(saturating_add(-2, -3));
    print(saturating_sub(-9223372036854775808, 1));
    print(saturating_sub(9223372036854775807, -1));
    print(saturating_sub(2, 3));
    print(saturating_sub(-2, -3));
    print(saturating_mul(9223372036854775807, 2));
    print(saturating_mul(-9223372036854775808, 2));
    print(saturating_mul(-9223372036854775808, -1));
    print(saturating_mul(6, 7));
    print(saturating_mul(-6, 7));
    return 0;
}
");
    assert_eq!(text.trim(), "9223372036854775807\n-9223372036854775808\n5\n-5\n-9223372036854775808\n9223372036854775807\n-1\n1\n9223372036854775807\n-9223372036854775808\n9223372036854775807\n42\n-42",
               "saturating arithmetic produced the wrong bound");
}

/// saturating_abs answers MAX for i64::MIN, where abs wraps to MIN.
#[test]
fn saturating_abs_clamps_the_minimum() {
    let text = run_source("saturating-abs", "\
fn main() -> i64 {
    print(saturating_abs(0));
    print(saturating_abs(5));
    print(saturating_abs(-5));
    print(saturating_abs(-9223372036854775808));
    print(saturating_abs(9223372036854775807));
    var i: i64 = -3;
    var total: i64 = 0;
    while i < 4 {
        total = total + saturating_abs(i);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "0\n5\n5\n9223372036854775807\n9223372036854775807\n12",
               "saturating_abs produced the wrong magnitude");
}

/// abs_diff answers |a - b| without wrapping at the i64 edges; the one case
/// that cannot fit in i64, |MIN - MAX|, answers the u64 pattern -1.
#[test]
fn abs_diff_answers_the_exact_magnitude() {
    let text = run_source("abs-diff", "\
fn main() -> i64 {
    print(abs_diff(5, 3));
    print(abs_diff(3, 5));
    print(abs_diff(-5, -3));
    print(abs_diff(0, 0));
    print(abs_diff(-9223372036854775808, 9223372036854775807));
    var i: i64 = 1;
    var total: i64 = 0;
    while i < 6 {
        total = total + abs_diff(i, 3);
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "2\n2\n2\n0\n-1\n6",
               "abs_diff produced the wrong magnitude");
}

/// saturating_div never traps: a zero divisor answers 0 and MIN / -1 answers
/// MAX; every other pair agrees with the truncating `/`.
#[test]
fn saturating_div_never_traps_or_overflows() {
    let text = run_source("saturating-div", "\
fn main() -> i64 {
    print(saturating_div(7, 2));
    print(saturating_div(-7, 2));
    print(saturating_div(7, -2));
    print(saturating_div(-9223372036854775808, -1));
    print(saturating_div(-9223372036854775808, 2));
    print(saturating_div(9223372036854775807, -1));
    print(saturating_div(5, 0));
    print(saturating_div(0, 5));
    return 0;
}
");
    assert_eq!(text.trim(), "3\n-3\n-3\n9223372036854775807\n-4611686018427387904\n-9223372036854775807\n0\n0",
               "saturating_div produced the wrong quotient");
}

/// str_chr answers the first occurrence's index, -1 when absent; a NUL search
/// byte finds the terminator and the byte masks to 0-255.
#[test]
fn str_chr_finds_the_first_occurrence() {
    let text = run_source("str-chr", "\
fn main() -> i64 {
    print(str_chr(\"hello\", 108));
    print(str_chr(\"hello\", 104));
    print(str_chr(\"hello\", 120));
    print(str_chr(\"\", 104));
    print(str_chr(\"hello\", 0));
    print(str_chr(\"hello\", 356));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 8 {
        total = total + str_chr(\"banana\", 97 + (i & 1));
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "2\n0\n-1\n-1\n5\n-1\n4",
               "str_chr produced the wrong index");
}

/// str_str answers the first occurrence's index, -1 when absent; an empty sub
/// answers 0 and a sub longer than the text is always absent.
#[test]
fn str_str_finds_the_first_occurrence() {
    let text = run_source("str-str", "\
fn main() -> i64 {
    print(str_str(\"hello\", \"ell\"));
    print(str_str(\"hello\", \"hello\"));
    print(str_str(\"hello\", \"x\"));
    print(str_str(\"hello\", \"\"));
    print(str_str(\"\", \"a\"));
    print(str_str(\"\", \"\"));
    print(str_str(\"hello\", \"hello world\"));
    print(str_str(\"aaa\", \"aa\"));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 4 {
        total = total + str_str(\"the quick brown fox jumps over the lazy dog\", \"lazy\");
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "1\n0\n-1\n0\n-1\n0\n-1\n0\n140",
               "str_str produced the wrong index");
}
/// str_rchr answers the last occurrence's index, -1 when absent; a NUL search byte finds the terminator and answers the length; the byte masks to 0-255.
#[test]
fn str_rchr_finds_the_last_occurrence() {
    let text = run_source("str-rchr", "\
fn main() -> i64 {
    print(str_rchr(\"hello\", 108));
    print(str_rchr(\"hello\", 104));
    print(str_rchr(\"hello\", 120));
    print(str_rchr(\"\", 104));
    print(str_rchr(\"hello\", 0));
    print(str_rchr(\"hello\", 356));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 4 {
        total = total + str_rchr(\"banana\", 97 + (i & 1));
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "3\n0\n-1\n-1\n5\n-1\n10",
               "str_rchr produced the wrong index");
}

/// str_starts_with answers 1 when the text begins with the prefix; an empty prefix always matches and a prefix longer than the text never does.
#[test]
fn str_starts_with_answers_the_prefix_check() {
    let text = run_source("str-starts-with", "\
fn main() -> i64 {
    print(str_starts_with(\"hello\", \"hello\"));
    print(str_starts_with(\"hello\", \"\"));
    print(str_starts_with(\"hello\", \"he\"));
    print(str_starts_with(\"hello\", \"hex\"));
    print(str_starts_with(\"hello\", \"hello world\"));
    print(str_starts_with(\"\", \"\"));
    print(str_starts_with(\"\", \"a\"));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 4 {
        total = total + str_starts_with(\"mississippi\", \"miss\");
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "1\n1\n1\n0\n0\n1\n0\n4",
               "str_starts_with produced the wrong answer");
}

/// str_ends_with answers 1 when the text ends with the suffix; an empty suffix always matches and a suffix longer than the text never does.
#[test]
fn str_ends_with_answers_the_suffix_check() {
    let text = run_source("str-ends-with", "\
fn main() -> i64 {
    print(str_ends_with(\"hello\", \"hello\"));
    print(str_ends_with(\"hello\", \"\"));
    print(str_ends_with(\"hello\", \"llo\"));
    print(str_ends_with(\"hello\", \"llox\"));
    print(str_ends_with(\"hello\", \"hello world\"));
    print(str_ends_with(\"\", \"\"));
    print(str_ends_with(\"\", \"a\"));
    print(str_ends_with(\"hello\", \"hell\"));
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 4 {
        total = total + str_ends_with(\"mississippi\", \"ippi\");
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    assert_eq!(text.trim(), "1\n1\n1\n0\n0\n1\n0\n0\n4",
               "str_ends_with produced the wrong answer");
}

/// Array parameters pass the caller array by reference: the callee reads and
/// writes the caller's elements, recursion shares one array, and a scalar
/// argument or a size mismatch is refused (E3018).
#[test]
fn array_parameters_share_the_caller_array_by_reference() {
    let text = run_source("array-params", "\

fn fill(a: [4]i64, base: i64) -> i64 {
    var i: i64 = 0;
    while i < 4 {
        a[i] = base + i;
        i = i + 1;
    }
    return a[3];
}

fn total(a: [4]i64) -> i64 {
    var i: i64 = 0;
    var sum: i64 = 0;
    while i < 4 {
        sum = sum + a[i];
        i = i + 1;
    }
    return sum;
}

fn recurse(a: [4]i64, depth: i64) -> i64 {
    if depth > 0 {
        a[depth - 1] = a[depth - 1] * 2;
        recurse(a, depth - 1);
    }
    return 0;
}

fn main() -> i64 {
    var a: [4]i64 = [0, 0, 0, 0];
    print(fill(a, 10));
    print(total(a));
    recurse(a, 4);
    print(total(a));
    print(a[0]);
    return 0;
}
");
    assert_eq!(text.trim(), "13\n46\n92\n20",
               "array parameters produced the wrong element values");
}

/// Recursive quicksort over a shared array - the workload ADR-355 proved
/// unwritable before array parameters existed. The partition reorders the
/// caller's elements across two levels of recursion and the final weighted
/// total pins the sorted order.
#[test]
fn recursive_quicksort_shares_one_array_across_calls() {
    let text = run_source("quicksort", "\
fn partition(a: [8]i64, lo: i64, hi: i64) -> i64 {
    var pivot: i64 = a[hi];
    var i: i64 = lo - 1;
    var j: i64 = lo;
    while j < hi {
        if a[j] <= pivot {
            i = i + 1;
            var t: i64 = a[i];
            a[i] = a[j];
            a[j] = t;
        }
        j = j + 1;
    }
    var t2: i64 = a[i + 1];
    a[i + 1] = a[hi];
    a[hi] = t2;
    return i + 1;
}

fn quicksort(a: [8]i64, lo: i64, hi: i64) -> i64 {
    if lo < hi {
        var p: i64 = partition(a, lo, hi);
        quicksort(a, lo, p - 1);
        quicksort(a, p + 1, hi);
    }
    return 0;
}

fn main() -> i64 {
    var a: [8]i64 = [5, 3, 8, 1, 7, 2, 6, 4];
    quicksort(a, 0, 7);
    var i: i64 = 0;
    var total: i64 = 0;
    while i < 8 {
        total = total + a[i] * (i + 1);
        i = i + 1;
    }
    print(total);
    print(a[0] * 10 + a[7]);
    return 0;
}
");
    assert_eq!(text.trim(), "204\n18",
               "quicksort over a shared array produced the wrong order");
}

/// A rotate whose count names the assignment destination must read the
/// destination's original value: the value parks on the stack while the
/// count is read, never in the destination (the clobber fed rotl a count
/// of the or-result instead of the variable).
#[test]
fn rotate_into_a_named_count_reads_the_original_value() {
    let text = run_source("rotate-count-dest", "\
fn main() -> i64 {
    var v0: i64 = 3;
    var v2: i64 = 7;
    var d1: i64 = 2;
    var x1: i64 = 16;
    v0 = rotl((0 || v2), v0);
    d1 = rotr(x1, d1);
    print(v0);
    print(d1);
    return 0;
}
");
    assert_eq!(text.trim(), "8\n4",
               "a rotate whose count names its destination read a clobbered value");
}

/// A saturating_sub whose second argument is a literal shift must not
/// clobber its first argument's register when the first was already
/// evaluated into rax; the old leaf-shape guard accepted a shift the
/// leaf lowering then refused, and the fallback overwrote rax.
#[test]
fn saturating_sub_of_a_literal_shift_keeps_both_operands() {
    let text = run_source("satsub-shift", "\
fn main() -> i64 {
    var v2: i64 = 6;
    var v3: i64 = 799875;
    if 0 {
    } else {
        v3 = (v3 - saturating_sub(0, (v2 << 0)));
    }
    print(v3);
    return 0;
}
");
    assert_eq!(text.trim(), "799881",
               "saturating_sub lost its first operand to the shift lowering");
}

#[test]
fn array_parameter_arguments_are_checked() {
    let source = "fn f(a: [2]i64) -> i64 { return a[0]; }\nfn main() -> i64 { var x: [3]i64 = [1, 2, 3]; return f(x); }";
    let error = compile_error_of(source);
    assert_eq!(error.code, "E3018", "a size mismatch must be refused");
    let source = "fn f(a: [2]i64) -> i64 { return a[0]; }\nfn main() -> i64 { return f(7); }";
    let error = compile_error_of(source);
    assert_eq!(error.code, "E3018", "a scalar argument must be refused");
}

#[test]
fn a_loop_with_a_break_still_exits_at_the_right_iteration() {
    let text = run_source("break-guard", "\
fn main() -> i64 {
    var i: i64 = 0;
    var t: i64 = 0;
    while i < 10 {
        if i == 3 {
            break;
        }
        t = t + i;
        i = i + 1;
    }
    print(t);
    print(i);
    return 0;
}
");
    assert_eq!(text.trim(), "3\n3", "a duplicated body ignored the early exit");
}

/// `3 < x` puts the literal on the left, which x86 cannot compare directly; the
/// relation must be mirrored rather than read as `x < 3`.
#[test]
fn a_literal_on_the_left_keeps_its_relation() {
    let text = run_source("literal-left", "\
fn main() -> i64 {
    var x: i64 = 5;
    var n: i64 = 0 - 5;
    var t: i64 = 0;
    if 3 < x { t = t + 1; }
    if 3 < n { t = t + 10; }
    if 5 == x { t = t + 100; }
    if 0 <= x { t = t + 1000; }
    print(t);
    return 0;
}
");
    // 3 < 5 holds, 3 < -5 fails, 5 == 5 holds, 0 <= 5 holds.
    assert_eq!(text.trim(), "1101", "a literal-first relation was inverted");
}

/// An element compared against a named value has no register-register shortcut;
/// it must still emit a real comparison instead of falling through.
#[test]
fn an_element_compared_with_a_name_jumps_correctly() {
    let text = run_source("index-name", "\
fn main() -> i64 {
    var a: [3]i64 = [10, 20, 30];
    var x: i64 = 25;
    var t: i64 = 0;
    var i: i64 = 0;
    while i < 3 {
        if a[i] < x { t = t + i + 1; }
        i = i + 1;
    }
    print(t);
    return 0;
}
");
    // Only a[0]=10 and a[1]=20 are below 25, contributing 1 and 2.
    assert_eq!(text.trim(), "3", "an element-to-name compare did not jump");
}

/// An element of one array compared with an element of another exercises the
/// general two-expression fallback.
#[test]
fn two_element_expressions_compare_correctly() {
    let text = run_source("index-index", "\
fn main() -> i64 {
    var a: [3]i64 = [5, 10, 15];
    var b: [3]i64 = [8, 8, 8];
    var t: i64 = 0;
    var i: i64 = 0;
    while i < 3 {
        if a[i] < b[i] { t = t + 1; }
        if a[i] >= b[i] { t = t + 10; }
        i = i + 1;
    }
    print(t);
    return 0;
}
");
    // a[0]=5<a[0]... 5<8 holds (+1), 10<8 fails, 15<8 fails; 5>=8 fails,
    // 10>=8 holds (+10), 15>=8 holds (+10): total 21.
    assert_eq!(text.trim(), "21", "two element expressions did not compare correctly");
}

/// SPEC.md line 112: a comparison yields 0 or 1 and is usable as an integer.
/// Before this test the relation leaked its right operand into the assignment.
#[test]
fn a_comparison_used_as_a_value_yields_one_or_zero() {
    let text = run_source("compare-value", "\
fn main() -> i64 {
    var x: i64 = 5;
    var below: i64 = x < 6;
    var above: i64 = x > 6;
    var equal: i64 = x == 5;
    var different: i64 = x != 5;
    print(below);
    print(above);
    print(equal);
    print(different);
    print(x < 6);
    print((x < 6) + (x > 6));
    return 0;
}
");
    assert_eq!(text.trim(), "1\n0\n1\n0\n1\n1",
               "a comparison did not yield 0 or 1 as an integer");
}

/// SPEC.md line 113: `&&` and `||` short-circuit and yield 0 or 1.
#[test]
fn logical_operators_yield_one_or_zero_when_used_as_values() {
    let text = run_source("logic-value", "\
fn main() -> i64 {
    var x: i64 = 5;
    var n: i64 = 0 - 2;
    var both: i64 = x > 3 && x < 9;
    var partial: i64 = x > 3 && n > 9;
    var either: i64 = x > 30 || n < 9;
    var neither: i64 = x > 30 || n > 9;
    print(both);
    print(partial);
    print(either);
    print(neither);
    print(x > 30 || x > 3);
    return 0;
}
");
    assert_eq!(text.trim(), "1\n0\n1\n0\n1",
               "a logical operator did not yield 0 or 1 as a value");
}

/// Short-circuiting must not evaluate the right side once the left decides.
#[test]
fn logical_operators_short_circuit() {
    let text = run_source("logic-short", "\
fn noisy(v: i64) -> i64 {
    print(v);
    return v;
}
fn main() -> i64 {
    var t: i64 = 0;
    if 0 != 0 && noisy(7) != 0 { t = t + 1; }
    if 1 != 0 || noisy(9) != 0 { t = t + 10; }
    print(t);
    return 0;
}
");
    // Neither call may run: the first body is skipped and only the second runs.
    assert_eq!(text.trim(), "10", "a short-circuit evaluated the right side anyway");
}

/// Magic-multiply division must truncate toward zero for both signs. The
/// multiplier for a divisor whose magic is below i64::MIN wraps to a positive
/// pattern, which used to add the dividend twice with the add-shift correction.
#[test]
fn division_and_remainder_by_constant_divisors_truncate() {
    let text = run_source("magic-division", "\
fn main() -> i64 {
    var cases: [8]i64 = [0; 8];
    cases[0] = 7 / 5;
    cases[1] = (0 - 7) / 5;
    cases[2] = 7 % 5;
    cases[3] = (0 - 7) % 5;
    cases[4] = 1000 / 3;
    cases[5] = (0 - 1000) / 3;
    cases[6] = 1000 % 3;
    cases[7] = (0 - 1000) % 3;
    var i: i64 = 0;
    while i < 8 {
        print(cases[i]);
        i = i + 1;
    }
    return 0;
}
");
    // Truncation toward zero: -7/5 = -1 with remainder -2, -1000/3 = -333 with -1.
    assert_eq!(text.trim(), "1\n-1\n2\n-2\n333\n-333\n1\n-1",
               "constant division did not truncate toward zero");
}

/// Every divisor's magic is exercised through a loop so the compiler cannot
/// fold the arithmetic into literals.
#[test]
fn division_in_a_loop_matches_truncating_arithmetic() {
    let text = run_source("magic-loop", "\
fn main() -> i64 {
    var total: i64 = 0;
    var i: i64 = 0 - 60;
    while i < 61 {
        total = total + i / 5;
        total = total + i % 7;
        i = i + 1;
    }
    print(total);
    return 0;
}
");
    // Reference: sum(trunc(i/5) + trunc(i%7) for i in -60..=60).
    let mut want = 0i64;
    for value in -60..=60 {
        want += value / 5 + value % 7;
    }
    assert_eq!(text.trim(), want.to_string(), "the loop totals disagree");
}

/// The destination of an in-place multiply must not be written before the other
/// operand reads it. `v2 = 5 * (7 & v2)` used to materialise 5 into v2's home
/// first, so the guarded read saw 5 instead of v2.
#[test]
fn an_in_place_multiply_keeps_the_operand_it_still_reads() {
    let text = run_source("multiply-alias", "\
fn main() -> i64 {
    var one: i64 = 1;
    var v2: i64 = 100;
    v2 = one / 65537;
    print(v2);
    v2 = 5 * (7 & v2);
    print(v2);
    return 0;
}
");
    assert_eq!(text.trim(), "0\n0", "the multiply read the clobbered destination");
}

/// The generic fallback parks the left operand in rcx, which a division inside the
/// right operand also uses.
#[test]
fn a_division_inside_a_compound_operand_keeps_the_parked_side() {
    let text = run_source("rcx-parked", "\
fn main() -> i64 {
    var v0: i64 = 4096;
    var v3: i64 = 0;
    var v4: i64 = 0 - 7;
    var v1: i64 = (((v0 / 7) ^ (2147483647 >> 70)) - (13 * ((3 - v4) + (v3 / 11))));
    print(v1);
    return 0;
}
");
    // 4096/7 = 585, 2147483647 >> 6 = 33554431, 585 ^ that = 33553846,
    // 13 * (10 + 0) = 130, so the total is 33553716.
    assert_eq!(text.trim(), "33553716", "the parked left side was clobbered by a division");
}

/// A shift inside the operand overwrites rcx, so the shift lowerer must keep the
/// value it holds in another register across the nested evaluation.
#[test]
fn a_shift_inside_an_operand_keeps_the_outer_value() {
    let text = run_source("shift-nested", "\
fn main() -> i64 {
    var v0: i64 = 0;
    var v1: i64 = 0 - 7;
    var v4: i64 = ((v1 * ((v0 << 64) - (11 << 0))) << 70);
    print(v4);
    return 0;
}
");
    // (0 << 64) - 11 = -11; -7 * -11 = 77; 77 << 6 = 4928.
    assert_eq!(text.trim(), "4928", "a nested shift clobbered the outer value");
}

#[test]
fn exit_stops_the_program_with_its_code() {
    // `exit` had no lowering arm at all: the call fell through to a user
    // function named `exit`, so the artifact carried a fixup to "fn.exit" that
    // no target could resolve.
    let folder = scratch("exit-code");
    let path = folder.join("quit.crn");
    std::fs::write(&path, "fn main() -> i64 {\n    print(1);\n    exit(3);\n    return 0;\n}\n").unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    assert_eq!(output.status.code(), Some(3), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "1\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn multifile_import_supports_diamond_and_check_json() {
    let folder = scratch("multifile-import");
    let shared = folder.join("shared.crn");
    let left = folder.join("left.crn");
    let right = folder.join("right.crn");
    let main_file = folder.join("main.crn");
    std::fs::write(&shared, "const BASE: i64 = 10;\nfn add_base(x: i64) -> i64 { return x + BASE; }\n").unwrap();
    std::fs::write(&left, "import \"shared.crn\";\nfn from_left(x: i64) -> i64 { return add_base(x) * 2; }\n").unwrap();
    std::fs::write(&right, "import \"shared.crn\";\nfn from_right(x: i64) -> i64 { return add_base(x) + 3; }\n").unwrap();
    std::fs::write(
        &main_file,
        "import \"left.crn\";\nimport \"right.crn\";\nfn main() -> i64 {\n    print(from_left(5));\n    print(from_right(5));\n    return 0;\n}\n",
    ).unwrap();
    let check = std::process::Command::new(binary())
        .arg("check").arg(&main_file).arg("--json")
        .output().expect("run check --json");
    assert!(check.status.success(), "check --json failed: {}", String::from_utf8_lossy(&check.stdout));
    let output = std::process::Command::new(binary())
        .arg("run").arg(&main_file)
        .output().expect("run main.crn");
    assert!(output.status.success(), "run failed: {}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "30\n18\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn multifile_import_reports_errors_where_they_were_written() {
    let folder = scratch("multifile-locations");
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write("library.crn", "// library\nfn helper(x: i64) -> i64 {\n    return x + 1;\n}\n");
    write("typo.crn", "import \"library.crn\"; // first\n\nfn typo() -> i64 {\n    return nope;\n}");
    write("syntax.crn", "fn broken() -> i64 {\n    return 1 +;\n}\n");
    write("in_main.crn", "import \"library.crn\";\nfn main() -> i64 {\n    return missing;\n}\n");
    write("late_import.crn", "fn main() -> i64 { return 0; }\nimport \"library.crn\";\nfn after() -> i64 { return missing; }");
    write("in_library.crn", "import \"typo.crn\";\nfn main() -> i64 { return typo(); }\n");
    write("in_syntax.crn", "import \"library.crn\";\nimport \"syntax.crn\";\nfn main() -> i64 { return 0; }\n");
    for (main, file, line, column, end_column) in [
        ("in_main.crn", "in_main.crn", 3, 12, 19),
        ("late_import.crn", "late_import.crn", 3, 28, 35),
        ("in_library.crn", "typo.crn", 4, 12, 16),
        ("in_syntax.crn", "syntax.crn", 3, 1, 2),
    ] {
        let output = std::process::Command::new(binary())
            .arg("check").arg(folder.join(main)).arg("--json").output().unwrap();
        let report = String::from_utf8_lossy(&output.stdout).into_owned();
        let path = cairn_rs::diagnostics::json_string(&folder.join(file).to_string_lossy());
        let expected = format!(
            "\"path\": {path},\n      \"line\": {line},\n      \"column\": {column},\n      \"end_line\": {line},\n      \"end_column\": {end_column},");
        assert!(report.contains(&expected), "{main}: wanted {expected} in {report}");
    }
    // The build line carries the byte offset in the file the error is in.
    let text = std::fs::read_to_string(folder.join("in_main.crn")).unwrap();
    let output = std::process::Command::new(binary())
        .arg("build").arg(folder.join("in_main.crn")).output().unwrap();
    let report = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(report.trim_end().ends_with(&format!(",{}]", text.find("missing").unwrap())), "{report}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn multifile_import_rejects_cycles_and_missing_files() {
    let folder = scratch("multifile-errors");
    let a = folder.join("a.crn");
    let b = folder.join("b.crn");
    std::fs::write(&a, "import \"b.crn\";\nfn main() -> i64 { return 0; }\n").unwrap();
    std::fs::write(&b, "import \"a.crn\";\nfn helper() -> i64 { return 1; }\n").unwrap();
    let cycle = std::process::Command::new(binary())
        .arg("check").arg(&a).arg("--json")
        .output().expect("check cycle");
    assert!(!cycle.status.success(), "cycle should fail");
    let cycle_out = String::from_utf8_lossy(&cycle.stdout);
    assert!(cycle_out.contains("circular import"), "unexpected cycle output: {cycle_out}");

    let missing = folder.join("missing_main.crn");
    std::fs::write(&missing, "import \"nope.crn\";\nfn main() -> i64 { return 0; }\n").unwrap();
    let miss = std::process::Command::new(binary())
        .arg("check").arg(&missing).arg("--json")
        .output().expect("check missing");
    assert!(!miss.status.success(), "missing import should fail");
    let miss_out = String::from_utf8_lossy(&miss.stdout);
    assert!(miss_out.contains("cannot read imported file"), "unexpected missing output: {miss_out}");
    let _ = std::fs::remove_dir_all(&folder);
}
