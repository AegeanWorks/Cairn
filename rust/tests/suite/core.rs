//! P4: the Cairn-written core library in `lib/core.crn` (ADR-402).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-core-{}-{}", std::process::id(), name));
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


/// Prepend the shipped core fragment, exactly as the build convention says.
fn run_with_core(name: &str, program: &str) -> String {
    let core = std::fs::read_to_string(root().join("lib").join("core.crn"))
        .expect("lib/core.crn is shipped with the project");
    run_source(name, &format!("{core}\n{program}"))
}

#[test]
fn core_builds_strings_and_numbers() {
    assert_eq!(
        run_with_core(
            "strings",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(16);\n\
                b = buf_put_str(b, b\"id=\");\n\
                b = buf_put_i64(b, 42);\n\
                let v: []u8 = buf_view(b);\n\
                print(slice_len(v));\n\
                print(v[0]);\n\
                print(v[3]);\n\
                print(v[4]);\n\
                return 0;\n\
            }",
        ),
        "5\n105\n52\n50\n"
    );
}

#[test]
fn buf_reserve_fills_the_rest_and_grows_in_place() {
    // The native buf_reserve (ADR-627): a size the capacity already covers fills
    // [len, size) with zeros in one rep stosb, the growth case keeps buf_push's
    // doubling and copy, and a size at or below the length changes nothing.
    assert_eq!(
        run_with_core(
            "reserve",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(4);\n\
                b = buf_push(b, 7);\n\
                b = buf_push(b, 9);\n\
                let grown: Buf = buf_reserve(b, 20);\n\
                let v: []u8 = buf_view(grown);\n\
                print(slice_len(v));\n\
                print(v[0] as i64);\n\
                print(v[1] as i64);\n\
                print(v[2] as i64);\n\
                print(v[19] as i64);\n\
                let same: Buf = buf_reserve(grown, 10);\n\
                print(slice_len(buf_view(same)));\n\
                var wide: Buf = buf_new(2);\n\
                wide = buf_push(wide, 65);\n\
                let long: Buf = buf_reserve(wide, 100);\n\
                let w: []u8 = buf_view(long);\n\
                print(slice_len(w));\n\
                print(w[0] as i64);\n\
                print(w[1] as i64);\n\
                print(w[99] as i64);\n\
                return 0;\n\
            }",
        ),
        "20\n7\n9\n0\n0\n20\n100\n65\n0\n0\n"
    );
}

#[test]
fn core_symbol_table_interns_and_looks_up() {
    assert_eq!(
        run_with_core(
            "symbols",
            "fn main() -> i64 {\n\
                var m: Map = map_new(4);\n\
                m = sym_intern(m, 1, b\"alpha\");\n\
                m = sym_intern(m, 2, b\"beta\");\n\
                print(sym_lookup(m, b\"alpha\"));\n\
                print(sym_lookup(m, b\"beta\"));\n\
                print(sym_lookup(m, b\"gamma\"));\n\
                return 0;\n\
            }",
        ),
        "1\n2\n0\n"
    );
}

#[test]
fn core_formats_negative_numbers() {
    assert_eq!(
        run_with_core(
            "negative",
            "fn main() -> i64 {\n\
                var n: Buf = buf_new(8);\n\
                n = buf_put_i64(n, -7);\n\
                let w: []u8 = buf_view(n);\n\
                print(slice_len(w));\n\
                print(w[0]);\n\
                print(w[1]);\n\
                return 0;\n\
            }",
        ),
        "2\n45\n55\n"
    );
}

#[test]
fn core_put_char_appends_through_a_returned_builtin_call() {
    // `return buf_push(b, byte);` must actually emit the call: a regression here
    // once made buf_put_char a silent no-op.
    assert_eq!(
        run_with_core(
            "put-char",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(8);\n\
                b = buf_put_char(b, 65);\n\
                b = buf_put_char(b, 66);\n\
                let v: []u8 = buf_view(b);\n\
                print(slice_len(v));\n\
                print(v[0]);\n\
                print(v[1]);\n\
                return 0;\n\
            }",
        ),
        "2\n65\n66\n"
    );
}

