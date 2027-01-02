//! The JSON toolkit as a stdlib module (ADR-756).
//!
//! A JSON value is one tagged i64 word (null, bool, int, boxed float, string
//! handle, object or array region). Every test drives the module through a
//! consumer package compiled against `lib/std`, in both optimised and
//! unoptimised code generation, so the region walks and the inlined builtins
//! agree on the arena layout. The cairn `print` builtin ends every number
//! with a newline, so each expected value sits on its own line.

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
    let folder = std::env::temp_dir().join(format!("cairn-json-{}-{}", std::process::id(), name));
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

/// Run one consumer program under both optimisation settings and demand the
/// same clean exit and output from each.
fn assert_both(name: &str, main: &str, expected: &str) {
    let (code, stdout, stderr) = run_consumer(&format!("{name}-opt"), main, true);
    assert_eq!(code, Some(0), "{name} optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_consumer(&format!("{name}-raw"), main, false);
    assert_eq!(code, Some(0), "{name} unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

#[test]
fn a_nested_document_round_trips() {
    assert_both(
        "round-trip",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::error_offset;

fn main() -> i64 {
    let doc: str = "{\"name\":\"ada\",\"n\":42,\"pi\":3.5,\"flags\":[true,false,null],\"nest\":{\"a\":[1,2,3]}}";
    let v: i64 = parse(doc);
    if error_offset(v) >= 0 {
        print_str("ERR at ");
        print(error_offset(v));
        return 1;
    }
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "{\"name\":\"ada\",\"n\":42,\"pi\":3.500000,\"flags\":[true,false,null],\"nest\":{\"a\":[1,2,3]}}\n",
    );
}

#[test]
fn arrays_nest_and_empty_containers_round_trip() {
    assert_both(
        "arrays",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::len;
use std::json::val_at;
use std::json::as_int;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("[[1,2],[3],[],\"s\",null,true]");
    if error_offset(v) >= 0 { print_str("ERR"); return 1; }
    print(len(v));
    print(len(val_at(v, 0)));
    print(len(val_at(v, 2)));
    print(as_int(val_at(val_at(v, 1), 0)));
    print_str(stringify(val_at(v, 2)));
    print_char(10);
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "6\n2\n0\n3\n[]\n[[1,2],[3],[],\"s\",null,true]\n",
    );
}

#[test]
fn objects_expose_keys_values_and_membership() {
    assert_both(
        "objects",
        r#"use std::json::parse;
use std::json::get;
use std::json::has;
use std::json::key_at;
use std::json::len;
use std::json::as_int;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("{\"a\":1,\"b\":{\"c\":2}}");
    if error_offset(v) >= 0 { print_str("ERR"); return 1; }
    print(len(v));
    print(as_int(get(v, "a")));
    print(has(v, "b"));
    print(has(v, "zz"));
    print_str(key_at(v, 1));
    print_char(10);
    print(as_int(get(get(v, "b"), "c")));
    print(as_int(get(v, "missing")));
    return 0;
}
"#,
        "2\n1\n1\n0\nb\n2\n0\n",
    );
}

#[test]
fn duplicate_keys_keep_the_last_value() {
    assert_both(
        "dup-keys",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::get;
use std::json::len;
use std::json::as_int;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("{\"x\":1,\"y\":2,\"x\":9}");
    if error_offset(v) >= 0 { print_str("ERR"); return 1; }
    print(len(v));
    print(as_int(get(v, "x")));
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "2\n9\n{\"x\":9,\"y\":2}\n",
    );
}

#[test]
fn integers_stay_exact_inside_the_tagged_range() {
    assert_both(
        "int-forms",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::kind;
use std::json::as_int;
use std::json::error_offset;

fn main() -> i64 {
    print_str(stringify(parse("0")));
    print_char(10);
    print_str(stringify(parse("-17")));
    print_char(10);
    let edge: i64 = parse("1152921504606846975");
    print(kind(edge));
    print(as_int(edge));
    print_str(stringify(parse("1152921504606846976")));
    print_char(10);
    return 0;
}
"#,
        "0\n-17\n2\n1152921504606846975\n1152921504606846976.000000\n",
    );
}

#[test]
fn floats_render_fixed_point_and_extremes_box_cleanly() {
    assert_both(
        "float-forms",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::error_offset;

fn main() -> i64 {
    print_str(stringify(parse("0.1")));
    print_char(10);
    print_str(stringify(parse("2.5e3")));
    print_char(10);
    print_str(stringify(parse("-4.2E-2")));
    print_char(10);
    print_str(stringify(parse("1e-400")));
    print_char(10);
    print_str(stringify(parse("1e400")));
    print_char(10);
    print_str(stringify(parse("-1e400")));
    print_char(10);
    return 0;
}
"#,
        "0.100000\n2500.000000\n-0.042000\n0.000000\n1e999\n-1e999\n",
    );
}

#[test]
fn a_wide_integer_boxes_through_the_float_tag() {
    assert_both(
        "wide-int",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::kind;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("1234567890123456789");
    if error_offset(v) >= 0 { print_str("ERR"); return 1; }
    print(kind(v));
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "3\n1234567890123456768.000000\n",
    );
}

#[test]
fn escapes_and_surrogate_pairs_decode_to_utf8() {
    assert_both(
        "escapes",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::as_str;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("\"A\\u0041\\n\\t\\\"\\\\/\\b\\f\\r\\uD83D\\uDE00\"");
    if error_offset(v) >= 0 {
        print_str("ERR ");
        print(error_offset(v));
        return 1;
    }
    let s: str = as_str(v);
    print(str_len(s));
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "14\n\"AA\\n\\t\\\"\\\\/\\b\\f\\r\u{1F600}\"\n",
    );
}

#[test]
fn builders_cover_every_tag() {
    assert_both(
        "builders",
        r#"use std::json::from_null;
use std::json::from_bool;
use std::json::from_int;
use std::json::from_float;
use std::json::from_str;
use std::json::stringify;

fn main() -> i64 {
    print_str(stringify(from_null()));
    print_char(10);
    print_str(stringify(from_bool(1)));
    print_char(10);
    print_str(stringify(from_bool(0)));
    print_char(10);
    print_str(stringify(from_int(0 - 3)));
    print_char(10);
    print_str(stringify(from_float(2.5)));
    print_char(10);
    print_str(stringify(from_str("hi")));
    print_char(10);
    return 0;
}
"#,
        "null\ntrue\nfalse\n-3\n2.500000\n\"hi\"\n",
    );
}

#[test]
fn broken_documents_report_byte_offsets() {
    assert_both(
        "error-offsets",
        r#"use std::json::parse;
use std::json::error_offset;

fn main() -> i64 {
    print(error_offset(parse("{\"a\":}")));
    print(error_offset(parse("[1,2")));
    print(error_offset(parse("{\"a\":1}x")));
    print(error_offset(parse("")));
    print(error_offset(parse("[1,2,]")));
    print(error_offset(parse("nul")));
    print(error_offset(parse("\"unterminated")));
    return 0;
}
"#,
        "5\n4\n7\n0\n5\n0\n13\n",
    );
}

#[test]
fn nesting_past_the_depth_limit_reports_an_error() {
    assert_both(
        "depth-limit",
        r#"use std::json::parse;
use std::json::error_offset;

fn main() -> i64 {
    print(error_offset(parse("[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]")));
    return 0;
}
"#,
        "64\n",
    );
}

#[test]
fn whitespace_is_insensitive_everywhere() {
    assert_both(
        "whitespace",
        r#"use std::json::parse;
use std::json::stringify;
use std::json::error_offset;

fn main() -> i64 {
    let v: i64 = parse("  { \"a\" : [ 1 , 2 ] , \"b\" : null }\n");
    if error_offset(v) >= 0 { print_str("ERR"); return 1; }
    print_str(stringify(v));
    print_char(10);
    return 0;
}
"#,
        "{\"a\":[1,2],\"b\":null}\n",
    );
}
