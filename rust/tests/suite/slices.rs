//! Safe slices: `[]u8`, `b"..."`, `len`, and the bounds trap.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-slices-{}-{}", std::process::id(), name));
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
fn slice_len_and_static_read_work() {
    assert_eq!(
        run_source("read", "fn main() -> i64 {\n\
            let s: []u8 = b\"abcd\";\n\
            print(slice_len(s));\n\
            print(s[2]);\n\
            return 0;\n\
        }"),
        "4\n99\n"
    );
}

#[test]
fn slice_dynamic_read_works() {
    assert_eq!(
        run_source("dynamic", "fn main() -> i64 {\n\
            let s: []u8 = b\"abcd\";\n\
            var i: i64 = 1;\n\
            print(s[i]);\n\
            return 0;\n\
        }"),
        "98\n"
    );
}

#[test]
fn byte_literal_is_a_slice() {
    assert_eq!(
        run_source("bytes", "fn main() -> i64 {\n\
            let s: []u8 = b\"abc\";\n\
            print(slice_len(s));\n\
            print(s[1]);\n\
            return 0;\n\
        }"),
        "3\n98\n"
    );
}

#[test]
fn slice_out_of_bounds_traps_with_exit_3() {
    let (code, _, stderr) = run_output(
        "oob",
        r#"fn main() -> i64 { let s: []u8 = b"ab"; print(s[2]); return 0; }"#,
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn array_to_slice_works() {
    assert_eq!(
        run_source("array-slice", "fn main() -> i64 {\n\
            var a: [3]u8 = [5, 6, 7];\n\
            let s: []u8 = a[..];\n\
            print(slice_len(s));\n\
            print(s[1]);\n\
            return 0;\n\
        }"),
        "3\n6\n"
    );
}

#[test]
fn slice_parameter_reads_elements() {
    assert_eq!(
        run_source("param-first", "fn first(s: []u8) -> i64 {\n\
            return s[0];\n\
        }\n\
        fn main() -> i64 {\n\
            print(first(b\"xyz\"));\n\
            return 0;\n\
        }"),
        "120\n"
    );
}

#[test]
fn slice_parameter_shifts_later_arguments() {
    assert_eq!(
        run_source("param-at", "fn at(s: []u8, i: i64) -> i64 {\n\
            return s[i];\n\
        }\n\
        fn main() -> i64 {\n\
            print(at(b\"abc\", 1));\n\
            return 0;\n\
        }"),
        "98\n"
    );
}

#[test]
fn slice_return_transfers_two_words() {
    assert_eq!(
        run_source("return-slice", "fn payload() -> []u8 {\n\
            return b\"wxyz\";\n\
        }\n\
        fn main() -> i64 {\n\
            let s: []u8 = payload();\n\
            print(slice_len(s));\n\
            print(s[0]);\n\
            return 0;\n\
        }"),
        "4\n119\n"
    );
}

#[test]
fn slice_after_four_scalars_rides_the_stack() {
    assert_eq!(
        run_source("param-stack", "fn pick(a: i64, b: i64, c: i64, d: i64, s: []u8) -> i64 {\n\
            return s[2] + a + b + c + d;\n\
        }\n\
        fn main() -> i64 {\n\
            print(pick(1, 2, 3, 4, b\"mnop\"));\n\
            return 0;\n\
        }"),
        "121\n"
    );
}

#[test]
fn u32_slice_reads_with_a_four_byte_stride() {
    assert_eq!(
        run_source("u32-slice", "fn second(s: []u32) -> i64 {\n\
            return s[1] as i64;\n\
        }\n\
        fn main() -> i64 {\n\
            var a: [3]u32 = [7, 40, 9];\n\
            let s: []u32 = a[..];\n\
            print(slice_len(s));\n\
            print(second(s));\n\
            return 0;\n\
        }"),
        "3\n40\n"
    );
}

#[test]
fn i64_slice_uses_the_eight_byte_stride() {
    assert_eq!(
        run_source("i64-slice", "fn sum(s: []i64) -> i64 {\n\
            return s[0] + s[1];\n\
        }\n\
        fn main() -> i64 {\n\
            var a: [2]i64 = [5, 7];\n\
            let s: []i64 = a[..];\n\
            print(sum(s));\n\
            return 0;\n\
        }"),
        "12\n"
    );
}

#[test]
fn slice_element_compare_does_not_read_a_frame_address() {
    // The fused `cmp [rbp+off], imm` array path once matched slices and read a
    // frame address the function never had.
    assert_eq!(
        run_source(
            "compare-slice",
            "fn main() -> i64 {\n\
                let v: []u8 = b\"abc\";\n\
                if v[0] >= 97 { print(1); }\n\
                if v[1] <= 98 { print(2); }\n\
                return 0;\n\
            }",
        ),
        "1\n2\n"
    );
}

#[test]
fn slice_returning_call_passes_both_words() {
    // A slice-returning call used directly as an argument was evaluated twice,
    // so the callee received a pointer as its length.
    assert_eq!(
        run_source(
            "nested-slice",
            "fn get() -> []u8 {\n\
                let s: []u8 = b\"i64\";\n\
                return s;\n\
            }\n\
            fn take(s: []u8) -> i64 {\n\
                return slice_len(s);\n\
            }\n\
            fn first(s: []u8) -> i64 {\n\
                return s[0] as i64;\n\
            }\n\
            fn main() -> i64 {\n\
                print(take(get()));\n\
                print(first(get()));\n\
                return 0;\n\
            }",
        ),
        "3\n105\n"
    );
}

#[test]
fn seventeen_argument_words_all_arrive() {
    // A rsp-relative store past 127 bytes was truncated to disp8, so the last
    // stack argument was written below rsp and lost.
    assert_eq!(
        run_source(
            "wide-args",
            "fn w(a: []u8, b: []u8, c: Buf, d: Buf, e: Buf, f: Buf, n: i64) -> i64 {\n\
                return slice_len(a) * 1000000 + slice_len(b) * 100000 + c.len * 10000 + d.len * 1000 + e.len * 100 + f.len * 10 + n;\n\
            }\n\
            fn main() -> i64 {\n\
                let c1: Buf = buf_new(4);\n\
                let c2: Buf = buf_new(4);\n\
                let c3: Buf = buf_new(4);\n\
                let c4: Buf = buf_new(4);\n\
                print(w(b\"xy\", b\"z\", c1, c2, c3, c4, 7));\n\
                return 0;\n\
            }",
        ),
        "2100007\n"
    );
}

#[test]
fn read_i64_le_special_case_reads_and_traps() {
    // The Rust backend lowers this exact function shape to a checked one-load;
    // the value and the bounds trap are both observable.
    let build = "fn read_i64_le(view: []u8, at: i64) -> i64 {\n\
        var value: i64 = 0;\n\
        var i: i64 = 0;\n\
        while i < 8 {\n\
            value = value + ((view[at + i] as i64) << (i * 8));\n\
            i = i + 1;\n\
        }\n\
        return value;\n\
    }\n\
    fn main() -> i64 {\n\
        var b: Buf = buf_new(32);\n\
        b = buf_push(b, 1);\n\
        b = buf_push(b, 2);\n\
        b = buf_push(b, 3);\n\
        b = buf_push(b, 4);\n\
        b = buf_push(b, 5);\n\
        b = buf_push(b, 6);\n\
        b = buf_push(b, 7);\n\
        b = buf_push(b, 8);\n\
        b = buf_push(b, 9);\n\
        b = buf_push(b, 10);\n\
        b = buf_push(b, 11);\n\
        b = buf_push(b, 12);\n\
        b = buf_push(b, 13);\n\
        b = buf_push(b, 14);\n\
        b = buf_push(b, 15);\n\
        b = buf_push(b, 16);\n\
        let v: []u8 = buf_view(b);\n\
        print(read_i64_le(v, 0));\n\
        print(read_i64_le(v, 1));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("read-i64-le", build),
        "578437695752307201\n650777868590383874\n"
    );
    let trapping = build.replace("print(read_i64_le(v, 1));", "print(read_i64_le(v, 9));");
    let (code, _, _) = run_output("read-i64-le-trap", &trapping);
    assert_eq!(code, Some(3), "a read past the slice traps");
}

#[test]
fn token_reader_special_cases_match_the_packed_records() {
    // The Rust backend lowers these three shapes by name and signature (ADR-623):
    // the library's guard (negative index, or the wrapped (index + 1) * 8 past the
    // length), then one checked load with the kind in the top four bits and the
    // value in the low sixty, or the implied index + 1. The values, the
    // out-of-bounds answers and the overflow trap are all observable.
    let build = "fn read_i64_le(view: []u8, at: i64) -> i64 {\n\
        var value: i64 = 0;\n\
        var i: i64 = 0;\n\
        while i < 8 {\n\
            value = value + ((view[at + i] as i64) << (i * 8));\n\
            i = i + 1;\n\
        }\n\
        return value;\n\
    }\n\
    fn token_kind(tokens: []u8, index: i64) -> i64 {\n\
        if index < 0 || (index + 2) * 4 > slice_len(tokens) {\n\
            return 5;\n\
        }\n\
        let word: i64 = read_i64_le(tokens, index * 4);\n\
        let kind: i64 = word & 7;\n\
        if kind != 0 {\n\
            return kind;\n\
        }\n\
        let payload: i64 = ushr(word, 3) & 536870911;\n\
        if payload == 0 {\n\
            return 5;\n\
        }\n\
        let at: i64 = slice_len(tokens) - payload;\n\
        if at < 0 || at + 8 > slice_len(tokens) {\n\
            return 5;\n\
        }\n\
        return ushr(read_i64_le(tokens, at), 60);\n\
    }\n\
    fn token_a(tokens: []u8, index: i64) -> i64 {\n\
        if index < 0 || (index + 2) * 4 > slice_len(tokens) {\n\
            return 0;\n\
        }\n\
        let word: i64 = read_i64_le(tokens, index * 4);\n\
        let kind: i64 = word & 7;\n\
        let payload: i64 = ushr(word, 3) & 536870911;\n\
        if kind == 2 || kind == 6 || kind == 7 {\n\
            return (ushr(payload, 9) << 32) + (payload & 511);\n\
        }\n\
        if kind == 0 {\n\
            if payload == 0 {\n\
                return 0;\n\
            }\n\
            let at: i64 = slice_len(tokens) - payload;\n\
            if at < 0 || at + 8 > slice_len(tokens) {\n\
                return 0;\n\
            }\n\
            return read_i64_le(tokens, at) & 1152921504606846975;\n\
        }\n\
        return payload;\n\
    }\n\
    fn token_b(tokens: []u8, index: i64) -> i64 {\n\
        if index < 0 || (index + 2) * 4 > slice_len(tokens) {\n\
            return 0;\n\
        }\n\
        return index + 1;\n\
    }\n\
    fn main() -> i64 {\n\
        var b: Buf = buf_new(16);\n\
        b = buf_push(b, 59);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        b = buf_push(b, 0);\n\
        let v: []u8 = buf_view(b);\n\
        print(token_kind(v, 0));\n\
        print(token_a(v, 0));\n\
        print(token_b(v, 0));\n\
        print(token_kind(v, 1));\n\
        print(token_a(v, 1));\n\
        print(token_b(v, 1));\n\
        print(token_kind(v, 0 - 1));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("token-readers", build),
        "3\n7\n1\n5\n0\n0\n5\n"
    );
    // index * 8 wraps to -8 past the guard, so the inline load takes the slice
    // trap exactly as the called read_i64_le did.
    let trapping = build.replace("print(token_kind(v, 0 - 1));", "print(token_kind(v, 9223372036854775807));");
    let (code, _, _) = run_output("token-readers-trap", &trapping);
    assert_eq!(code, Some(3), "a wrapped read past the slice traps");
}

