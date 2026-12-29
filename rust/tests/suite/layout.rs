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
    first_error(source).code
}

fn first_error(source: &str) -> cairn_rs::diagnostics::Diagnostic {
    let mut program = cairn_rs::parser::parse(source, "<test>").unwrap();
    match cairn_rs::sema::analyze(&mut program, "<test>") {
        Ok(_) => panic!("expected a diagnostic error"),
        Err(error) => error.diagnostics[0].clone(),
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

fn run_source_raw(name: &str, source: &str, extra: &[&str]) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary());
    command.arg("run").arg(&path).args(extra);
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let (code, stdout, stderr) = (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    );
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}

// ADR-732: an aggregate wider than four slots no longer uses return
// registers; the caller passes a hidden destination pointer as argument
// word 0 and the callee writes its slots through it.
#[test]
fn a_six_field_struct_returns_through_the_hidden_pointer() {
    let source = "struct Huge { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
        fn make(base: i64) -> Huge {\n\
            let h: Huge = Huge(base, base + 1, base + 2, base + 3, base + 4, base + 5);\n\
            return h;\n\
        }\n\
        fn main() -> i64 {\n\
            let h: Huge = make(10);\n\
            print(h.a);\n\
            print(h.b);\n\
            print(h.c);\n\
            print(h.d);\n\
            print(h.e);\n\
            print(h.f);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-six", source), "10\n11\n12\n13\n14\n15\n");
    assert_eq!(run_source_raw("sret-six-raw", source, &["--no-optimize"]), "10\n11\n12\n13\n14\n15\n");
}

#[test]
fn a_wide_return_passes_through_a_call_and_an_assignment() {
    let source = "struct Huge { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
        fn make(base: i64) -> Huge {\n\
            let h: Huge = Huge(base, 2, 3, 4, 5, base * 10);\n\
            return h;\n\
        }\n\
        fn relay(base: i64) -> Huge {\n\
            return make(base + 1);\n\
        }\n\
        fn main() -> i64 {\n\
            var h: Huge = make(1);\n\
            print(h.f);\n\
            h = relay(4);\n\
            print(h.a);\n\
            print(h.f);\n\
            let r: Huge = relay(9);\n\
            print(r.a);\n\
            print(r.e);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-relay", source), "10\n5\n50\n10\n5\n");
    assert_eq!(run_source_raw("sret-relay-raw", source, &["--no-optimize"]), "10\n5\n50\n10\n5\n");
}

#[test]
fn a_wide_struct_with_a_float_field_returns_intact() {
    let source = "struct Reading { id: i64, weight: f64, lo: i64, hi: i64, extra: i64 }\n\
        fn make(id: i64) -> Reading {\n\
            let r: Reading = Reading(id, 2.5, 4, 9, id * 3);\n\
            return r;\n\
        }\n\
        fn main() -> i64 {\n\
            let r: Reading = make(6);\n\
            print(r.id);\n\
            print_float(r.weight);\n\
            print(r.lo);\n\
            print(r.hi);\n\
            print(r.extra);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-float", source), "6\n2.500000\n4\n9\n18\n");
    assert_eq!(run_source_raw("sret-float-raw", source, &["--no-optimize"]), "6\n2.500000\n4\n9\n18\n");
}

#[test]
fn a_wide_enum_returns_direct_variants_and_matches() {
    let source = "enum Big { Small(i64), Large(i64, i64, i64, i64, i64) }\n\
        fn make(kind: i64) -> Big {\n\
            if kind == 0 { return Small(7); }\n\
            return Large(1, 2, 3, 4, 5);\n\
        }\n\
        fn relay(kind: i64) -> Big {\n\
            return make(kind);\n\
        }\n\
        fn show(value: Big) -> i64 {\n\
            match value {\n\
                Small(v) => { print(v); }\n\
                Large(p, q, r, s, t) => { print(p * 100000 + q * 1000 + r * 10 + s + t); }\n\
            }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Big = make(0);\n\
            show(a);\n\
            let b: Big = make(1);\n\
            show(b);\n\
            let c: Big = relay(1);\n\
            show(c);\n\
            var d: Big = Small(3);\n\
            d = make(1);\n\
            show(d);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-enum", source), "7\n102039\n102039\n102039\n");
    assert_eq!(run_source_raw("sret-enum-raw", source, &["--no-optimize"]), "7\n102039\n102039\n102039\n");
}

