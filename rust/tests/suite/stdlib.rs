//! M5c: the user standard library package in `lib/std` (ADR-742).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn std_path() -> String {
    root().join("lib").join("std").to_string_lossy().replace('\\', "/")
}

fn consumer_manifest() -> String {
    format!(
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\n\n\
         [dependencies]\nstd = {{ path = \"{}\" }}\n",
        std_path()
    )
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-stdlib-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_consumer(name: &str, main: &str, optimize: bool) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    std::fs::write(folder.join("cairn.toml"), consumer_manifest()).unwrap();
    std::fs::write(folder.join("main.crn"), main).unwrap();
    let mut command = std::process::Command::new(binary());
    command.arg("run").arg(folder.join("main.crn"));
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

fn assert_both(name: &str, main: &str, expected: &str) {
    let (code, stdout, stderr) = run_consumer(&format!("{name}-opt"), main, true);
    assert_eq!(code, Some(0), "optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_consumer(&format!("{name}-raw"), main, false);
    assert_eq!(code, Some(0), "unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

fn first_error_code(name: &str, main: &str) -> (String, String) {
    let folder = scratch(name);
    std::fs::write(folder.join("cairn.toml"), consumer_manifest()).unwrap();
    std::fs::write(folder.join("main.crn"), main).unwrap();
    let output = std::process::Command::new(binary())
        .arg("check")
        .arg(folder.join("main.crn"))
        .arg("--json")
        .output()
        .expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.contains("\"ok\": true") {
        return ("ok".to_string(), text);
    }
    let code = match text.find("\"code\": \"") {
        Some(start) => text[start + 9..].chars().take_while(|c| *c != '"').collect(),
        None => format!("no-code: {text}"),
    };
    let message = match text.find("\"message\": \"") {
        Some(start) => text[start + 12..].chars().take_while(|c| *c != '"').collect(),
        None => String::new(),
    };
    (code, message)
}

#[test]
fn the_stdlib_package_is_a_valid_package() {
    let dir = root().join("lib").join("std");
    let manifest = cairn_rs::manifest::load_manifest(&dir.join("cairn.toml"))
        .expect("lib/std/cairn.toml parses");
    assert_eq!(manifest.name, "std");
    assert_eq!(manifest.version, "0.1.0");
    assert!(manifest.dependencies.is_empty());
    for file in ["std.crn", "scalar.crn", "num.crn", "outcome.crn", "bytes.crn", "sync.crn"] {
        assert!(dir.join(file).is_file(), "the stdlib must include {file}");
    }
}

#[test]
fn a_program_uses_the_stdlib_as_a_path_dependency() {
    let main = "use std::num::is_even;\n\
        fn main() -> i64 {\n\
            print(std::scalar::max_of(3, 7));\n\
            print_float(std::scalar::clamp_of(2.5, 0.0, 2.0));\n\
            print(is_even(10));\n\
            print(is_even(7));\n\
            print(std::num::div_ceil(7, 2));\n\
            print(std::num::div_floor(0 - 7, 2));\n\
            let ok: Outcome = Ok(9);\n\
            print(std::outcome::unwrap_or(ok, 0));\n\
            let bad: Outcome = Err(5);\n\
            print(std::outcome::code_or(bad, 0));\n\
            print(std::outcome::is_ok(bad));\n\
            print(std::bytes::is_blank(b\"  \\t\"));\n\
            print(std::bytes::trim_span_len(b\"  hi \\n\"));\n\
            return 0;\n\
        }";
    assert_both(
        "stdlib-consumer",
        main,
        "7\n2.000000\n1\n0\n4\n-4\n9\n5\n0\n1\n2\n",
    );
}

#[test]
fn generic_helpers_instantiate_for_several_scalar_types() {
    let main = "fn main() -> i64 {\n\
            print(std::scalar::max_of(3, 7));\n\
            print(std::scalar::min_of(3, 7));\n\
            print(std::scalar::clamp_of(12, 0, 10));\n\
            print_float(std::scalar::max_of(1.5, 0.5));\n\
            print_float(std::scalar::min_of(1.5, 0.5));\n\
            let a: u8 = 200;\n\
            let b: u8 = 40;\n\
            print(std::scalar::max_of(a, b) as i64);\n\
            print(std::scalar::clamp_of(a, b, b) as i64);\n\
            return 0;\n\
        }";
    assert_both("stdlib-generics", main, "7\n3\n10\n1.500000\n0.500000\n200\n40\n");
}

#[test]
fn num_helpers_cover_negative_division_and_zero_divisors() {
    let main = "fn main() -> i64 {\n\
            print(std::num::div_floor(7, 2));\n\
            print(std::num::div_floor(0 - 7, 2));\n\
            print(std::num::div_ceil(7, 2));\n\
            print(std::num::div_ceil(0 - 7, 2));\n\
            print(std::num::div_floor(7, 0 - 2));\n\
            print(std::num::div_ceil(7, 0 - 2));\n\
            print(std::num::mod_floor(7, 2));\n\
            print(std::num::mod_floor(0 - 7, 2));\n\
            print(std::num::mod_floor(7, 0 - 2));\n\
            print(std::num::mod_floor(0 - 7, 0 - 2));\n\
            print(std::num::div_floor(5, 0));\n\
            print(std::num::div_ceil(5, 0));\n\
            print(std::num::mod_floor(5, 0));\n\
            print(std::num::is_odd(0 - 3));\n\
            print(std::num::median3(3, 1, 2));\n\
            print(std::num::median3(9, 5, 1));\n\
            print(std::num::percent_of(25, 200));\n\
            print(std::num::percent_of(1, 0));\n\
            return 0;\n\
        }";
    assert_both(
        "stdlib-num",
        main,
        "3\n-4\n4\n-3\n-4\n-3\n1\n1\n-1\n-1\n0\n0\n0\n1\n2\n5\n12\n0\n",
    );
}

#[test]
fn outcome_helpers_read_the_predeclared_enum() {
    let main = "fn main() -> i64 {\n\
            let yes: Outcome = Ok(42);\n\
            let no: Outcome = Err(7);\n\
            print(std::outcome::is_ok(yes));\n\
            print(std::outcome::is_ok(no));\n\
            print(std::outcome::unwrap_or(yes, 0 - 1));\n\
            print(std::outcome::unwrap_or(no, 0 - 1));\n\
            print(std::outcome::code_or(yes, 99));\n\
            print(std::outcome::code_or(no, 99));\n\
            return 0;\n\
        }";
    assert_both("stdlib-outcome", main, "1\n0\n42\n-1\n99\n7\n");
}

#[test]
fn bytes_helpers_are_built_from_language_operations() {
    let main = "fn main() -> i64 {\n\
            print(std::bytes::is_blank(b\"\"));\n\
            print(std::bytes::is_blank(b\" \\t\\n\"));\n\
            print(std::bytes::is_blank(b\" x \"));\n\
            print(std::bytes::trim_span_len(b\"\"));\n\
            print(std::bytes::trim_span_len(b\"   \"));\n\
            print(std::bytes::trim_span_len(b\"  hi \\n\"));\n\
            print(std::bytes::trim_span_len(b\"abc\"));\n\
            return 0;\n\
        }";
    assert_both("stdlib-bytes", main, "1\n1\n0\n0\n0\n2\n3\n");
}

#[test]
fn private_helpers_inside_the_stdlib_stay_private() {
    let (code, message) = first_error_code(
        "stdlib-private",
        "fn main() -> i64 { print(std::num::same_sign(1, 2)); return 0; }",
    );
    assert_eq!(code, "E3051", "{message}");
    assert!(message.contains("std::num::same_sign"), "{message}");
}

#[test]
fn stdlib_helpers_are_reachable_through_use_aliases() {
    let main = "use std::scalar::max_of;\n\
        use std::num::div_ceil as ceil_div;\n\
        use std::outcome::unwrap_or;\n\
        fn main() -> i64 {\n\
            let r: Outcome = Ok(11);\n\
            print(max_of(4, 9));\n\
            print(ceil_div(9, 4));\n\
            print(unwrap_or(r, 0));\n\
            return 0;\n\
        }";
    assert_both("stdlib-use", main, "9\n3\n11\n");
}

#[test]
fn a_program_without_the_dependency_does_not_see_the_stdlib() {
    let folder = scratch("stdlib-undeclared");
    std::fs::write(folder.join("main.crn"), "fn main() -> i64 { print(std::num::is_even(2)); return 0; }").unwrap();
    let output = std::process::Command::new(binary())
        .arg("check")
        .arg(folder.join("main.crn"))
        .arg("--json")
        .output()
        .expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(text.contains("\"code\": \"E3003\""), "{text}");
}

// ADR-746: the stdlib sync module builds its spin lock on the atomic builtins.
#[test]
fn a_consumer_uses_the_stdlib_sync_lock() {
    let main = "use std::sync::lock_acquire;\n\
        use std::sync::lock_release;\n\
        fn worker(ptr: i64) -> i64 {\n\
            let block: []u8 = slice_from(ptr, 16);\n\
            var i: i64 = 0;\n\
            while i < 200 {\n\
                lock_acquire(block);\n\
                atomic_store(block, 8, atomic_load(block, 8) + 1);\n\
                lock_release(block);\n\
                i = i + 1;\n\
            }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            let block: []u8 = heap_alloc(16);\n\
            let a: i64 = thread_spawn(worker, slice_data(block));\n\
            let b: i64 = thread_spawn(worker, slice_data(block));\n\
            thread_join(a);\n\
            thread_join(b);\n\
            print(atomic_load(block, 8));\n\
            heap_free(block);\n\
            return 0;\n\
        }";
    assert_both("stdlib-sync", main, "400\n");
}