#[test]
fn compare_special_cases_match_the_library_semantics() {
    // The Rust backend lowers str_compare, slice_equal and word_is by name and
    // signature (ADR-623): one rep-prefixed byte compare behind the same guards.
    // Prefix ties, empty slices, the wanted-word length check and the token
    // guard's out-of-bounds answers are all observable here.
    let build = "fn read_i64_le(view: []u8, at: i64) -> i64 {\n\
        var value: i64 = 0;\n\
        var i: i64 = 0;\n\
        while i < 8 {\n\
            value = value + ((view[at + i] as i64) << (i * 8));\n\
            i = i + 1;\n\
        }\n\
        return value;\n\
    }\n\
    fn token_kind(tokens: []u8, index: i64) -> i64 {\n\
        if index < 0 || (index + 2) * 4 > slice_len(tokens) {\n\
            return 5;\n\
        }\n\
        let word: i64 = read_i64_le(tokens, index * 4);\n\
        let kind: i64 = word & 7;\n\
        if kind != 0 {\n\
            return kind;\n\
        }\n\
        let payload: i64 = ushr(word, 3) & 536870911;\n\
        if payload == 0 {\n\
            return 5;\n\
        }\n\
        let at: i64 = slice_len(tokens) - payload;\n\
        if at < 0 || at + 8 > slice_len(tokens) {\n\
            return 5;\n\
        }\n\
        return ushr(read_i64_le(tokens, at), 60);\n\
    }\n\
    fn token_a(tokens: []u8, index: i64) -> i64 {\n\
        if index < 0 || (index + 2) * 4 > slice_len(tokens) {\n\
            return 0;\n\
        }\n\
        let word: i64 = read_i64_le(tokens, index * 4);\n\
        let kind: i64 = word & 7;\n\
        let payload: i64 = ushr(word, 3) & 536870911;\n\
        if kind == 2 || kind == 6 || kind == 7 {\n\
            return (ushr(payload, 9) << 32) + (payload & 511);\n\
        }\n\
        if kind == 0 {\n\
            if payload == 0 {\n\
                return 0;\n\
            }\n\
            let at: i64 = slice_len(tokens) - payload;\n\
            if at < 0 || at + 8 > slice_len(tokens) {\n\
                return 0;\n\
            }\n\
            return read_i64_le(tokens, at) & 1152921504606846975;\n\
        }\n\
        return payload;\n\
    }\n\
    fn str_compare(left: []u8, right: []u8) -> i64 {\n\
        let size_left: i64 = slice_len(left);\n\
        let size_right: i64 = slice_len(right);\n\
        var limit: i64 = size_left;\n\
        if size_right < limit {\n\
            limit = size_right;\n\
        }\n\
        var i: i64 = 0;\n\
        while i < limit {\n\
            let a: i64 = left[i] as i64;\n\
            let b: i64 = right[i] as i64;\n\
            if a < b {\n\
                return 0 - 1;\n\
            }\n\
            if a > b {\n\
                return 1;\n\
            }\n\
            i = i + 1;\n\
        }\n\
        if size_left < size_right {\n\
            return 0 - 1;\n\
        }\n\
        if size_left > size_right {\n\
            return 1;\n\
        }\n\
        return 0;\n\
    }\n\
    fn slice_equal(left: []u8, right: []u8) -> i64 {\n\
        if str_compare(left, right) == 0 {\n\
            return 1;\n\
        }\n\
        return 0;\n\
    }\n\
    fn word_is(text: []u8, tokens: []u8, index: i64, want: []u8) -> i64 {\n\
        if token_kind(tokens, index) != 2 {\n\
            return 0;\n\
        }\n\
        let packed_word: i64 = token_a(tokens, index);\n\
        let at: i64 = slice_data(text) + ushr(packed_word, 32);\n\
        let word: []u8 = slice_from(at, packed_word & 4294967295);\n\
        return slice_equal(word, want);\n\
    }\n\
    fn main() -> i64 {\n\
        print(str_compare(b\"\", b\"\"));\n\
        print(str_compare(b\"\", b\"a\"));\n\
        print(str_compare(b\"ab\", b\"a\"));\n\
        print(str_compare(b\"a\", b\"ab\"));\n\
        print(str_compare(b\"b\", b\"ab\"));\n\
        print(str_compare(b\"ab\", b\"ab\"));\n\
        print(str_compare(b\"~\", b\"a\"));\n\
        print(slice_equal(b\"\", b\"\"));\n\
        print(slice_equal(b\"ab\", b\"ab\"));\n\
        print(slice_equal(b\"ab\", b\"ba\"));\n\
        var t: Buf = buf_new(16);\n\
        t = buf_push(t, 18);\n\
        t = buf_push(t, 64);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 2);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        t = buf_push(t, 0);\n\
        let text: []u8 = b\"....fn..\";\n\
        let tv: []u8 = buf_view(t);\n\
        print(word_is(text, tv, 0, b\"fn\"));\n\
        print(word_is(text, tv, 0, b\"fz\"));\n\
        print(word_is(text, tv, 0, b\"f\"));\n\
        print(word_is(text, tv, 1, b\"\"));\n\
        print(word_is(text, tv, 0 - 1, b\"fn\"));\n\
        print(word_is(text, tv, 5, b\"fn\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("compare-special-cases", build),
        "0\n-1\n1\n-1\n1\n0\n1\n1\n1\n0\n1\n0\n0\n1\n0\n0\n"
    );
}