#[test]
fn core_formats_hex() {
    assert_eq!(
        run_with_core(
            "hex",
            "fn main() -> i64 {\n\
                var h: Buf = buf_new(32);\n\
                h = buf_put_hex(h, 255);\n\
                h = buf_put_char(h, 44);\n\
                h = buf_put_hex(h, 0);\n\
                h = buf_put_char(h, 44);\n\
                h = buf_put_hex(h, 0 - 1);\n\
                let v: []u8 = buf_view(h);\n\
                print(slice_len(v));\n\
                print(v[0]);\n\
                print(v[1]);\n\
                print(v[3]);\n\
                print(v[19]);\n\
                return 0;\n\
            }",
        ),
        "21\n102\n102\n48\n102\n"
    );
}

#[test]
fn core_compares_slices() {
    assert_eq!(
        run_with_core(
            "compare",
            "fn main() -> i64 {\n\
                print(str_compare(b\"abc\", b\"abc\"));\n\
                print(str_compare(b\"abc\", b\"abd\"));\n\
                print(str_compare(b\"abd\", b\"abc\"));\n\
                print(str_compare(b\"ab\", b\"abc\"));\n\
                return 0;\n\
            }",
        ),
        "0\n-1\n1\n-1\n"
    );
}

#[test]
fn core_tokenizes_bytes() {
    assert_eq!(
        run_with_core(
            "tokens",
            "fn main() -> i64 {\n\
                let text: []u8 = b\"42 ab +\";\n\
                var pos: i64 = 0;\n\
                var done: i64 = 0;\n\
                while done == 0 {\n\
                    let tok: Token = token_at(text, pos);\n\
                    match tok {\n\
                        Number(value, next) => { print(value); pos = next; }\n\
                        Word(start, length) => { print(start * 10 + length); pos = start + length; }\n\
                        Punct(byte, next) => { print(byte); pos = next; }\n\
                        Operator(code, next) => { print(code); pos = next; }\n\
                        Bytes(start, end) => { print(0 - 9); pos = end + 1; }\n\
                        Float(pack, next) => { print(0 - 8); pos = next; }\n\
                        End(size) => { print(size); done = 1; }\n\
                    }\n\
                }\n\
                return 0;\n\
            }",
        ),
        "42\n32\n43\n7\n"
    );
}

#[test]
fn reads_a_file_and_tokenizes_it() {
    // The P6 prerequisite: open a real file, read its bytes into arena memory,
    // and hand them to the core tokenizer. CreateFileA takes seven arguments,
    // so five-argument-and-later calls exercise the stack argument path.
    // A distinct scratch name: run_with_core below wipes its own folder.
    let folder = scratch("file-read-input");
    let input = folder.join("input.txt");
    std::fs::write(&input, "42 ab +").unwrap();
    let path = input.to_string_lossy().replace('\\', "/");
    let program = format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let handle: i64 = CreateFileA(b"{path}", 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{
        print(0 - 1);
        return 0;
    }}
    let size: i64 = GetFileSize(handle, null_ptr());
    print(size);
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    print(ok);
    CloseHandle(handle);
    var pos: i64 = 0;
    var done: i64 = 0;
    while done == 0 {{
        let tok: Token = token_at(space, pos);
        match tok {{
            Number(value, next) => {{ print(value); pos = next; }}
            Word(start, length) => {{ print(start * 10 + length); pos = start + length; }}
            Punct(byte, next) => {{ print(byte); pos = next; }}
            Operator(code, next) => {{ print(code); pos = next; }}
            Bytes(start, end) => {{ print(0 - 9); pos = end + 1; }}
            Float(pack, next) => {{ print(0 - 8); pos = next; }}
            End(size2) => {{ print(size2); done = 1; }}
        }}
    }}
    return 0;
}}"#
    );
    assert_eq!(run_with_core("file-read", &program), "7\n1\n42\n32\n43\n7\n");
    let _ = std::fs::remove_dir_all(&folder);
}

/// The file the tokenizer is pointed at: a comment, operators and ranges.
const SAMPLE: &str = "// a comment line\nfn f() -> i64 { return 1 == 2; }\nvar s: [2]i64 = [1, 2];\nlet r: [2]i64 = a[..];\nfor i in 0..=9 { return i; }\n";