#[test]
fn a_wide_struct_round_trips_through_a_parameter_too() {
    // Parameters were already word-per-slot; the wide return must compose
    // with a wide argument and a scalar function in the same program.
    let source = "struct Huge { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
        fn make(base: i64) -> Huge {\n\
            let h: Huge = Huge(base, base, base, base, base, base);\n\
            return h;\n\
        }\n\
        fn total(h: Huge) -> i64 {\n\
            return h.a + h.b + h.c + h.d + h.e + h.f;\n\
        }\n\
        fn main() -> i64 {\n\
            let h: Huge = make(3);\n\
            print(total(h));\n\
            let k: Huge = make(5);\n\
            print(total(k));\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-param", source), "18\n30\n");
    assert_eq!(run_source_raw("sret-param-raw", source, &["--no-optimize"]), "18\n30\n");
}

#[test]
fn a_wide_return_composes_with_float_slice_stack_and_wide_arguments() {
    // The hidden destination pointer shifts every user argument word by one:
    // a float keeps its positional xmm register, a slice spans two words, a
    // fourth scalar word goes to the stack and a wide binding still travels
    // one word per slot.
    let source = "struct Huge { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
        fn make(weight: f64, id: i64) -> Huge {\n\
            let h: Huge = Huge(id, 2, 3, 4, 5, id + 10);\n\
            return h;\n\
        }\n\
        fn from_slice(text: []u8, n: i64) -> Huge {\n\
            let h: Huge = Huge(slice_len(text), n, 3, 4, 5, 6);\n\
            return h;\n\
        }\n\
        fn four(a: i64, b: i64, c: i64, d: i64) -> Huge {\n\
            let h: Huge = Huge(a, b, c, d, 5, 6);\n\
            return h;\n\
        }\n\
        fn echo(h: Huge, n: i64) -> Huge {\n\
            let r: Huge = Huge(h.a + n, h.b, h.c, h.d, h.e, h.f);\n\
            return r;\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Huge = make(2.5, 7);\n\
            print(a.a);\n\
            print(a.f);\n\
            let s: []u8 = b\"abcd\";\n\
            let b: Huge = from_slice(s, 9);\n\
            print(b.a);\n\
            print(b.b);\n\
            let c: Huge = four(1, 2, 3, 4);\n\
            print(c.d);\n\
            let d: Huge = echo(c, 100);\n\
            print(d.a);\n\
            print(d.f);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-combo", source), "7\n17\n4\n9\n4\n101\n6\n");
    assert_eq!(run_source_raw("sret-combo-raw", source, &["--no-optimize"]), "7\n17\n4\n9\n4\n101\n6\n");
}

#[test]
fn a_wide_enum_returns_a_float_payload_directly() {
    let source = "enum Reading { One(f64), Big(f64, i64, i64, i64, i64) }\n\
        fn make(kind: i64) -> Reading {\n\
            if kind == 0 { return One(1.5); }\n\
            return Big(2.5, 1, 2, 3, 4);\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Reading = make(1);\n\
            match a { One(x) => { print_float(x); } Big(w, p, q, r, s) => { print_float(w); print(p + q + r + s); } }\n\
            let b: Reading = make(0);\n\
            match b { One(x) => { print_float(x); } Big(w, p, q, r, s) => { print_float(w); } }\n\
            return 0;\n\
        }";
    assert_eq!(run_source("sret-enum-float", source), "2.500000\n10\n1.500000\n");
    assert_eq!(run_source_raw("sret-enum-float-raw", source, &["--no-optimize"]), "2.500000\n10\n1.500000\n");
}

#[test]
fn a_parenthesized_aggregate_call_initializer_binds_its_value() {
    // Matching through parentheses: `(call())` used to fall into the `_` arm
    // of the aggregate initializer match and emit nothing.
    let source = "struct Small { a: i64, b: i64 }\n\
        struct Huge { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 }\n\
        fn small(base: i64) -> Small {\n\
            let s: Small = Small(base, 2);\n\
            return s;\n\
        }\n\
        fn huge(base: i64) -> Huge {\n\
            let h: Huge = Huge(base, 2, 3, 4, 5, 6);\n\
            return h;\n\
        }\n\
        fn main() -> i64 {\n\
            let s: Small = (small(22));\n\
            var t: Small = Small(1, 1);\n\
            t = (small(33));\n\
            let h: Huge = (huge(44));\n\
            print(s.a);\n\
            print(t.a);\n\
            print(h.a);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("paren-aggregate", source), "22\n33\n44\n");
    assert_eq!(run_source_raw("paren-aggregate-raw", source, &["--no-optimize"]), "22\n33\n44\n");
}

