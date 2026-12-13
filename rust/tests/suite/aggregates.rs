//! P2 aggregates: struct layout, construction, field reads and writes (ADR-392).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-aggregates-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_source(name: &str, source: &str) -> String {
    let (code, stdout, stderr) = run_output(name, source);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}


#[test]
fn struct_fields_read_write_and_copy() {
    assert_eq!(
        run_source("struct-basic", "struct Point { x: i64, y: i64 }\n\
        fn main() -> i64 {\n\
            var p: Point = Point(3, 4);\n\
            print(p.x + p.y);\n\
            p.x = 10;\n\
            print(p.x + p.y);\n\
            let q: Point = p;\n\
            print(q.x);\n\
            return 0;\n\
        }"),
        "7\n14\n10\n"
    );
}

#[test]
fn struct_unknown_field_is_refused() {
    let error = match cairn_rs::parser::parse(
        "struct Point { x: i64, y: i64 }\nfn main() -> i64 { let p: Point = Point(1, 2); print(p.z); return 0; }",
        "<test>",
    )
    .and_then(|mut program| cairn_rs::sema::analyze(&mut program, "<test>").map(|_| program))
    {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    };
    assert_eq!(error.code, "E3029");
}
#[test]
fn wide_struct_duplicate_check_uses_only_accepted_fields() {
    let fields = (0..40).map(|i| format!("f{i}: i64")).collect::<Vec<_>>().join(", ");
    let source = format!(
        "struct Wide {{ {fields}, extra: f64, extra: i64, extra: f64 }}\nfn main() -> i64 {{ return 0; }}"
    );
    let mut program = cairn_rs::parser::parse(&source, "<test>").unwrap();
    let error = cairn_rs::sema::analyze(&mut program, "<test>").unwrap_err();
    let codes: Vec<_> = error.diagnostics.iter().map(|diag| diag.code.as_str()).collect();
    assert_eq!(codes, ["E3027", "E3026"]);
}

#[test]
fn struct_fields_survive_a_loop() {
    assert_eq!(
        run_source("struct-loop", "struct Counter { hits: i64, step: i64 }\n\
        fn main() -> i64 {\n\
            var c: Counter = Counter(0, 3);\n\
            var i: i64 = 0;\n\
            while i < 4 {\n\
                c.hits = c.hits + c.step;\n\
                i = i + 1;\n\
            }\n\
            print(c.hits);\n\
            return 0;\n\
        }"),
        "12\n"
    );
}

/// Analyze one inline program and return its first diagnostic.
fn diagnostic_of(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    match cairn_rs::parser::parse(source, "<test>")
        .and_then(|mut program| cairn_rs::sema::analyze(&mut program, "<test>").map(|_| program))
    {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
    }
}

#[test]
fn enum_variants_carry_payloads() {
    assert_eq!(
        run_source("enum-payload", "enum Value { Nil, Int(i64), Pair(i64, i64) }\n\
        fn main() -> i64 {\n\
            let a: Value = Int(7);\n\
            var total: i64 = 0;\n\
            match a {\n\
                Nil() => { total = 0; }\n\
                Int(n) => { total = total + n; }\n\
                Pair(x, y) => { total = total + x + y; }\n\
            }\n\
            print(total);\n\
            let b: Value = Pair(3, 4);\n\
            match b {\n\
                Nil() => { total = 0; }\n\
                Int(n) => { total = n; }\n\
                Pair(x, y) => { total = x * y; }\n\
            }\n\
            print(total);\n\
            let c: Value = Nil();\n\
            match c {\n\
                Nil() => { print(42); }\n\
                Int(n) => { print(n); }\n\
                Pair(x, y) => { print(x + y); }\n\
            }\n\
            return 0;\n\
        }"),
        "7\n12\n42\n"
    );
}

#[test]
fn enum_match_must_be_exhaustive() {
    let error = diagnostic_of(
        "enum Value { Nil, Int(i64) }\n\
        fn main() -> i64 {\n\
            let v: Value = Nil();\n\
            match v { Nil() => { print(0); } }\n\
            return 0;\n\
        }",
    );
    assert_eq!(error.code, "E3033");
    assert!(error.message.contains("not exhaustive"), "{}", error.message);
}

#[test]
fn enum_match_reports_duplicate_unknown_and_missing_variants_in_order() {
    let source = "enum Value { First, Second, Third, Fourth }\n\
        enum Other { Foreign }\n\
        fn main() -> i64 {\n\
            let value: Value = First();\n\
            match value { Third() => {} Third() => {} Unknown() => {} Foreign() => {} First() => {} }\n\
            return 0;\n\
        }";
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    let error = cairn_rs::sema::analyze(&mut program, "<test>").unwrap_err();
    let messages: Vec<_> = error.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(messages, vec![
        "variant 'Third' is matched twice",
        "'Unknown' is not a variant of this enum",
        "'Foreign' is not a variant of this enum",
        "match is not exhaustive; missing Second, Fourth",
    ]);
}