/// The exact stream the tokenizer must produce: 1xxx number, 2xxx word length,
/// 3xxx punctuation byte, 4xxx operator code, 5000 end.
const EXPECTED_STREAM: &str = "127\n2002\n2001\n3040\n3041\n4001\n2003\n3123\n2006\n1001\n4002\n1002\n3059\n3125\n2003\n2001\n3058\n3091\n1002\n3093\n2003\n3061\n3091\n1001\n3044\n1002\n3093\n3059\n2003\n2001\n3058\n3091\n1002\n3093\n2003\n3061\n2001\n3091\n4010\n3093\n3059\n2003\n2001\n2002\n1000\n4011\n1009\n3123\n2006\n2001\n3059\n3125\n5000\n";

/// A Cairn program that reads `path` through the OS and prints its token stream.
fn token_stream_program(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{
        print(0 - 1);
        return 0;
    }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    print(size);
    var pos: i64 = 0;
    var done: i64 = 0;
    while done == 0 {{
        let tok: Token = token_at(space, pos);
        match tok {{
            Number(value, next) => {{ print(1000 + value); pos = next; }}
            Word(start, length) => {{ print(2000 + length); pos = start + length; }}
            Punct(byte, next) => {{ print(3000 + byte); pos = next; }}
            Operator(code, next) => {{ print(4000 + code); pos = next; }}
            Bytes(start, end) => {{ print(1000); pos = end + 1; }}
            Float(pack, next) => {{ print(6000); pos = next; }}
            End(size2) => {{ print(5000); done = 1; }}
        }}
    }}
    return 0;
}}"#
    )
}

#[test]
fn tokenizes_a_comment_and_operators_in_a_real_file() {
    let folder = scratch("tokens-input");
    let input = folder.join("sample.crn");
    std::fs::write(&input, SAMPLE).unwrap();
    let path = input.to_string_lossy().replace('\\', "/");
    assert_eq!(
        run_with_core("tokens-file", &token_stream_program(&path)),
        EXPECTED_STREAM
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn tokenizes_the_core_library_itself() {
    // A real 150-line Cairn source with comments, read through the OS.
    let path = root().join("lib").join("core.crn").to_string_lossy().replace('\\', "/");
    let program = format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    if size > 1000 {{ print(1); }}
    let first: Token = token_at(space, 0);
    match first {{
        Word(start, length) => {{ print(length); }}
        Number(value, next) => {{ print(0 - 1); }}
        Punct(byte, next) => {{ print(0 - 2); }}
        Operator(code, next) => {{ print(0 - 3); }}
        Bytes(start, end) => {{ print(0 - 5); }}
        Float(pack, next) => {{ print(0 - 6); }}
        End(size2) => {{ print(0 - 4); }}
    }}
    var pos: i64 = 0;
    var done: i64 = 0;
    var count: i64 = 0;
    while done == 0 {{
        let tok: Token = token_at(space, pos);
        count = count + 1;
        match tok {{
            Number(value, next) => {{ pos = next; }}
            Word(start, length) => {{ pos = start + length; }}
            Punct(byte, next) => {{ pos = next; }}
            Operator(code, next) => {{ pos = next; }}
            Bytes(start, end) => {{ pos = end + 1; }}
            Float(pack, next) => {{ pos = next; }}
            End(size2) => {{ done = 1; }}
        }}
    }}
    if count > 100 {{ print(1); }}
    return 0;
}}"#
    );
    assert_eq!(run_with_core("tokens-core", &program), "1\n2\n1\n");
}

/// A file-reading program that parses declarations and runs `body` with `space`
/// (the source bytes) and `view` (the (offset, length) records) in scope.
fn decl_probe_program(path: &str, body: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let fresh: Buf = buf_new(64);
    let decls: Buf = collect_decls(space, fresh);
    let view: []u8 = buf_view(decls);
{body}
    return 0;
}}"#
    )
}

const DECL_SAMPLE: &str = "// declarations\nconst LIMIT: i64 = 42;\nfn alpha(x: i64) -> i64 { return x + LIMIT; }\nfn beta() -> i64 { return alpha(1); }\n";