// ADR-734: a slice field occupies two slots (data pointer, then length),
// exactly like a slice binding, so reads ride the existing slice paths.
#[test]
fn slice_fields_hold_a_data_word_and_a_length() {
    let source = "struct Label { name: []u8, count: i64 }\n\
        fn first(s: []u8) -> i64 { return s[0] as i64; }\n\
        fn measure(s: []u8) -> i64 { return slice_len(s); }\n\
        fn main() -> i64 {\n\
            let l: Label = Label(b\"cairn\", 7);\n\
            print(slice_len(l.name));\n\
            print(l.count);\n\
            print(measure(l.name));\n\
            print(first(l.name));\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-field-basic", source), "5\n7\n5\n99\n");
    assert_eq!(run_source_raw("slice-field-basic-raw", source, &["--no-optimize"]), "5\n7\n5\n99\n");
}

#[test]
fn slice_fields_accept_slice_bindings_and_calls() {
    let source = "struct Pack { head: []u8, tail: []u8, flag: i64 }\n\
        fn make() -> []u8 { return b\"abcdef\"; }\n\
        fn first(s: []u8) -> i64 { return s[0] as i64; }\n\
        fn main() -> i64 {\n\
            let src: []u8 = b\"hi\";\n\
            let p: Pack = Pack(src, make(), 5);\n\
            print(slice_len(p.head));\n\
            print(slice_len(p.tail));\n\
            print(p.flag);\n\
            print(first(p.tail));\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-field-sources", source), "2\n6\n5\n97\n");
    assert_eq!(run_source_raw("slice-field-sources-raw", source, &["--no-optimize"]), "2\n6\n5\n97\n");
}

#[test]
fn slice_field_assignment_copies_both_words() {
    let source = "struct Held { name: []u8, n: i64 }\n\
        fn main() -> i64 {\n\
            var h: Held = Held(b\"one\", 1);\n\
            h.name = b\"three\";\n\
            print(slice_len(h.name));\n\
            let other: []u8 = b\"longer\";\n\
            h.name = other;\n\
            print(slice_len(h.name));\n\
            let copy: Held = h;\n\
            print(slice_len(copy.name));\n\
            h.name = copy.name;\n\
            print(slice_len(h.name));\n\
            print(copy.n);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-field-assign", source), "5\n6\n6\n6\n1\n");
    assert_eq!(run_source_raw("slice-field-assign-raw", source, &["--no-optimize"]), "5\n6\n6\n6\n1\n");
}

#[test]
fn slice_field_reads_into_slice_bindings() {
    let source = "struct Held { name: []u8, n: i64 }\n\
        fn main() -> i64 {\n\
            let h: Held = Held(b\"hello\", 2);\n\
            let t: []u8 = h.name;\n\
            print(slice_len(t));\n\
            print(t[0] as i64);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-field-binding", source), "5\n104\n");
    assert_eq!(run_source_raw("slice-field-binding-raw", source, &["--no-optimize"]), "5\n104\n");
}

#[test]
fn wide_slice_field_struct_returns_through_the_hidden_pointer() {
    // Three slice fields (six slots) plus one scalar make seven slots, so the
    // return goes through the hidden destination pointer (ADR-732).
    let source = "struct Wide { a: []u8, b: []u8, c: []u8, n: i64 }\n\
        fn make() -> Wide {\n\
            let w: Wide = Wide(b\"aa\", b\"bbbb\", b\"cccccc\", 9);\n\
            return w;\n\
        }\n\
        fn main() -> i64 {\n\
            let w: Wide = make();\n\
            print(slice_len(w.a));\n\
            print(slice_len(w.b));\n\
            print(slice_len(w.c));\n\
            print(w.n);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-field-sret", source), "2\n4\n6\n9\n");
    assert_eq!(run_source_raw("slice-field-sret-raw", source, &["--no-optimize"]), "2\n4\n6\n9\n");
}