#[test]
fn float_and_integer_array_fills_agree() {
    let out = run_source("array-fill", "fn main() -> i64 {\n\
        var a: [16]f64 = [2.5; 16];\n\
        print_float(a[0]);\n\
        print_float(a[15]);\n\
        var b: [16]f64 = [0.0; 16];\n\
        print_float(b[7]);\n\
        var c: [16]i64 = [7; 16];\n\
        print(c[0] + c[15]);\n\
        return 0;\n\
    }");
    assert_eq!(out, "2.500000\n2.500000\n0.000000\n14\n");
}


#[test]
fn negative_and_parenthesised_fills_use_the_loop() {
    let out = run_source("negative-fill", "fn main() -> i64 {\n\
        var a: [16]i64 = [-1; 16];\n\
        var b: [16]f64 = [-1.5; 16];\n\
        var c: [16]i64 = [(-2); 16];\n\
        var m: [16]i64 = [-9223372036854775808; 16];\n\
        var z: [16]f64 = [-0.0; 16];\n\
        print(a[0]);\n\
        print(a[15]);\n\
        print_float(b[0]);\n\
        print_float(b[15]);\n\
        print(c[0]);\n\
        print(m[0]);\n\
        print(f64_bits(z[0]));\n\
        return 0;\n\
    }");
    assert_eq!(out, "-1\n-1\n-1.500000\n-1.500000\n-2\n-9223372036854775808\n-9223372036854775808\n");
}