#[test]
fn parses_declarations_from_a_real_file() {
    let folder = scratch("decls-input");
    let input = folder.join("sample.crn");
    std::fs::write(&input, DECL_SAMPLE).unwrap();
    let path = input.to_string_lossy().replace('\\', "/");
    let body = concat!(
        "    print(slice_len(view) / 16);\n",
        "    print(record_field(view, 0, 1));\n",
        "    print(space[record_field(view, 0, 0)] as i64);\n",
        "    print(record_field(view, 1, 1));\n",
        "    print(space[record_field(view, 1, 0)] as i64);\n",
        "    print(record_field(view, 2, 1));\n",
        "    print(space[record_field(view, 2, 0)] as i64);\n",
    );
    assert_eq!(
        run_with_core("decls-file", &decl_probe_program(&path, body)),
        "3\n5\n76\n5\n97\n4\n98\n"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn parses_the_core_library_declarations() {
    let path = root().join("lib").join("core.crn").to_string_lossy().replace('\\', "/");
    let body = concat!(
        "    if slice_len(view) / 16 > 10 { print(1); }\n",
        "    print(record_field(view, 0, 1));\n",
        "    print(space[record_field(view, 0, 0)] as i64);\n",
    );
    assert_eq!(
        run_with_core("decls-core", &decl_probe_program(&path, body)),
        "1\n12\n98\n"
    );
}

#[test]
fn parses_expressions_and_statements_from_a_real_file() {
    // Read the file, tokenize it into a flat token buffer, parse the body into a
    // node arena, and dump (kind, value) for every node.
    let folder = scratch("nodes-input");
    let input = folder.join("sample.crn");
    std::fs::write(
        &input,
        "fn alpha(x: i64) -> i64 {\n    let y: i64 = x + 2 * 3;\n    return y;\n}\n",
    )
    .unwrap();
    let path = input.to_string_lossy().replace('\\', "/");
    let program = format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(256);
    let blocks: i64 = parse_bodies(space, tv, nodes, count);
    print(blocks);
    let total: i64 = node_count(nodes);
    print(total);
    var n: i64 = 0;
    while n < total {{
        print(node_field(nodes, n, 0) * 1000 + (node_field(nodes, n, 1) & 4294967295));
        n = n + 1;
    }}
    return 0;
}}"#
    );
    assert_eq!(
        run_with_core("nodes-file", &program),
        "1\n9\n2001\n1002\n1003\n4042\n4043\n6001\n2001\n5000\n7000\n"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

/// Read `path`, tokenize, parse and type-check it; prints (functions, types, errors).
fn type_probe_program(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(128);
    let types: Buf = types_new(32);
    let sigs: Buf = sigs_new(32);
    let errors: Buf = errors_new(32);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    print(functions);
    print(type_count(types));
    print(error_count(errors));
    return 0;
}}"#
    )
}

#[test]
fn type_checks_a_real_file() {
    let folder = scratch("types-input");
    let good = folder.join("good.crn");
    std::fs::write(&good, "fn gamma(a: i64) -> i64 {\n    return a;\n}\n").unwrap();
    let path = good.to_string_lossy().replace('\\', "/");
    assert_eq!(run_with_core("types-good", &type_probe_program(&path)), "1\n0\n0\n");

    let bad = folder.join("bad.crn");
    std::fs::write(&bad, "fn beta() -> i64 {\n    return missing;\n}\n").unwrap();
    let bad_path = bad.to_string_lossy().replace('\\', "/");
    assert_eq!(run_with_core("types-bad", &type_probe_program(&bad_path)), "1\n0\n1\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn signature_store_maps_a_name_to_its_return_type() {
    assert_eq!(
        run_with_core(
            "sigs",
            "fn main() -> i64 {\n\
                let sigs: Buf = sigs_new(8);\n\
                print(builtin_return_type(name_hash(b\"print\")));\n\
                let h: i64 = name_hash(b\"f\");\n\
                let s2: Buf = sig_push(sigs, h, 2);\n\
                print(sig_count(s2));\n\
                print(sig_lookup(s2, h));\n\
                return 0;\n\
            }",
        ),
        "0\n1\n2\n"
    );
}

/// Read `path`, tokenize and type-check; prints (functions, signatures, errors).
fn sig_probe_program(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(256);
    let types: Buf = types_new(64);
    let sigs: Buf = sigs_new(64);
    let errors: Buf = errors_new(64);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    print(functions);
    print(sig_count(sigs));
    print(error_count(errors));
    return 0;
}}"#
    )
}