#[test]
fn slice_fields_refuse_scalar_initializers_and_values() {
    assert_eq!(
        first_error_code(
            "struct P { s: []u8, n: i64 }\nfn main() -> i64 { let p: P = P(5, 1); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct P { s: []u8, n: i64 }\nfn main() -> i64 { let p: P = P(\"x\", 1); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct P { s: []u8, n: i64 }\nfn main() -> i64 { var p: P = P(b\"a\", 1); p.s = 7; return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct P { s: []u8, n: i64 }\nfn main() -> i64 { let p: P = P(b\"a\", 1); let t: []u8 = p.n; return 0; }"
        ),
        "E3024"
    );
}

// ADR-735: a slice enum payload occupies two slots (data word, length)
// after the tag, like a slice binding; match arm bindings are slice values.
#[test]
fn slice_enum_payloads_hold_a_data_word_and_a_length() {
    let source = "enum Msg { Text([]u8), Num(i64) }\n\
        fn first(s: []u8) -> i64 { return s[0] as i64; }\n\
        fn show(m: Msg) -> i64 {\n\
            match m {\n\
                Text(s) => { print(slice_len(s)); print(first(s)); }\n\
                Num(n) => { print(n); }\n\
            }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Msg = Text(b\"cairn\");\n\
            show(a);\n\
            let b: Msg = Num(42);\n\
            show(b);\n\
            match a { Text(t) => { let copy: []u8 = t; print(slice_len(copy)); } Num(n) => { print(n); } }\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-enum-basic", source), "5\n99\n42\n5\n");
    assert_eq!(run_source_raw("slice-enum-basic-raw", source, &["--no-optimize"]), "5\n99\n42\n5\n");
}

#[test]
fn slice_enum_payloads_build_from_slice_bindings_and_calls() {
    let source = "enum Msg { Text([]u8), Num(i64) }\n\
        fn make() -> []u8 { return b\"abcd\"; }\n\
        fn len_of(m: Msg) -> i64 {\n\
            var n: i64 = 0;\n\
            match m { Text(s) => { n = slice_len(s); } Num(k) => { n = k; } }\n\
            return n;\n\
        }\n\
        fn main() -> i64 {\n\
            let src: []u8 = b\"hi\";\n\
            let a: Msg = Text(src);\n\
            let b: Msg = Text(make());\n\
            let c: Msg = Num(7);\n\
            print(len_of(a));\n\
            print(len_of(b));\n\
            print(len_of(c));\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-enum-sources", source), "2\n4\n7\n");
    assert_eq!(run_source_raw("slice-enum-sources-raw", source, &["--no-optimize"]), "2\n4\n7\n");
}

#[test]
fn slice_enum_payloads_return_directly_from_functions() {
    let source = "enum Msg { Text([]u8), Num(i64) }\n\
        fn make(kind: i64) -> Msg {\n\
            if kind == 0 { return Num(9); }\n\
            return Text(b\"hello\");\n\
        }\n\
        fn len_of(m: Msg) -> i64 {\n\
            var n: i64 = 0;\n\
            match m { Text(s) => { n = slice_len(s); } Num(k) => { n = k; } }\n\
            return n;\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Msg = make(0);\n\
            let b: Msg = make(1);\n\
            print(len_of(a));\n\
            print(len_of(b));\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-enum-return", source), "9\n5\n");
    assert_eq!(run_source_raw("slice-enum-return-raw", source, &["--no-optimize"]), "9\n5\n");
}

#[test]
fn wide_slice_enum_payload_returns_through_the_hidden_pointer() {
    // Blob's payload is 2+1+1+2 = 6 slots plus the tag = 7 slots, so the
    // return goes through the hidden destination pointer (ADR-732).
    let source = "enum Big { Small(i64), Blob([]u8, i64, i64, []u8) }\n\
        fn make(kind: i64) -> Big {\n\
            if kind == 0 { return Small(4); }\n\
            return Blob(b\"ab\", 6, 7, b\"wxyz\");\n\
        }\n\
        fn show(v: Big) -> i64 {\n\
            match v {\n\
                Small(n) => { print(n); }\n\
                Blob(a, x, y, b) => { print(slice_len(a)); print(x + y); print(slice_len(b)); }\n\
            }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            let p: Big = make(0);\n\
            show(p);\n\
            let q: Big = make(1);\n\
            show(q);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("slice-enum-sret", source), "4\n2\n13\n4\n");
    assert_eq!(run_source_raw("slice-enum-sret-raw", source, &["--no-optimize"]), "4\n2\n13\n4\n");
}

