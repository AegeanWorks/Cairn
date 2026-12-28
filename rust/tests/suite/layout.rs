//! P2 M5: layout invariants - declaration order, no padding, one slot per field.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-layout-{}-{}", std::process::id(), name));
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


// A struct's fields keep declaration order because each write and read is bound
// to the field's own slot, not to the order the program touches them.
#[test]
fn struct_field_offsets_follow_declaration_order() {
    assert_eq!(
        run_source("order", "struct S { a: i64, b: i64, c: i64 }\n\
        fn main() -> i64 {\n\
            let s: S = S(1, 2, 3);\n\
            print(s.c);\n\
            print(s.a);\n\
            print(s.b);\n\
            return 0;\n\
        }"),
        "3\n1\n2\n"
    );
}

// A two-field struct must reserve two slots: a following binding lands after the
// run and cannot overwrite the last field. A one-slot layout would print 99.
#[test]
fn struct_slots_do_not_overlap_the_next_binding() {
    assert_eq!(
        run_source("slots", "struct Point { x: i64, y: i64 }\n\
        fn main() -> i64 {\n\
            let p: Point = Point(10, 20);\n\
            let marker: i64 = 99;\n\
            print(p.x);\n\
            print(p.y);\n\
            print(marker);\n\
            return 0;\n\
        }"),
        "10\n20\n99\n"
    );
}

// One slot per field regardless of the field's own width: a u8 does not pack
// into the spare bytes of a neighbouring i64.
#[test]
fn mixed_width_fields_use_one_slot_each() {
    assert_eq!(
        run_source("mixed", "struct Mix { small: u8, big: i64 }\n\
        fn main() -> i64 {\n\
            var m: Mix = Mix(255, 7);\n\
            let marker: i64 = 99;\n\
            m.small = 3;\n\
            print(m.small as i64);\n\
            print(m.big);\n\
            print(marker);\n\
            return 0;\n\
        }"),
        "3\n7\n99\n"
    );
}

// An enum reserves one tag slot plus its widest payload; a following binding
// cannot overwrite the tag or the payload of the active variant.
#[test]
fn enum_slots_do_not_overlap_the_next_binding() {
    assert_eq!(
        run_source("enum-slots", "enum E { A, B(i64), C(i64, i64) }\n\
        fn main() -> i64 {\n\
            let v: E = C(11, 22);\n\
            let marker: i64 = 99;\n\
            match v {\n\
                A() => { print(0); }\n\
                B(n) => { print(1); }\n\
                C(x, y) => { print(x * 100 + y); }\n\
            }\n\
            print(marker);\n\
            return 0;\n\
        }"),
        "1122\n99\n"
    );
}

// A two-field aggregate takes exactly two argument words, so the parameter after
// it lands on word three. A one-word layout would read the wrong value.
#[test]
fn aggregate_calling_words_equal_the_field_count() {
    assert_eq!(
        run_source("words", "struct Pair { a: i64, b: i64 }\n\
        fn mix(lead: i64, p: Pair, tail: i64) -> i64 {\n\
            return lead * 1000 + p.a * 100 + p.b * 10 + tail;\n\
        }\n\
        fn main() -> i64 {\n\
            let p: Pair = Pair(2, 3);\n\
            print(mix(1, p, 4));\n\
            return 0;\n\
        }"),
        "1234\n"
    );
}

// A three-field return delivers three words; a shorter convention would lose c.
#[test]
fn aggregate_return_words_equal_the_field_count() {
    assert_eq!(
        run_source("return-words", "struct Tri { a: i64, b: i64, c: i64 }\n\
        fn make() -> Tri {\n\
            let t: Tri = Tri(4, 5, 6);\n\
            return t;\n\
        }\n\
        fn main() -> i64 {\n\
            let t: Tri = make();\n\
            print(t.a * 100 + t.b * 10 + t.c);\n\
            return 0;\n\
        }"),
        "456\n"
    );
}

fn first_error_code(source: &str) -> String {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].code.clone(),
    }
}