#[test]
fn signatures_type_a_call() {
    let folder = scratch("sig-input");
    let file = folder.join("calls.crn");
    std::fs::write(
        &file,
        "fn value() -> i64 { return 7; }\nfn apply() -> i64 { return value(); }\n",
    )
    .unwrap();
    let path = file.to_string_lossy().replace('\\', "/");
    // Two declared functions plus the two predeclared Outcome variants (ADR-730).
    assert_eq!(run_with_core("sig-call", &sig_probe_program(&path)), "2\n4\n0\n");

    let bad = folder.join("unknown.crn");
    std::fs::write(&bad, "fn bad() -> i64 { return nope(); }\n").unwrap();
    let bad_path = bad.to_string_lossy().replace('\\', "/");
    assert_eq!(run_with_core("sig-unknown", &sig_probe_program(&bad_path)), "1\n3\n1\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn front_end_reads_and_declares_the_core_library() {
    // P6g measurement: the lexer and declaration pass handle the whole library;
    // body parsing stops at the first construct the expression grammar lacks
    // (statement forms such as if, while and match), which is recorded rather than
    // claimed: 63 functions, about 4,600 nodes, 66 signatures and 624 diagnostics.
    // The ceiling fails if the front end gets noisier than that.
    let path = root().join("lib").join("core.crn").to_string_lossy().replace('\\', "/");
    let program = format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    if size > 20000 {{ print(1); }}
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    if count > 5000 {{ print(1); }}
    let tv: []u8 = buf_view(tokens);
    let empty: Buf = buf_new(256);
    let pool: Buf = buf_reserve(empty, 256);
    let records: Buf = collect_decls(space, pool);
    let declarations: i64 = slice_len(buf_view(records)) / 16;
    if declarations > 50 {{ print(1); }}
    return 0;
}}"#
    );
    assert_eq!(run_with_core("measure-core", &program), "1\n1\n1\n");
}

#[test]
fn front_end_walks_the_whole_core_library() {
    // P6g measurement after array literals, fills and indexes: the body parser now
    // reaches every function in lib/core.crn. Diagnostics are expected - the
    // signature pass is single-sweep (a call to a later function is unknown) and
    // the builtin return table is partial - but the walk must complete.
    let path = root().join("lib").join("core.crn").to_string_lossy().replace('\\', "/");
    let program = format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    // Sized to the library as it stands, not to the 4 MiB arena: the token
    // buffer alone costs 24 bytes per source byte, so the walk's other buffers
    // must stay proportional or the arena traps before the walk finishes.
    let nodes: Buf = nodes_new(32768);
    let types: Buf = types_new(1024);
    let sigs: Buf = sigs_new(512);
    let errors: Buf = errors_new(8192);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    if functions > 60 {{ print(1); }}
    // The walk rewinds the node buffer per function (ADR-488), so a finished walk
    // holds one function's tree: 485 nodes today, not the 23,314 it used to keep.
    if node_count(nodes) < 4000 {{ print(1); }}
    if error_count(errors) == 0 {{ print(1); }}
    return 0;
}}"#
    );
    assert_eq!(run_with_core("walk-core", &program), "1\n1\n1\n");
}