#[test]
fn nested_match_restores_each_arm_and_its_enclosing_scope() {
    let source = "enum Outer { Left(i64), Right(i64) }\n\
        enum Inner { Zero, One(i64) }\n\
        fn main() -> i64 {\n\
            let outer: Outer = Left(4); let inner: Inner = One(5);\n\
            let outside: i64 = 7;\n\
            match outer {\n\
                Left(item) => {\n\
                    let local: i64 = item + outside;\n\
                    match inner {\n\
                        Zero() => { let temporary: i64 = 0; print(temporary); }\n\
                        One(payload) => { let temporary: i64 = payload; print(temporary); }\n\
                    }\n\
                    print(local);\n\
                }\n\
                Right(item) => { let local: i64 = item; print(local); }\n\
            }\n\
            print(outside); return 0;\n\
        }";
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    cairn_rs::sema::analyze(&mut program, "<test>").unwrap();

    let leaking = source.replace("print(outside); return 0;", "print(local); return 0;");
    let error = diagnostic_of(&leaking);
    assert_eq!(error.code, "E3007");
    assert!(error.message.contains("local"));
}

#[test]
fn invalid_enum_variant_does_not_reserve_its_name() {
    let source = "enum Value { Item(f64), Item, Item }\nfn main() -> i64 { return 0; }";
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    let error = cairn_rs::sema::analyze(&mut program, "<test>").unwrap_err();
    let messages: Vec<_> = error.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(messages, vec![
        "variant 'Item' has payload type 'f64'",
        "variant 'Item' is declared twice",
    ]);
}

#[test]
fn enum_variant_namespace_preserves_declaration_order_and_rejected_names() {
    let source = "enum First { Keep, Bad(f64), Local, Local }\n\
        enum Second { Bad, Keep, Bad }\n\
        fn main() -> i64 { return 0; }";
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    let error = cairn_rs::sema::analyze(&mut program, "<test>").unwrap_err();
    let messages: Vec<_> = error.diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(messages, vec![
        "variant 'Bad' has payload type 'f64'",
        "variant 'Local' is declared twice",
        "variant 'Keep' is already used by another enum",
        "variant 'Bad' is declared twice",
    ]);
}

#[test]
fn enum_variant_of_another_enum_is_refused() {
    let error = diagnostic_of(
        "enum A { One }\n\
        enum B { Two }\n\
        fn main() -> i64 {\n\
            let b: B = One();\n\
            return 0;\n\
        }",
    );
    assert_eq!(error.code, "E3034");
}

#[test]
fn aggregate_parameter_carries_its_slots() {
    assert_eq!(
        run_source("enum-param", "enum Value { Nil, Int(i64), Pair(i64, i64) }\n\
        fn eval(v: Value) -> i64 {\n\
            match v {\n\
                Nil() => { return 0; }\n\
                Int(n) => { return n; }\n\
                Pair(a, b) => { return a * b; }\n\
            }\n\
        }\n\
        fn main() -> i64 {\n\
            let p: Value = Pair(3, 4);\n\
            print(eval(p));\n\
            let n: Value = Int(9);\n\
            print(eval(n));\n\
            return 0;\n\
        }"),
        "12\n9\n"
    );
}

#[test]
fn struct_parameter_after_a_scalar_uses_stack_words() {
    assert_eq!(
        run_source("struct-stack-param", "struct Quad { a: i64, b: i64, c: i64, d: i64 }\n\
        fn weigh(lead: i64, q: Quad) -> i64 {\n\
            return lead + q.a + q.b * 2 + q.c * 3 + q.d * 4;\n\
        }\n\
        fn main() -> i64 {\n\
            let q: Quad = Quad(1, 2, 3, 4);\n\
            print(weigh(10, q));\n\
            return 0;\n\
        }"),
        "40\n"
    );
}

#[test]
fn aggregate_literal_argument_is_refused() {
    let error = diagnostic_of(
        "enum Value { Nil }\n\
        fn take(v: Value) -> i64 { return 0; }\n\
        fn main() -> i64 { return take(Nil()); }",
    );
    assert_eq!(error.code, "E3036");
}

#[test]
fn scalar_return_from_an_aggregate_function_is_refused() {
    let error = diagnostic_of(concat!(
        "struct Point { x: i64 }\n",
        "fn make() -> Point { return 0; }\n",
        "fn main() -> i64 { return 0; }",
    ));
    assert_eq!(error.code, "E3038");
}
#[test]
fn enum_return_transfers_its_words() {
    assert_eq!(
        run_source("enum-return", "enum Value { Nil, Int(i64) }\n\
        fn make(v: i64) -> Value {\n\
            let out: Value = Int(v);\n\
            return out;\n\
        }\n\
        fn main() -> i64 {\n\
            let x: Value = make(5);\n\
            match x {\n\
                Nil() => { print(0); }\n\
                Int(n) => { print(n * 2); }\n\
            }\n\
            return 0;\n\
        }"),
        "10\n"
    );
}

#[test]
fn struct_return_transfers_its_words() {
    assert_eq!(
        run_source("struct-return", "struct Pair2 { a: i64, b: i64 }\n\
        fn mk(a: i64, b: i64) -> Pair2 {\n\
            let p: Pair2 = Pair2(a, b);\n\
            return p;\n\
        }\n\
        fn main() -> i64 {\n\
            let q: Pair2 = mk(7, 3);\n\
            print(q.a - q.b);\n\
            return 0;\n\
        }"),
        "4\n"
    );
}

#[test]
fn aggregate_return_wider_than_four_words_is_refused() {
    let error = diagnostic_of(
        "struct Wide { a: i64, b: i64, c: i64, d: i64, e: i64 }\n\
        fn make() -> Wide { return 0; }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(error.code, "E3037");
}

#[test]
fn returned_aggregate_literal_is_refused() {
    let error = diagnostic_of(
        "enum Value { Int(i64) }\n\
        fn make() -> Value { return Int(3); }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(error.code, "E3038");
}
