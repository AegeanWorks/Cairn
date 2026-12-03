//! Range-proven math builtins: when a builtin argument is a literal, a value
//! masked by a non-negative literal, or a sum of such values, the generator
//! proves the argument non-negative with an upper bound and drops the abs and
//! sign machinery; two operands under 2^32 also divide in 32 bits. The shapes
//! are emitted in both pipelines (the proof lives in the generator, not the
//! optimiser), so the check is differential: the compiled executable must
//! reproduce hand-derived totals with and without `--no-optimize`.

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
    let folder = std::env::temp_dir().join(format!("cairn-ranges-{}-{}", std::process::id(), name));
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
fn masked_builtin_arguments_take_the_proven_paths() {
    // seed = 0x0005005B + argc(), and the test runner invokes the executable
    // bare, so argc() is 1 (the program name) and every value below is
    // hand-derived: seed = 327772, seed & 65535 = 92, seed >> 16 = 5,
    // seed & 255 = 92, seed >> 8 & 255 = 0, seed >> 4 & 15 = 5, seed2 = 125,
    // (125 >> 2) & 31 = 31. The expectations:
    // gcd(93, 6) = 3, lcm(93, 1) = 93, pow(3, 5) = 243,
    // isqrt(327772) = 572 (572^2 = 327184, 573^2 = 328329),
    // gcd(12, 18) = 6, lcm(12, 18) = 36, gcd(-12, 18) = 6, lcm(-12, 18) = 36,
    // pow(2, 15) = 32768, pow(7, 0) = 1, pow(0, 0) = 1, pow(5, 1) = 5,
    // pow(2, 31) = 2147483648 (a proven but 5-bit exponent keeps the loop),
    // isqrt(999999) = 999, isqrt(1000000) = 1000, isqrt(0) = 0.
    // Total: 3 + 93 + 243 + 572 + 6 + 36 + 6 + 36 + 32768 + 1 + 1 + 5
    //        + 2147483648 + 999 + 1000 + 0 = 2147519417.
    let source = r#"fn main() -> i64 {
    var seed: i64 = 327771 + argc();
    var seed2: i64 = 124 + argc();
    var acc: i64 = 0;
    acc = acc + gcd((seed & 65535) + 1, (seed >> 16 & 65535) + 1);
    acc = acc + lcm((seed & 255) + 1, (seed >> 8 & 255) + 1);
    acc = acc + pow(3, (seed >> 4) & 15);
    acc = acc + isqrt(seed & 4611686018427387903);
    acc = acc + pow(2, (seed2 >> 2) & 31);
    acc = acc + gcd(12, 18);
    acc = acc + lcm(12, 18);
    acc = acc + gcd(-12, 18);
    acc = acc + lcm(-12, 18);
    acc = acc + pow(2, 15);
    acc = acc + pow(7, 0);
    acc = acc + pow(0, 0);
    acc = acc + pow(5, argc());
    acc = acc + isqrt(999999);
    acc = acc + isqrt(1000000);
    acc = acc + isqrt(0);
    print(acc);
    return 0;
}
"#;
    run_both(source, "masked-builtins", "2147519417\n");
}