#[test]
fn slice_enum_payloads_refuse_non_slice_arguments() {
    assert_eq!(
        first_error_code(
            "enum Msg { Text([]u8) }\nfn main() -> i64 { let m: Msg = Text(5); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "enum Msg { Text([]u8) }\nfn main() -> i64 { let m: Msg = Text(\"x\"); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "enum Msg { Num(i64) }\nfn main() -> i64 { let m: Msg = Num(1.5); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "enum Msg { Text([]u8), Num(i64) }\nfn main() -> i64 { let m: Msg = Text(b\"a\"); match m { Text(s) => { print(1); } } return 0; }"
        ),
        "E3033"
    );
}

// ADR-736: a struct-typed field occupies the inner struct's slots inline, so
// `o.inner` copies the run and `o.inner.x` reads the inner field's slot.
#[test]
fn nested_struct_fields_copy_and_read_their_fields() {
    let source = "struct Inner { x: i64, y: i64 }\n\
        struct Outer { inner: Inner, tag: i64 }\n\
        fn main() -> i64 {\n\
            let i: Inner = Inner(3, 4);\n\
            let o: Outer = Outer(i, 9);\n\
            print(o.tag);\n\
            print(o.inner.x);\n\
            print(o.inner.y);\n\
            let j: Inner = o.inner;\n\
            print(j.x + j.y);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-read", source), "9\n3\n4\n7\n");
    assert_eq!(run_source_raw("nested-read-raw", source, &["--no-optimize"]), "9\n3\n4\n7\n");
}

#[test]
fn nested_struct_field_assignment_and_whole_copy_work() {
    let source = "struct Inner { x: i64, y: i64 }\n\
        struct Outer { inner: Inner, tag: i64 }\n\
        fn main() -> i64 {\n\
            let a: Inner = Inner(1, 2);\n\
            var o: Outer = Outer(a, 0);\n\
            let b: Inner = Inner(5, 6);\n\
            o.inner = b;\n\
            print(o.inner.x);\n\
            print(o.inner.y);\n\
            let p: Outer = o;\n\
            print(p.inner.x);\n\
            print(p.inner.y);\n\
            print(p.tag);\n\
            let c: Inner = p.inner;\n\
            print(c.x + c.y);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-assign", source), "5\n6\n5\n6\n0\n11\n");
    assert_eq!(run_source_raw("nested-assign-raw", source, &["--no-optimize"]), "5\n6\n5\n6\n0\n11\n");
}

#[test]
fn enum_payloads_carry_struct_values() {
    let source = "struct Inner { x: i64, y: i64 }\n\
        enum Wrap { Empty, Has(Inner) }\n\
        fn show(w: Wrap) -> i64 {\n\
            match w {\n\
                Empty() => { print(0 - 1); }\n\
                Has(i) => { print(i.x); print(i.y); }\n\
            }\n\
            return 0;\n\
        }\n\
        fn make(k: i64) -> Wrap {\n\
            if k == 0 { return Empty(); }\n\
            let i: Inner = Inner(7, 8);\n\
            return Has(i);\n\
        }\n\
        fn main() -> i64 {\n\
            let a: Inner = Inner(1, 2);\n\
            let w: Wrap = Has(a);\n\
            show(w);\n\
            let m: Wrap = make(1);\n\
            show(m);\n\
            let e: Wrap = make(0);\n\
            show(e);\n\
            let t: Wrap = Has(a);\n\
            match t { Empty() => { print(0); } Has(v) => { print(v.x + v.y); } }\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-enum-payload", source), "1\n2\n7\n8\n-1\n3\n");
    assert_eq!(run_source_raw("nested-enum-payload-raw", source, &["--no-optimize"]), "1\n2\n7\n8\n-1\n3\n");
}

#[test]
fn struct_fields_carry_enum_values() {
    let source = "enum Color { Red, Green, Blue }\n\
        struct Dot { c: Color, x: i64 }\n\
        fn main() -> i64 {\n\
            let col: Color = Green();\n\
            var d: Dot = Dot(col, 5);\n\
            print(d.x);\n\
            let copy: Color = d.c;\n\
            match copy { Red() => { print(1); } Green() => { print(2); } Blue() => { print(3); } }\n\
            let col2: Color = Blue();\n\
            d.c = col2;\n\
            let copy2: Color = d.c;\n\
            match copy2 { Red() => { print(4); } Green() => { print(5); } Blue() => { print(6); } }\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-enum-field", source), "5\n2\n6\n");
    assert_eq!(run_source_raw("nested-enum-field-raw", source, &["--no-optimize"]), "5\n2\n6\n");
}

