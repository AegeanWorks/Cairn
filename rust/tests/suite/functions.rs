//! M4a: function values - fn(T, ...) -> R types, addressing a named function,
//! calling through a binding, passing a comparator, and returning a function.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-functions-{}-{}", std::process::id(), name));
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

fn run_source(name: &str, source: &str) -> String {
    let (code, stdout, stderr) = run_output(name, source, true);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}

fn assert_both(name: &str, source: &str, expected: &str) {
    let (code, stdout, stderr) = run_output(&format!("{name}-opt"), source, true);
    assert_eq!(code, Some(0), "optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_output(&format!("{name}-raw"), source, false);
    assert_eq!(code, Some(0), "unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

fn first_error(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    }
}

fn first_error_code(source: &str) -> String {
    first_error(source).code
}

// ADR-737: a named function is a value of type fn(T, ...) -> R; a binding of
// that type is called with the same syntax as a direct call.
#[test]
fn a_function_binding_is_called_through_its_pointer() {
    let source = "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn main() -> i64 {\n\
            let f: fn(i64) -> i64 = double;\n\
            print(f(21));\n\
            let y: i64 = f(4) + 1;\n\
            print(y);\n\
            return 0;\n\
        }";
    assert_both("fn-bind-call", source, "42\n9\n");
}

#[test]
fn a_function_value_passes_as_an_argument_and_is_called_there() {
    let source = "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn apply(f: fn(i64) -> i64, x: i64) -> i64 { return f(x); }\n\
        fn main() -> i64 {\n\
            print(apply(double, 5));\n\
            let g: fn(i64) -> i64 = double;\n\
            print(apply(g, 7));\n\
            return 0;\n\
        }";
    assert_both("fn-argument", source, "10\n14\n");
}

#[test]
fn a_function_value_returns_from_a_function() {
    let source = "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn triple(x: i64) -> i64 { return x * 3; }\n\
        fn pick(k: i64) -> fn(i64) -> i64 {\n\
            if k == 0 { return double; }\n\
            return triple;\n\
        }\n\
        fn main() -> i64 {\n\
            let f: fn(i64) -> i64 = pick(0);\n\
            let g: fn(i64) -> i64 = pick(1);\n\
            print(f(5));\n\
            print(g(5));\n\
            return 0;\n\
        }";
    assert_both("fn-return", source, "10\n15\n");
}

#[test]
fn a_float_function_signature_uses_xmm_through_the_pointer() {
    let source = "fn scale(x: f64) -> f64 { return x * 2.0; }\n\
        fn main() -> i64 {\n\
            let g: fn(f64) -> f64 = scale;\n\
            print_float(g(1.5));\n\
            print_float(g(g(0.5)));\n\
            return 0;\n\
        }";
    assert_both("fn-float", source, "3.000000\n2.000000\n");
}

// The plan gate: a comparator passed as a function value drives a sort over a
// reference array.
#[test]
fn a_comparator_function_value_drives_a_sort() {
    let source = "fn ascending(a: i64, b: i64) -> i64 {\n\
            if a < b { return 1; }\n\
            return 0;\n\
        }\n\
        fn descending(a: i64, b: i64) -> i64 {\n\
            if a > b { return 1; }\n\
            return 0;\n\
        }\n\
        fn sort(a: [6]i64, less: fn(i64, i64) -> i64) -> i64 {\n\
            var i: i64 = 1;\n\
            while i < 6 {\n\
                let key: i64 = a[i];\n\
                var j: i64 = i - 1;\n\
                while j >= 0 {\n\
                    if less(a[j], key) != 0 { break; }\n\
                    a[j + 1] = a[j];\n\
                    j = j - 1;\n\
                }\n\
                a[j + 1] = key;\n\
                i = i + 1;\n\
            }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            var values: [6]i64 = [5, 2, 9, 1, 7, 3];\n\
            sort(values, ascending);\n\
            for k in 0..6 { print(values[k]); }\n\
            sort(values, descending);\n\
            for k in 0..6 { print(values[k]); }\n\
            return 0;\n\
        }";
    assert_both("fn-sort-comparator", source, "1\n2\n3\n5\n7\n9\n9\n7\n5\n3\n2\n1\n");
}

// A function value is a plain word: it compares, selects and flows through
// conditions and loops without special support.
#[test]
fn a_function_value_flows_through_conditions_and_loops() {
    let source = "fn inc(x: i64) -> i64 { return x + 1; }\n\
        fn dec(x: i64) -> i64 { return x - 1; }\n\
        fn main() -> i64 {\n\
            let f: fn(i64) -> i64 = inc;\n\
            let g: fn(i64) -> i64 = dec;\n\
            var n: i64 = 10;\n\
            var k: i64 = 0;\n\
            while k < 4 {\n\
                if k % 2 == 0 { n = f(n); } else { n = g(n); }\n\
                k = k + 1;\n\
            }\n\
            print(n);\n\
            if f == inc { print(1); } else { print(0); }\n\
            return 0;\n\
        }";
    assert_both("fn-flow", source, "10\n1\n");
}

#[test]
fn function_value_signatures_are_checked() {
    let mismatch = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn main() -> i64 { let f: fn(i64) -> f64 = double; return 0; }",
    );
    assert_eq!(mismatch.code, "E3049", "{}", mismatch.message);
    let arity = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn main() -> i64 { let f: fn(i64, i64) -> i64 = double; return 0; }",
    );
    assert_eq!(arity.code, "E3049", "{}", arity.message);
    let literal = first_error(
        "fn main() -> i64 { let f: fn(i64) -> i64 = 5; return 0; }",
    );
    assert_eq!(literal.code, "E3049", "{}", literal.message);
    let bad_return = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn pick() -> fn(i64) -> f64 { return double; }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(bad_return.code, "E3049", "{}", bad_return.message);
    let non_scalar = first_error(
        "fn first(s: []u8) -> i64 { return s[0] as i64; }\n\
        fn main() -> i64 { let x: i64 = first; return 0; }",
    );
    assert_eq!(non_scalar.code, "E3049", "{}", non_scalar.message);
}