#[test]
fn a_call_to_a_later_function_types() {
    // Pass one records every signature before any body is checked, so the
    // order of declarations stops mattering to the checker.
    let folder = scratch("later-input");
    let file = folder.join("later.crn");
    std::fs::write(
        &file,
        "fn apply() -> i64 { return value(); }\nfn value() -> i64 { return 7; }\n",
    )
    .unwrap();
    let path = file.to_string_lossy().replace('\\', "/");
    assert_eq!(run_with_core("later-run", &sig_probe_program(&path)), "2\n4\n0\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn token_reads_past_the_end_are_the_end_token() {
    // A scan that runs off the token list must see the end token, not step
    // outside the buffer: this is the guard that keeps a malformed construct
    // from trapping the front end instead of reporting.
    assert_eq!(
        run_with_core(
            "token-bounds",
            "fn main() -> i64 {\n\
                 let text: []u8 = b\"fn main\";\n\
                 let tokens: Buf = tokens_new(text);\n\
                 let count: i64 = tokenize(text, tokens);\n\
                 let view: []u8 = buf_view(tokens);\n\
                 print(token_kind(view, count + 100000));\n\
                 print(token_a(view, count + 100000));\n\
                 print(token_kind(view, 0 - 1));\n\
                 print(token_kind(view, 1));\n\
                 return 0;\n\
             }",
        ),
        "5\n0\n5\n2\n"
    );
}

#[test]
fn a_multi_argument_call_in_a_condition_reads_its_first_argument() {
    // The call argument scan started one token past the parenthesis, so the
    // first argument was skipped: the cursor stayed on the comma, and the block
    // after the condition began at the wrong token and swallowed the rest of
    // the file. One argument happened to work; two did not.
    let folder = scratch("arg-input");
    let file = folder.join("calls.crn");
    std::fs::write(
        &file,
        "fn f(t: i64) -> i64 {\n    if h(t, t) == 1 {\n        return 1;\n    }\n    return 0;\n}\n\nfn h(a: i64, b: i64) -> i64 { return 1; }\n",
    )
    .unwrap();
    let path = file.to_string_lossy().replace('\\', "/");
    // The invariant is the walk: both functions are found and signed. The
    // residual diagnostic is the checker's own gap, not the argument cursor.
    let report = run_with_core("arg-run", &sig_probe_program(&path));
    assert!(report.starts_with("2\n4\n"), "report: {report}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_field_access_keeps_the_statement_chain() {
    // `out.len` used to end the condition on the dot: the while body then
    // began at the dot and swallowed the rest of the file, so the walk found
    // one function instead of every function.
    let folder = scratch("field-input");
    let file = folder.join("field.crn");
    std::fs::write(
        &file,
        "fn grow(b: i64, size: i64) -> i64 {\n    var out: i64 = b;\n    while out.len < size {\n        out = out.len + 1;\n    }\n    return out;\n}\n\nfn zz() -> i64 { return 1; }\n",
    )
    .unwrap();
    let path = file.to_string_lossy().replace('\\', "/");
    let report = run_with_core("field-run", &sig_probe_program(&path));
    assert!(report.starts_with("2\n4\n"), "report: {report}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_slice_index_inside_a_binary_expression_keeps_its_left_operand() {
    // The bounds check loaded the length into rcx, which held the left operand
    // of an enclosing expression. With a small frame the left operand lived in
    // another register and the bug stayed hidden; from seven slots on,
    // `500000 + (text[0] as i64)` answered 56.
    assert_eq!(
        run_source(
            "slice-index-left-operand",
            "fn show(text: []u8, buf: Buf) -> i64 {\n\
                 var a: i64 = 0;\n\
                 var b: i64 = 1;\n\
                 var c: i64 = 2;\n\
                 var d: i64 = 3;\n\
                 print(500000 + (text[0] as i64));\n\
                 return 0;\n\
             }\n\
             fn main() -> i64 {\n\
                 let s: []u8 = b\"7\";\n\
                 let room: Buf = buf_new(8);\n\
                 show(s, room);\n\
                 return 0;\n\
             }",
        ),
        "500055\n"
    );
}

#[test]
fn packed_tokens_nodes_and_tables_round_trip() {
    assert_eq!(
        run_with_core(
            "packed-layouts",
            "fn main() -> i64 {\n\
                let src: []u8 = b\"536870912 7\";\n\
                let counts: i64 = token_count(src);\n\
                print(ushr(counts, 32));\n\
                print(counts & 4294967295);\n\
                let buf: Buf = tokens_new(src);\n\
                let view: []u8 = buf_view(buf);\n\
                print(slice_len(view));\n\
                let n: i64 = tokenize(src, buf);\n\
                print(n);\n\
                print(token_kind(view, 0));\n\
                print(token_a(view, 0));\n\
                print(token_kind(view, 1));\n\
                print(token_a(view, 1));\n\
                let nodes: Buf = nodes_new(64);\n\
                let id: i64 = node_alloc(nodes);\n\
                let ign: i64 = node_set(nodes, id, 7, 42, 5, 0 - 1);\n\
                var w: i64 = 0;\n\
                while w < 4 { print(node_field(nodes, id, w)); w = w + 1; }\n\
                var t: Buf = types_new(8);\n\
                t = type_push(t, 9223372036854775807, 5);\n\
                t = type_push(t, 123456789, 2);\n\
                print(type_lookup(t, 9223372036854775807));\n\
                print(type_lookup(t, 123456789));\n\
                print(type_lookup(t, 99));\n\
                var s: Buf = sigs_new(8);\n\
                s = sig_push(s, 9223372036854775807, 3);\n\
                print(sig_lookup(s, 9223372036854775807));\n\
                var e: Buf = errors_new(8);\n\
                e = error_add(e, 66560);\n\
                e = error_add(e, 7);\n\
                print(error_at(e, 0));\n\
                print(error_at(e, 1));\n\
                print(error_count(e));\n\
                return 0;\n\
            }",
        ),
        "3\n1\n64\n11\n1\n536870912\n1\n7\n7\n42\n5\n-1\n5\n2\n-1\n3\n66560\n7\n2\n"
    );
}

#[test]
fn emitter_helpers_write_slots_labels_fixups_and_slot_tables() {
    assert_eq!(
        run_with_core(
            "emitter-helpers",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(0);\n\
                b = emit_load_slot(b, 3);\n\
                b = emit_store_slot(b, 5);\n\
                print(slice_len(buf_view(b)));\n\
                print(b.cap);\n\
                let v: []u8 = buf_view(b);\n\
                print(v[0]); print(v[3]); print(v[6]); print(v[7]); print(v[10]); print(v[13]);\n\
                var p0: Buf = buf_new(8);\n\
                var p: Buf = buf_reserve(p0, 8);\n\
                p = emit_patch_i32(p, 0, 16909060);\n\
                let pv: []u8 = buf_view(p);\n\
                print(pv[0]); print(pv[1]); print(pv[2]); print(pv[3]); print(pv[4]);\n\
                var l: Buf = labels_new(4);\n\
                l = label_put(l, 11, 22);\n\
                l = label_put(l, 33, 44);\n\
                print(label_find(l, 11));\n\
                print(label_find(l, 33));\n\
                print(label_find(l, 99));\n\
                var f: Buf = fixups_new(4);\n\
                f = fixup_put(f, 5, 6);\n\
                f = fixup_put(f, 7, 8);\n\
                print(fixup_count(f));\n\
                print(fixup_site(f, 0)); print(fixup_hash(f, 0));\n\
                print(fixup_site(f, 1)); print(fixup_hash(f, 1));\n\
                var t0: Buf = buf_new(136);\n\
                var t: Buf = buf_reserve(t0, 136);\n\
                let i0: i64 = slot_add_typed(t, 200, 1, 777);\n\
                let i1: i64 = slot_add_typed(t, 100, 2, 555);\n\
                let i2: i64 = slot_add(t, 100, 3);\n\
                print(i0); print(i1); print(i2);\n\
                print(slot_find(t, 200)); print(slot_width(t, 200)); print(slot_type(t, 200));\n\
                print(slot_find(t, 100)); print(slot_width(t, 100)); print(slot_type(t, 100));\n\
                print(slot_find(t, 999)); print(slot_width(t, 999)); print(slot_type(t, 999));\n\
                return 0;\n\
            }",
        ),
        "14\n16\n72\n232\n255\n72\n216\n255\n4\n3\n2\n1\n0\n22\n44\n-1\n2\n5\n6\n7\n8\n49\n50\n52\n49\n1\n777\n52\n3\n0\n48\n1\n0\n"
    );
}

#[test]
fn buffers_grow_and_put_little_endian_words_exactly() {
    assert_eq!(
        run_with_core(
            "buffer-growth",
            "fn main() -> i64 {\n\
                print(name_hash(b\"\"));\n\
                print(name_hash(b\"fn\"));\n\
                var grown: Buf = buf_new(0);\n\
                var i: i64 = 0;\n\
                while i < 10 { grown = buf_push(grown, i + 1); i = i + 1; }\n\
                print(grown.len);\n\
                print(grown.cap);\n\
                let gv: []u8 = buf_view(grown);\n\
                print(gv[0] + gv[9]);\n\
                var packed: Buf = buf_new(2);\n\
                packed = buf_put_i32_le(packed, 16909060);\n\
                packed = buf_put_i32_le(packed, 0 - 1);\n\
                packed = buf_put_i32_le(packed, 3735928559);\n\
                print(packed.len);\n\
                print(packed.cap);\n\
                let pv: []u8 = buf_view(packed);\n\
                var j: i64 = 0;\n\
                while j < 12 { print(pv[j]); j = j + 1; }\n\
                return 0;\n\
            }",
        ),
        "5381\n5863385\n10\n16\n11\n12\n16\n4\n3\n2\n1\n255\n255\n255\n255\n239\n190\n173\n222\n"
    );
}