#[test]
fn nested_aggregates_resolve_forward_and_deep() {
    // Root is declared before Branch, which is declared before Leaf, and the
    // read chain `root.branch.leaf.v` resolves through all three layouts.
    let source = "struct Root { branch: Branch }\n\
        struct Branch { leaf: Leaf, n: i64 }\n\
        struct Leaf { v: i64 }\n\
        fn main() -> i64 {\n\
            let leaf: Leaf = Leaf(11);\n\
            let branch: Branch = Branch(leaf, 2);\n\
            let root: Root = Root(branch);\n\
            print(root.branch.leaf.v);\n\
            print(root.branch.n);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-forward", source), "11\n2\n");
    assert_eq!(run_source_raw("nested-forward-raw", source, &["--no-optimize"]), "11\n2\n");
}

#[test]
fn wide_nested_structs_return_through_the_hidden_pointer() {
    // Pair is three slots, Wide two Pairs is six slots: the return uses sret.
    let source = "struct Pair { a: i64, b: i64, c: i64 }\n\
        struct Wide { p: Pair, q: Pair }\n\
        fn make(base: i64) -> Wide {\n\
            let a: Pair = Pair(base, base + 1, base + 2);\n\
            let b: Pair = Pair(base + 10, base + 11, base + 12);\n\
            let w: Wide = Wide(a, b);\n\
            return w;\n\
        }\n\
        fn main() -> i64 {\n\
            let w: Wide = make(1);\n\
            print(w.p.a);\n\
            print(w.p.c);\n\
            print(w.q.a);\n\
            print(w.q.c);\n\
            print(w.p.b + w.q.b);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("nested-sret", source), "1\n3\n11\n13\n14\n");
    assert_eq!(run_source_raw("nested-sret-raw", source, &["--no-optimize"]), "1\n3\n11\n13\n14\n");
}

#[test]
fn nested_aggregate_operands_are_type_checked() {
    assert_eq!(
        first_error_code(
            "struct Inner { x: i64 }\nstruct Outer { inner: Inner }\nfn main() -> i64 { let o: Outer = Outer(5); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct Inner { x: i64 }\nenum W { Has(Inner) }\nfn main() -> i64 { let w: W = Has(5); return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct Inner { x: i64 }\nstruct Outer { inner: Inner }\nfn main() -> i64 { let i: Inner = Inner(1); let o: Outer = Outer(i); let n: i64 = o.inner; return 0; }"
        ),
        "E3024"
    );
    assert_eq!(
        first_error_code(
            "struct Inner { x: i64 }\nstruct Outer { inner: Inner }\nfn main() -> i64 { let i: Inner = Inner(1); var o: Outer = Outer(i); let n: i64 = 2; o.inner = n; return 0; }"
        ),
        "E3020"
    );
    assert_eq!(
        first_error_code(
            "struct Inner { x: i64 }\nstruct Other { y: i64 }\nstruct Outer { inner: Inner }\nfn main() -> i64 { let i: Inner = Inner(1); var o: Outer = Outer(i); let z: Other = Other(2); o.inner = z; return 0; }"
        ),
        "E3020"
    );
}

#[test]
fn recursive_aggregates_are_refused() {
    let direct = first_error("struct Loop { next: Loop }\nfn main() -> i64 { return 0; }");
    assert_eq!(direct.code, "E3027");
    assert!(direct.message.contains("recursive"), "{}", direct.message);
    let mutual = first_error(
        "struct A { b: B }\nstruct B { a: A }\nfn main() -> i64 { return 0; }"
    );
    assert_eq!(mutual.code, "E3027");
    assert!(mutual.message.contains("recursive"), "{}", mutual.message);
    let tagged = first_error("enum Loop { V(Loop) }\nfn main() -> i64 { return 0; }");
    assert_eq!(tagged.code, "E3031");
    assert!(tagged.message.contains("recursive"), "{}", tagged.message);
}