#[test]
fn a_function_type_parser_refuses_bad_shapes() {
    // A zero-parameter function type parses; the sema error is the undeclared
    // initializer, not the type.
    let mut program = cairn_rs::parser::parse(
        "fn main() -> i64 { let f: fn() -> i64 = x; return 0; }", "<test>",
    )
    .expect("fn() -> i64 is a valid type");
    assert!(cairn_rs::sema::analyze(&mut program, "<test>").is_err());
    // Only scalar parameters and returns, at most four parameters.
    assert!(cairn_rs::parser::parse(
        "fn main() -> i64 { let f: fn(i64, i64, i64, i64, i64) -> i64 = x; return 0; }",
        "<test>",
    ).is_err());
    assert!(cairn_rs::parser::parse(
        "fn main() -> i64 { let f: fn([]u8) -> i64 = x; return 0; }",
        "<test>",
    ).is_err());
    assert!(cairn_rs::parser::parse(
        "fn main() -> i64 { let f: fn(i64) -> []u8 = x; return 0; }",
        "<test>",
    ).is_err());
}

#[test]
fn indirect_calls_check_their_arguments() {
    let arity = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn main() -> i64 { let f: fn(i64) -> i64 = double; print(f(1, 2)); return 0; }",
    );
    assert_eq!(arity.code, "E3004", "{}", arity.message);
    let float_arg = first_error(
        "fn double(x: f64) -> f64 { return x * 2.0; }\n\
        fn main() -> i64 { let f: fn(f64) -> f64 = double; print_float(f(1)); return 0; }",
    );
    assert_eq!(float_arg.code, "E3020", "{}", float_arg.message);
    let int_arg = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn main() -> i64 { let f: fn(i64) -> i64 = double; print(f(1.5)); return 0; }",
    );
    assert_eq!(int_arg.code, "E3020", "{}", int_arg.message);
    let wrong_function_argument = first_error(
        "fn double(x: i64) -> i64 { return x * 2; }\n\
        fn triple(x: i64) -> i64 { return x * 3; }\n\
        fn apply(f: fn(f64) -> f64, x: i64) -> i64 { return x; }\n\
        fn main() -> i64 { return apply(double, 1); }",
    );
    assert_eq!(wrong_function_argument.code, "E3049", "{}", wrong_function_argument.message);
}