// ADR-731: an f64 field is one 8-byte slot holding the float's bit pattern.
#[test]
fn f64_struct_fields_hold_float_values() {
    assert_eq!(
        run_source("f64-field-basic", "struct Sample { value: f64, count: i64 }\n\
        fn main() -> i64 {\n\
            let s: Sample = Sample(1.5, 7);\n\
            print_float(s.value);\n\
            print(s.count);\n\
            let marker: i64 = 99;\n\
            print(marker);\n\
            return 0;\n\
        }"),
        "1.500000\n7\n99\n"
    );
}

#[test]
fn f64_struct_fields_take_arithmetic_and_assignment() {
    assert_eq!(
        run_source("f64-field-ops", "struct Sample { value: f64, count: i64 }\n\
        fn main() -> i64 {\n\
            var s: Sample = Sample(1.5, 2);\n\
            s.value = s.value + 0.25;\n\
            print_float(s.value);\n\
            s.value = s.value * 2.0;\n\
            print_float(s.value);\n\
            print(s.count);\n\
            return 0;\n\
        }"),
        "1.750000\n3.500000\n2\n"
    );
}

#[test]
fn f64_struct_fields_compare_and_cross_functions() {
    assert_eq!(
        run_source("f64-field-calls", "struct Sample { value: f64, count: i64 }\n\
        fn double(v: f64) -> f64 { return v * 2.0; }\n\
        fn keep(s: Sample) -> Sample { return s; }\n\
        fn main() -> i64 {\n\
            let a: Sample = Sample(1.25, 4);\n\
            let b: Sample = keep(a);\n\
            print_float(double(b.value));\n\
            if b.value < 2.0 { print(1); } else { print(0); }\n\
            if b.value == 1.25 { print(1); } else { print(0); }\n\
            return 0;\n\
        }"),
        "2.500000\n1\n1\n"
    );
}

// A function returning f64 reads a field straight into xmm0.
#[test]
fn f64_struct_field_returns_through_a_float_function() {
    assert_eq!(
        run_source("f64-field-return", "struct Sample { value: f64 }\n\
        fn read(s: Sample) -> f64 { return s.value; }\n\
        fn make() -> Sample { let s: Sample = Sample(3.5); return s; }\n\
        fn main() -> i64 {\n\
            let m: Sample = make();\n\
            print_float(read(m));\n\
            return 0;\n\
        }"),
        "3.500000\n"
    );
}

// ADR-731: an enum payload may be f64; the payload slot holds the bit
// pattern and a match binding carries it in xmm on read.
#[test]
fn f64_enum_payloads_round_trip() {
    assert_eq!(
        run_source("f64-payload", "enum Reading { Empty, Temp(f64), Span(f64, f64) }\n\
        fn show(r: Reading) -> i64 {\n\
            match r {\n\
                Empty() => { print(0 - 1); }\n\
                Temp(t) => { print_float(t); }\n\
                Span(lo, hi) => { print_float(hi - lo); }\n\
            }\n\
            return 0;\n\
        }\n\
        fn make(k: i64) -> Reading {\n\
            if k == 0 { return Empty(); }\n\
            if k == 1 { return Temp(2.5); }\n\
            return Span(1.0, 4.5);\n\
        }\n\
        fn main() -> i64 {\n\
            let first: Reading = make(1);\n\
            show(first);\n\
            let second: Reading = make(2);\n\
            show(second);\n\
            let third: Reading = make(0);\n\
            show(third);\n\
            let r: Reading = Temp(8.25);\n\
            match r { Empty() => { print(0); } Temp(t) => { print_float(t + 0.5); } Span(lo, hi) => { print_float(lo); } }\n\
            return 0;\n\
        }"),
        "2.500000\n3.500000\n-1\n8.750000\n"
    );
}

#[test]
fn float_struct_fields_and_payloads_still_check_their_types() {
    // `P(1, 2)` puts an i64 into an f64 field: still E3020.
    assert_eq!(
        first_error_code(
            "struct P { x: f64, y: i64 }\nfn main() -> i64 { let p: P = P(1, 2); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "enum V { F(f64) }\nfn main() -> i64 { let v: V = F(2); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct P { x: f64 }\nfn main() -> i64 { var p: P = P(1.0); p.x = 2; return 0; }"
        ),
        "E3020"
    );
}
