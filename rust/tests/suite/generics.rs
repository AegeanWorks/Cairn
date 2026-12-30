//! M4b: monomorphised generic functions - `fn name<T, ...>(...) -> T` is
//! declared once and instantiated per concrete scalar type at each call.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-generics-{}-{}", std::process::id(), name));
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
    let (code, stdout, stderr) = run_output(&format!("{name}-opt"), source, true);
    assert_eq!(code, Some(0), "optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_output(&format!("{name}-raw"), source, false);
    assert_eq!(code, Some(0), "unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

fn listing(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("listing")
        .arg(&path)
        .output()
        .expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn first_error(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    }
}

fn parse_error_code(source: &str) -> String {
    match cairn_rs::parser::parse(source, "<test>") {
        Ok(_) => panic!("expected a parse error"),
        Err(error) => error.diagnostics[0].code.clone(),
    }
}

// ADR-738: `max_of<T>` is declared once, instantiated at i64 and f64 calls,
// and each instantiation is its own ordinary function.
#[test]
fn a_generic_function_instantiates_for_i64_and_f64() {
    let source = "fn max_of<T>(a: T, b: T) -> T {\n\
        if a > b { return a; }\n\
        return b;\n\
    }\n\
    fn main() -> i64 {\n\
        print(max_of(3, 7));\n\
        print(max_of(9, 2));\n\
        print_float(max_of(1.5, 0.5));\n\
        print_float(max_of(0.25, 2.0));\n\
        let x: i64 = max_of(11, 4);\n\
        print(x);\n\
        return 0;\n\
    }";
    assert_both("generic-max", source, "7\n9\n1.500000\n2.000000\n11\n");
}

#[test]
fn a_generic_function_works_over_narrow_and_wide_scalars() {
    let source = "fn pick_bigger<T>(a: T, b: T) -> T {\n\
        if a > b { return a; }\n\
        return b;\n\
    }\n\
    fn main() -> i64 {\n\
        let a: u8 = 3;\n\
        let b: u8 = 5;\n\
        print(pick_bigger(a, b) as i64);\n\
        let c: u32 = 30;\n\
        let d: u32 = 12;\n\
        print(pick_bigger(c, d) as i64);\n\
        let e: usize = 9;\n\
        let f: usize = 4;\n\
        print(pick_bigger(e, f) as i64);\n\
        let g: u64 = 100;\n\
        let h: u64 = 42;\n\
        print(pick_bigger(g, h) as i64);\n\
        return 0;\n\
    }";
    assert_both("generic-scalars", source, "5\n30\n9\n100\n");
}

#[test]
fn a_generic_function_calls_another_generic_function() {
    let source = "fn max_of<T>(a: T, b: T) -> T {\n\
        if a > b { return a; }\n\
        return b;\n\
    }\n\
    fn max3<T>(a: T, b: T, c: T) -> T {\n\
        let m: T = max_of(a, b);\n\
        return max_of(m, c);\n\
    }\n\
    fn main() -> i64 {\n\
        print(max3(4, 9, 2));\n\
        print_float(max3(1.0, 2.5, 0.5));\n\
        return 0;\n\
    }";
    assert_both("generic-nested", source, "9\n2.500000\n");
}

#[test]
fn a_generic_function_can_recurse() {
    let source = "fn settle<T>(v: T, n: i64) -> T {\n\
        if n <= 0 { return v; }\n\
        return settle(v, n - 1);\n\
    }\n\
    fn main() -> i64 {\n\
        print(settle(42, 5));\n\
        print_float(settle(2.5, 3));\n\
        return 0;\n\
    }";
    assert_both("generic-recursive", source, "42\n2.500000\n");
}

#[test]
fn a_generic_function_takes_concrete_parameters_alongside() {
    let source = "fn first_of<T>(s: []u8, a: T, b: T) -> T {\n\
        if slice_len(s) > 0 { return a; }\n\
        return b;\n\
    }\n\
    fn main() -> i64 {\n\
        let empty: []u8 = b\"\";\n\
        print(first_of(empty, 10, 20));\n\
        print_float(first_of(b\"x\", 1.5, 2.5));\n\
        return 0;\n\
    }";
    assert_both("generic-mixed", source, "20\n1.500000\n");
}

// Monomorphisation is real codegen: one function per distinct concrete
// signature, named `fn.<name>$<types>`, and one shared copy for repeated calls.
#[test]
fn an_instantiated_generic_is_a_real_function_in_the_image() {
    let source = "fn max_of<T>(a: T, b: T) -> T {\n\
        if a > b { return a; }\n\
        return b;\n\
    }\n\
    fn main() -> i64 {\n\
        print(max_of(1, 2));\n\
        print(max_of(3, 4));\n\
        print_float(max_of(0.5, 0.25));\n\
        return 0;\n\
    }";
    let text = listing("generic-listing", source);
    assert!(text.contains("<fn.max_of$i64>"), "missing the i64 instantiation:\n{text}");
    assert!(text.contains("<fn.max_of$f64>"), "missing the f64 instantiation:\n{text}");
    assert!(!text.contains("<fn.max_of>"), "the template must not be emitted itself:\n{text}");
    assert_eq!(
        text.matches("<fn.max_of$i64>").count(),
        1,
        "one shared i64 instantiation for two calls"
    );
}

#[test]
fn generic_inference_diagnostics() {
    let uninferable = first_error(
        "fn first_of<T>(a: i64) -> T {\n\
        let x: T = a;\n\
        return x;\n\
    }\n\
    fn main() -> i64 { print(first_of(1)); return 0; }",
    );
    assert_eq!(uninferable.code, "E3050", "{}", uninferable.message);
    assert!(uninferable.message.contains("infer"), "{}", uninferable.message);
    let conflict = first_error(
        "fn max_of<T>(a: T, b: T) -> T { return a; }\n\
        fn main() -> i64 { print(max_of(1, 2.5)); return 0; }",
    );
    assert_eq!(conflict.code, "E3050", "{}", conflict.message);
    assert!(conflict.message.contains("conflict"), "{}", conflict.message);
    let arity = first_error(
        "fn max_of<T>(a: T, b: T) -> T { return a; }\n\
        fn main() -> i64 { print(max_of(1)); return 0; }",
    );
    assert_eq!(arity.code, "E3004", "{}", arity.message);
    let as_value = first_error(
        "fn max_of<T>(a: T, b: T) -> T { return a; }\n\
        fn main() -> i64 { let f: fn(i64, i64) -> i64 = max_of; return 0; }",
    );
    assert_eq!(as_value.code, "E3050", "{}", as_value.message);
    let wrong_concrete = first_error(
        "fn add_one<T>(a: T, n: f64) -> T { return a; }\n\
        fn main() -> i64 { print(add_one(1, 2)); return 0; }",
    );
    assert_eq!(wrong_concrete.code, "E3020", "{}", wrong_concrete.message);
}

#[test]
fn generic_declaration_errors() {
    assert_eq!(
        parse_error_code("fn bad<T, T>(a: T) -> T { return a; }\nfn main() -> i64 { return 0; }"),
        "E2002"
    );
    assert_eq!(
        parse_error_code("fn bad<i64>(a: i64) -> i64 { return a; }\nfn main() -> i64 { return 0; }"),
        "E2002"
    );
    assert_eq!(
        parse_error_code("fn bad<T>(a: []T) -> i64 { return 0; }\nfn main() -> i64 { return 0; }"),
        "E2002"
    );
    // A generic that is never called is a valid program: the template is
    // parsed, validated and simply not emitted.
    let mut program = cairn_rs::parser::parse(
        "fn never<T>(a: T) -> T { let x: T = a; return x; }\nfn main() -> i64 { return 0; }",
        "<test>",
    )
    .expect("a generic declaration parses");
    assert!(
        cairn_rs::sema::analyze(&mut program, "<test>").is_ok(),
        "an uninstantiated generic passes analysis"
    );
}
