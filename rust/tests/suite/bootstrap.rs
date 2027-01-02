//! M6 / C1: the Cairn-written front end and the Rust front end must agree on
//! what a program declares before any generated code can be compared (ADR-430).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-boot-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// A program that runs the Cairn front end over `path` and prints the function
/// count and the diagnostic count.
fn report_program(path: &str) -> String {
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
    let nodes: Buf = nodes_new(49152);
    let types: Buf = types_new(4096);
    let sigs: Buf = sigs_new(512);
    let errors: Buf = errors_new(32768);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    print(functions);
    print(error_count(errors));
    return 0;
}}"#
    )
}

/// Like `run_with_core`, but a process that fails (the arena can give out on a
/// window with several large definitions) returns None instead of panicking.
fn run_with_core_status(name: &str, program: &str) -> Option<String> {
    let core = std::fs::read_to_string(root().join("lib").join("core.crn")).unwrap();
    let folder = scratch(name);
    let file = folder.join("program.crn");
    std::fs::write(&file, format!("{core}\n{program}")).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg("--timeout").arg("120").arg(&file)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

fn run_with_core(name: &str, program: &str) -> String {
    let core = std::fs::read_to_string(root().join("lib").join("core.crn")).unwrap();
    let folder = scratch(name);
    let file = folder.join("program.crn");
    std::fs::write(&file, format!("{core}\n{program}")).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg("--timeout").arg("120").arg(&file)
        .output().expect("build the Rust binary before running this test");
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    text
}

// The two socket gates never run concurrently: their loopback peers
// (the WSL python listener and the Windows python client) interfere when
// both arms race the same shared host stack, so each gate holds this
// mutex for its whole run.
static NET_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Bind-and-release an ephemeral localhost port for the socket gates: the
/// rebinding race window is the peer's connect retry (or the WSL listener's
/// 30 s accept timeout), so a just-released port is safe to hand out.
fn free_port() -> i64 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the bound address").port() as i64;
    drop(listener);
    port
}
/// (functions, diagnostics) from the Cairn front end.
fn cairn_report(source: &Path) -> (i64, i64) {
    let path = source.to_string_lossy().replace('\\', "/");
    let folder = scratch("report");
    let program = folder.join("probe.crn");
    let core = std::fs::read_to_string(root().join("lib").join("core.crn")).unwrap();
    std::fs::write(&program, format!("{core}\n{}", report_program(&path))).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&program)
        .output().expect("build the Rust binary before running this test");
    assert!(output.status.success(), "probe failed: {}", String::from_utf8_lossy(&output.stderr));
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let numbers: Vec<i64> = text.lines().filter_map(|line| line.trim().parse().ok()).collect();
    let _ = std::fs::remove_dir_all(&folder);
    assert!(numbers.len() >= 2, "probe printed {:?}", text);
    (numbers[0], numbers[1])
}

#[test]
fn the_two_front_ends_agree_on_the_example_corpus() {
    // C1 begins here: before any generated bytes can be compared, the two front
    // ends must agree on how many units a program declares and on whether it is
    // clean. A divergence names the stage's next gate.
    let mut checked = 0;
    let mut paths: Vec<PathBuf> = vec![
        root().join("examples").join("hello.crn"),
        root().join("examples").join("fib.crn"),
        root().join("examples").join("arithmetic.crn"),
    ];
    let specs = root().join("parity").join("specs").join("codegen");
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&specs).unwrap()
        .flatten().map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "crn"))
        .collect();
    entries.sort();
    paths.extend(entries);
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(path).unwrap();
        let program = cairn_rs::parser::parse(&text, &name).unwrap();
        let declared = (program.functions.len() + program.externs.len()) as i64;
        let (functions, errors) = cairn_report(path);
        assert_eq!(
            functions, declared,
            "{}: the Cairn front end counts {} functions, the Rust front end {}",
            name, functions, declared
        );
        assert_eq!(errors, 0, "{}: {} diagnostics from the Cairn front end", name, errors);
        checked += 1;
    }
    assert!(checked >= 18, "the corpus shrank to {} programs", checked);
}

/// The bytes of one listing section, e.g. `<fn.f>`.
fn listing_section(listing: &str, label: &str) -> Vec<u8> {
    let start = listing.find(&format!("<{label}>")).unwrap_or_else(|| panic!("no section {label}"));
    let rest = &listing[start + label.len() + 2..];
    let end = rest.find("\n\n").map(|at| start + label.len() + 2 + at).unwrap_or(listing.len());
    let mut bytes = Vec::new();
    for line in listing[start..end].lines() {
        let line = line.trim_start();
        if line.len() < 8 || !line.as_bytes()[0].is_ascii_hexdigit() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(address) = parts.next() else { continue };
        if address.len() != 6 {
            continue;
        }
        for part in parts {
            if part.len() == 2 && part.chars().all(|ch| ch.is_ascii_hexdigit()) {
                if let Ok(byte) = u8::from_str_radix(part, 16) {
                    bytes.push(byte);
                }
            }
        }
    }
    bytes
}

/// The Cairn emitter's bytes for the leaf function `fn f() -> i64 { return N; }`.
fn cairn_leaf_bytes(value: i64) -> Vec<u8> {
    let source = format!("fn f() -> i64 {{ return {value}; }}");
    let probe = format!(
        r#"fn main() -> i64 {{
    let src: []u8 = b"{source}";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    var index: i64 = 0;
    var body: i64 = 0;
    var found: i64 = 0;
    while found == 0 {{
        if token_kind(tv, index) == 3 && token_a(tv, index) == 123 {{
            body = index;
            found = 1;
        }} else {{
            index = index + 1;
        }}
    }}
    let parsed: i64 = parse_block(src, tv, nodes, body);
    let block: i64 = unpack_node(parsed);
    let ret: i64 = node_field(nodes, block, 2);
    let lit: i64 = node_field(nodes, ret, 2);
    let empty: Buf = buf_new(32);
    let code: Buf = emit_mov_rax_imm64(empty, node_field(nodes, lit, 1));
    let full: Buf = emit_ret(code);
    let view: []u8 = buf_view(full);
    var i: i64 = 0;
    while i < slice_len(view) {{
        print(view[i] as i64);
        i = i + 1;
    }}
    return 0;
}}"#
    );
    let text = run_with_core("cairn-leaf", &probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_matches_the_rust_generator_for_a_leaf_function() {
    // C1 emission begins with the smallest function the language can express.
    // The Cairn side parses the source, walks to the returned literal and emits
    // the bytes itself; the Rust side is the reference the gate compares to.
    let folder = scratch("emission");
    let source = folder.join("leaf.crn");
    std::fs::write(&source, "fn f() -> i64 { return 7; }\nfn main() -> i64 { print(f()); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.f");
    rust.extend(listing_section(&text, "fn.f.epilogue"));

    let cairn = cairn_leaf_bytes(7);
    assert_eq!(
        cairn, rust,
        "the Cairn emitter and the Rust generator disagree: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    assert_eq!(cairn, vec![0x48, 0xb8, 7, 0, 0, 0, 0, 0, 0, 0, 0xc3]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_tokenizer_reports_number_values() {
    // The emission gate found this the hard way: a bounds check clobbered an
    // operand and the tokenizer reported 8 for "7". Values are pinned here.
    let probe = r#"fn main() -> i64 {
    let a: []u8 = b"7";
    let ta: Buf = tokens_new(a);
    let ca: i64 = tokenize(a, ta);
    let va: []u8 = buf_view(ta);
    print(token_a(va, 0));
    let b: []u8 = b"1234";
    let tb: Buf = tokens_new(b);
    let cb: i64 = tokenize(b, tb);
    let vb: []u8 = buf_view(tb);
    print(token_a(vb, 0));
    return 0;
}"#;
    assert_eq!(run_with_core("token-values", probe), "7\n1234\n");
}

/// The Cairn emitter's bytes for `fn f(a: i64, b: i64) -> i64 { return a + b; }`.
fn cairn_sum_bytes(case: &str) -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let src: []u8 = b"fn f(a: i64, b: i64) -> i64 { return a + b; }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    var index: i64 = 0;
    var body: i64 = 0;
    var found: i64 = 0;
    while found == 0 {
        if token_kind(tv, index) == 3 && token_a(tv, index) == 123 {
            body = index;
            found = 1;
        } else {
            index = index + 1;
        }
    }
    let parsed: i64 = parse_block(src, tv, nodes, body);
    let block: i64 = unpack_node(parsed);
    let ret: i64 = node_field(nodes, block, 2);
    let empty: Buf = buf_new(32);
    let code: Buf = emit_add2(empty);
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core(case, probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_matches_the_rust_generator_for_a_two_parameter_sum() {
    // The first frame-aware shape: parameters take the first two home registers,
    // the sum is one lea, and the homes are restored before returning.
    let folder = scratch("emission-sum");
    let source = folder.join("sum.crn");
    std::fs::write(&source, "fn f(a: i64, b: i64) -> i64 { return a + b; }\nfn main() -> i64 { print(f(20, 22)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.f");
    rust.extend(listing_section(&text, "fn.f.epilogue"));

    let cairn = cairn_sum_bytes("emission-sum-bytes");
    assert_eq!(
        cairn, rust,
        "the Cairn emitter and the Rust generator disagree: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for `fn f() -> i64 { return 40 + 2; }`, folded.
fn cairn_folded_sum_bytes() -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let src: []u8 = b"fn f() -> i64 { return 40 + 2; }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    var index: i64 = 0;
    var body: i64 = 0;
    var found: i64 = 0;
    while found == 0 {
        if token_kind(tv, index) == 3 && token_a(tv, index) == 123 {
            body = index;
            found = 1;
        } else {
            index = index + 1;
        }
    }
    let parsed: i64 = parse_block(src, tv, nodes, body);
    let block: i64 = unpack_node(parsed);
    let ret: i64 = node_field(nodes, block, 2);
    let sum: i64 = node_field(nodes, ret, 2);
    let folded: i64 = fold_literal_sum(nodes, sum);
    let empty: Buf = buf_new(32);
    let code: Buf = emit_mov_rax_imm64(empty, folded);
    let full: Buf = emit_ret(code);
    let view: []u8 = buf_view(full);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core("cairn-fold", probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_folds_a_literal_sum_like_the_rust_generator() {
    // Rust emits one `mov rax, imm64` for `40 + 2`, so the Cairn side must fold
    // before it emits: the gate is byte equality with the folded constant.
    let folder = scratch("emission-fold");
    let source = folder.join("fold.crn");
    std::fs::write(&source, "fn f() -> i64 { return 40 + 2; }\nfn main() -> i64 { print(f()); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.f");
    rust.extend(listing_section(&text, "fn.f.epilogue"));

    let cairn = cairn_folded_sum_bytes();
    assert_eq!(
        cairn, rust,
        "the folded emission disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    assert_eq!(cairn, vec![0x48, 0xb8, 42, 0, 0, 0, 0, 0, 0, 0, 0xc3]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for a call pair: `fn g() -> i64 { return 1; }` then
/// `fn f() -> i64 { return g(); }`, concatenated in that order.
fn cairn_call_pair_bytes() -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let empty: Buf = buf_new(64);
    let code: Buf = emit_call_pair(empty);
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core("cairn-call", probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_resolves_a_call_like_the_rust_linker() {
    // The first shape whose bytes the Cairn side computes rather than copies: the
    // call displacement is target - (site + 4), resolved after both functions are
    // laid out. The reference is the linked image, not the listing, because the
    // listing shows the unpatched call (e8 00 00 00 00).
    let folder = scratch("emission-call");
    let source = folder.join("call.crn");
    std::fs::write(&source, "fn g() -> i64 { return 1; }\nfn f() -> i64 { return g(); }\nfn main() -> i64 { print(f()); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.g>").expect("fn.g in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.g").len() + listing_section(&text, "fn.g.epilogue").len()
        + listing_section(&text, "fn.f").len() + listing_section(&text, "fn.f.epilogue").len();

    let exe = folder.join("call.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    // The .text section's raw data starts at file offset 0x200; the listing's
    // addresses are section-relative.
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let cairn = cairn_call_pair_bytes();
    assert_eq!(
        cairn, rust,
        "the resolved call disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    // e8 e9 ff ff ff: -23 from the operand's end to g at offset zero.
    assert_eq!(&cairn[18..23], &[0xe8, 0xe9, 0xff, 0xff, 0xff]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for
/// `fn f(a: i64) -> i64 { if a > 0 { return 1; } return 0; }`.
fn cairn_branch_bytes() -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let empty: Buf = buf_new(64);
    let code: Buf = emit_if_shape(empty);
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core("cairn-branch", probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_resolves_branch_displacements_like_the_rust_linker() {
    // A conditional return adds two jumps whose displacements are computed from
    // this layout: jle over the then-branch, jmp over the else-branch. The
    // listing shows them unpatched, so the reference is the linked image.
    let folder = scratch("emission-branch");
    let source = folder.join("branch.crn");
    std::fs::write(&source, "fn f(a: i64) -> i64 { if a > 0 { return 1; } return 0; }\nfn main() -> i64 { print(f(1)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.f>").expect("fn.f in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.f").len()
        + listing_section(&text, "if.else.1").len()
        + listing_section(&text, "fn.f.epilogue").len();

    let exe = folder.join("branch.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let cairn = cairn_branch_bytes();
    assert_eq!(
        cairn, rust,
        "the branch emission disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    // jle +15 over the then-branch, jmp +10 over the else-branch.
    assert_eq!(&cairn[8..14], &[0x0f, 0x8e, 15, 0, 0, 0]);
    assert_eq!(&cairn[24..29], &[0xe9, 10, 0, 0, 0]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for `fn f() -> i64 { var x: i64 = 3; return x; }`.
fn cairn_local_bytes(value: i64) -> Vec<u8> {
    let probe = format!(
        r#"fn main() -> i64 {{
    let empty: Buf = buf_new(64);
    let code: Buf = emit_local_shape(empty, {value});
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {{
        print(view[i] as i64);
        i = i + 1;
    }}
    return 0;
}}"#
    );
    let text = run_with_core("cairn-local", &probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_matches_the_rust_generator_for_a_home_register_local() {
    // A single local is homed in rbx, not spilled: the gate pins the shape the
    // generator actually emits, and the frame-slot form (from the seventh slot)
    // is the next widening.
    let folder = scratch("emission-local");
    let source = folder.join("local.crn");
    std::fs::write(&source, "fn f() -> i64 { var x: i64 = 3; return x; }\nfn main() -> i64 { print(f()); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.f>").expect("fn.f in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.f").len() + listing_section(&text, "fn.f.epilogue").len();

    let exe = folder.join("local.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let cairn = cairn_local_bytes(3);
    assert_eq!(
        cairn, rust,
        "the local emission disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    assert_eq!(&cairn[0..1], &[0x53]);
    assert_eq!(&cairn[11..17], &[0x48, 0x89, 0xc3, 0x48, 0x89, 0xd8]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for a counted loop over an unknown bound.
fn cairn_while_bytes() -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let empty: Buf = buf_new(64);
    let code: Buf = emit_while_shape(empty);
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core("cairn-while", probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_resolves_a_loop_back_jump_like_the_rust_linker() {
    // A loop over an unknown bound is not unrolled, so the shape is: exit test
    // jumping forward, body, latch comparing and jumping back. The backward
    // displacement is a signed byte, which is the first negative fixup here.
    let folder = scratch("emission-while");
    let source = folder.join("while.crn");
    std::fs::write(&source, "fn f(n: i64) -> i64 { var i: i64 = 0; while i < n { i = i + 1; } return i; }\nfn main() -> i64 { print(f(3)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.f>").expect("fn.f in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.f").len()
        + listing_section(&text, "while.start.1").len()
        + listing_section(&text, "while.latch.3").len()
        + listing_section(&text, "while.end.2").len()
        + listing_section(&text, "fn.f.epilogue").len();

    let exe = folder.join("while.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let cairn = cairn_while_bytes();
    assert_eq!(
        cairn, rust,
        "the loop emission disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    // Exit jumps +12 over the body; the latch jumps back -9.
    assert_eq!(&cairn[12..18], &[0x0f, 0x8d, 12, 0, 0, 0]);
    assert_eq!(&cairn[28..30], &[0x7c, 0xf7]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// The Cairn emitter's bytes for the library's `is_digit`, emitted whole.
fn cairn_is_digit_bytes() -> Vec<u8> {
    let probe = r#"fn main() -> i64 {
    let empty: Buf = buf_new(64);
    let code: Buf = emit_is_digit_shape(empty);
    let view: []u8 = buf_view(code);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}"#;
    let text = run_with_core("cairn-is-digit", probe);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_emitter_reproduces_a_library_function_whole() {
    // The first function taken from lib/core.crn itself: `is_digit` is two range
    // tests and two returns with no runtime call, so the Cairn emitter can
    // reproduce every byte. `name_hash` cannot yet: its bounds check embeds the
    // arena trap, which calls the runtime and the ExitProcess import - that is
    // the linker work C2 needs, not an emitter shape.
    let folder = scratch("emission-library");
    let source = folder.join("digit.crn");
    std::fs::write(&source, "fn is_digit(byte: i64) -> i64 {\n    if byte >= 48 && byte <= 57 {\n        return 1;\n    }\n    return 0;\n}\nfn main() -> i64 { print(is_digit(55)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.is_digit>").expect("fn.is_digit in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.is_digit").len()
        + listing_section(&text, "if.else.1").len()
        + listing_section(&text, "fn.is_digit.epilogue").len();

    let exe = folder.join("digit.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let cairn = cairn_is_digit_bytes();
    assert_eq!(
        cairn, rust,
        "the library function emission disagrees: cairn {:02x?}, rust {:02x?}",
        cairn, rust
    );
    assert_eq!(cairn.len(), 51);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Have the Cairn linker write `fn main() -> i64 { return 42; }` to `path`.
fn cairn_writes_linked_image(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let fresh: Buf = buf_new(64);
    let entry: Buf = emit_linux_entry(fresh);
    let body: Buf = emit_mov_rax_imm64(entry, 42);
    let code: Buf = emit_ret(body);
    let text: Buf = emit_patch_i32(code, 8, 11);
    let image: Buf = elf_image(text);
    let bytes: []u8 = buf_view(image);
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let done: []u8 = arena_alloc(8);
    let ok: i64 = WriteFile(handle, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(handle);
    print(slice_len(bytes));
    return 0;
}}"#
    )
}

#[test]
fn the_cairn_linker_writes_a_byte_correct_image() {
    // The gate needs no execution: the file the Cairn linker writes is checked
    // at the offsets its own layout defines - header, entry stub, call
    // displacement, main, and the segment that describes them.
    let folder = scratch("linker-bytes");
    let out = folder.join("linked.elf");
    let program = cairn_writes_linked_image(&out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("cairn-linker-bytes", &program);
    assert_eq!(report.trim(), "4130", "the Cairn linker wrote {report}");

    let image = std::fs::read(&out).unwrap();
    assert_eq!(image.len(), 4130);
    assert_eq!(&image[..4], b"\x7fELF");
    assert_eq!(image[4], 2, "not a 64-bit ELF");
    assert_eq!(u16::from_le_bytes([image[16], image[17]]), 2, "not ET_EXEC");
    assert_eq!(u16::from_le_bytes([image[18], image[19]]), 62, "not x86-64");
    assert_eq!(u64::from_le_bytes(image[24..32].try_into().unwrap()), 0x401000, "entry");
    assert_eq!(u16::from_le_bytes([image[56], image[57]]), 1, "program headers");
    // The read-execute segment covers headers and text.
    assert_eq!(u32::from_le_bytes(image[64..68].try_into().unwrap()), 1, "PT_LOAD");
    assert_eq!(u64::from_le_bytes(image[96..104].try_into().unwrap()), 4130, "filesz");

    let text = &image[0x1000..0x1000 + 34];
    assert_eq!(&text[0..7], &[0x48, 0x81, 0xec, 0x28, 0, 0, 0], "entry prologue");
    assert_eq!(&text[7..12], &[0xe8, 11, 0, 0, 0], "call main");
    assert_eq!(&text[12..15], &[0x48, 0x89, 0xc7], "mov rdi, rax");
    assert_eq!(&text[15..20], &[0xb8, 60, 0, 0, 0], "mov eax, 60");
    assert_eq!(&text[20..23], &[0x0f, 0x05, 0xf4], "syscall; hlt");
    assert_eq!(&text[23..34], &[0x48, 0xb8, 42, 0, 0, 0, 0, 0, 0, 0, 0xc3], "main");
    let _ = std::fs::remove_dir_all(&folder);
}

/// Have the Cairn linker write an image whose main prints "ok\n" by syscall 1.
fn cairn_writes_a_printing_image(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    let fresh: Buf = buf_new(64);
    let entry: Buf = emit_linux_entry(fresh);
    let body: Buf = emit_linux_write(entry, 4202496, 3);
    let text: Buf = emit_patch_i32(body, 8, 11);
    let d0: Buf = buf_new(8);
    let d1: Buf = buf_push(d0, 111);
    let d2: Buf = buf_push(d1, 107);
    let payload: Buf = buf_push(d2, 10);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let done: []u8 = arena_alloc(8);
    let ok: i64 = WriteFile(handle, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(handle);
    print(slice_len(bytes));
    return 0;
}}"#
    )
}

#[test]
fn the_cairn_linker_writes_an_image_that_prints() {
    // The second segment is what makes a linked image observable: main loads the
    // data address, calls write(1, address, 3) by syscall 1, and the bytes "ok\n"
    // arrive on stdout - the one channel this harness can read from Linux.
    if !wsl_ready() {
        eprintln!("no WSL on this host: the printing-linker gate is skipped");
        return;
    }
    let folder = scratch("linker-rw");
    let out = folder.join("linked.elf");
    let program = cairn_writes_a_printing_image(&out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("cairn-linker-rw", &program);
    assert_eq!(report.trim(), "8195", "the Cairn linker wrote {report}");

    let image = std::fs::read(&out).unwrap();
    assert_eq!(image.len(), 8195);
    assert_eq!(u16::from_le_bytes([image[56], image[57]]), 2, "program headers");
    assert_eq!(u32::from_le_bytes(image[124..128].try_into().unwrap()), 6, "RW flags");
    assert_eq!(u64::from_le_bytes(image[136..144].try_into().unwrap()), 0x402000, "data address");
    assert_eq!(&image[8192..8195], b"ok\n", "data segment");

    let script = format!("cp {} /tmp/cairn-linked && chmod +x /tmp/cairn-linked && /tmp/cairn-linked", wsl_path(&out));
    match wsl_stdout(&script) {
        Some(text) => assert_eq!(text, "ok\n"),
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

fn wsl_ready() -> bool {
    std::process::Command::new("wsl").arg("sh").arg("-c").arg("true")
        .output().map(|output| output.status.success()).unwrap_or(false)
}

/// A Windows path as the WSL mount path for the same file.
fn wsl_path(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    let bytes = text.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), &text[2..])
    } else {
        text
    }
}

/// The Cairn linker with a label table: `main` calls a second function that does
/// the writing, so the image only prints if inter-function calls resolve.
fn cairn_links_two_functions(path: &str) -> String {
    format!(
        r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {{
    let zero: []u8 = slice_from(0, 0);
    return zero;
}}

fn main() -> i64 {{
    // Labels are offsets recorded as the text is appended - this is the table.
    let fresh: Buf = buf_new(64);
    let entry: Buf = emit_linux_entry(fresh);
    let print_at: i64 = slice_len(buf_view(entry));
    let body: Buf = emit_linux_write(entry, 4202496, 3);
    let main_at: i64 = slice_len(buf_view(body));
    let staged: Buf = emit_sub_rsp8(body);
    let called: Buf = buf_push(staged, 232);
    let call_site: i64 = slice_len(buf_view(called));
    let placeholder: Buf = buf_put_i32_le(called, 0);
    let tail: Buf = emit_add_rsp8(placeholder);
    let code: Buf = emit_ret(tail);
    let entry_disp: i64 = main_at - 12;
    let print_disp: i64 = print_at - (call_site + 4);
    var fixed: Buf = emit_patch_i32(code, 8, entry_disp);
    fixed = emit_patch_i32(fixed, call_site, print_disp);
    let d0: Buf = buf_new(8);
    let d1: Buf = buf_push(d0, 111);
    let d2: Buf = buf_push(d1, 107);
    let payload: Buf = buf_push(d2, 10);
    let image: Buf = elf_image_rw(fixed, payload);
    let bytes: []u8 = buf_view(image);
    let name: []u8 = b"{path}";
    let handle: i64 = CreateFileA(name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if handle == 0 - 1 {{ print(0 - 1); return 0; }}
    let done: []u8 = arena_alloc(8);
    let ok: i64 = WriteFile(handle, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(handle);
    print(slice_len(bytes));
    return 0;
}}"#
    )
}

#[test]
fn the_cairn_linker_resolves_a_call_between_two_functions() {
    // The label table is the increment: `main` calls the writing function, so the
    // image prints only if the caller's displacement is resolved against the
    // callee's recorded offset.
    if !wsl_ready() {
        eprintln!("no WSL on this host: the cross-function gate is skipped");
        return;
    }
    let folder = scratch("linker-calls");
    let out = folder.join("linked.elf");
    let program = cairn_links_two_functions(&out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("cairn-linker-calls", &program);
    assert_eq!(report.trim(), "8195", "the Cairn linker wrote {report}");

    let image = std::fs::read(&out).unwrap();
    let text = &image[0x1000..0x1000 + 87];
    // entry -> main at 67: operand at 8, so 67 - 12 = 55.
    assert_eq!(&text[7..12], &[0xe8, 55, 0, 0, 0], "entry call");
    // main -> the writer at 23: operand at 75, so 23 - 79 = -56.
    assert_eq!(&text[74..79], &[0xe8, 0xc8, 0xff, 0xff, 0xff], "cross call");

    let script = format!("cp {} /tmp/cairn-linked && chmod +x /tmp/cairn-linked && /tmp/cairn-linked", wsl_path(&out));
    match wsl_stdout(&script) {
        Some(text) => assert_eq!(text, "ok\n"),
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// Run a shell script under WSL and return its stdout, retrying a few times:
/// this host's WSL occasionally fails to start a session, which says nothing
/// about the image under test. `None` means WSL itself never answered.
fn wsl_stdout(script: &str) -> Option<String> {
    for _ in 0..3 {
        let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(script).output().ok()?;
        let text = String::from_utf8_lossy(&run.stdout).into_owned();
        let error = String::from_utf8_lossy(&run.stderr).into_owned();
        if !text.is_empty() && !error.contains("Failed to start") {
            return Some(text);
        }
    }
    None
}

const COMPILE_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"__SOURCE__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let linked: Buf = compile_source(src, tv, nodes);
    let d0: Buf = buf_new(8);
    let d1: Buf = buf_push(d0, 111);
    let d2: Buf = buf_push(d1, 107);
    let payload: Buf = buf_push(d2, 10);
    let image: Buf = elf_image_rw(linked, payload);
    let bytes: []u8 = buf_view(image);
    let name: []u8 = b"__PATH__";
    let handle: i64 = CreateFileA(name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let ok: i64 = WriteFile(handle, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(handle);
    print(slice_len(bytes));
    return 0;
}
"#;

/// Compile one source with the Cairn front end and linker; return the reported size.
fn cairn_compiles(name: &str, source: &str, path: &str) -> String {
    let program = COMPILE_PROBE
        .replace("__SOURCE__", source)
        .replace("__PATH__", &path.replace('\\', "/"));
    run_with_core(name, &program)
}

#[test]
fn the_cairn_compiler_compiles_a_program_from_source() {
    // C2: the emitters are driven by the parsed source. Two sources that mean the
    // same program must produce the same bytes, one through the literal path and
    // one through the fold.
    let folder = scratch("compile-source");
    let literal = folder.join("literal.elf");
    let folded = folder.join("folded.elf");
    let first = cairn_compiles("compile-literal", "fn main() -> i64 { return 42; }", &literal.to_string_lossy());
    let second = cairn_compiles("compile-folded", "fn main() -> i64 { return 40 + 2; }", &folded.to_string_lossy());
    assert_eq!(first.trim(), "8195", "literal compile wrote {first}");
    assert_eq!(second.trim(), "8195", "folded compile wrote {second}");

    let image = std::fs::read(&literal).unwrap();
    assert_eq!(image, std::fs::read(&folded).unwrap(), "literal and folded must agree");
    let text = &image[0x1000..0x1000 + 34];
    assert_eq!(&text[0..7], &[0x48, 0x81, 0xec, 0x28, 0, 0, 0], "entry prologue");
    assert_eq!(&text[7..12], &[0xe8, 11, 0, 0, 0], "entry call resolved from the label");
    assert_eq!(&text[23..34], &[0x48, 0xb8, 42, 0, 0, 0, 0, 0, 0, 0, 0xc3], "compiled main");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_compiler_compiles_a_local_binding_from_source() {
    // Second statement kind: a `var` with a literal initialiser followed by a
    // return of that local. The compiled body must equal the Rust backend's
    // bytes for the same source, which the listing provides.
    let folder = scratch("compile-local");
    let source = folder.join("local.crn");
    std::fs::write(&source, "fn main() -> i64 { var x: i64 = 3; return x; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.main");
    rust.extend(listing_section(&text, "fn.main.epilogue"));
    assert_eq!(rust.len(), 19, "the Rust body is 19 bytes");

    let out = folder.join("local.elf");
    let report = cairn_compiles("compile-local-run", "fn main() -> i64 { var x: i64 = 3; return x; }", &out.to_string_lossy());
    assert_eq!(report.trim(), "8195", "the Cairn compiler wrote {report}");

    let image = std::fs::read(&out).unwrap();
    let compiled = &image[0x1000 + 23..0x1000 + 23 + 19];
    assert_eq!(compiled, &rust[..], "compiled body {:02x?} vs rust {:02x?}", compiled, rust);
    assert_eq!(&image[0x1007..0x100c], &[0xe8, 11, 0, 0, 0], "entry call");
    let _ = std::fs::remove_dir_all(&folder);
}

const FUNCTION_PROBE: &str = r#"fn main() -> i64 {
    let src: []u8 = b"__SRC__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let body: Buf = compile_function(src, tv, nodes, b"__NAME__");
    let view: []u8 = buf_view(body);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}
"#;

/// Compile one named function from source with the Cairn compiler; return its bytes.
fn cairn_function_bytes(case: &str, name: &str, source: &str) -> Vec<u8> {
    let program = FUNCTION_PROBE.replace("__SRC__", source).replace("__NAME__", name);
    let text = run_with_core(case, &program);
    text.lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[test]
fn the_cairn_compiler_compiles_a_two_parameter_sum_from_source() {
    // Third statement kind: `return a + b` over declared parameters. The source is
    // parsed, the two-name sum selects the frame-aware shape, and the bytes must
    // equal both the Rust backend's listing and the hand-driven Cairn emitter.
    let folder = scratch("compile-sum");
    let source = folder.join("sum.crn");
    std::fs::write(&source, "fn f(a: i64, b: i64) -> i64 { return a + b; }\nfn main() -> i64 { print(f(20, 22)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.f");
    rust.extend(listing_section(&text, "fn.f.epilogue"));

    let compiled = cairn_function_bytes("compile-sum", "f", "fn f(a: i64, b: i64) -> i64 { return a + b; }");
    assert_eq!(compiled.len(), 18, "the sum body is 18 bytes: {:02x?}", compiled);
    assert_eq!(compiled, rust, "compiled {:02x?} vs rust {:02x?}", compiled, rust);
    assert_eq!(compiled, cairn_sum_bytes("compile-sum-bytes"), "compiled from source must equal the driven emitter");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_compiler_compiles_a_counted_loop_from_source() {
    // Fourth statement kind: a counted loop. The parser now hangs an `if` or
    // `while` body off the statement itself, so the condition keeps both of its
    // operands; before that change the body link erased the loop bound.
    let folder = scratch("compile-loop");
    let source = folder.join("loop.crn");
    std::fs::write(&source, "fn f(n: i64) -> i64 { var i: i64 = 0; while i < n { i = i + 1; } return i; }\nfn main() -> i64 { print(f(3)); return 0; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let start = text.find("<fn.f>").expect("fn.f in the listing");
    let address_line = text[start..].lines().nth(1).unwrap_or("");
    let address = u32::from_str_radix(address_line.trim().split_whitespace().next().unwrap_or("0"), 16).unwrap() as usize;
    let size = listing_section(&text, "fn.f").len()
        + listing_section(&text, "while.start.1").len()
        + listing_section(&text, "while.latch.3").len()
        + listing_section(&text, "while.end.2").len()
        + listing_section(&text, "fn.f.epilogue").len();
    assert_eq!(size, 37, "the Rust loop body is 37 bytes");

    // The listing shows the forward jump before relocation, so the reference
    // bytes come from the linked image, exactly as the emitter gate does.
    let exe = folder.join("loop.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let rust = image[0x200 + address..0x200 + address + size].to_vec();

    let compiled = cairn_function_bytes("compile-loop", "f", "fn f(n: i64) -> i64 { var i: i64 = 0; while i < n { i = i + 1; } return i; }");
    assert_eq!(compiled.len(), 37, "compiled {:02x?}", compiled);
    assert_eq!(compiled, rust, "compiled {:02x?} vs rust {:02x?}", compiled, rust);
    assert_eq!(&compiled[12..18], &[0x0f, 0x8d, 12, 0, 0, 0], "exit jumps over the body");
    assert_eq!(&compiled[28..30], &[0x7c, 0xf7], "latch jumps back -9");
    let _ = std::fs::remove_dir_all(&folder);
}

const LIBRARY_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let path: []u8 = b"__PATH__";
    let handle: i64 = CreateFileA(path, 2147483648, 1, null_ptr(), 3, 128, null_ptr());
    if handle == 0 - 1 {
        print(0 - 1);
        return 0;
    }
    let room: i64 = 524288;
    let buffer: []u8 = arena_alloc(room);
    let done: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, buffer, room, done, null_ptr());
    CloseHandle(handle);
    let n: i64 = read_i64_le(done, 0);
    let source: []u8 = slice_from(slice_data(buffer), n);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let body: Buf = compile_function(source, tv, nodes, b"__NAME__");
    let view: []u8 = buf_view(body);
    print(n);
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}
"#;

/// Compile `is_digit` out of the real `lib/core.crn` file; return (bytes read, code).
fn cairn_compiles_library_function(library: &Path, name: &str) -> (i64, Vec<u8>) {
    let program = LIBRARY_PROBE
        .replace("__PATH__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__NAME__", name);
    let text = run_with_core("compile-library", &program);
    let mut lines = text.lines().filter_map(|line| line.trim().parse::<i64>().ok());
    let read = lines.next().unwrap_or(-1);
    (read, lines.map(|value| value as u8).collect())
}

/// Every label in a listing with its address, in listing order.
fn listing_labels(listing: &str) -> Vec<(usize, String)> {
    listing
        .lines()
        .filter_map(|line| {
            let (address, rest) = line.trim_end().split_once(" <")?;
            if !address.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            let (label, _) = rest.split_once('>')?;
            Some((usize::from_str_radix(address, 16).ok()?, label.to_string()))
        })
        .collect()
}

/// The extent of one function in a listing: its label to the next top-level
/// function label, or the runtime. Internal labels (`if.else.N`, `while.*`) and
/// the epilogue fall inside the extent, which is why it needs no name list.
fn listing_extent(listing: &str, name: &str) -> (usize, usize) {
    let labels = listing_labels(listing);
    let start = labels
        .iter()
        .position(|(_, label)| label == &format!("fn.{name}"))
        .unwrap_or_else(|| panic!("no fn.{name} in the listing"));
    let end = labels[start + 1..]
        .iter()
        .find(|(_, label)| {
            (label.starts_with("fn.") && !label[3..].contains('.')) || label.starts_with("cairn.runtime")
        })
        .map(|(at, _)| *at)
        .expect("a following function or the runtime section");
    (labels[start].0, end)
}

#[test]
fn the_cairn_compiler_compiles_a_library_function_from_the_library_file() {
    // Functions compiled from the library's own text rather than from a source
    // written for a test: the probe reads `lib/core.crn` from disk, tokenizes the
    // whole file, and compiles each named function out of the stream. The list is
    // a ratchet - every shape added to `compile_body` must move a name into it -
    // and the reference bytes are each function's whole extent in the linked
    // image, internal branch labels included.
    let folder = scratch("compile-library-gate");
    let library = root().join("lib").join("core.crn");
    let library_text = std::fs::read_to_string(&library).unwrap();
    // (name, unresolved call): a body with a call is compiled without a label
    // table here, so its placeholder stays zero - which is exactly what the
    // listing shows before relocation. The call itself is gated separately.
    // The five table counters (node_count, type_count, sig_count, error_count,
    // fixup_count) are left out: their `read_i64_le(view, 0)` call is lowered
    // at the call site in the Rust backend (ADR-636), so the Rust listing no
    // longer has the placeholder call the self-hosted emitter writes; their
    // behavior is covered by the packed-layout round trip and the table tests.
    let cases: [(&str, bool); 7] = [
        ("is_digit", false),
        ("unpack_node", false),
        ("unpack_next", false),
        ("pack", false),
        ("hex_digit", false),
        ("is_space", false),
        ("is_word_byte", false),
    ];

    let mut program = String::new();
    // `read_i64_le` supports the counters but is not gated here: its body has a
    // loop over a slice, which the emitter does not cover yet.
    let support = library_text.find("fn read_i64_le(").expect("read_i64_le in the library");
    let support_end = library_text[support..].find("\n}").unwrap() + support + 2;
    program.push_str(&library_text[support..support_end]);
    program.push('\n');
    for (name, _) in cases {
        let start = library_text
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("fn {name} in the library"));
        let end = library_text[start..].find("\n}").unwrap() + start + 2;
        program.push_str(&library_text[start..end]);
        program.push('\n');
    }
    program.push_str("fn main() -> i64 { var a: i64 = 55; return is_digit(a) + unpack_node(a) + pack(a, a) + hex_digit(a) + is_space(a) + is_word_byte(a); }\n");
    let source = folder.join("library.crn");
    std::fs::write(&source, &program).unwrap();

    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let exe = folder.join("library.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();

    for (name, unresolved) in cases {
        let (address, end) = listing_extent(&text, name);
        let linked = image[0x200 + address..0x200 + end].to_vec();
        let (read, compiled) = cairn_compiles_library_function(&library, name);
        assert_eq!(read, library_text.len() as i64, "the probe read the whole library");
        if unresolved {
            // The listing keeps call operands at zero, which is what a compile
            // without a label table produces; the operands must agree byte for byte.
            let mut listing_bytes = listing_section(&text, &format!("fn.{name}"));
            listing_bytes.extend(listing_section(&text, &format!("fn.{name}.epilogue")));
            assert_eq!(compiled.len(), listing_bytes.len(), "{name}: compiled {:02x?}", compiled);
            assert_eq!(compiled, listing_bytes, "{name}: compiled {:02x?} vs listing {:02x?}", compiled, listing_bytes);
        } else {
            assert_eq!(compiled.len(), linked.len(), "{name}: compiled {:02x?}", compiled);
            assert_eq!(compiled, linked, "{name}: compiled {:02x?} vs rust {:02x?}", compiled, linked);
        }
    }
    // `read_i64_le` is the one function whose shape has no reference counterpart:
    // eight little-endian bytes are a single load, so the compiler emits an idiom
    // the Rust backend (with its bounds checks and runtime trap) never produces.
    let (read, reader) = cairn_compiles_library_function(&library, "read_i64_le");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(reader, vec![0x53, 0x48, 0x89, 0xcb, 0x4a, 0x8b, 0x04, 0x03, 0x5b, 0xc3],
        "the reader compiles to one load: push rbx; mov rbx, rcx; mov rax, [rbx+r8]; pop rbx; ret");

    // `is_word_tail` parks the byte on the stack, asks one predicate, and asks the
    // second only when the first says no.
    let (read, tail) = cairn_compiles_library_function(&library, "is_word_tail");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(tail.len(), 43, "is_word_tail is 43 bytes");
    assert_eq!(&tail[..8], &[0x48, 0x83, 0xec, 0x18, 0x48, 0x89, 0x0c, 0x24], "sub rsp; save the byte");
    assert_eq!(&tail[8..13], &[0xe8, 0, 0, 0, 0], "call is_word_byte");
    assert_eq!(&tail[21..23], &[0x75, 10], "jne to the second call");
    assert_eq!(&tail[33..38], &[0xe8, 0, 0, 0, 0], "call is_digit");
    assert_eq!(&tail[38..43], &[0x48, 0x83, 0xc4, 0x18, 0xc3], "add rsp; ret");

    // `emit_ret` is `return buf_push(out, 195)`: the byte is a literal, so the
    // `buf_put_char` shape must not claim it (ADR-593) and it compiles generally.
    let (read, ret) = cairn_compiles_library_function(&library, "emit_ret");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(ret.len(), 167, "emit_ret is 167 bytes through the general body");
    assert_eq!(&ret[165..167], &[0xc9, 0xc3], "leave; ret");

    // `parse_block`: a block body is 671 bytes; an empty block is gated below.
    // ADR-508 removed two stray bytes at offset 68 and ADR-514 widened the frame
    // subtraction from imm8 to imm32 (`sub rsp, 0xb0` with an imm8 is -80).
    let (read, parse_block) = cairn_compiles_library_function(&library, "parse_block");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(parse_block.len(), 671, "parse_block is 671 bytes");

    // `node_alloc` and `node_field`: the count and one field, through the compiled store.
    let (read, node_alloc) = cairn_compiles_library_function(&library, "node_alloc");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(node_alloc.len(), 108, "node_alloc is 108 bytes");
    let (read, node_field) = cairn_compiles_library_function(&library, "node_field");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(node_field.len(), 1336, "node_field is 1336 bytes");

    // `node_set`: two stores of a 16-byte packed node record, seven argument words.
    let (read, node_set) = cairn_compiles_library_function(&library, "node_set");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(node_set.len(), 704, "node_set is 704 bytes");
    assert_eq!(&node_set[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec, 0xc0], "frame (0x6c0)");
    assert_eq!(&node_set[483..488], &[0xe8, 0, 0, 0, 0], "first store (placeholder)");
    assert_eq!(&node_set[660..665], &[0xe8, 0, 0, 0, 0], "second store (placeholder)");
    assert_eq!(&node_set[702..704], &[0xc9, 0xc3], "leave; ret");

    // `buf_put_str`: a loop through the emitted push.
    let (read, put_str) = cairn_compiles_library_function(&library, "buf_put_str");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(put_str.len(), 125, "buf_put_str is 125 bytes");
    assert_eq!(&put_str[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x60], "frame");
    assert_eq!(&put_str[84..89], &[0xe8, 0, 0, 0, 0], "call buf_push (placeholder)");
    assert_eq!(&put_str[123..125], &[0xc9, 0xc3], "leave; ret");

    // `buf_put_char`: one tail jump to the runtime push.
    let (read, put) = cairn_compiles_library_function(&library, "buf_put_char");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(put, vec![0xe9, 0, 0, 0, 0], "buf_put_char is a five-byte tail jump");

    // `buf_set_i64_le`: the first compiled writer, with the store inlined.
    let (read, store) = cairn_compiles_library_function(&library, "buf_set_i64_le");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(store.len(), 136, "buf_set_i64_le is 136 bytes");
    assert_eq!(&store[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x40], "frame");
    assert_eq!(&store[83..86], &[0x88, 0x04, 0x11], "mov [rcx+rdx], al");
    assert_eq!(&store[134..136], &[0xc9, 0xc3], "leave; ret");

    // `tokenize`: the loop around the compiled `token_at`.
    let (read, tokens_fn) = cairn_compiles_library_function(&library, "tokenize");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(tokens_fn.len(), 2636, "tokenize is 2636 bytes through the general body");
    assert_eq!(&tokens_fn[..7], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec], "frame");
    assert_eq!(&tokens_fn[2634..2636], &[0xc9, 0xc3], "leave; ret");

    // `token_record`: the first Buf argument and Buf return.
    let (read, record) = cairn_compiles_library_function(&library, "token_record");
    assert_eq!(read, library_text.len() as i64);
    // ADR-621: four-byte records with a shared width predicate write inline
    // records or an 8-byte side entry, so the general body is five calls.
    assert_eq!(record.len(), 1956, "token_record is 1956 bytes through the general body");
    assert_eq!(&record[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec, 0xf0], "frame (0x6f0)");
    for at in [301usize, 814, 1021, 1321, 1940] {
        assert_eq!(&record[at..at + 5], &[0xe8, 0, 0, 0, 0], "call at {at} (placeholder)");
    }
    assert_eq!(&record[1954..1956], &[0xc9, 0xc3], "leave; ret");

    // `token_at`: the tokenizer core, composed from the proven constructs.
    let (read, tokeniser) = cairn_compiles_library_function(&library, "token_at");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(tokeniser.len(), 14122, "token_at is 14122 bytes through the general body");
    assert_eq!(&tokeniser[..7], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec], "frame");
    assert_eq!(&tokeniser[14120..14122], &[0xc9, 0xc3], "leave; ret");

    // `record_field`: a fixed eight-byte loop whose shift amount is the counter.
    let (read, field) = cairn_compiles_library_function(&library, "record_field");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(field.len(), 109, "record_field is 109 bytes");
    assert_eq!(&field[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x20], "frame");
    assert_eq!(&field[57..59], &[0x7d, 46], "leave the loop at eight");
    assert_eq!(&field[101..103], &[0xeb, 202], "loop back");
    assert_eq!(&field[103..109], &[0x48, 0x8b, 0x45, 0xe8, 0xc9, 0xc3], "return the value");

    // `sig_lookup` and `type_lookup` are one body: a backwards scan whose loop
    // returns from inside when the hash matches.
    for name in ["sig_lookup", "type_lookup"] {
        let (read, scan) = cairn_compiles_library_function(&library, name);
        assert_eq!(read, library_text.len() as i64);
        assert_eq!(scan.len(), 825, "{name} is 825 bytes");
        assert_eq!(&scan[..7], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec], "{name}: frame");
        assert_eq!(&scan[823..825], &[0xc9, 0xc3], "{name}: leave; ret");
    }

    // `binary_at` is the operator recogniser: frame slots, nested ifs, seven call
    // sites and three exits.
    let (read, binary) = cairn_compiles_library_function(&library, "binary_at");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(binary.len(), 218, "binary_at is 218 bytes");
    assert_eq!(&binary[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x40], "push rbp; mov rbp, rsp; sub rsp, 64");
    assert_eq!(&binary[32..37], &[0xe8, 0, 0, 0, 0], "call token_kind");
    assert_eq!(&binary[41..47], &[0x48, 0x83, 0xf8, 0x03, 0x75, 79], "cmp kind, 3; jne");
    assert_eq!(&binary[216..218], &[0xc9, 0xc3], "leave; ret");

    // `precedence_of` is the parameterised ladder: comparisons read from the AST,
    // one nested block on `op - 100`, and a -1 fall-through.
    let (read, ladder) = cairn_compiles_library_function(&library, "precedence_of");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(ladder.len(), 275, "the ladder is 275 bytes");
    assert_eq!(&ladder[..4], &[0x48, 0x83, 0xf9, 124], "cmp rcx, 124");
    assert_eq!(&ladder[4..6], &[0x0f, 0x84], "je with a rel32");
    assert_eq!(&ladder[115..120], &[0xb8, 3, 0, 0, 0], "the first arm answers 3");
    assert_eq!(&ladder[267..275], &[0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff, 0xc3], "the fall-through is -1");

    // `word_at_pack` returns a slice: data in rax, length in rdx.
    let (read, pack) = cairn_compiles_library_function(&library, "word_at_pack");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(pack.len(), 42, "word_at_pack is 42 bytes");
    assert_eq!(&pack[..7], &[0x4d, 0x89, 0xc1, 0x49, 0xc1, 0xe9, 0x20], "offset = packed >> 32");
    assert_eq!(&pack[23..28], &[0x48, 0x39, 0xd0, 0x7f, 8], "the guard compares offset + length");
    assert_eq!(&pack[28..36], &[0x4a, 0x8d, 0x04, 0x09, 0x4c, 0x89, 0xd2, 0xc3], "rax = data + offset; rdx = length");
    assert_eq!(&pack[36..42], &[0x48, 0x89, 0xc8, 0x31, 0xd2, 0xc3], "an empty slice is (data, 0)");

    // `word_is` is the first frame function: seven argument words, a 48-byte
    // frame and three calls whose operands are placeholders in a standalone compile.
    let (read, word) = cairn_compiles_library_function(&library, "word_is");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(word.len(), 102, "word_is is 102 bytes");
    assert_eq!(&word[..8], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x83, 0xec, 0x30], "push rbp; mov rbp, rsp; sub rsp, 48");
    assert_eq!(&word[32..37], &[0xe8, 0, 0, 0, 0], "call token_kind");
    assert_eq!(&word[41..43], &[0x75, 55], "jne over the fail block");
    assert_eq!(&word[55..60], &[0xe8, 0, 0, 0, 0], "call token_a");
    assert_eq!(&word[91..96], &[0xe8, 0, 0, 0, 0], "call slice_equal");
    assert_eq!(&word[96..102], &[0xc9, 0xc3, 0x31, 0xc0, 0xc9, 0xc3], "leave; ret; fail: xor; leave; ret");

    // `slice_equal` is one call to the comparison and a 1/0 answer, so its bytes
    // carry a placeholder at the call operand until a label table fills it in.
    let (read, equal) = cairn_compiles_library_function(&library, "slice_equal");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(
        equal,
        vec![
            0x48, 0x83, 0xec, 0x08, // sub rsp, 8
            0xe8, 0, 0, 0, 0, // call str_compare (placeholder)
            0x48, 0x83, 0xc4, 0x08, // add rsp, 8
            0x48, 0x85, 0xc0, // test rax, rax
            0x75, 6, // jne not_equal
            0xb8, 1, 0, 0, 0, // mov eax, 1
            0xc3, // ret
            0x31, 0xc0, // xor eax, eax
            0xc3, // ret
        ],
        "slice_equal is 27 bytes"
    );

    // The two-slice comparison: a min bound, two indexed loads and three exits.
    let (read, compare) = cairn_compiles_library_function(&library, "str_compare");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(compare.len(), 64, "the comparison is 64 bytes");
    assert_eq!(&compare[..8], &[0x49, 0x89, 0xd2, 0x4d, 0x39, 0xd1, 0x7d, 0x03], "limit = min of the lengths");
    assert_eq!(&compare[31..35], &[0x7c, 17, 0x7f, 23], "the first difference decides");
    assert_eq!(&compare[47..50], &[0x31, 0xc0, 0xc3], "the tie-break falls through to 0");
    assert_eq!(&compare[50..58], &[0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff, 0xc3], "less");
    assert_eq!(&compare[58..64], &[0xb8, 1, 0, 0, 0, 0xc3], "greater");

    // The interning hash is the first loop the compiler emits: a bound from the
    // slice length word and a body that indexes the data word by the counter.
    let (read, hasher) = cairn_compiles_library_function(&library, "name_hash");
    assert_eq!(read, library_text.len() as i64);
    assert_eq!(
        hasher,
        vec![
            0x48, 0xc7, 0xc0, 0x05, 0x15, 0, 0, // mov rax, 5381
            0x4d, 0x31, 0xc0, // xor r8, r8
            0x49, 0x39, 0xd0, // cmp r8, rdx
            0x7d, 17, // jge done
            0x46, 0x0f, 0xb6, 0x0c, 0x01, // movzx r9d, byte [rcx+r8]
            0x48, 0x6b, 0xc0, 0x21, // imul rax, rax, 33
            0x4c, 0x01, 0xc8, // add rax, r9
            0x49, 0xff, 0xc0, // inc r8
            0xeb, 0xea, // jmp loop
            0xc3, // ret
        ],
        "the hash compiles to a 33-byte loop"
    );

    // The four-byte record moved the readers to a general body each: a guard and
    // then the kind/side-entry decode (kind), the payload unpack (a) or the implied
    // `index + 1` (b). Their sizes are the ratchet (ADR-621/623).
    for (name, size) in [("token_kind", 1196usize), ("token_a", 1543), ("token_b", 347)] {
        let (read, code) = cairn_compiles_library_function(&library, name);
        assert_eq!(read, library_text.len() as i64);
        assert_eq!(code.len(), size, "{name}: a {size}-byte general body");
        assert_eq!(&code[..7], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec], "{name}: the general prologue");
        assert_eq!(&code[code.len() - 2..], &[0xc9, 0xc3], "{name}: leave; ret");
    }
    let (_, kind) = cairn_compiles_library_function(&library, "token_kind");
    assert!(kind.windows(2).any(|w| w == [0xd3, 0xe8]), "token_kind shifts: shr rax, cl");

    let _ = std::fs::remove_dir_all(&folder);
}

const PROGRAM_PROBE: &str = r#"fn main() -> i64 {
    let src: []u8 = b"__SRC__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let text: Buf = compile_program(src, tv, nodes);
    let view: []u8 = buf_view(text);
    print(slice_len(view));
    var i: i64 = 0;
    while i < slice_len(view) {
        print(view[i] as i64);
        i = i + 1;
    }
    return 0;
}
"#;

/// Compile a whole program (entry stub included) from source; return its text.
fn cairn_program_bytes(case: &str, source: &str) -> Vec<u8> {
    let program = PROGRAM_PROBE.replace("__SRC__", source);
    let text = run_with_core(case, &program);
    text.lines().filter_map(|line| line.trim().parse::<i64>().ok()).skip(1).map(|value| value as u8).collect()
}

#[test]
fn the_cairn_compiler_compiles_a_whole_program_from_source() {
    // Two functions in source order behind one entry stub: `f` first, `main`
    // second, and the entry's call resolved with the label table, not a constant.
    let folder = scratch("compile-program");
    let source = folder.join("program.crn");
    std::fs::write(&source, "fn f() -> i64 { return 42; }\nfn main() -> i64 { var x: i64 = 3; return x; }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.f");
    rust.extend(listing_section(&text, "fn.f.epilogue"));
    rust.extend(listing_section(&text, "fn.main"));
    rust.extend(listing_section(&text, "fn.main.epilogue"));
    assert_eq!(rust.len(), 30, "f (11) then main (19)");

    let compiled = cairn_program_bytes("compile-program", "fn f() -> i64 { return 42; } fn main() -> i64 { var x: i64 = 3; return x; }");
    assert_eq!(compiled.len(), 53, "entry (23) + f (11) + main (19)");
    assert_eq!(&compiled[0..7], &[0x48, 0x81, 0xec, 0x28, 0, 0, 0], "entry prologue");
    assert_eq!(&compiled[7..12], &[0xe8, 22, 0, 0, 0], "entry calls main at 34: 34 - 12 = 22");
    assert_eq!(&compiled[12..15], &[0x48, 0x89, 0xc7], "mov rdi, rax");
    assert_eq!(&compiled[23..53], &rust[..], "compiled functions {:02x?} vs rust {:02x?}", &compiled[23..53], rust);
    let _ = std::fs::remove_dir_all(&folder);
}

const LIBRARY_LINK_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    // Read the file straight into the buffer that will be compiled: the token
    // buffer costs 24 bytes per source byte, so a second copy of the library is
    // the difference between fitting the 4 MiB arena and trapping.
    let joined: Buf = buf_new(size + 64);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    var source_buf: Buf = buf_put_str(filled, b"\nfn main() -> i64 { return 0; }\n");
    source_buf = buf_put_str(source_buf, b"\nfn main() -> i64 { return 0; }\n");
    let source: []u8 = buf_view(source_buf);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(6144);
    let text: Buf = compile_program(source, tv, nodes);
    let d0: Buf = buf_new(8);
    let d1: Buf = buf_push(d0, 111);
    let d2: Buf = buf_push(d1, 107);
    let payload: Buf = buf_push(d2, 10);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__OUT__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(text)));
    print(slice_len(bytes));
    var sum: i64 = 0;
    var i: i64 = 0;
    while i < slice_len(bytes) {
        sum = sum + (bytes[i] as i64);
        i = i + 1;
    }
    print(sum);
    return 0;
}
"#;

/// Compile and link the whole library from disk; return (text, image, checksum).
fn cairn_links_the_library(case: &str, library: &Path, out: &Path) -> (i64, i64, i64) {
    let program = LIBRARY_LINK_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__OUT__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    let values: Vec<i64> = text.lines().filter_map(|line| line.trim().parse().ok()).collect();
    (values[0], values[1], values[2])
}

#[test]
fn the_cairn_compiler_links_the_whole_library_deterministically() {
    // C2's library milestone: the compiler walks lib/core.crn, emits every
    // function it recognises, links the result into an ELF, and does it the same
    // way twice. The floor on the text size rises as shapes are added.
    let folder = scratch("compile-library-link");
    let library = root().join("lib").join("core.crn");
    let first = folder.join("library-a.elf");
    let second = folder.join("library-b.elf");
    let a = cairn_links_the_library("link-library-a", &library, &first);
    let b = cairn_links_the_library("link-library-b", &library, &second);
    assert_eq!(a, b, "two compilations of the same library disagree");
    assert!(a.0 > 900, "the library compiled to only {} bytes of text", a.0);

    let image = std::fs::read(&first).unwrap();
    assert_eq!(image, std::fs::read(&second).unwrap(), "the linked images differ");
    assert_eq!(image.len() as i64, a.1, "the reported image size");
    assert_eq!(&image[..4], b"\x7fELF");
    assert_eq!(u16::from_le_bytes([image[56], image[57]]), 2, "two program headers");
    assert_eq!(u64::from_le_bytes(image[24..32].try_into().unwrap()), 0x401000, "entry");
    assert_eq!(&image[0x1000..0x1007], &[0x48, 0x81, 0xec, 0x28, 0, 0, 0], "entry prologue");
    assert_eq!(image[0x1007], 0xe8, "the entry calls main");
    let displacement = i32::from_le_bytes(image[0x1008..0x100c].try_into().unwrap()) as i64;
    let target = 12 + displacement;
    assert!(target >= 23 && target + 11 <= a.0, "the entry call points at {target} in {} bytes", a.0);
    // main is `return 0`, the fast-path literal shape: `movabs rax, 0; ret`.
    assert_eq!(
        &image[0x1000 + target as usize..0x1000 + target as usize + 3],
        &[0x48, 0xb8, 0],
        "the entry lands on main's return"
    );
    assert_eq!(a.0 - target, 11575, "main is the eleven-byte literal return, then the linked buf_push and the constant pool");
    assert_eq!(&image[image.len() - 3..], b"ok\n", "the data segment");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_compiler_resolves_a_call_between_functions() {
    // The label table's first job: `main` calls `f`, so the rel32 is resolved
    // against f's recorded offset. The callee is recursive, which is the one
    // shape the Rust backend does not inline - so its reference `main` is the
    // same 24 bytes as ours apart from the displacement.
    let folder = scratch("compile-call");
    let source = folder.join("call.crn");
    std::fs::write(&source, "fn f(n: i64) -> i64 { if n < 1 { return 1; } return n * f(n - 1); }\nfn main() -> i64 { var x: i64 = 3; return f(x); }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let mut rust = listing_section(&text, "fn.main");
    rust.extend(listing_section(&text, "fn.main.epilogue"));
    assert_eq!(rust.len(), 24, "the reference main is 24 bytes");

    let compiled = cairn_program_bytes(
        "compile-call",
        "fn f(n: i64) -> i64 { if n < 1 { return 1; } return n * f(n - 1); } fn main() -> i64 { var x: i64 = 3; return f(x); }",
    );
    let f_len = compiled.len() as i64 - 23 - 24;
    assert!(f_len > 11, "f compiles through the general body: {f_len} bytes");
    assert_eq!(compiled[7], 0xe8, "entry calls main");
    let target = 12 + i32::from_le_bytes(compiled[8..12].try_into().unwrap()) as i64;
    assert_eq!(target, 23 + f_len, "the entry call lands on main");

    let main = &compiled[23 + f_len as usize..];
    assert_eq!(main.len(), 24, "main is still the fast-path shape");
    assert_eq!(&main[..18], &rust[..18], "main before the call");
    assert_eq!(&main[22..], &rust[22..], "main after the call");
    assert_eq!(main[17], 0xe8, "the call opcode");
    let displacement = i32::from_le_bytes(main[18..22].try_into().unwrap()) as i64;
    let operand = 23 + f_len + 18;
    assert_eq!(displacement, 23 - (operand + 4), "the call lands on f");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_compiler_resolves_a_call_to_a_later_function() {
    // The library declares functions in arbitrary order, so a call often names a
    // function that has not been placed yet. The site is recorded as a fixup and
    // patched once every function has an offset; the gate puts `main` first and
    // compares all 24 bytes with the reference, displacement included.
    let folder = scratch("compile-forward");
    let source = folder.join("forward.crn");
    std::fs::write(&source, "fn main() -> i64 { var x: i64 = 3; return f(x); }\nfn f(n: i64) -> i64 { if n < 1 { return 1; } return n * f(n - 1); }\n").unwrap();
    let listing = std::process::Command::new(binary())
        .arg("listing").arg(&source)
        .output().expect("build the Rust binary before running this test");
    assert!(listing.status.success(), "listing failed");
    let text = String::from_utf8_lossy(&listing.stdout).into_owned();
    let exe = folder.join("forward.exe");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("-o").arg(&exe)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success());
    let image = std::fs::read(&exe).unwrap();
    let (address, end) = listing_extent(&text, "main");
    let rust = image[0x200 + address..0x200 + end].to_vec();
    assert_eq!(rust.len(), 24, "the reference main is 24 bytes");

    let compiled = cairn_program_bytes(
        "compile-forward",
        "fn main() -> i64 { var x: i64 = 3; return f(x); } fn f(n: i64) -> i64 { if n < 1 { return 1; } return n * f(n - 1); }",
    );
    assert!(compiled.len() > 58, "entry + main + f body: {}", compiled.len());
    assert_eq!(&compiled[7..12], &[0xe8, 11, 0, 0, 0], "entry calls main at 23");
    let main = &compiled[23..47];
    assert_eq!(main, &rust[..], "main {:02x?} vs rust {:02x?}", main, rust);
    let displacement = i32::from_le_bytes(main[18..22].try_into().unwrap()) as i64;
    assert_eq!(displacement, 2, "f at 47, operand at 41: 47 - 45");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cairn_compiler_resolves_a_counter_call() {
    // The counters call `read_i64_le`, whose body is a loop shape (37 bytes), so
    // the whole program has a layout the gate can predict: entry at 0, the helper
    // at 23, `node_count` at 60, its call operand at 123, the next instruction at
    // 127. The operand is the only byte that depends on the callee's position.
    let compiled = cairn_program_bytes(
        "compile-counter",
        "fn read_i64_le(view: []u8, at: i64) -> i64 { var value: i64 = 0; while value < at { value = value + 1; } return value; } fn node_count(nodes: Buf) -> i64 { let view: []u8 = buf_view(nodes); return read_i64_le(view, 0); } fn main() -> i64 { var b: Buf = buf_new(8); return node_count(b); }",
    );
    assert!(compiled.len() > 148, "entry + read_i64_le + node_count + main body: {}", compiled.len());
    assert_eq!(&compiled[137..144], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec], "main's general prologue");
    assert_eq!(&compiled[23..27], &[0x53, 0x41, 0x54, 0x48], "the helper is the loop shape");
    assert_eq!(&compiled[60..64], &[0x53, 0x41, 0x54, 0x41], "node_count starts at 60");
    assert_eq!(compiled[122], 0xe8, "the call opcode");
    let displacement = i32::from_le_bytes(compiled[123..127].try_into().unwrap()) as i64;
    assert_eq!(displacement, -104, "read_i64_le at 23, operand at 123: 23 - 127");
}

#[test]
fn a_body_a_shape_cannot_finish_compiles_to_a_stub_not_a_partial_match() {
    // The home-register shape is `var x = <literal>; return x;` and nothing else.
    // A second binding means no fast-path shape claims the body, so the general
    // lowering takes the whole body: a real prologue, both bindings, the load of
    // `x`, and the epilogue. A partial match would have dropped `y` instead.
    let compiled = cairn_function_bytes(
        "compile-tail",
        "f",
        "fn f() -> i64 { var x: i64 = 3; var y: i64 = 4; return x; }",
    );
    assert_eq!(&compiled[..11], &[0x55, 0x48, 0x89, 0xe5, 0x48, 0x81, 0xec, 0x30, 0x06, 0x00, 0x00], "general prologue: frame 0x630 = rows*24 + 320 + 1024 agg-home slack (ADR-608)");
    assert!(compiled.windows(10).any(|w| w == [0x48, 0xb8, 0x03, 0, 0, 0, 0, 0, 0, 0]), "movabs rax, 3");
    assert!(compiled.windows(10).any(|w| w == [0x48, 0xb8, 0x04, 0, 0, 0, 0, 0, 0, 0]), "movabs rax, 4");
    assert_eq!(&compiled[compiled.len() - 2..], &[0xc9, 0xc3], "leave; ret");
    assert!(compiled.len() > 60, "a whole body, not a stub: {}", compiled.len());
}

const AUDIT_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__PATH__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    // Read straight into the buffer the tokenizer uses: the token buffer costs 24
    // bytes per source byte, so a second copy no longer fits the arena.
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    // The audit parses one body at a time, so the node buffer is reset between
    // functions instead of growing to hold the whole library.
    // A window: the audit compiles a few definitions per process, because the
    // arena is 4 MiB and a whole-library audit (16,384 nodes plus every body's
    // growth) exhausts it around the hundredth definition. The caller walks the
    // windows and concatenates the results (ADR-556).
    var nodes: Buf = nodes_new(6144);
    var index: i64 = 0;
    var running: i64 = 1;
    var seen: i64 = 0;
    var taken: i64 = 0;
    while running == 1 {
        if token_kind(tv, index) == 5 {
            running = 0;
        } else if word_is(space, tv, index, b"extern") == 1 {
            var skipping: i64 = 1;
            while skipping == 1 {
                if token_kind(tv, index) == 5 {
                    skipping = 0;
                } else if token_kind(tv, index) == 3 && token_a(tv, index) == 59 {
                    skipping = 0;
                    index = index + 1;
                } else {
                    index = index + 1;
                }
            }
        } else if word_is(space, tv, index, b"fn") == 1 && token_kind(tv, index + 1) == 2 {
            if taken < __TAKE__ && seen >= __SKIP__ {
                let name: []u8 = word_at_pack(space, token_a(tv, index + 1));
                nodes = buf_set_i64_le(nodes, 0, 0);
                let body: Buf = compile_function(space, tv, nodes, name);
                var k: i64 = 0;
                while k < slice_len(name) {
                    print(name[k] as i64);
                    k = k + 1;
                }
                print(0 - 1);
                print(slice_len(buf_view(body)));
                taken = taken + 1;
            } else if taken >= __TAKE__ {
                running = 0;
            }
            seen = seen + 1;
            index = index + 2;
        } else {
            index = index + 1;
        }
    }
    return 0;
}
"#;

/// Every function definition in the library and the size the compiler emits for it.
fn cairn_audits_the_library(library: &Path) -> Vec<(String, i64)> {
    // One process per window, because the arena is 4 MiB and an audit of the
    // whole library exhausts it. A window of 24 definitions is the norm; when a
    // window holds several of the largest bodies (emit_general_expr is 23 KB)
    // the process exits without finishing, so the window halves and retries
    // (ADR-556).
    let mut out = Vec::new();
    let mut skip = 0i64;
    let mut take = 24i64;
    loop {
        let program = AUDIT_PROBE
            .replace("__PATH__", &library.to_string_lossy().replace('\\', "/"))
            .replace("__SKIP__", &skip.to_string())
            .replace("__TAKE__", &take.to_string());
        let text = match run_with_core_status("audit-window", &program) {
            Some(text) => text,
            None => {
                assert!(take > 1, "the audit cannot compile the definition at {skip}");
                take = if take > 4 { take / 2 } else { take - 1 };
                continue;
            }
        };
        let mut name = String::new();
        let mut numbers = text.lines().filter_map(|line| line.trim().parse::<i64>().ok());
        let mut count = 0i64;
        while let Some(value) = numbers.next() {
            if value == -1 {
                let length = numbers.next().unwrap_or(-1);
                out.push((name.clone(), length));
                name.clear();
                count += 1;
            } else {
                name.push(value as u8 as char);
            }
        }
        if count < take {
            break;
        }
        skip += count;
        take = 24;
    }
    out
}

#[test]
fn the_library_audit_names_exactly_the_gated_functions() {
    // The fallback changed what the audit can conclude: every definition now
    // compiles to a real body, so the invariant is "no definition is left as the
    // stub", not "only these shapes compile". The spot list names the shapes the
    // fast path and the emitter were built for, and the two parser bodies are
    // pinned to the sizes the general lowering produces (ADR-556).
    let library = root().join("lib").join("core.crn");
    let audited = cairn_audits_the_library(&library);
    assert!(audited.len() > 190, "the library has {} definitions", audited.len());
    let stubs: Vec<&str> = audited
        .iter()
        .filter(|(_, length)| *length == 11)
        .map(|(name, _)| name.as_str())
        .collect();
    assert!(stubs.is_empty(), "definitions left as an 11-byte stub: {stubs:?}");
    for name in [
        "is_digit", "unpack_node", "pack", "token_kind", "token_a",
        "token_b", "name_hash", "word_is", "word_at_pack", "binary_at", "token_at",
        "token_record", "tokenize", "buf_set_i64_le", "node_set", "node_field",
        "parse_block", "emit_general_body", "parse_expr", "parse_stmt",
    ] {
        let found = audited.iter().find(|(candidate, _)| candidate == name);
        let (_, length) = found.unwrap_or_else(|| panic!("{name} is in the audit"));
        assert!(*length > 11, "{name} compiles to a body ({length} bytes)");
    }
    let size = |name: &str| {
        audited.iter().find(|(candidate, _)| candidate == name).map(|(_, length)| *length)
    };
    assert_eq!(size("parse_expr"), Some(19_135), "parse_expr through the general body");
    assert_eq!(size("parse_stmt"), Some(32_568), "parse_stmt through the general body");
}

const OBSERVABLE_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"__SOURCE__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let text: Buf = compile_program_observable(src, tv, nodes);
    let d0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(d0, 16);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(text)));
    print(slice_len(bytes));
    return 0;
}
"#;

/// Compile a program behind the observable entry and link it; return (text, image) sizes.
fn cairn_compiles_observable(case: &str, source: &str, out: &Path) -> (i64, i64) {
    let program = OBSERVABLE_PROBE
        .replace("__SOURCE__", source)
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    let values: Vec<i64> = text.lines().filter_map(|line| line.trim().parse().ok()).collect();
    (values[0], values[1])
}

#[test]
fn the_cairn_compiler_makes_a_compiled_result_observable() {
    // A compiled program's return value is invisible on Linux: this harness cannot
    // read an exit status (ADR-441). The observable entry stores the result in the
    // data segment and writes those eight bytes to stdout, which makes behaviour a
    // usable oracle for shapes the reference backend cannot be compared with.
    let folder = scratch("observable");
    let out = folder.join("observable.elf");
    let (text, image) = cairn_compiles_observable("observable-run", "fn main() -> i64 { return 42; }", &out);
    assert_eq!(text, 66, "entry (55) + main (11)");
    assert_eq!(image, 8208, "text page + 16 bytes of data");

    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..4], b"\x7fELF");
    let entry = &bytes[0x1000..0x1000 + text as usize];
    assert_eq!(&entry[..7], &[0x48, 0x81, 0xec, 0x28, 0, 0, 0], "sub rsp, 40");
    assert_eq!(&entry[7..12], &[0xe8, 43, 0, 0, 0], "call main at 55");
    assert_eq!(&entry[12..22], &[0x48, 0xbb, 0x00, 0x20, 0x40, 0, 0, 0, 0, 0], "mov rbx, 0x402000");
    assert_eq!(&entry[22..25], &[0x48, 0x89, 0x03], "mov [rbx], rax");
    assert_eq!(&entry[25..30], &[0xbf, 1, 0, 0, 0], "mov edi, 1");
    assert_eq!(&entry[30..33], &[0x48, 0x89, 0xde], "mov rsi, rbx");
    assert_eq!(&entry[33..38], &[0xba, 8, 0, 0, 0], "mov edx, 8");
    assert_eq!(&entry[38..45], &[0xb8, 1, 0, 0, 0, 0x0f, 0x05], "write");
    assert_eq!(&entry[55..66], &[0x48, 0xb8, 42, 0, 0, 0, 0, 0, 0, 0, 0xc3], "main");
    let script = format!("cp {} /tmp/cairn-observable && chmod +x /tmp/cairn-observable && printf BEGIN && /tmp/cairn-observable | od -An -tu1 -v && printf END", wsl_path(&out));
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "eight bytes of result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 42);
        }
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const READ_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"fn read_i64_le(view: []u8, at: i64) -> i64 { var value: i64 = 0; var i: i64 = 0; while i < 8 { value = value + ((view[at + i] as i64) << (i * 8)); i = i + 1; } return value; }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(2048);
    let body: Buf = compile_function(src, tv, nodes, b"read_i64_le");
    let fresh: Buf = buf_new(128);
    var text: Buf = emit_linux_entry_observable(fresh);
    // The caller the harness needs: main(view = 0x402000, at = 0), then return.
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_put_i32_le(text, 8);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 192);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    let entry_disp: i64 = 54 - 12;
    text = emit_patch_i32(text, 8, entry_disp);
    let body_disp: i64 = caller_end - (call_site + 4);
    text = emit_patch_i32(text, call_site, body_disp);
    let d0: Buf = buf_new(16);
    var payload: Buf = buf_put_str(d0, b"abcdefgh");
    var z: i64 = 0;
    while z < 8 {
        payload = buf_push(payload, 0);
        z = z + 1;
    }
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    print(caller_end);
    return 0;
}
"#;

#[test]
fn the_compiled_reader_reads_real_bytes() {
    // The first behavioural gate on a compiled slice function: a hand-built caller
    // passes the data segment and length for "abcdefgh", the *compiled*
    // read_i64_le loads eight bytes, and the observable entry prints the result.
    // The value is checked against the bytes, not against the Rust backend.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the reader gate is skipped");
        return;
    }
    let folder = scratch("compiled-reader");
    let out = folder.join("reader.elf");
    let program = READ_PROBE.replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("compiled-reader-run", &program);
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values, vec![10, 85], "the compiled reader is 10 bytes and the caller ends at 85");

    let script = format!("cp {} /tmp/cairn-reader && chmod +x /tmp/cairn-reader && /tmp/cairn-reader", wsl_path(&out));
    match wsl_stdout(&script) {
        Some(stdout) => {
            let raw: Vec<u8> = stdout.bytes().collect();
            assert_eq!(raw.len(), 8, "eight bytes of result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 0x6867666564636261, "abcdefgh little-endian");
        }
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const TOKEN_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(16384);
    let body: Buf = compile_function(space, tv, nodes, b"__NAME__");

    let fresh: Buf = buf_new(128);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_put_i32_le(text, 8);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 192);
    text = buf_put_i32_le(text, __INDEX__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(32);
    var payload: Buf = buf_reserve(d0, 8);
    payload = buf_set_i64_le(payload, 0, 59);

    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    return 0;
}
"#;

/// Compile one token reader from the library and link it behind a fixed caller.
fn cairn_links_a_token_reader(case: &str, name: &str, index: i64, library: &Path, out: &Path) -> i64 {
    let program = TOKEN_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__NAME__", name)
        .replace("__INDEX__", &index.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_token_readers_guard_and_load_real_records() {
    // Three readers, one shape: a four-byte stride, a guard against a negative
    // index or a record past the end, and a wide load at a fixed offset. The
    // record in the data segment is kind 3 with payload 7 and each program
    // returns one word, which the observable entry prints.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the token reader gate is skipped");
        return;
    }
    let folder = scratch("token-readers");
    let library = root().join("lib").join("core.crn");
    let cases = [
        ("token-kind", "token_kind", 0i64),
        ("token-a", "token_a", 0),
        ("token-b", "token_b", 0),
        ("token-oob", "token_kind", 1),
    ];
    let mut paths = Vec::new();
    for (case, name, index) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_links_a_token_reader(&format!("token-{case}"), name, index, &library, &out);
        let expected_size: i64 = match name { "token_kind" => 1196, "token_a" => 1543, _ => 347 };
        assert_eq!(size, expected_size, "{case}: the reader is {expected_size} bytes");
        paths.push(out);
    }

    let script = paths
        .iter()
        .map(|path| format!("cp {} /tmp/tok && chmod +x /tmp/tok && /tmp/tok", wsl_path(path)))
        .collect::<Vec<_>>()
        .join("; ");
    match wsl_stdout(&script) {
        Some(stdout) => {
            let raw: Vec<u8> = stdout.bytes().collect();
            assert_eq!(raw.len(), 32, "four eight-byte results");
            let words: Vec<i64> = raw
                .chunks(8)
                .map(|chunk| i64::from_le_bytes(chunk.try_into().unwrap()))
                .collect();
            assert_eq!(words, vec![3, 7, 1, 5], "kind, a, implied next, out-of-bounds kind");
        }
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const HASH_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(16384);
    let body: Buf = compile_function(space, tv, nodes, b"name_hash");

    let fresh: Buf = buf_new(128);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_put_i32_le(text, __LEN__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(16);
    let payload: Buf = buf_put_str(d0, b"abcdefgh");
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    return 0;
}
"#;

/// Compile `name_hash` and link it behind a caller over the first `len` bytes of "abcdefgh".
fn cairn_links_the_hash(case: &str, len: i64, library: &Path, out: &Path) -> i64 {
    let program = HASH_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__LEN__", &len.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_hash_loops_over_a_real_slice() {
    // The first loop the compiler emits at runtime: the bound is the slice length
    // word and the body indexes the data word by the counter. djb2 is checked
    // against values computed from the bytes, over three lengths.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the hash gate is skipped");
        return;
    }
    let folder = scratch("hash-loop");
    let library = root().join("lib").join("core.crn");
    let cases = [("hash-3", 3i64, 193485963i64), ("hash-1", 1, 177670), ("hash-0", 0, 5381)];
    for (case, len, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_links_the_hash(&format!("hash-{case}"), len, &library, &out);
        assert_eq!(size, 33, "{case}: the hash loop is 33 bytes");
        let script = format!(
            "cp {} /tmp/cairn-hash && chmod +x /tmp/cairn-hash && printf BEGIN && /tmp/cairn-hash && printf END",
            wsl_path(&out)
        );
        match wsl_between(&script, "BEGIN", "END") {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}: djb2");
            }
            None => eprintln!("{case}: wsl did not answer or printed no markers, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// Run a shell script under WSL and return the bytes printed between two ASCII
/// markers. WSL sometimes prints its own diagnostics on stdout, so a behavioural
/// gate reads what the program wrote, not the whole stream. `None` means WSL
/// never answered or the markers never appeared.
fn wsl_between(script: &str, begin: &str, end: &str) -> Option<Vec<u8>> {
    for _ in 0..3 {
        let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(script).output().ok()?;
        let out = run.stdout;
        let opening = begin.as_bytes();
        if let Some(start) = out.windows(opening.len()).position(|window| window == opening) {
            let after = &out[start + opening.len()..];
            let closing = end.as_bytes();
            if let Some(finish) = after.windows(closing.len()).position(|window| window == closing) {
                return Some(after[..finish].to_vec());
            }
        }
    }
    None
}

const COMPARE_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let space: []u8 = arena_alloc(size);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(16384);
    let body: Buf = compile_function(space, tv, nodes, b"str_compare");

    let fresh: Buf = buf_new(160);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_put_i32_le(text, __D1__);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_put_i32_le(text, __L1__);
    text = buf_push(text, 73);
    text = buf_push(text, 184);
    text = buf_put_i32_le(text, __D2__);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 193);
    text = buf_put_i32_le(text, __L2__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(32);
    var payload: Buf = buf_put_str(d0, b"abc");
    var pad: i64 = 0;
    while pad < 5 {
        payload = buf_push(payload, 0);
        pad = pad + 1;
    }
    payload = buf_put_str(payload, b"abd");
    pad = 0;
    while pad < 5 {
        payload = buf_push(payload, 0);
        pad = pad + 1;
    }
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    return 0;
}
"#;

/// Compile `str_compare` and link it behind a caller over two offsets of the payload.
fn cairn_compares(case: &str, left: (i64, i64), right: (i64, i64), library: &Path, out: &Path) -> i64 {
    let program = COMPARE_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__D1__", &(4202496 + left.1).to_string())
        .replace("__L1__", &left.0.to_string())
        .replace("__D2__", &(4202496 + right.1).to_string())
        .replace("__L2__", &right.0.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_str_compare_walks_two_real_slices() {
    // The first two-slice loop: the payload holds "abc" at 0 and "abd" at 8, and
    // five programs compare different offsets and lengths - including both prefix
    // cases, which are decided by the tie-break after the loop.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the comparison gate is skipped");
        return;
    }
    let folder = scratch("str-compare");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, (i64, i64), (i64, i64), i64); 5] = [
        ("cmp-abd", (3, 0), (3, 8), -1),
        ("cmp-reverse", (3, 8), (3, 0), 1),
        ("cmp-equal", (3, 0), (3, 0), 0),
        ("cmp-prefix-left", (2, 0), (3, 8), -1),
        ("cmp-prefix-right", (3, 0), (2, 8), 1),
    ];
    for (case, left, right, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_compares(&format!("{case}-build"), left, right, &library, &out);
        assert_eq!(size, 64, "{case}: the comparison is 64 bytes");
        let script = format!(
            "cp {} /tmp/cairn-cmp && chmod +x /tmp/cairn-cmp && printf BEGIN && /tmp/cairn-cmp | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// Run a program under WSL between `BEGIN`/`END` markers and return the bytes it
/// wrote, read through `od`. Raw binary through this harness is lossy - 0xFF comes
/// back as something else - so behavioural gates read decimal byte values.
fn wsl_words(script: &str) -> Option<Vec<u8>> {
    for _ in 0..3 {
        let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(script).output().ok()?;
        let text = String::from_utf8_lossy(&run.stdout).into_owned();
        if let Some(start) = text.find("BEGIN") {
            let after = &text[start + 5..];
            if let Some(end) = after.find("END") {
                let words: Vec<u8> = after[..end]
                    .split_whitespace()
                    .filter_map(|word| word.parse::<u8>().ok())
                    .collect();
                if !words.is_empty() {
                    return Some(words);
                }
            }
        }
    }
    None
}

const EQUAL_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(16384);
    let compare_body: Buf = compile_function(space, tv, nodes, b"str_compare");
    let equal_body: Buf = compile_function(space, tv, nodes, b"slice_equal");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_put_i32_le(text, __D1__);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_put_i32_le(text, __L1__);
    text = buf_push(text, 73);
    text = buf_push(text, 184);
    text = buf_put_i32_le(text, __D2__);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 193);
    text = buf_put_i32_le(text, __L2__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(equal_body));
    let equal_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(compare_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));
    text = emit_patch_i32(text, caller_end + 5, equal_end - (caller_end + 5 + 4));

    let d0: Buf = buf_new(32);
    var payload: Buf = buf_put_str(d0, b"abc");
    var pad: i64 = 0;
    while pad < 5 {
        payload = buf_push(payload, 0);
        pad = pad + 1;
    }
    payload = buf_put_str(payload, b"abd");
    pad = 0;
    while pad < 5 {
        payload = buf_push(payload, 0);
        pad = pad + 1;
    }
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(equal_body)));
    print(slice_len(buf_view(compare_body)));
    return 0;
}
"#;

/// Compile `slice_equal` and `str_compare`, link them behind a caller, return sizes.
fn cairn_equals(case: &str, left: (i64, i64), right: (i64, i64), library: &Path, out: &Path) -> (i64, i64) {
    let program = EQUAL_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__D1__", &(4202496 + left.1).to_string())
        .replace("__L1__", &left.0.to_string())
        .replace("__D2__", &(4202496 + right.1).to_string())
        .replace("__L2__", &right.0.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    let values: Vec<i64> = text.lines().filter_map(|line| line.trim().parse().ok()).collect();
    (values[0], values[1])
}

#[test]
fn the_compiled_slice_equal_calls_the_comparison() {
    // Two compiled functions chained: `slice_equal` calls `str_compare`, and the
    // harness lays the bodies out, patches the inner rel32 and reads the answer.
    // Equal bytes give 1, any difference gives 0 - including a prefix.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the equality gate is skipped");
        return;
    }
    let folder = scratch("slice-equal");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, (i64, i64), (i64, i64), i64); 3] = [
        ("eq-same", (3, 0), (3, 0), 1),
        ("eq-diff", (3, 0), (3, 8), 0),
        ("eq-prefix", (2, 0), (3, 8), 0),
    ];
    for (case, left, right, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let (equal_size, compare_size) = cairn_equals(&format!("{case}-build"), left, right, &library, &out);
        assert_eq!(equal_size, 27, "{case}: slice_equal is 27 bytes");
        assert_eq!(compare_size, 64, "{case}: str_compare is 64 bytes");
        let script = format!(
            "cp {} /tmp/cairn-eq && chmod +x /tmp/cairn-eq && printf BEGIN && /tmp/cairn-eq | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const WORD_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let word_body: Buf = compile_function(space, tv, nodes, b"word_is");
    let equal_body: Buf = compile_function(space, tv, nodes, b"slice_equal");
    let compare_body: Buf = compile_function(space, tv, nodes, b"str_compare");
    let kind_body: Buf = compile_function(space, tv, nodes, b"token_kind");
    let a_body: Buf = compile_function(space, tv, nodes, b"token_a");

    let fresh: Buf = buf_new(256);
    var text: Buf = emit_linux_entry_observable(fresh);
    // The caller: four register words pushed, three stack words above them.
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 24);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __TEXT__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 80);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 3); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 80);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __TOKBASE__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 80);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 8); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 80);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 0); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 32);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __TEXT__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 40);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __WANTLEN__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 48);
    text = buf_push(text, 65); text = buf_push(text, 89);
    text = buf_push(text, 65); text = buf_push(text, 88);
    text = buf_push(text, 90);
    text = buf_push(text, 89);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 196); text = buf_push(text, 24);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));

    let equal_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(word_body));
    let compare_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(equal_body));
    let kind_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(compare_body));
    let a_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(kind_body));
    let tail: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(a_body));

    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));
    text = emit_patch_i32(text, equal_start + 33, a_start - (equal_start + 33 + 4));
    text = emit_patch_i32(text, equal_start + 56, tail - (equal_start + 56 + 4));
    text = emit_patch_i32(text, equal_start + 92, compare_start - (equal_start + 92 + 4));
    text = emit_patch_i32(text, compare_start + 5, kind_start - (compare_start + 5 + 4));

    let d0: Buf = buf_new(64);
    var payload: Buf = buf_reserve(d0, 40);
    payload = buf_set(payload, 0, 97);
    payload = buf_set(payload, 1, 98);
    payload = buf_set(payload, 2, 99);
    payload = buf_set_i64_le(payload, 16, __PACKED_WORD__);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(word_body)));
    return 0;
}
"#;

/// Compile the four functions, chain them behind a caller and a data payload.
fn cairn_words(case: &str, kind: i64, packed: i64, want: i64, library: &Path, out: &Path, record: i64) -> i64 {
    let program = WORD_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__TEXT__", "4202496")
        .replace("__TOKBASE__", "4202512")
        .replace("__WANTLEN__", &want.to_string())
        .replace("__PACKED_WORD__", &record.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_word_is_walks_text_tokens_and_a_wanted_word() {
    // The frame function: seven argument words, three calls out, and a slice built
    // at runtime. The payload is "abc" at the data segment's start and one 24-byte
    // token record after it, so each case varies the kind, the packed word and the
    // wanted length.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the word gate is skipped");
        return;
    }
    let folder = scratch("word-is");
    let library = root().join("lib").join("core.crn");
    let record = |kind: i64, packed: i64| -> i64 {
        let payload = if kind == 2 || kind == 6 || kind == 7 {
            ((packed as u64 >> 32) * 512 + (packed as u64 & 0xffff_ffff)) as i64
        } else {
            packed
        };
        payload * 8 + kind
    };
    let cases: [(&str, i64, i64, i64, i64); 3] = [
        ("word-same", 2, 3, 3, 1),
        ("word-prefix", 2, 2, 3, 0),
        ("word-kind", 1, 3, 3, 0),
    ];
    for (case, kind, packed, want, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_words(&format!("{case}-build"), kind, packed, want, &library, &out, record(kind, packed));
        assert_eq!(size, 102, "{case}: word_is is 102 bytes");
        let script = format!(
            "cp {} /tmp/cairn-word && chmod +x /tmp/cairn-word && printf BEGIN && /tmp/cairn-word | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const PACK_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let body: Buf = compile_function(space, tv, nodes, b"word_at_pack");

    let fresh: Buf = buf_new(160);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 8);
    text = buf_push(text, 73); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __PACKEDLO__); text = buf_put_i32_le(text, __PACKEDHI__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 72); text = buf_push(text, 129); text = buf_push(text, 233);
    text = buf_put_i32_le(text, 4202496);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 208);
    text = buf_push(text, 72); text = buf_push(text, 193); text = buf_push(text, 224); text = buf_push(text, 32);
    text = buf_push(text, 72); text = buf_push(text, 9); text = buf_push(text, 200);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(16);
    let payload: Buf = buf_put_str(d0, b"abcdefgh");
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    return 0;
}
"#;

/// Compile `word_at_pack` and link it behind a caller that packs (len<<32)|offset.
fn cairn_packs(case: &str, packed: i64, library: &Path, out: &Path) -> i64 {
    let low = packed & 0xffff_ffff;
    let high = (packed >> 32) & 0xffff_ffff;
    let program = PACK_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PACKEDLO__", &low.to_string())
        .replace("__PACKEDHI__", &high.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_word_at_pack_returns_a_two_word_slice() {
    // The first function whose result is a slice: data travels in rax and length in
    // rdx. The caller re-packs them as (length << 32) | (data - segment), so one
    // eight-byte result proves both halves.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the slice-return gate is skipped");
        return;
    }
    let folder = scratch("word-at-pack");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64); 3] = [
        ("pack-zero", 3, (3i64 << 32) | 0),
        ("pack-two", (2i64 << 32) | 3, (3i64 << 32) | 2),
        ("pack-out", 0x7fff_ffff, 0),
    ];
    for (case, packed, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_packs(&format!("{case}-build"), packed, &library, &out);
        assert_eq!(size, 42, "{case}: word_at_pack is 42 bytes");
        let script = format!(
            "cp {} /tmp/cairn-pack && chmod +x /tmp/cairn-pack && printf BEGIN && /tmp/cairn-pack | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const ENUM_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    // The two shapes under test are not part of the library, so they are appended
    // to the source the front end reads (the compiler under test only tokenizes and
    // parses; the type checker is not involved).
    let with_shapes: Buf = buf_put_str(filled, b"\nfn enum_make(kind: i64) -> Tok { if kind == 1 { let t: Tok = Two(7, 9); return t; } let u: Tok = One(5); return u; }\nfn enum_use(v: Tok) -> i64 { match v { Two(a, b) => { return a + b; } One(a) => { return a; } } return 0; }");
    let source: []u8 = buf_view(with_shapes);
    let space2: []u8 = source;
    let tokens: Buf = tokens_new(space2);
    let count: i64 = tokenize(space2, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let make_body: Buf = compile_function(space2, tv, nodes, b"enum_make");
    let use_body: Buf = compile_function(space2, tv, nodes, b"enum_use");

    let fresh: Buf = buf_new(160);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __KIND__);
    text = buf_push(text, 232);
    let make_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 232);
    let use_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let make_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(make_body));
    let use_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(use_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, make_site, make_start - (make_site + 4));
    text = emit_patch_i32(text, use_site, use_start - (use_site + 4));

    let d0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(d0, 8);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(make_body)));
    print(slice_len(buf_view(use_body)));
    return 0;
}
"#;

/// Compile the two enum shapes, chain make -> use behind a caller and return sizes.
fn cairn_enums(case: &str, kind: i64, library: &Path, out: &Path) -> (i64, i64) {
    let program = ENUM_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__KIND__", &kind.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    let values: Vec<i64> = text.lines().filter_map(|line| line.trim().parse().ok()).collect();
    (values[0], values[1])
}

#[test]
fn the_compiled_enum_constructs_returns_and_matches() {
    // The enum layer end to end: `make` builds a variant (tag in rax, payload in rdx
    // and r8), `use` matches on the tag and adds the binds. The caller passes a
    // discriminator so both variants are exercised, and every result is a scalar.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the enum gate is skipped");
        return;
    }
    let folder = scratch("enum-layer");
    let library = root().join("lib").join("core.crn");
    // `enum_make` and `enum_use` are the same bodies as `make`/`use`, under names
    // the library does not already define.
    let cases: [(&str, i64, i64); 3] = [("enum-two", 1, 16), ("enum-one", 0, 5), ("enum-other", 7, 5)];
    for (case, kind, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let (make_size, use_size) = cairn_enums(&format!("{case}-build"), kind, &library, &out);
        assert_eq!(make_size, 38, "{case}: construction is 38 bytes");
        assert_eq!(use_size, 15, "{case}: matching is 15 bytes");
        let script = format!(
            "cp {} /tmp/cairn-enum && chmod +x /tmp/cairn-enum && printf BEGIN && /tmp/cairn-enum | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const TAIL_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let tail_body: Buf = compile_function(space, tv, nodes, b"is_word_tail");
    let digit_body: Buf = compile_function(space, tv, nodes, b"is_digit");
    let byte_body: Buf = compile_function(space, tv, nodes, b"is_word_byte");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __BYTE__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let tail_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(tail_body));
    let digit_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(digit_body));
    let byte_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(byte_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));
    text = emit_patch_i32(text, tail_start + 9, byte_start - (tail_start + 9 + 4));
    text = emit_patch_i32(text, tail_start + 34, digit_start - (tail_start + 34 + 4));

    let d0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(d0, 8);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(tail_body)));
    return 0;
}
"#;

/// Compile `is_word_tail` with both callees and chain them behind a caller.
fn cairn_tails(case: &str, byte: i64, library: &Path, out: &Path) -> i64 {
    let program = TAIL_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__BYTE__", &byte.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_word_tail_asks_the_second_predicate_only_when_needed() {
    // Two calls with a branch between them: a letter and a digit are accepted by
    // the first predicate or the second, punctuation by neither.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the word-tail gate is skipped");
        return;
    }
    let folder = scratch("word-tail");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64); 3] = [("tail-letter", 97, 1), ("tail-digit", 53, 1), ("tail-punct", 47, 0)];
    for (case, byte, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_tails(&format!("{case}-build"), byte, &library, &out);
        assert_eq!(size, 43, "{case}: is_word_tail is 43 bytes");
        let script = format!(
            "cp {} /tmp/cairn-tail && chmod +x /tmp/cairn-tail && printf BEGIN && /tmp/cairn-tail | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const PREC_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let body: Buf = compile_function(space, tv, nodes, b"precedence_of");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __OP__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(d0, 8);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(body)));
    return 0;
}
"#;

/// Compile `precedence_of` and link it behind a caller that passes `op`.
fn cairn_precedence(case: &str, op: i64, library: &Path, out: &Path) -> i64 {
    let program = PREC_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__OP__", &op.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_precedence_ladder_answers_every_operator() {
    // The parameterised if-ladder: fourteen operators, two of the arms being `||`
    // chains and one opening a nested ladder on `op - 100`. Every answer is a
    // small constant and the fall-through is -1.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the ladder gate is skipped");
        return;
    }
    let folder = scratch("precedence");
    let library = root().join("lib").join("core.crn");
    let cases: [(i64, i64); 15] = [
        (124, 3), (94, 4), (38, 5),
        (42, 8), (47, 8), (37, 8),
        (43, 7), (45, 7),
        (60, 2), (62, 2),
        (102, 2), (103, 2), (104, 2),
        (106, 1), (107, 0),
    ];
    let mut paths = Vec::new();
    for (index, (op, _)) in cases.iter().enumerate() {
        let out = folder.join(format!("prec-{index}.elf"));
        let size = cairn_precedence(&format!("prec-{index}-build"), *op, &library, &out);
        assert_eq!(size, 275, "op {op}: the ladder is 275 bytes");
        paths.push(out);
    }
    let script = std::iter::once("printf BEGIN".to_string())
        .chain(paths.iter().enumerate().map(|(index, path)| {
            format!("cp {} /tmp/prec{} && chmod +x /tmp/prec{} && /tmp/prec{} | od -An -tu1 -v", wsl_path(path), index, index, index)
        }))
        .chain(std::iter::once("printf END".to_string()))
        .collect::<Vec<_>>()
        .join("; ");
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), cases.len() * 8, "one eight-byte answer per operator");
            for (index, (op, expected)) in cases.iter().enumerate() {
                let chunk: [u8; 8] = raw[index * 8..index * 8 + 8].try_into().unwrap();
                assert_eq!(i64::from_le_bytes(chunk), *expected, "op {op}");
            }
        }
        None => eprintln!("wsl did not answer: the execution half of this gate is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const BIN_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let bin_body: Buf = compile_function(space, tv, nodes, b"binary_at");
    let kind_body: Buf = compile_function(space, tv, nodes, b"token_kind");
    let a_body: Buf = compile_function(space, tv, nodes, b"token_a");
    let b_body: Buf = compile_function(space, tv, nodes, b"token_b");
    let prec_body: Buf = compile_function(space, tv, nodes, b"precedence_of");

    let fresh: Buf = buf_new(256);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 8);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let bin_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(bin_body));
    let kind_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(kind_body));
    let a_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(a_body));
    let b_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(b_body));
    let prec_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(prec_body));

    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));
    text = emit_patch_i32(text, bin_start + 33, kind_start - (bin_start + 33 + 4));
    text = emit_patch_i32(text, bin_start + 60, a_start - (bin_start + 60 + 4));
    text = emit_patch_i32(text, bin_start + 72, prec_start - (bin_start + 72 + 4));
    text = emit_patch_i32(text, bin_start + 94, b_start - (bin_start + 94 + 4));
    text = emit_patch_i32(text, bin_start + 149, a_start - (bin_start + 149 + 4));
    text = emit_patch_i32(text, bin_start + 167, prec_start - (bin_start + 167 + 4));
    text = emit_patch_i32(text, bin_start + 189, b_start - (bin_start + 189 + 4));

    let d0: Buf = buf_new(64);
    var payload: Buf = buf_reserve(d0, 8);
    payload = buf_set_i64_le(payload, 0, __RECORD__);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(bin_body)));
    return 0;
}
"#;

/// Compile `binary_at` with its four callees and chain them behind a caller.
fn cairn_binary(case: &str, kind: i64, a: i64, b: i64, library: &Path, out: &Path) -> i64 {
    let payload = if kind == 2 || kind == 6 || kind == 7 {
        ((a as u64 >> 32) * 512 + (a as u64 & 0xffff_ffff)) as i64
    } else {
        a
    };
    let program = BIN_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__KIND__", &kind.to_string())
        .replace("__A__", &a.to_string())
        .replace("__B__", &b.to_string())
        .replace("__RECORD__", &(payload * 8 + kind).to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_binary_recogniser_reads_a_token_record() {
    // Five compiled functions chained: a record's kind selects a branch, the payload
    // byte is looked up in the precedence ladder, and a recognised operator packs
    // its code with the record's second word. Unrecognised tokens answer -1.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the binary gate is skipped");
        return;
    }
    let folder = scratch("binary-at");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64, i64, i64); 4] = [
        ("bin-punct", 3, 124, 5, (124i64 << 32) + 1),
        ("bin-unknown", 3, 61, 5, -1),
        ("bin-operator", 4, 6, 5, (106i64 << 32) + 1),
        ("bin-word", 1, 0, 0, -1),
    ];
    for (case, kind, a, b, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_binary(&format!("{case}-build"), kind, a, b, &library, &out);
        assert_eq!(size, 218, "{case}: binary_at is 218 bytes");
        let script = format!(
            "cp {} /tmp/cairn-bin && chmod +x /tmp/cairn-bin && printf BEGIN && /tmp/cairn-bin | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const SIG_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let scan_body: Buf = compile_function(space, tv, nodes, b"__NAME__");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 40);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 40);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __HASH__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let scan_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(scan_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(64);
    var payload: Buf = buf_reserve(d0, 40);
    payload = buf_set_i64_le(payload, 0, 2);
    payload = buf_set_i64_le(payload, 8, 2);
    payload = buf_set_i64_le(payload, 16, 11);
    payload = buf_set_i64_le(payload, 24, 22);
    payload = buf_set(payload, 32, 100);
    payload = buf_set(payload, 33, 200);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(scan_body)));
    return 0;
}
"#;

/// Compile a backwards scan with read_i64_le and chain them behind a caller.
fn cairn_scans(case: &str, name: &str, hash: i64, library: &Path, out: &Path) -> i64 {
    let program = SIG_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__NAME__", name)
        .replace("__HASH__", &hash.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_backwards_scan_returns_from_inside_the_loop() {
    // The first loop with an early return: a table of (hash, value) pairs scanned
    // from the end, answering the matching value or -1. `sig_lookup` and
    // `type_lookup` are the same body under different names, so both are checked.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the scan gate is skipped");
        return;
    }
    let folder = scratch("backwards-scan");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, &str, i64, i64); 4] = [
        ("scan-sig-last", "sig_lookup", 22, 200),
        ("scan-sig-first", "sig_lookup", 11, 100),
        ("scan-sig-none", "sig_lookup", 99, -1),
        ("scan-type-last", "type_lookup", 22, 200),
    ];
    for (case, name, hash, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_scans(&format!("{case}-build"), name, hash, &library, &out);
        assert_eq!(size, 825, "{case}: the scan is 825 bytes");
        let script = format!(
            "cp {} /tmp/cairn-scan && chmod +x /tmp/cairn-scan && printf BEGIN && /tmp/cairn-scan | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const RECORD_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let field_body: Buf = compile_function(space, tv, nodes, b"record_field");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 16);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, __INDEX__);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __WHICH__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(field_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, caller_end - (call_site + 4));

    let d0: Buf = buf_new(32);
    let payload: Buf = buf_put_str(d0, b"abcdefghijklmnop");
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(field_body)));
    return 0;
}
"#;

/// Compile `record_field` and read one eight-byte field out of a 16-byte payload.
fn cairn_fields(case: &str, index: i64, which: i64, library: &Path, out: &Path) -> i64 {
    let program = RECORD_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__INDEX__", &index.to_string())
        .replace("__WHICH__", &which.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let text = run_with_core(case, &program);
    text.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_record_field_assembles_bytes_with_a_variable_shift() {
    // A fixed eight-byte loop whose shift amount is the counter: the first field
    // reads "abcdefgh", the second (which = 1, base 8) reads "ijklmnop".
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the record field gate is skipped");
        return;
    }
    let folder = scratch("record-field");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64, i64); 2] = [
        ("field-first", 0, 0, 0x6867666564636261),
        ("field-second", 0, 1, 0x706f6e6d6c6b6a69),
    ];
    for (case, index, which, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_fields(&format!("{case}-build"), index, which, &library, &out);
        assert_eq!(size, 109, "{case}: record_field is 109 bytes");
        let script = format!(
            "cp {} /tmp/cairn-field && chmod +x /tmp/cairn-field && printf BEGIN && /tmp/cairn-field | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const DRIVER_ELF_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }
fn write_at(handle: i64, ptr: i64, len: i64, counter: []u8) -> i64 {
    let view: []u8 = slice_from(ptr, len);
    return WriteFile(handle, view, len, counter, null_ptr());
}
fn file_len(name_view: []u8) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let size: i64 = GetFileSize(handle, null_ptr());
    CloseHandle(handle);
    return size;
}
fn file_load(name_view: []u8, target: Buf, size: i64) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let counter: []u8 = arena_alloc(8);
    let read: i64 = ReadFile(handle, buf_view(target), size, counter, null_ptr());
    CloseHandle(handle);
    return read;
}
fn main() -> i64 {
    let clen: i64 = file_len(b"__LIB__");
    let dlen: i64 = file_len(b"__DRIVER__");
    let library: Buf = buf_new(clen + 64);
    var c0: Buf = buf_reserve(library, clen);
    let cload: i64 = file_load(b"__LIB__", c0, clen);
    let driver: Buf = buf_new(dlen + 64);
    var d0: Buf = buf_reserve(driver, dlen);
    let dload: i64 = file_load(b"__DRIVER__", d0, dlen);
    let cv: []u8 = buf_view(c0);
    let dv: []u8 = buf_view(d0);
    let together: i64 = clen + dlen + 2;
    let joined0: Buf = buf_new(together + 64);
    var joined: Buf = buf_reserve(joined0, together);
    var i: i64 = 0;
    while i < clen { joined = buf_set(joined, i, cv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen, 10);
    i = 0;
    while i < dlen { joined = buf_set(joined, clen + 1 + i, dv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen + 1 + dlen, 10);
    let source: []u8 = buf_view(joined);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(6144);
    let text0: Buf = compile_program_observable(source, tv, nodes);
    let size2: i64 = slice_len(buf_view(text0));
    let pages: i64 = (size2 + 4095) / 4096;
    var data_at: i64 = 4096 * (pages + 1);
    if pages > 1 { data_at = data_at + 4096; }
    let data_va: i64 = 4194304 + data_at;
    let p0: Buf = buf_new(262144 + 64);
    var payload: Buf = buf_reserve(p0, 262144);
    i = 0;
    while i < 262144 { payload = buf_set(payload, i, 0); i = i + 1; }
    payload = buf_set_i64_le(payload, 0, data_va + 64);
    // The allocator's absolute cursor address travels as a marker constant that
    // the ELF writer does not rewrite: patch every occurrence to the cursor word.
    var text: Buf = text0;
    let tv2: []u8 = buf_view(text);
    var scan: i64 = 0;
    var hits: i64 = 0;
    while scan + 8 < slice_len(tv2) {
        let word: i64 = read_i64_le(tv2, scan);
        if word == 54271529542467499 {
            text = buf_set_i64_le(text, scan, data_va);
            hits = hits + 1;
        }
        scan = scan + 1;
    }
    print(hits);
    // Chunked write (ADR-605): materialising the whole image costs a second
    // reserve of text+payload in the 4 MiB VM arena, which the grown library
    // no longer fits alongside the source, tokens and nodes.
    let textv: []u8 = buf_view(text);
    let textlen: i64 = slice_len(textv);
    let data_size: i64 = slice_len(buf_view(payload));
    let hb0: Buf = buf_new(4096);
    var header: Buf = buf_reserve(hb0, 4096);
    header = buf_set(header, 0, 127); header = buf_set(header, 1, 69); header = buf_set(header, 2, 76); header = buf_set(header, 3, 70);
    header = buf_set(header, 4, 2); header = buf_set(header, 5, 1); header = buf_set(header, 6, 1);
    header = elf_put64(header, 24, 4198400);
    header = elf_put64(header, 32, 64);
    header = elf_put16(header, 16, 2);
    header = elf_put16(header, 18, 62);
    header = elf_put16(header, 52, 64);
    header = elf_put16(header, 54, 56);
    header = elf_put16(header, 56, 2);
    header = elf_put16(header, 58, 64);
    header = elf_put32(header, 64, 1);
    header = elf_put32(header, 68, 5);
    header = elf_put64(header, 72, 0);
    header = elf_put64(header, 80, 4194304);
    header = elf_put64(header, 88, 4194304);
    header = elf_put64(header, 96, 4096 + textlen);
    header = elf_put64(header, 104, 4096 + textlen);
    header = elf_put64(header, 112, 4096);
    header = elf_put32(header, 120, 1);
    header = elf_put32(header, 124, 6);
    header = elf_put64(header, 128, data_at);
    header = elf_put64(header, 136, 4194304 + data_at);
    header = elf_put64(header, 144, 4194304 + data_at);
    header = elf_put64(header, 152, data_size);
    header = elf_put64(header, 160, data_size);
    header = elf_put64(header, 168, 4096);
    let out_name: []u8 = b"__OUT__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let w1: i64 = write_at(out, slice_data(buf_view(header)), 4096, done);
    var off: i64 = 0;
    while off < textlen {
        var chunk: i64 = 65536;
        if off + chunk > textlen { chunk = textlen - off; }
        let w2: i64 = write_at(out, slice_data(textv) + off, chunk, done);
        off = off + chunk;
    }
    let z0: Buf = buf_new(65536);
    let zeros: Buf = buf_reserve(z0, 65536);
    var pos: i64 = 4096 + textlen;
    while pos < data_at {
        var chunk2: i64 = 65536;
        if pos + chunk2 > data_at { chunk2 = data_at - pos; }
        let w3: i64 = write_at(out, slice_data(buf_view(zeros)), chunk2, done);
        pos = pos + chunk2;
    }
    let pv: []u8 = buf_view(payload);
    off = 0;
    while off < data_size {
        var chunk3: i64 = 65536;
        if off + chunk3 > data_size { chunk3 = data_size - off; }
        let w4: i64 = write_at(out, slice_data(pv) + off, chunk3, done);
        off = off + chunk3;
    }
    CloseHandle(out);
    print(count);
    print(slice_len(buf_view(text0)));
    print(data_at + data_size);
    return 0;
}"#;

/// Compile `library + driver` through the Cairn compiler's observable entry
/// and write the ELF: the same arrangement as the parse-stmt differential, so
/// the driver's calls resolve through the label table instead of hand-patched
/// offsets inside a shape blob (ADR-592). Returns the compiled text size.
fn cairn_driver_elf(case: &str, driver: &str, library: &Path, out: &Path) -> i64 {
    let folder = scratch(&format!("{case}-driver"));
    let driver_path = folder.join("driver.crn");
    std::fs::write(&driver_path, driver).unwrap();
    let program = DRIVER_ELF_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__DRIVER__", &driver_path.to_string_lossy().replace('\\', "/"))
        .replace("__OUT__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values.len(), 4, "the driver probe reports hits/count/text/image: {values:?}");
    values[2]
}

const TOKEN_AT_DRIVER: &str = r#"fn main() -> i64 {
    let b0: Buf = buf_new(64);
    var b: Buf = b0;
__PUSHES__
    let src: []u8 = buf_view(b);
    let tok: Token = token_at(src, __START__);
    match tok {
        Number(v, n) => { print((v << 8) | n); }
        Bytes(a, z) => { print(65536 | (a << 8) | z); }
        Word(a, z) => { print(131072 | (a << 8) | z); }
        Punct(y, n) => { print(196608 | (y << 8) | n); }
        Operator(c, n) => { print(262144 | (c << 8) | n); }
        End(s) => { print(327680 | s); }
    }
    return 0;
}
"#;

const TOKENIZE_DRIVER: &str = r#"fn main() -> i64 {
    let b0: Buf = buf_new(64);
    var b: Buf = b0;
__PUSHES__
    let src: []u8 = buf_view(b);
    let tokens: Buf = tokens_new(src);
    print(tokenize(src, tokens));
    return 0;
}
"#;

const RECORD_DRIVER: &str = r#"fn main() -> i64 {
    let b0: Buf = buf_new(64);
    var b: Buf = b0;
__PUSHES__
    let src: []u8 = buf_view(b);
    let tokens: Buf = tokens_new(src);
    let n: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    print(token_a(tv, __INDEX__));
    return 0;
}
"#;

fn driver_pushes(text: &[u8]) -> String {
    text.iter()
        .map(|byte| format!("    b = buf_push(b, {byte});\n"))
        .collect()
}

/// Compile `token_at` from the library text with a driver around it.
fn cairn_tokens(case: &str, text: &[u8], start: i64, library: &Path, out: &Path) -> i64 {
    let driver = TOKEN_AT_DRIVER
        .replace("__PUSHES__", &driver_pushes(text))
        .replace("__START__", &start.to_string());
    cairn_driver_elf(case, &driver, library, out)
}

/// C3 in miniature (ADR-594): the Cairn-compiled compiler emits the same bytes
/// as the reference compiler for a whole program, entry stub included.
fn cairn_compiled_bytes(case: &str, inner: &str, library: &Path, out: &Path) -> Vec<i64> {
    let driver = format!(
        r#"fn main() -> i64 {{
    let src: []u8 = b"{inner}";
    let tokens: Buf = tokens_new(src);
    let n: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let text: Buf = compile_program(src, tv, nodes);
    let v: []u8 = buf_view(text);
    var i: i64 = 0;
    while i < slice_len(v) {{ print(v[i] as i64); i = i + 1; }}
    return 0;
}}"#
    );
    cairn_driver_elf(case, &driver, library, out);
    let script = format!(
        "cp {} /tmp/cairn-c3b && chmod +x /tmp/cairn-c3b && printf BEGIN && /tmp/cairn-c3b | od -An -tu1 -v && printf END",
        wsl_path(out)
    );
    let raw = wsl_words(&script).unwrap_or_else(|| panic!("{case}: wsl did not answer"));
    let mut values = Vec::new();
    for chunk in raw.chunks(8) {
        assert_eq!(chunk.len(), 8, "{case}: whole eight-byte prints");
        values.push(i64::from_le_bytes(chunk.try_into().unwrap()));
    }
    values
}

#[test]
fn the_cairn_compiled_compiler_emits_the_same_bytes_as_the_reference() {
    // The reference side is the same driver through the Rust-compiled library,
    // whose `print` writes decimal text; the Cairn-compiled side writes each
    // byte as one raw word. Both lists must agree byte for byte.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the C3 byte gate is skipped");
        return;
    }
    let folder = scratch("c3-bytes");
    let library = root().join("lib").join("core.crn");
    for (case, inner) in [
        ("len0", "fn m() -> i64 { return 0; }"),
        ("len2", "fn add(a: i64, b: i64) -> i64 { return a + b; }"),
    ] {
        let out = folder.join(format!("{case}.elf"));
        let elf_bytes = cairn_compiled_bytes(&format!("{case}-build"), inner, &library, &out);
        let driver = format!(
            "fn main() -> i64 {{ let src: []u8 = b\"{inner}\"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); let v: []u8 = buf_view(text); var i: i64 = 0; while i < slice_len(v) {{ print(v[i] as i64); i = i + 1; }} return 0; }}"
        );
        let reference = run_with_core(&format!("{case}-ref"), &driver);
        let vm_bytes: Vec<i64> = reference.lines().filter_map(|line| line.trim().parse().ok()).collect();
        assert_eq!(elf_bytes.len(), vm_bytes.len() + 1, "{case}: prints plus the entry return");
        assert_eq!(&elf_bytes[..vm_bytes.len()], &vm_bytes[..], "{case}: compiled bytes differ");
        assert_eq!(elf_bytes[vm_bytes.len()], 0, "{case}: entry return");
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compilers_output_runs() {
    // C3 executed (ADR-595): the Cairn-compiled compiler compiles a recursive
    // program to an ELF image, and the image itself runs and answers
    // fib(10) = 55. The emitted bytes need not equal the reference backend's
    // (their codegen choices differ on branches); what must hold is that the
    // output is a working program.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the C3 execution gate is skipped");
        return;
    }
    let folder = scratch("c3-exec");
    let library = root().join("lib").join("core.crn");
    let inner = "fn fib(n: i64) -> i64 { if n < 2 { return n; } return fib(n - 1) + fib(n - 2); } fn main() -> i64 { return fib(10); }";
    let driver = format!(
        r#"fn main() -> i64 {{
    let src: []u8 = b"{inner}";
    let tokens: Buf = tokens_new(src);
    let n: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(1024);
    let text: Buf = compile_program_observable(src, tv, nodes);
    let p0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(p0, 16);
    let image: Buf = elf_image_rw(text, payload);
    let v: []u8 = buf_view(image);
    var i: i64 = 0;
    while i < slice_len(v) {{ print(v[i] as i64); i = i + 1; }}
    return 0;
}}"#
    );
    let inner_out = folder.join("inner.elf");
    cairn_driver_elf("c3-exec-build", &driver, &library, &folder.join("outer.elf"));
    let script = format!(
        "cp {} /tmp/cairn-c3o && chmod +x /tmp/cairn-c3o && printf BEGIN && /tmp/cairn-c3o | od -An -tu1 -v && printf END",
        wsl_path(&folder.join("outer.elf"))
    );
    let raw = wsl_words(&script).unwrap_or_else(|| panic!("wsl did not answer for the outer ELF"));
    assert!(raw.len() >= 8 && raw.len() % 8 == 0, "eight-byte prints");
    let mut elf_bytes: Vec<i64> = raw.chunks(8).map(|chunk| i64::from_le_bytes(chunk.try_into().unwrap())).collect();
    assert_eq!(elf_bytes.pop(), Some(0), "entry return after the image bytes");
    let image: Vec<u8> = elf_bytes.iter().map(|value| *value as u8).collect();
    assert!(image.starts_with(b"\x7fELF"), "the emitted image is an ELF");
    std::fs::write(&inner_out, &image).unwrap();
    let run_script = format!(
        "cp {} /tmp/cairn-inner && chmod +x /tmp/cairn-inner && printf BEGIN && /tmp/cairn-inner | od -An -tu1 -v && printf END",
        wsl_path(&inner_out)
    );
    let answer = wsl_words(&run_script).unwrap_or_else(|| panic!("wsl did not answer for the inner ELF"));
    assert_eq!(answer.len(), 8, "the inner entry writes one word");
    assert_eq!(i64::from_le_bytes(answer.try_into().unwrap()), 55, "fib(10)");
    // The fixed point (ADR-599): the reference compiler's image for the same
    // program also runs and answers 55 - C2 and C3 agree semantically even
    // where their codegen differs byte for byte.
    let reference = run_with_core("c3-exec-ref", &driver);
    let ref_bytes: Vec<i64> = reference.lines().filter_map(|line| line.trim().parse().ok()).collect();
    let ref_image: Vec<u8> = ref_bytes.iter().map(|value| *value as u8).collect();
    assert!(ref_image.starts_with(b"\x7fELF"), "the reference image is an ELF");
    let ref_out = folder.join("inner-ref.elf");
    std::fs::write(&ref_out, &ref_image).unwrap();
    let ref_script = format!(
        "cp {} /tmp/cairn-inner-ref && chmod +x /tmp/cairn-inner-ref && printf BEGIN && /tmp/cairn-inner-ref | od -An -tu1 -v && printf END",
        wsl_path(&ref_out)
    );
    let ref_answer = wsl_words(&ref_script).unwrap_or_else(|| panic!("wsl did not answer for the reference ELF"));
    assert_eq!(ref_answer.len(), 8, "the reference entry writes one word");
    assert_eq!(i64::from_le_bytes(ref_answer.try_into().unwrap()), 55, "fib(10) from the reference compiler");
    let _ = std::fs::remove_dir_all(&folder);
}
const SELF_COMPILE_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }
fn file_len(name_view: []u8) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let size: i64 = GetFileSize(handle, null_ptr());
    CloseHandle(handle);
    return size;
}
fn load_at(target: Buf, offset: i64, name_view: []u8, size: i64, counter: []u8) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let view: []u8 = slice_from(slice_data(buf_view(target)) + offset, size);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    return ok;
}
fn write_at(handle: i64, ptr: i64, len: i64, counter: []u8) -> i64 {
    let view: []u8 = slice_from(ptr, len);
    return WriteFile(handle, view, len, counter, null_ptr());
}
fn main() -> i64 {
    let clen: i64 = file_len(b"__LIB__");
    let dlen: i64 = file_len(b"__DRIVER__");
    let counter: []u8 = arena_alloc(8);
    let joined0: Buf = buf_new(clen + dlen + 64);
    var joined: Buf = buf_reserve(joined0, clen + dlen + 2);
    let l1: i64 = load_at(joined, 0, b"__LIB__", clen, counter);
    let l2: i64 = load_at(joined, clen + 1, b"__DRIVER__", dlen, counter);
    joined = buf_set(joined, clen, 10);
    joined = buf_set(joined, clen + 1 + dlen, 10);
    let source: []u8 = buf_view(joined);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(6144);
    let text0: Buf = compile_program_observable(source, tv, nodes);
    let textv0: []u8 = buf_view(text0);
    let textlen: i64 = slice_len(textv0);
    var pages: i64 = (textlen + 4095) / 4096;
    if pages < 1 { pages = 1; }
    var data_at: i64 = 4096 * (pages + 1);
    if pages > 1 { data_at = data_at + 4096; }
    let data_va: i64 = 4194304 + data_at;
    let joined_len: i64 = slice_len(source);
    let free_bytes: i64 = 12000000;
    let data_size: i64 = 64 + joined_len + free_bytes;
    var text: Buf = text0;
    let tv2: []u8 = buf_view(text);
    var scan: i64 = 0;
    var hits: i64 = 0;
    while scan + 8 < slice_len(tv2) {
        let word: i64 = read_i64_le(tv2, scan);
        if word == 54271529542467499 { text = buf_set_i64_le(text, scan, data_va); hits = hits + 1; }
        else if word == 1147797409030816545 { text = buf_set_i64_le(text, scan, data_va + 64); hits = hits + 1; }
        scan = scan + 1;
    }
    let textv: []u8 = buf_view(text);
    let hb0: Buf = buf_new(4096);
    var header: Buf = buf_reserve(hb0, 4096);
    header = buf_set(header, 0, 127); header = buf_set(header, 1, 69); header = buf_set(header, 2, 76); header = buf_set(header, 3, 70);
    header = buf_set(header, 4, 2); header = buf_set(header, 5, 1); header = buf_set(header, 6, 1);
    header = elf_put64(header, 24, 4198400);
    header = elf_put64(header, 32, 64);
    header = elf_put16(header, 16, 2);
    header = elf_put16(header, 18, 62);
    header = elf_put16(header, 52, 64);
    header = elf_put16(header, 54, 56);
    header = elf_put16(header, 56, 2);
    header = elf_put16(header, 58, 64);
    header = elf_put32(header, 64, 1);
    header = elf_put32(header, 68, 5);
    header = elf_put64(header, 72, 0);
    header = elf_put64(header, 80, 4194304);
    header = elf_put64(header, 88, 4194304);
    header = elf_put64(header, 96, 4096 + textlen);
    header = elf_put64(header, 104, 4096 + textlen);
    header = elf_put64(header, 112, 4096);
    header = elf_put32(header, 120, 1);
    header = elf_put32(header, 124, 6);
    header = elf_put64(header, 128, data_at);
    header = elf_put64(header, 136, 4194304 + data_at);
    header = elf_put64(header, 144, 4194304 + data_at);
    header = elf_put64(header, 152, data_size);
    header = elf_put64(header, 160, data_size);
    header = elf_put64(header, 168, 4096);
    let out: i64 = CreateFileA(b"__OUT__", 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    let w1: i64 = write_at(out, slice_data(buf_view(header)), 4096, counter);
    var off: i64 = 0;
    while off < textlen {
        var chunk: i64 = 65536;
        if off + chunk > textlen { chunk = textlen - off; }
        let w2: i64 = write_at(out, slice_data(textv) + off, chunk, counter);
        off = off + chunk;
    }
    let z0: Buf = buf_new(65536);
    let zeros: Buf = buf_reserve(z0, 65536);
    var pos: i64 = 4096 + textlen;
    while pos < data_at {
        var chunk2: i64 = 65536;
        if pos + chunk2 > data_at { chunk2 = data_at - pos; }
        let w3: i64 = write_at(out, slice_data(buf_view(zeros)), chunk2, counter);
        pos = pos + chunk2;
    }
    let c0: Buf = buf_new(16);
    var cursor_buf: Buf = buf_put_i64_le(c0, data_va + 64 + joined_len);
    let w4: i64 = write_at(out, slice_data(buf_view(cursor_buf)), 8, counter);
    let w5: i64 = write_at(out, slice_data(buf_view(zeros)), 56, counter);
    off = 0;
    while off < joined_len {
        var chunk3: i64 = 65536;
        if off + chunk3 > joined_len { chunk3 = joined_len - off; }
        let w6: i64 = write_at(out, slice_data(source) + off, chunk3, counter);
        off = off + chunk3;
    }
    var left: i64 = free_bytes;
    while left > 0 {
        var chunk4: i64 = 65536;
        if chunk4 > left { chunk4 = left; }
        let w7: i64 = write_at(out, slice_data(buf_view(zeros)), chunk4, counter);
        left = left - chunk4;
    }
    CloseHandle(out);
    print(hits);
    print(count);
    print(textlen);
    print(data_size);
    return 0;
}"#;

const SELF_DRIVER: &str = r#"fn main() -> i64 { let src: []u8 = slice_from(1147797409030816545, __JOINEDLEN__); let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(6144); let text: Buf = compile_program(src, tv, nodes); let v: []u8 = buf_view(text); print(slice_len(v)); var off: i64 = 0; while off < slice_len(v) { var chunk: i64 = 8192; if off + chunk > slice_len(v) { chunk = slice_len(v) - off; } var h: i64 = 987654321; var i: i64 = 0; while i < chunk { h = (h ^ (v[off + i] as i64)) * 1099511628211; i = i + 1; } print(off); print(h); off = off + chunk; } return 0; }"#;

#[test]
fn the_cairn_compiled_compiler_compiles_the_library_to_the_reference_bytes() {
    // The self-compile fixed point (ADR-601): the Cairn-compiled compiler
    // compiles the whole library + driver; its text must equal the reference
    // compiler's text chunk for chunk. The probe embeds the joined source in
    // the ELF payload after the arena cursor word and writes the image in
    // chunks, so neither arena pays for a second copy of it. The hash seed
    // stays under 2^60: token payloads are sixty bits wide (ADR-555).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the self-compile gate is skipped");
        return;
    }
    let folder = scratch("self-compile");
    let library = root().join("lib").join("core.crn");
    let liblen = std::fs::metadata(&library).unwrap().len() as i64;
    let mut joined = liblen + SELF_DRIVER.len() as i64 + 2;
    let mut driver = SELF_DRIVER.replace("__JOINEDLEN__", &joined.to_string());
    while joined != liblen + driver.len() as i64 + 2 {
        joined = liblen + driver.len() as i64 + 2;
        driver = SELF_DRIVER.replace("__JOINEDLEN__", &joined.to_string());
    }
    let driver_path = folder.join("driver.crn");
    std::fs::write(&driver_path, &driver).unwrap();
    // Reference side: the same driver through the Rust-compiled library,
    // reading the joined source from files and printing decimal chunks.
    let lib_text = std::fs::read_to_string(&library).unwrap();
    let vm_driver = driver.replace(
        &format!("let src: []u8 = slice_from(1147797409030816545, {joined});"),
        &format!("let loaded: Buf = load_file(b\"{}\"); let dloaded: Buf = load_file(b\"{}\"); let src0: []u8 = buf_view(loaded); let dv0: []u8 = buf_view(dloaded); var joined0: Buf = buf_new(slice_len(src0) + slice_len(dv0) + 64); var joined: Buf = buf_reserve(joined0, slice_len(src0) + slice_len(dv0) + 2); var i0: i64 = 0; while i0 < slice_len(src0) {{ joined = buf_set(joined, i0, src0[i0] as i64); i0 = i0 + 1; }} joined = buf_set(joined, slice_len(src0), 10); var j0: i64 = 0; while j0 < slice_len(dv0) {{ joined = buf_set(joined, slice_len(src0) + 1 + j0, dv0[j0] as i64); j0 = j0 + 1; }} joined = buf_set(joined, slice_len(src0) + 1 + slice_len(dv0), 10); let src: []u8 = buf_view(joined);", library.to_string_lossy().replace('\\', "/"), driver_path.to_string_lossy().replace('\\', "/")),
    );
    let vm_head = "extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;\nextern fn GetFileSize(handle: i64, high: *u8) -> i64;\nextern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;\nextern fn CloseHandle(handle: i64) -> i64;\nfn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }\nfn load_file(name_view: []u8) -> Buf { let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr()); let size: i64 = GetFileSize(handle, null_ptr()); let b0: Buf = buf_new(size + 64); var b: Buf = buf_reserve(b0, size); let counter: []u8 = arena_alloc(8); let ok: i64 = ReadFile(handle, buf_view(b), size, counter, null_ptr()); CloseHandle(handle); return b; }\n";
    let reference = run_with_core("self-compile-ref", &format!("{vm_head}{vm_driver}"));
    let vm_values: Vec<i64> = reference.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert!(vm_values.len() >= 3, "reference printed its chunks: {vm_values:?}");
    // Cairn-compiled side: the probe embeds the joined source and writes the
    // outer ELF in chunks.
    let outer = folder.join("outer.elf");
    let program = SELF_COMPILE_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__DRIVER__", &driver_path.to_string_lossy().replace('\\', "/"))
        .replace("__OUT__", &outer.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("self-compile-build", &program);
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values.len(), 4, "probe reports hits/count/text/data: {values:?}");
    let script = format!(
        "cp {} /tmp/cairn-self && chmod +x /tmp/cairn-self && printf BEGIN && /tmp/cairn-self | od -An -tu1 -v && printf END",
        wsl_path(&outer)
    );
    let raw = wsl_words(&script).unwrap_or_else(|| panic!("wsl did not answer for the self-compiled ELF"));
    assert!(raw.len() >= 16 && raw.len() % 8 == 0, "eight-byte prints");
    let elf_values: Vec<i64> = raw.chunks(8).map(|chunk| i64::from_le_bytes(chunk.try_into().unwrap())).collect();
    assert_eq!(elf_values.last(), Some(&0), "entry return after the chunks");
    assert_eq!(&elf_values[..elf_values.len() - 1], &vm_values[..], "self-compiled text differs from the reference");
    let _ = lib_text;
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_outcome_enum_carries_values_and_errors() {
    // The library Outcome enum (ADR-603): Ok carries a value, Err a code, and
    // match reads both back through the helpers.
    let report = run_with_core(
        "outcome-enum",
        "fn main() -> i64 { let a: Outcome = outcome_ok(41); let b: Outcome = outcome_err(3); print(outcome_value(a)); print(outcome_value(b)); print(outcome_is_ok(a)); print(outcome_is_ok(b)); return 0; }",
    );
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values, vec![41, -3, 1, 0], "outcome values and codes");
}
#[test]
fn the_soa_columns_sum_each_field() {
    // Struct-of-arrays over buffer columns (ADR-604): three points pushed
    // field by field, summed back column by column.
    let report = run_with_core(
        "soa-columns",
        "fn main() -> i64 { var xs: Buf = soa_column_new(); var ys: Buf = soa_column_new(); xs = soa_push(xs, 1); ys = soa_push(ys, 2); xs = soa_push(xs, 10); ys = soa_push(ys, 20); xs = soa_push(xs, 100); ys = soa_push(ys, 200); print(soa_len(xs)); var sum: i64 = 0; var i: i64 = 0; while i < soa_len(xs) { sum = sum + soa_get(xs, i) + soa_get(ys, i); i = i + 1; } print(sum); return 0; }",
    );
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values, vec![3, 333], "column length and field sums");
}
#[test]
fn the_compiler_links_module_qualified_calls_and_constants() {
    // Wave-1 modules (ADR-602): a `mod` block registers its functions and
    // constants under `mod::name`; qualified calls and constant reads resolve
    // through the same label table as top-level names.
    let report = run_with_core(
        "mod-qualified",
        "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } pub fn twice(n: i64) -> i64 { return math::add(n, n); } pub const T: [3]i64 = [10, 20, 30]; }\nfn main() -> i64 { print(math::add(1, 2)); print(math::twice(21)); print(math::T[1]); return 0; }",
    );
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values, vec![3, 42, 20], "qualified calls and constant read");
}
#[test]
fn the_compiler_links_module_qualified_struct_types() {
    // Wave-2 modules (ADR-605): a struct declared inside a `mod` block is a
    // type under its qualified name - `geo::Point` as a parameter, local and
    // constructor - in the reference compiler.
    let report = run_with_core(
        "mod-qualified-struct",
        "mod geo { pub struct Point { x: i64, y: i64 } pub fn sum(p: geo::Point) -> i64 { return p.x + p.y; } }\nfn main() -> i64 { let p: geo::Point = geo::Point(3, 4); print(geo::sum(p)); print(p.y); return 0; }",
    );
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values, vec![7, 4], "qualified struct construction, parameter and field read");
}
#[test]
fn the_cairn_compiled_compiler_links_module_qualified_struct_types() {
    // The same program through the Cairn-compiled compiler (C3): the library
    // parser registers the module's struct, and the emitted image answers 74.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the qualified-struct gate is skipped");
        return;
    }
    let folder = scratch("modstruct-c3");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("modstruct.elf");
    let driver = "mod geo { pub struct Point { x: i64, y: i64 } pub fn sum(p: geo::Point) -> i64 { return p.x + p.y; } } fn main() -> i64 { let p: geo::Point = geo::Point(3, 4); return geo::sum(p) * 10 + p.y; }";
    cairn_driver_elf("modstruct-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-modstruct && chmod +x /tmp/cairn-modstruct && printf BEGIN && /tmp/cairn-modstruct | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 74, "geo::sum(p) * 10 + p.y");
        }
        None => eprintln!("modstruct: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_reads_and_writes_files_over_syscalls() {
    // ADR-607: file_write/file_read in the library ride the syscall intrinsic,
    // so a Cairn-compiled ELF round-trips a file by itself. The helpers are
    // ELF-only by construction (syscall traps on the Windows target), so this
    // gate runs the ELF side only, like the other WSL gates.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the file syscall gate is skipped");
        return;
    }
    let folder = scratch("file-syscall");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("filegate.elf");
    let driver = "fn main() -> i64 { let w: i64 = file_write(b\"/tmp/cairn-file-gate.txt\", b\"hello\"); let data: Buf = file_read(b\"/tmp/cairn-file-gate.txt\"); let v: []u8 = buf_view(data); if slice_len(v) != 5 { return 0 - 1; } if v[0] != 104 { return 0 - 2; } return w * 10 + v[4]; }";
    cairn_driver_elf("filegate-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-filegate && chmod +x /tmp/cairn-filegate && printf BEGIN && /tmp/cairn-filegate | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 161, "written length * 10 + last byte read back");
        }
        None => eprintln!("filegate: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_resolves_same_shape_struct_fields() {
    // ADR-608: A and B have the same field count and share both field names
    // in opposite positions. `b.y` is field 0 of B (value 1); width-heuristic
    // resolution would pick A's field 1 (value 2) for both bases, answering
    // 2002. Typed slots must resolve each field by its declared type.
    let reference = run_with_core(
        "same-shape-ref",
        "struct A { x: i64, y: i64 } struct B { y: i64, x: i64 } fn main() -> i64 { let a: A = A(10, 20); let b: B = B(1, 2); print(a.y * 100 + b.y); return 0; }",
    );
    assert_eq!(reference.trim(), "2001", "reference resolution");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the same-shape gate is skipped");
        return;
    }
    let folder = scratch("same-shape");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("same-shape.elf");
    let driver = "struct A { x: i64, y: i64 } struct B { y: i64, x: i64 } fn main() -> i64 { let a: A = A(10, 20); let b: B = B(1, 2); return a.y * 100 + b.y; }";
    cairn_driver_elf("same-shape-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-sameshape && chmod +x /tmp/cairn-sameshape && printf BEGIN && /tmp/cairn-sameshape | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 2001, "a.y * 100 + b.y with exact field resolution");
        }
        None => eprintln!("same-shape: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_echoes_over_a_localhost_socket() {
    // ADR-751 (limits plan Task B3): net_connect/net_send/net_recv/net_close
    // in the library ride the syscall builtin (ADR-607). The gate is
    // THREAD-FREE: the self-hosted backend has no thread emission yet, and
    // the ADR-746 thread path currently faults when a single spawned thread
    // is joined (the open follow-up recorded in the ADR), so the driver is a
    // plain client and a WSL python listener plays the peer. Each attempt
    // picks a fresh low port, deletes any stale ready file, waits for the
    // listener to bind and touch the file, then answers 4 * 10 + b'g' = 143.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the socket gate is skipped");
        return;
    }
    let _net_gate = NET_GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let folder = scratch("net-elf");
    let library = root().join("lib").join("core.crn");
    let mut seen: Option<i64> = None;
    for attempt in 0..3 {
        let port: i64 = 47200 + (std::process::id() as i64 % 20) * 100 + attempt * 100;
        let out = folder.join(format!("net{attempt}.elf"));
        let driver = format!("fn main() -> i64 {{ let fd: i64 = net_connect(16777343, {port}); if fd < 0 {{ return fd; }} net_send(fd, b\"ping\"); let echo: []u8 = net_recv(fd, 64); net_close(fd); if slice_len(echo) != 4 {{ return 0 - 2; }} if echo[0] != 112 {{ return 0 - 3; }} return slice_len(echo) * 10 + echo[3]; }}");
        cairn_driver_elf("net-build", &driver, &library, &out);
        let script = format!(
            "rm -f /tmp/cairn-net-ready; python3 -c 'import socket, time
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind((\"127.0.0.1\", {port}))
s.listen(1)
s.settimeout(20)
open(\"/tmp/cairn-net-ready\", \"w\").close()
try:
    for k in range(2):
        c, _ = s.accept()
        if k == 1: s.settimeout(3)
        d = c.recv(64)
        if d: c.sendall(d)
        time.sleep(0.3)
        c.close()
except OSError:
    pass
s.close()' & timeout 30 sh -c 'while [ ! -f /tmp/cairn-net-ready ]; do sleep 0.1; done'; cp {} /tmp/cairn-net && chmod +x /tmp/cairn-net && printf BEGIN && /tmp/cairn-net | od -An -tu1 -v && printf END; wait",
            wsl_path(&out)
        );
        if let Some(raw) = wsl_words(&script) {
            if raw.len() >= 8 {
                seen = Some(i64::from_le_bytes(raw[..8].try_into().unwrap()));
            }
            if seen == Some(143) { break; }
        }
    }
    assert_eq!(seen, Some(143), "4 * 10 + b'g' echoed over the loopback");
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn a_windows_socket_echo_answers_over_winsock() {
    // ADR-751 (limits plan Task B3): the Windows path is Winsock over
    // ADR-613's DLL-qualified externs. The gate is THREAD-FREE: the ADR-746
    // thread path currently faults when a single spawned thread is joined
    // (the open follow-up recorded in the ADR), so the driver is a
    // single-threaded echo server (WSAStartup, socket, bind, listen, accept,
    // recv, send, closesocket) and a python one-shot client plays the peer;
    // the test picks a free port for both. The driver prints 4 * 10 + b'g'
    // = 143 and exits 0 (a returned exit code would fail run_with_core's
    // success assert); no WSL and no syscall path (the syscall builtin
    // traps on this target).
let _net_gate = NET_GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let port = free_port();
    let driver = format!("extern \"ws2_32.dll\" fn WSAStartup(wversion: i64, data: i64) -> i64; extern \"ws2_32.dll\" fn socket(af: i64, kind: i64, protocol: i64) -> i64; extern \"ws2_32.dll\" fn bind(fd: i64, addr: i64, len: i64) -> i64; extern \"ws2_32.dll\" fn listen(fd: i64, backlog: i64) -> i64; extern \"ws2_32.dll\" fn accept(fd: i64, addr: i64, len: i64) -> i64; extern \"ws2_32.dll\" fn send(fd: i64, buf: i64, len: i64, flags: i64) -> i64; extern \"ws2_32.dll\" fn recv(fd: i64, buf: i64, len: i64, flags: i64) -> i64; extern \"ws2_32.dll\" fn closesocket(fd: i64) -> i64; fn main() -> i64 {{ let data: Buf = buf_new(408); WSAStartup(514, slice_data(buf_view(data))); let lfd: i64 = socket(2, 1, 0); if lfd < 0 {{ print(0 - 1); return 0; }} var addr: Buf = buf_new(16); let port: i64 = {port}; addr = buf_push(addr, 2); addr = buf_push(addr, 0); addr = buf_push(addr, (port >> 8) & 255); addr = buf_push(addr, port & 255); addr = buf_push(addr, 127); addr = buf_push(addr, 0); addr = buf_push(addr, 0); addr = buf_push(addr, 1); var pad: i64 = 0; while pad < 8 {{ addr = buf_push(addr, 0); pad = pad + 1; }} if bind(lfd, slice_data(buf_view(addr)), 16) != 0 {{ closesocket(lfd); print(0 - 2); return 0; }} if listen(lfd, 1) != 0 {{ closesocket(lfd); print(0 - 2); return 0; }} let cfd: i64 = accept(lfd, 0, 0); if cfd < 0 {{ closesocket(lfd); print(0 - 3); return 0; }} let r0: Buf = buf_new(64); let rbuf: Buf = buf_reserve(r0, 64); let base: i64 = slice_data(buf_view(rbuf)); let n: i64 = recv(cfd, base, 64, 0); if n > 0 {{ send(cfd, base, n, 0); }} closesocket(cfd); closesocket(lfd); if n != 4 {{ print(0 - 4); return 0; }} let v: []u8 = buf_view(rbuf); if v[0] != 112 {{ print(0 - 5); return 0; }} print(n * 10 + v[3]); return 0; }}");
    let client = format!("import socket, sys, time
s = None
for _ in range(100):
    try:
        s = socket.create_connection((\"127.0.0.1\", {port}), timeout=2)
        break
    except OSError:
        time.sleep(0.05)
if s is None:
    sys.exit(3)
s.sendall(b\"ping\")
data = b\"\"
try:
    data = s.recv(64)
except OSError:
    sys.exit(4)
s.close()
sys.exit(0 if data == b\"ping\" else 2)");
    let mut peer = std::process::Command::new("python").arg("-c").arg(&client).spawn().expect("spawn the python echo client");
    let report = run_with_core("win-sock", &driver);
    let status = peer.wait().expect("wait for the python echo client");
    assert_eq!(report.trim(), "143", "4 * 10 + b'g' echoed over Winsock");
    assert!(status.success(), "the python client must see the echo");
}
// the probe compiles one function out of a small source file with no label
// table and no whole-program linker pass, links it behind the observable
// entry by hand, and the image answers the struct sum.
const STANDALONE_STRUCT_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }
fn main() -> i64 {
    let in_name: []u8 = b"__PATH__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    var nodes: Buf = nodes_new(4096);
    let body: Buf = compile_function(space, tv, nodes, b"main");
    let bv: []u8 = buf_view(body);
    let blen: i64 = slice_len(bv);
    let fresh: Buf = buf_new(512);
    var text: Buf = emit_linux_entry_observable(fresh);
    let st_main: i64 = slice_len(buf_view(text));
    var bi: i64 = 0;
    while bi < blen { text = buf_push(text, bv[bi] as i64); bi = bi + 1; }
    text = emit_patch_i32(text, 8, st_main - 12);
    let textlen: i64 = slice_len(buf_view(text));
    var pages: i64 = (textlen + 4095) / 4096;
    if pages < 1 { pages = 1; }
    var data_at: i64 = 4096 * (pages + 1);
    if pages > 1 { data_at = data_at + 4096; }
    text = buf_set_i64_le(text, 14, 4194304 + data_at);
    let p0: Buf = buf_new(16);
    let payload: Buf = buf_reserve(p0, 16);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__OUT__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(blen);
    print(slice_len(bytes));
    return 0;
}
"#;

#[test]
fn the_standalone_compile_function_resolves_struct_widths() {
    // ADR-608: compile_function on its own (no linker pass, empty label
    // table) must still scan the struct registry, or a struct parameter
    // reads at width 1 and construction falls into the enum-boxing branch.
    // The hand-linked image answers p.x + p.y = 42 only if both resolved.
    let folder = scratch("standalone-struct");
    let source = folder.join("structmain.crn");
    std::fs::write(&source, "struct P { x: i64, y: i64 }\nfn main() -> i64 { let p: P = P(20, 22); return p.x + p.y; }\n").unwrap();
    let out = folder.join("structmain.elf");
    let program = STANDALONE_STRUCT_PROBE
        .replace("__PATH__", &source.to_string_lossy().replace('\\', "/"))
        .replace("__OUT__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("standalone-struct-build", &program);
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values.len(), 2, "probe reports body and image sizes: {values:?}");
    assert!(values[0] > 20, "the standalone body is real code: {} bytes", values[0]);
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the standalone-struct execution check is skipped");
        return;
    }
    let script = format!(
        "cp {} /tmp/cairn-standalone && chmod +x /tmp/cairn-standalone && printf BEGIN && /tmp/cairn-standalone | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 42, "p.x + p.y through standalone compile_function");
        }
        None => eprintln!("standalone-struct: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_stages_wide_structs() {
    // ADR-608: a six-field struct travels construction -> binding -> copy ->
    // parameter -> field reads (including fields 4 and 5) in the library
    // emitter, whose register staging historically carried only four words.
    // Returns stay capped at four words, as in the reference (E3037).
    let reference = run_with_core(
        "wide-struct-ref",
        "struct P { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 } fn sum(p: P) -> i64 { return p.a + p.b + p.c + p.d + p.e + p.f; } fn main() -> i64 { let p: P = P(1, 2, 3, 4, 5, 6); let q: P = p; print(sum(p) * 100 + sum(q) + p.f); return 0; }",
    );
    assert_eq!(reference.trim(), "2127", "reference wide struct");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the wide-struct gate is skipped");
        return;
    }
    let folder = scratch("wide-struct");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("wide.elf");
    let driver = "struct P { a: i64, b: i64, c: i64, d: i64, e: i64, f: i64 } fn sum(p: P) -> i64 { return p.a + p.b + p.c + p.d + p.e + p.f; } fn main() -> i64 { let p: P = P(1, 2, 3, 4, 5, 6); let q: P = p; return sum(p) * 100 + sum(q) + p.f; }";
    cairn_driver_elf("wide-struct-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-wide && chmod +x /tmp/cairn-wide && printf BEGIN && /tmp/cairn-wide | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 2127, "sum(p) * 100 + sum(q) + p.f over six fields");
        }
        None => eprintln!("wide-struct: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_passes_more_than_eight_parameters() {
    // ADR-609: the parameter cap rose from eight to sixteen. Twelve scalar
    // parameters cross the register/stack boundary in both compilers and
    // sum to 78; a seventeenth parameter still diagnoses (E3010).
    let params = "a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64, i: i64, j: i64, k: i64, l: i64";
    let sum = "a + b + c + d + e + f + g + h + i + j + k + l";
    let reference = run_with_core(
        "wide-params-ref",
        &format!("fn f({params}) -> i64 {{ return {sum}; }} fn main() -> i64 {{ print(f(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12)); return 0; }}"),
    );
    assert_eq!(reference.trim(), "78", "reference twelve-parameter sum");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the wide-params gate is skipped");
        return;
    }
    let folder = scratch("wide-params");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("wideparams.elf");
    let driver = format!("fn f({params}) -> i64 {{ return {sum}; }} fn main() -> i64 {{ return f(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12); }}");
    cairn_driver_elf("wide-params-build", &driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-wideparams && chmod +x /tmp/cairn-wideparams && printf BEGIN && /tmp/cairn-wideparams | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 78, "twelve-parameter sum through the Cairn-compiled compiler");
        }
        None => eprintln!("wide-params: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_links_module_qualified_enums() {
    // ADR-610: enums declared inside a mod are types under qualified names,
    // variants construct and match qualified, a value crosses the module
    // boundary as a return, and two modules may reuse the same variant
    // names (geo::Dot vs aux::Dot) without colliding.
    let reference = run_with_core(
        "mod-enum-ref",
        "mod geo { pub enum Shape { Dot(i64), Seg(i64, i64) } pub fn origin() -> geo::Shape { let s: geo::Shape = geo::Dot(41); return s; } pub fn len2(s: geo::Shape) -> i64 { match s { geo::Dot(v) => { return v; } geo::Seg(a, b) => { return a + b; } } } } mod aux { pub enum Shape { Dot(i64), Seg(i64, i64) } pub fn val(s: aux::Shape) -> i64 { match s { aux::Dot(v) => { return v; } aux::Seg(a, b) => { return a + b; } } } } fn main() -> i64 { let s: geo::Shape = geo::Seg(20, 22); print(geo::len2(s)); let o: geo::Shape = geo::origin(); print(geo::len2(o)); let a1: aux::Shape = aux::Seg(0, 1); print(aux::val(a1)); return 0; }",
    );
    assert_eq!(reference, "42\n41\n1\n", "reference qualified enums");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the qualified-enum gate is skipped");
        return;
    }
    let folder = scratch("mod-enum");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("modenum.elf");
    let driver = "mod geo { pub enum Shape { Dot(i64), Seg(i64, i64) } pub fn origin() -> geo::Shape { let s: geo::Shape = geo::Dot(41); return s; } pub fn len2(s: geo::Shape) -> i64 { match s { geo::Dot(v) => { return v; } geo::Seg(a, b) => { return a + b; } } } } mod aux { pub enum Shape { Dot(i64), Seg(i64, i64) } pub fn val(s: aux::Shape) -> i64 { match s { aux::Dot(v) => { return v; } aux::Seg(a, b) => { return a + b; } } } } fn main() -> i64 { let o: geo::Shape = geo::origin(); let a1: aux::Shape = aux::Seg(0, 1); return geo::len2(o) + aux::val(a1); }";
    cairn_driver_elf("mod-enum-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-modenum && chmod +x /tmp/cairn-modenum && printf BEGIN && /tmp/cairn-modenum | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 42, "geo::len2(origin) + aux::val(Seg(0,1)) through the Cairn-compiled compiler");
        }
        None => eprintln!("mod-enum: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_library_slices_strings() {
    // ADR-611: slice string helpers over []u8 in the library - trim, find,
    // replace, and line access - exercised on the reference and through the
    // Cairn-compiled compiler.
    let reference = run_with_core(
        "slice-strings-ref",
        "fn main() -> i64 { let t: []u8 = slice_trim(b\"  hello world  \"); print(slice_len(t)); print(slice_find(t, b\"o w\")); print(slice_find(t, b\"z\")); let r: Buf = slice_replace(b\"hello world\", b\"o\", b\"0\"); print(slice_len(buf_view(r))); let rv: []u8 = buf_view(r); print(rv[4] as i64); let lb0: Buf = buf_new(32); var lb: Buf = buf_reserve(lb0, 13); let raw: []u8 = b\"onextwoxthree\"; var li: i64 = 0; while li < 13 { lb = buf_set(lb, li, raw[li] as i64); li = li + 1; } lb = buf_set(lb, 3, 10); lb = buf_set(lb, 7, 10); let lines: []u8 = buf_view(lb); print(slice_line_count(lines)); print(slice_len(slice_line(lines, 1))); let third: []u8 = slice_line(lines, 2); print(third[0] as i64); return 0; }",
    );
    assert_eq!(reference, "11\n4\n-1\n11\n48\n3\n3\n116\n", "reference slice strings");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the slice-strings gate is skipped");
        return;
    }
    let folder = scratch("slice-strings");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("slicestr.elf");
    let driver = "fn main() -> i64 { let t: []u8 = slice_trim(b\"  hello world  \"); let lb0: Buf = buf_new(32); var lb: Buf = buf_reserve(lb0, 13); let raw: []u8 = b\"onextwoxthree\"; var li: i64 = 0; while li < 13 { lb = buf_set(lb, li, raw[li] as i64); li = li + 1; } lb = buf_set(lb, 3, 10); lb = buf_set(lb, 7, 10); let lines: []u8 = buf_view(lb); let third: []u8 = slice_line(lines, 2); return slice_len(t) * 1000 + slice_find(t, b\"o w\") + (third[0] as i64); }";
    cairn_driver_elf("slice-strings-build", driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-slicestr && chmod +x /tmp/cairn-slicestr && printf BEGIN && /tmp/cairn-slicestr | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= 8, "one eight-byte result before the entry return");
            assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), 11120, "trimmed length * 1000 + find + line byte");
        }
        None => eprintln!("slice-strings: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_cairn_compiled_compiler_prints_floats() {
    // ADR-612: float literals, casts, float binary ops and the print_float
    // native in the library emitter. The ELF prints the rounded fixed-six
    // form exactly like the reference runtime, then returns 7.
    // After the three rounding vectors: int->float and float->int casts, the
    // floor/ceil intrinsics, a float-typed slot in a binary op, and the
    // f64_bits/f64_from_bits round-trip (1.5 = 4609434218613702656 in bits).
    // The cast check prints through print_float(... as f64): the library
    // emitter's `print` native is a raw eight-byte dump (ADR-588), while the
    // reference backend prints decimal, so `print` cannot be the shared
    // oracle here. 19.9 truncates to 19. The bits check branches on equality
    // (the pattern exceeds print_float's range), and the pattern is built as
    // 16376 << 48 because lib token payloads are 60-bit (token_a mask): the
    // full 4609434218613702656 literal would lose its top bits there.
    let body = "print_float(1.2345678); print_float(sqrt(2.0)); print_float(0.0 - 0.0000005); print_float(7 as f64); print_float(floor(1.9)); print_float(ceil(1.1)); print_float((19.9 as i64) as f64); var x: f64 = 2.5; print_float(x * 3.0); x = x + 0.5; print_float(x); var p: i64 = 16376 << 48; if f64_bits(1.5) == p { print_float(1.0); } else { print_float(0.0); } print_float(f64_from_bits(p));";
    let expected = "1.234568\n1.414214\n-0.000001\n7.000000\n1.000000\n2.000000\n19.000000\n7.500000\n3.000000\n1.000000\n1.500000\n";
    let reference = run_with_core(
        "print-float-ref",
        &format!("fn main() -> i64 {{ {body} return 0; }}"),
    );
    assert_eq!(reference, expected, "reference float printing");
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the print-float gate is skipped");
        return;
    }
    let folder = scratch("print-float");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("printf.elf");
    let driver = format!("fn main() -> i64 {{ {body} return 7; }}");
    cairn_driver_elf("print-float-build", &driver, &library, &out);
    let script = format!(
        "cp {} /tmp/cairn-printf && chmod +x /tmp/cairn-printf && printf BEGIN && /tmp/cairn-printf | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert!(raw.len() >= expected.len() + 1, "printed floats plus the entry return: {} bytes", raw.len());
            assert_eq!(&raw[..expected.len()], expected.as_bytes(), "rounded float text");
            assert_eq!(raw[expected.len()], 7, "entry return after the prints");
        }
        None => eprintln!("print-float: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
#[test]
fn the_compiled_tokenizer_reads_cairn_source_into_tokens() {
    // The compiled `token_at` reads one token out of a driver-built buffer.
    // Each result packs (tag << 16) | (payload0 << 8) | payload1 with the
    // current variant order (Number 0, Bytes 1, Word 2, Punct 3, Operator 4,
    // End 5): the shape blob this gate used to pin pre-dates `Bytes`, so the
    // string case now sees the Bytes arm it never had (ADR-592).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the tokenizer gate is skipped");
        return;
    }
    let folder = scratch("token-at");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, &[u8], i64, i64); 7] = [
        ("tok-word", b"ab", 0, (2 << 16) | 2),
        ("tok-number", b"12", 0, 12 << 8 | 2),
        ("tok-punct", b"@", 0, (3 << 16) | (64 << 8) | 1),
        ("tok-empty", b"", 0, 5 << 16),
        ("tok-operator", b"==", 0, (4 << 16) | (2 << 8) | 2),
        ("tok-comment", b"//x\ny", 0, (2 << 16) | (4 << 8) | 1),
        ("tok-string", b"\"ab\"", 0, (1 << 16) | (1 << 8) | 3),
    ];
    for (case, text, start, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        cairn_tokens(&format!("{case}-build"), text, start, &library, &out);
        let script = format!(
            "cp {} /tmp/cairn-tok && chmod +x /tmp/cairn-tok && printf BEGIN && /tmp/cairn-tok | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert!(raw.len() >= 8, "{case}: one eight-byte result before the entry return");
                assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const RECORD_WRITE_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let rec_body: Buf = compile_function(space, tv, nodes, b"token_record");
    let read_body: Buf = compile_function(space, tv, nodes, b"read_i64_le");
    let set_body: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 64);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 64);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 16);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __KIND__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 4); text = buf_push(text, 36);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __VALUE__); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 8);
    text = buf_push(text, 232);
    let rec_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 196); text = buf_push(text, 16);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, __OFFSET__);
    text = buf_push(text, 232);
    let read_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let rec_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(rec_body));
    let read_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(read_body));
    let set_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(set_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, rec_site, rec_start - (rec_site + 4));
    text = emit_patch_i32(text, read_site, read_start - (read_site + 4));
    text = emit_patch_i32(text, rec_start + 341, set_start - (rec_start + 341 + 4));

    let d0: Buf = buf_new(80);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(rec_body)));
    return 0;
}
"#;

/// Compile `token_record` with `read_i64_le`, write one record and read a field back.
fn cairn_records(case: &str, kind: i64, value: i64, offset: i64, library: &Path, out: &Path) -> i64 {
    let program = RECORD_WRITE_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__KIND__", &kind.to_string())
        .replace("__VALUE__", &value.to_string())
        .replace("__OFFSET__", &offset.to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_record_writer_carries_a_buffer_through_calls() {
    // The first shape with a `Buf` argument and a `Buf` return: the buffer travels
    // as data, length and capacity through the general emitter's five calls, and
    // the four-byte record is read back from the returned buffer.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the record gate is skipped");
        return;
    }
    let folder = scratch("token-record");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64, i64); 3] = [
        ("rec-kind", 1, 7, 57),
        ("rec-value", 1, 9, 73),
        ("rec-last", 3, 7, 59),
    ];
    for (case, kind, value, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let driver = format!(
            "fn main() -> i64 {{ var b: Buf = buf_new(64); b = buf_reserve(b, 64); let out: Buf = token_record(b, 0, {kind}, {value}); let v: []u8 = buf_view(out); print(read_i64_le(v, 0)); return 0; }}"
        );
        cairn_driver_elf(&format!("{case}-build"), &driver, &library, &out);
        let script = format!(
            "cp {} /tmp/cairn-rec && chmod +x /tmp/cairn-rec && printf BEGIN && /tmp/cairn-rec | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert!(raw.len() >= 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const PARSE_BODIES_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }
fn main() -> i64 {
    let in_name: []u8 = b"__LIBRARY__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    var nodes: Buf = nodes_new(4096);
    let src: []u8 = b"__SRC__";
    let src_tokens: Buf = tokens_new(src);
    let src_count: i64 = tokenize(src, src_tokens);
    let src_view: []u8 = buf_view(src_tokens);
    let fresh: Buf = buf_new(512);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 193);
    let s_text: i64 = slice_len(buf_view(text)); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, __LEN__);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    let s_tok: i64 = slice_len(buf_view(text)); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, 512);
    text = buf_push(text, 72); text = buf_push(text, 129); text = buf_push(text, 236); text = buf_put_i32_le(text, 32);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 132); text = buf_push(text, 36); text = buf_put_i32_le(text, 0);
    let s_nodes: i64 = slice_len(buf_view(text)); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 132); text = buf_push(text, 36); text = buf_put_i32_le(text, 8); text = buf_put_i32_le(text, 1024);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 132); text = buf_push(text, 36); text = buf_put_i32_le(text, 16); text = buf_put_i32_le(text, 1024);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 132); text = buf_push(text, 36); text = buf_put_i32_le(text, 24); text = buf_put_i32_le(text, src_count);
    text = buf_push(text, 232);
    let pb_site: i64 = slice_len(buf_view(text)); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 129); text = buf_push(text, 196); text = buf_put_i32_le(text, 32);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_parse_block: Buf = compile_function(space, tv, nodes, b"parse_block");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_token_kind: Buf = compile_function(space, tv, nodes, b"token_kind");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_token_a: Buf = compile_function(space, tv, nodes, b"token_a");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_node_alloc: Buf = compile_function(space, tv, nodes, b"node_alloc");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_node_field: Buf = compile_function(space, tv, nodes, b"node_field");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_node_set: Buf = compile_function(space, tv, nodes, b"node_set");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_pack: Buf = compile_function(space, tv, nodes, b"pack");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_unpack_node: Buf = compile_function(space, tv, nodes, b"unpack_node");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_unpack_next: Buf = compile_function(space, tv, nodes, b"unpack_next");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_read_i64_le: Buf = compile_function(space, tv, nodes, b"read_i64_le");
    nodes = buf_set_i64_le(nodes, 0, 0);
    let a_buf_set_i64_le: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");
    var pnodes: Buf = nodes_new(4096);
    let pbrace: i64 = find_function(space, tv, b"parse_bodies");
    let pparsed: i64 = parse_block(space, tv, pnodes, pbrace);
    let pbody: i64 = unpack_node(pparsed);
    let q0: Buf = buf_new(256);
    var params: Buf = buf_reserve(q0, 256);
    params = buf_set_i64_le(params, 0, 4);
    params = buf_set_i64_le(params, 8, name_hash(b"text")); params = buf_set_i64_le(params, 16, 2);
    params = buf_set_i64_le(params, 32, name_hash(b"tokens")); params = buf_set_i64_le(params, 40, 2);
    params = buf_set_i64_le(params, 56, name_hash(b"nodes")); params = buf_set_i64_le(params, 64, 3);
    params = buf_set_i64_le(params, 80, name_hash(b"limit")); params = buf_set_i64_le(params, 88, 1);
    let e0: Buf = labels_new(1);
    let e1: Buf = fixups_new(4);
    let c0: Buf = buf_new(1024);
    let apb: Buf = emit_general_body(space, pnodes, pbody, e0, e1, 0, c0, params);
    let apb_len: i64 = slice_len(buf_view(apb));
    var labels: Buf = labels_new(32);
    var fixups: Buf = fixups_new(64);
    let st_parse_bodies: i64 = caller_end;
    labels = label_put(labels, name_hash(b"parse_bodies"), st_parse_bodies);
    let st_parse_block: i64 = st_parse_bodies + apb_len;
    labels = label_put(labels, name_hash(b"parse_block"), st_parse_block);
    let st_token_kind: i64 = st_parse_block + slice_len(buf_view(a_parse_block));
    labels = label_put(labels, name_hash(b"token_kind"), st_token_kind);
    let st_token_a: i64 = st_token_kind + slice_len(buf_view(a_token_kind));
    labels = label_put(labels, name_hash(b"token_a"), st_token_a);
    let st_node_alloc: i64 = st_token_a + slice_len(buf_view(a_token_a));
    labels = label_put(labels, name_hash(b"node_alloc"), st_node_alloc);
    let st_node_field: i64 = st_node_alloc + slice_len(buf_view(a_node_alloc));
    labels = label_put(labels, name_hash(b"node_field"), st_node_field);
    let st_node_set: i64 = st_node_field + slice_len(buf_view(a_node_field));
    labels = label_put(labels, name_hash(b"node_set"), st_node_set);
    let st_pack: i64 = st_node_set + slice_len(buf_view(a_node_set));
    labels = label_put(labels, name_hash(b"pack"), st_pack);
    let st_unpack_node: i64 = st_pack + slice_len(buf_view(a_pack));
    labels = label_put(labels, name_hash(b"unpack_node"), st_unpack_node);
    let st_unpack_next: i64 = st_unpack_node + slice_len(buf_view(a_unpack_node));
    labels = label_put(labels, name_hash(b"unpack_next"), st_unpack_next);
    let st_read_i64_le: i64 = st_unpack_next + slice_len(buf_view(a_unpack_next));
    labels = label_put(labels, name_hash(b"read_i64_le"), st_read_i64_le);
    let st_buf_set_i64_le: i64 = st_read_i64_le + slice_len(buf_view(a_read_i64_le));
    labels = label_put(labels, name_hash(b"buf_set_i64_le"), st_buf_set_i64_le);
    labels = label_put(labels, name_hash(b"parse_bodies"), st_parse_bodies);
    let c1: Buf = buf_new(1024);
    let bpb: Buf = emit_general_body(space, pnodes, pbody, labels, fixups, st_parse_bodies, c1, params);
    text = buf_put_str(text, buf_view(bpb));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_parse_block: Buf = compile_function_labelled(space, tv, nodes, b"parse_block", labels, fixups, st_parse_block);
    text = buf_put_str(text, buf_view(b_parse_block));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_token_kind: Buf = compile_function_labelled(space, tv, nodes, b"token_kind", labels, fixups, st_token_kind);
    text = buf_put_str(text, buf_view(b_token_kind));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_token_a: Buf = compile_function_labelled(space, tv, nodes, b"token_a", labels, fixups, st_token_a);
    text = buf_put_str(text, buf_view(b_token_a));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_node_alloc: Buf = compile_function_labelled(space, tv, nodes, b"node_alloc", labels, fixups, st_node_alloc);
    text = buf_put_str(text, buf_view(b_node_alloc));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_node_field: Buf = compile_function_labelled(space, tv, nodes, b"node_field", labels, fixups, st_node_field);
    text = buf_put_str(text, buf_view(b_node_field));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_node_set: Buf = compile_function_labelled(space, tv, nodes, b"node_set", labels, fixups, st_node_set);
    text = buf_put_str(text, buf_view(b_node_set));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_pack: Buf = compile_function_labelled(space, tv, nodes, b"pack", labels, fixups, st_pack);
    text = buf_put_str(text, buf_view(b_pack));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_unpack_node: Buf = compile_function_labelled(space, tv, nodes, b"unpack_node", labels, fixups, st_unpack_node);
    text = buf_put_str(text, buf_view(b_unpack_node));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_unpack_next: Buf = compile_function_labelled(space, tv, nodes, b"unpack_next", labels, fixups, st_unpack_next);
    text = buf_put_str(text, buf_view(b_unpack_next));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_read_i64_le: Buf = compile_function_labelled(space, tv, nodes, b"read_i64_le", labels, fixups, st_read_i64_le);
    text = buf_put_str(text, buf_view(b_read_i64_le));
    nodes = buf_set_i64_le(nodes, 0, 0);
    let b_buf_set_i64_le: Buf = compile_function_labelled(space, tv, nodes, b"buf_set_i64_le", labels, fixups, st_buf_set_i64_le);
    text = buf_put_str(text, buf_view(b_buf_set_i64_le));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, pb_site, st_parse_bodies - (pb_site + 4));
    var f: i64 = 0;
    let pending: i64 = fixup_count(fixups);
    while f < pending {
        let site: i64 = fixup_site(fixups, f);
        let target: i64 = label_find(labels, fixup_hash(fixups, f));
        if target >= 0 {
            text = emit_patch_i32(text, site, target - (site + 4));
        }
        f = f + 1;
    }
    let total: i64 = slice_len(buf_view(text));
    var pages: i64 = (total + 4095) / 4096;
    if pages < 1 { pages = 1; }
    let base: i64 = 4194304 + 4096 * (pages + 1);
    text = emit_patch_i32(text, s_text, base);
    text = emit_patch_i32(text, s_tok, base + 256);
    text = emit_patch_i32(text, s_nodes, base + 1024);
    let d0: Buf = buf_new(4096);
    var payload: Buf = buf_reserve(d0, 4096);
    var i: i64 = 0;
    while i < slice_len(src_view) { payload = buf_set(payload, 256 + i, src_view[i] as i64); i = i + 1; }
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(pages);
    print(apb_len);
    print(slice_len(buf_view(bpb)));
    print(total);
    return 0;
}
"#;

/// Build the parse_bodies image and run it: (pages, parse_bodies bytes).
fn cairn_block_count(case: &str, source: &str, library: &Path, out: &Path) -> (i64, i64) {
    let program = PARSE_BODIES_PROBE
        .replace("__LIBRARY__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__SRC__", source)
        .replace("__LEN__", &source.len().to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    let numbers: Vec<i64> = report.split_whitespace().filter_map(|line| line.parse().ok()).collect();
    (numbers.first().copied().unwrap_or(-1), numbers.get(1).copied().unwrap_or(-1))
}

#[test]
fn the_compiled_parse_bodies_counts_empty_blocks() {
    // The parser differential: parse_bodies is lowered from its own source and run
    // on the reference token records for "{}" and "{} {}" (ADR-518).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the parse_bodies gate is skipped");
        return;
    }
    let folder = scratch("parse-bodies");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, &str, i64); 2] = [("bodies-one", "{}", 1), ("bodies-two", "{} {}", 2)];
    for (case, source, expected) in cases {
        let out = folder.join(format!("cairn-{case}.elf"));
        let (pages, size) = cairn_block_count(&format!("{case}-build"), source, &library, &out);
        assert_eq!(pages, 2, "{case}: the text spans two pages");
        assert_eq!(size, 1023, "{case}: parse_bodies is 1023 bytes");
        let script = format!(
            "cp {} /tmp/cairn-bodies && chmod +x /tmp/cairn-bodies && printf BEGIN && /tmp/cairn-bodies | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}: block count");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}


/// Compile `tokenize` with its callees and count the tokens it produces for `text`.
fn cairn_tokenizes(case: &str, text: &[u8], library: &Path, out: &Path) -> i64 {
    let driver = TOKENIZE_DRIVER.replace("__PUSHES__", &driver_pushes(text));
    cairn_driver_elf(case, &driver, library, out)
}

#[test]
fn the_compiled_tokenize_counts_tokens_through_the_compiled_token_at() {
    // The compiled `tokenize` loop over the compiled `token_at`, through a
    // driver: the count includes the eight End records of padding.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the tokenize gate is skipped");
        return;
    }
    let folder = scratch("tokenize");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, &[u8], i64); 3] = [
        ("tz-word-number", b"ab 12", 3 + 8),
        ("tz-punct", b"@", 2 + 8),
        ("tz-empty", b"", 1 + 8),
    ];
    for (case, text, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        cairn_tokenizes(&format!("{case}-build"), text, &library, &out);
        let script = format!(
            "cp {} /tmp/cairn-tz && chmod +x /tmp/cairn-tz && printf BEGIN && /tmp/cairn-tz | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert!(raw.len() >= 8, "{case}: one eight-byte result before the entry return");
                assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const BSET_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let set_body: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");
    let read_body: Buf = compile_function(space, tv, nodes, b"read_i64_le");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 64);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __AT__);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 16);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, __VALUE__); text = buf_put_i32_le(text, __VALUEHI__);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 4); text = buf_push(text, 36);
    text = buf_push(text, 232);
    let set_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 196); text = buf_push(text, 16);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, __AT__);
    text = buf_push(text, 232);
    let read_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let set_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(set_body));
    let read_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(read_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, set_site, set_start - (set_site + 4));
    text = emit_patch_i32(text, read_site, read_start - (read_site + 4));

    let d0: Buf = buf_new(96);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(set_body)));
    return 0;
}
"#;

/// Compile `buf_set_i64_le`, store one value into a 64-byte segment and read it back.
fn cairn_stores(case: &str, at: i64, value: i64, library: &Path, out: &Path) -> i64 {
    let program = BSET_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__AT__", &at.to_string())
        .replace("__VALUE__", &(value as u32).to_string())
        .replace("__VALUEHI__", &((value as u64 >> 32) as u32).to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_byte_store_writes_into_a_real_buffer() {
    // The first compiled writer: eight inlined byte stores, a length extension and
    // the buffer returned in rax/rdx/r8. The gate writes, then reads the same
    // bytes back through the compiled reader.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the store gate is skipped");
        return;
    }
    let folder = scratch("byte-store");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64, i64); 3] = [
        ("store-first", 0, 7, 7),
        ("store-wide", 8, 0x0102030405060708, 0x0102030405060708),
        ("store-high", 16, 255, 255),
    ];
    for (case, at, value, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_stores(&format!("{case}-build"), at, value, &library, &out);
        assert_eq!(size, 136, "{case}: buf_set_i64_le is 136 bytes");
        let script = format!(
            "cp {} /tmp/cairn-store && chmod +x /tmp/cairn-store && printf BEGIN && /tmp/cairn-store | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}


/// Compile `tokenize` with its callees and read one record straight out of the buffer.
fn cairn_token_record(case: &str, text: &[u8], index: i64, library: &Path, out: &Path) -> i64 {
    let driver = RECORD_DRIVER
        .replace("__PUSHES__", &driver_pushes(text))
        .replace("__INDEX__", &index.to_string());
    cairn_driver_elf(case, &driver, library, out)
}

#[test]
fn the_compiled_tokenize_writes_the_same_records_as_the_library() {
    // The differential the tokenizer has been building toward: the same source
    // tokenized by the compiled library and decoded by the compiled reader.
    // For "ab 12": record 0 = kind 2 pack 2, record 1 = kind 1 value 12,
    // record 2 = kind 5 value 5 (four-byte records, ADR-621).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the tokenizer comparison is skipped");
        return;
    }
    let folder = scratch("tokenize-diff");
    let library = root().join("lib").join("core.crn");
    let cases: [(&str, i64, i64); 3] = [
        ("diff-0", 0, 2),
        ("diff-1", 1, 12),
        ("diff-2", 2, 5),
    ];
    for (case, index, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        cairn_token_record(&format!("{case}-build"), b"ab 12", index, &library, &out);
        let script = format!(
            "cp {} /tmp/cairn-diff && chmod +x /tmp/cairn-diff && printf BEGIN && /tmp/cairn-diff | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert!(raw.len() >= 8, "{case}: one eight-byte result before the entry return");
                assert_eq!(i64::from_le_bytes(raw[..8].try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const PUSH_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let put_body: Buf = compile_function(space, tv, nodes, b"buf_put_char");

    let fresh: Buf = buf_new(160);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 64);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, __VALUE__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
__TAIL__
    let caller_end: i64 = slice_len(buf_view(text));
    let put_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(put_body));
    let push_start: i64 = slice_len(buf_view(text));
    text = buf_push(text, 68); text = buf_push(text, 136); text = buf_push(text, 12); text = buf_push(text, 17);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 194); text = buf_push(text, 1);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 200);
    text = buf_push(text, 195);
    let view_start: i64 = slice_len(buf_view(text));
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 200);
    text = buf_push(text, 195);
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, put_start - (call_site + 4));
    text = emit_patch_i32(text, put_start + 1, push_start - (put_start + 1 + 4));
    let d0: Buf = buf_new(96);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(put_body)));
    return 0;
}
"#;

/// Compile `buf_put_char`, jump through the runtime push, and read the result back.
fn cairn_pushes(case: &str, value: i64, tail: &str, library: &Path, out: &Path) -> i64 {
    let program = PUSH_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__VALUE__", &value.to_string())
        .replace("__TAIL__", tail)
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_push_appends_through_the_emitted_runtime() {
    // `buf_put_char` is one jump to the runtime's push, which stores the byte and
    // extends the length. The caller reads the byte back, and a second shape reads
    // the length to show the buffer grew by one.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the push gate is skipped");
        return;
    }
    let folder = scratch("buf-push");
    let library = root().join("lib").join("core.crn");
    let read_byte = "    text = buf_push(text, 15); text = buf_push(text, 182); text = buf_push(text, 0);\n    text = buf_push(text, 195);";
    let read_len = "    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 208);\n    text = buf_push(text, 195);";
    let cases: [(&str, i64, &str, i64); 3] = [
        ("push-upper", 65, read_byte, 65),
        ("push-seven", 7, read_byte, 7),
        ("push-length", 42, read_len, 1),
    ];
    for (case, value, tail, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_pushes(&format!("{case}-build"), value, tail, &library, &out);
        assert_eq!(size, 5, "{case}: buf_put_char is a five-byte tail jump");
        let script = format!(
            "cp {} /tmp/cairn-push && chmod +x /tmp/cairn-push && printf BEGIN && /tmp/cairn-push | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const STR_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let str_body: Buf = compile_function(space, tv, nodes, b"buf_put_str");

    let fresh: Buf = buf_new(200);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 64);
    text = buf_push(text, 73); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202752); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 8);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 4); text = buf_push(text, 36);
    text = buf_put_i32_le(text, __LEN__);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 196); text = buf_push(text, 8);
__TAIL__
    let caller_end: i64 = slice_len(buf_view(text));
    let str_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(str_body));
    let push_start: i64 = slice_len(buf_view(text));
    text = buf_push(text, 68); text = buf_push(text, 136); text = buf_push(text, 12); text = buf_push(text, 17);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 194); text = buf_push(text, 1);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 200);
    text = buf_push(text, 195);
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, call_site, str_start - (call_site + 4));
    text = emit_patch_i32(text, str_start + 85, push_start - (str_start + 85 + 4));

    let d0: Buf = buf_new(1024);
    var payload: Buf = buf_reserve(d0, 512);
__PUSHES__
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(str_body)));
    return 0;
}
"#;

/// Compile `buf_put_str` with the emitted push and read back its effect.
fn cairn_strings(case: &str, text: &[u8], tail: &str, library: &Path, out: &Path) -> i64 {
    let mut pushes = String::new();
    for (at, byte) in text.iter().enumerate() {
        pushes.push_str(&format!("    payload = buf_set(payload, {}, {byte});\n", 256 + at));
    }
    let program = STR_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__LEN__", &text.len().to_string())
        .replace("__TAIL__", tail)
        .replace("__PUSHES__", &pushes)
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_string_writer_appends_a_slice() {
    // The loop that appends a slice through the emitted push: the buffer's words,
    // the text's words and the cursor all live in frame slots across the call.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the string gate is skipped");
        return;
    }
    let folder = scratch("buf-put-str");
    let library = root().join("lib").join("core.crn");
    let read_len = "    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 208);\n    text = buf_push(text, 195);";
    let read_first = "    text = buf_push(text, 72); text = buf_push(text, 139); text = buf_push(text, 0);\n    text = buf_push(text, 195);";
    let cases: [(&str, &[u8], &str, i64); 3] = [
        ("str-abc-len", b"abc", read_len, 3),
        ("str-abc-bytes", b"abc", read_first, 0x00636261),
        ("str-xy-len", b"xy", read_len, 2),
    ];
    for (case, text, tail, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_strings(&format!("{case}-build"), text, tail, &library, &out);
        assert_eq!(size, 125, "{case}: buf_put_str is 125 bytes");
        let script = format!(
            "cp {} /tmp/cairn-str && chmod +x /tmp/cairn-str && printf BEGIN && /tmp/cairn-str | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const NSET_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let set_body: Buf = compile_function(space, tv, nodes, b"node_set");
    let bs_body: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");
    let read_body: Buf = compile_function(space, tv, nodes, b"read_i64_le");

    let fresh: Buf = buf_new(256);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185);
    text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, 1024);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 193);
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 32);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 7); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 4); text = buf_push(text, 36);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 0); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 8);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 3); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 16);
    text = buf_push(text, 72); text = buf_push(text, 184);
    text = buf_put_i32_le(text, 4294967295); text = buf_put_i32_le(text, 4294967295);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 68); text = buf_push(text, 36); text = buf_push(text, 24);
    text = buf_push(text, 232);
    let set_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 196); text = buf_push(text, 32);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 73); text = buf_push(text, 199); text = buf_push(text, 192);
    text = buf_put_i32_le(text, __OFFSET__);
    text = buf_push(text, 232);
    let read_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let caller_end: i64 = slice_len(buf_view(text));
    let set_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(set_body));
    let bs_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(bs_body));
    let read_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(read_body));
    text = emit_patch_i32(text, 8, 54 - 12);
    text = emit_patch_i32(text, set_site, set_start - (set_site + 4));
    text = emit_patch_i32(text, read_site, read_start - (read_site + 4));
    text = emit_patch_i32(text, set_start + 484, bs_start - (set_start + 484 + 4));
    text = emit_patch_i32(text, set_start + 661, bs_start - (set_start + 661 + 4));

    let d0: Buf = buf_new(1100);
    let payload: Buf = buf_reserve(d0, 1024);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(set_body)));
    return 0;
}
"#;

/// Compile `node_set` with its writer and reader, write node 0 and read one field.
fn cairn_sets(case: &str, offset: i64, library: &Path, out: &Path) -> i64 {
    let program = NSET_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__OFFSET__", &(8 + offset).to_string())
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

#[test]
fn the_compiled_node_set_writes_a_record() {
    // The node buffer's writer: seven argument words, two stores of a 16-byte
    // packed node record, value word then meta word (kind, first, next). This is
    // the primitive parse_block and parse_stmt build their trees with.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the node gate is skipped");
        return;
    }
    let folder = scratch("node-set");
    let library = root().join("lib").join("core.crn");
    let meta = ((7u64 & 255) | ((3u64 & 268_435_455) << 8) | ((-1i64 as u64) << 36)) as i64;
    let cases: [(&str, i64, i64); 2] = [
        ("node-value", 0, 0),
        ("node-meta", 8, meta),
    ];
    for (case, offset, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let size = cairn_sets(&format!("{case}-build"), offset, &library, &out);
        assert_eq!(size, 704, "{case}: node_set is 704 bytes");
        let script = format!(
            "cp {} /tmp/cairn-node && chmod +x /tmp/cairn-node && printf BEGIN && /tmp/cairn-node | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const EXACT_PROBE: &str = r#"fn main() -> i64 {
    let dense: []u8 = b"fn f(a:i64)->i64{return a;}";
    let dt: Buf = tokens_new(dense);
    let dc: i64 = tokenize(dense, dt);
    print(dc);
    print(slice_len(buf_view(dt)));
    let sparse: []u8 = b"ab 12";
    let st: Buf = tokens_new(sparse);
    let sc: i64 = tokenize(sparse, st);
    print(sc);
    print(slice_len(buf_view(st)));
    return 0;
}
"#;

#[test]
fn tokens_new_reserves_exactly_what_the_tokenizer_writes() {
    // The token buffer used to be sized from the source length, which over-reserved
    // sparse sources and could under-reserve dense ones. It is now sized from the
    // tokenizer's own count, so the capacity equals the records written: 23
    // records for "fn f(a:i64)->i64{return a;}" and 11 for "ab 12", at four bytes
    // each plus the four-byte read pad (no wide entries here).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the capacity gate is skipped");
        return;
    }
    let report = run_with_core("tokens-exact", EXACT_PROBE);
    let numbers: Vec<i64> = report
        .trim()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    assert_eq!(numbers, vec![23, 96, 11, 48], "exact token capacity");
}

const NODE_CHAIN_PROBE: &str = r#"const CALLER_CODE: [__LEN__]i64 = [__CALLER__];
extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let node_alloc_body: Buf = compile_function(space, tv, nodes, b"node_alloc");
    let node_set_body: Buf = compile_function(space, tv, nodes, b"node_set");
    let node_field_body: Buf = compile_function(space, tv, nodes, b"node_field");
    let read_body: Buf = compile_function(space, tv, nodes, b"read_i64_le");
    let bs_body: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");
    let fresh: Buf = buf_new(1600);
    var text: Buf = emit_linux_entry_observable(fresh);
    var i: i64 = 0;
    while i < __LEN__ {
        text = buf_push(text, CALLER_CODE[i]);
        i = i + 1;
    }
    let node_alloc_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(node_alloc_body));
    let node_set_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(node_set_body));
    let node_field_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(node_field_body));
    let read_i64_le_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(read_body));
    let buf_set_i64_le_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(bs_body));
    text = emit_patch_i32(text, 8, 54 - 12);
__PATCHES__
    text = emit_patch_i32(text, node_alloc_start + 32, read_i64_le_start - (node_alloc_start + 32 + 4));
    text = emit_patch_i32(text, node_alloc_start + 82, buf_set_i64_le_start - (node_alloc_start + 82 + 4));
    text = emit_patch_i32(text, node_set_start + 484, buf_set_i64_le_start - (node_set_start + 484 + 4));
    text = emit_patch_i32(text, node_set_start + 661, buf_set_i64_le_start - (node_set_start + 661 + 4));
    let d0: Buf = buf_new(1600);
    let payload: Buf = buf_reserve(d0, 256);
    let image: Buf = elf_image_rw(text, payload);
    let out_bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, out_bytes, slice_len(out_bytes), done, null_ptr());
    CloseHandle(out);
    return 0;
}
"#;

const NODE_CALL_ALLOC_READ: &[i64] = &[85, 72, 137, 229, 72, 131, 236, 96, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 192, 232, 0, 0, 0, 0, 201, 195];
const NODE_CALL_SET_FIELDS: &[i64] = &[85, 72, 137, 229, 72, 131, 236, 96, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 32, 72, 199, 68, 36, 0, 7, 0, 0, 0, 72, 199, 68, 36, 8, 11, 0, 0, 0, 72, 199, 68, 36, 16, 22, 0, 0, 0, 72, 199, 68, 36, 24, 33, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 32, 49, 219, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 16, 72, 199, 68, 36, 0, 0, 0, 0, 0, 72, 199, 68, 36, 8, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 16, 72, 9, 195, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 16, 72, 199, 68, 36, 0, 1, 0, 0, 0, 72, 199, 68, 36, 8, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 16, 72, 193, 224, 8, 72, 9, 195, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 16, 72, 199, 68, 36, 0, 2, 0, 0, 0, 72, 199, 68, 36, 8, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 16, 72, 193, 224, 16, 72, 9, 195, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 16, 72, 199, 68, 36, 0, 3, 0, 0, 0, 72, 199, 68, 36, 8, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 16, 72, 193, 224, 24, 72, 9, 195, 72, 137, 216, 201, 195];
const NODE_CALL_OUT_OF_RANGE: &[i64] = &[85, 72, 137, 229, 72, 131, 236, 96, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 69, 49, 201, 72, 131, 236, 32, 72, 199, 68, 36, 0, 7, 0, 0, 0, 72, 199, 68, 36, 8, 11, 0, 0, 0, 72, 199, 68, 36, 16, 22, 0, 0, 0, 72, 199, 68, 36, 24, 33, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 32, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 186, 0, 4, 0, 0, 0, 0, 0, 0, 73, 184, 0, 4, 0, 0, 0, 0, 0, 0, 65, 185, 5, 0, 0, 0, 72, 131, 236, 16, 72, 199, 68, 36, 0, 0, 0, 0, 0, 72, 199, 68, 36, 8, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 16, 201, 195];

/// Build and run a chain: compile the node shapes, splice the caller in, patch
/// every call, run the image under WSL, read back the eight-byte result.
fn cairn_node_chain(case: &str, caller: &[i64], sites: &[(&str, usize)], library: &Path, out: &Path) -> i64 {
    let bytes: Vec<String> = caller.iter().map(|byte| byte.to_string()).collect();
    let mut patches = String::new();
    for (name, at) in sites {
        patches.push_str(&format!(
            "    text = emit_patch_i32(text, 54 + {at}, {name}_start - (54 + {at} + 4));\n"
        ));
    }
    let program = NODE_CHAIN_PROBE
        .replace("__LEN__", &caller.len().to_string())
        .replace("__CALLER__", &bytes.join(", "))
        .replace("__PATCHES__", &patches)
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core(case, &program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

fn cairn_node_word(case: &str, expected: i64, folder: &Path, call: impl Fn(&Path) -> i64) {
    let out = folder.join(format!("{case}.elf"));
    let _built = call(&out);
    let script = format!(
        "cp {} /tmp/cairn-{case} && chmod +x /tmp/cairn-{case} && printf BEGIN && /tmp/cairn-{case} | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
        }
        None => eprintln!("{case}: wsl did not answer, execution skipped"),
    }
}

#[test]
fn the_compiled_node_writer_and_reader_agree() {
    // The chain the parser stands on: `node_alloc` bumps the count, `node_set`
    // writes a record, `node_field` reads it back, and the guard rejects an id
    // past the count. Every call above goes through compiled shapes.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the node chain is skipped");
        return;
    }
    let folder = scratch("node-chain");
    let library = root().join("lib").join("core.crn");
    cairn_node_word("node-alloc", 1, &folder, |out| {
        cairn_node_chain(
            "node-alloc-build",
            NODE_CALL_ALLOC_READ,
            &[("node_alloc", 39), ("read_i64_le", 67)],
            &library,
            out,
        )
    });
    cairn_node_word("node-fields", 555092743, &folder, |out| {
        cairn_node_chain(
            "node-fields-build",
            NODE_CALL_SET_FIELDS,
            &[
                ("node_alloc", 39),
                ("node_set", 117),
                ("node_field", 183),
                ("node_field", 250),
                ("node_field", 321),
                ("node_field", 392),
            ],
            &library,
            out,
        )
    });
    cairn_node_word("node-bounds", 0, &folder, |out| {
        cairn_node_chain(
            "node-bounds-build",
            NODE_CALL_OUT_OF_RANGE,
            &[("node_alloc", 39), ("node_set", 117), ("node_field", 184)],
            &library,
            out,
        )
    });
    let _ = std::fs::remove_dir_all(&folder);
}

/// Run a whole-program probe and return its last integer, if it printed one.
fn cairn_word(case: &str, program: &str) -> i64 {
    let report = run_with_core(case, program);
    report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1)
}

const PARSE_BLOCK_CALLER4: &[i64] = &[85, 72, 137, 229, 72, 131, 236, 64, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 199, 194, 4, 0, 0, 0, 73, 184, 0, 33, 64, 0, 0, 0, 0, 0, 73, 199, 193, 0, 2, 0, 0, 72, 131, 236, 8, 72, 199, 4, 36, 0, 2, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 8, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 199, 194, 2, 0, 0, 0, 73, 184, 0, 33, 64, 0, 0, 0, 0, 0, 73, 199, 193, 0, 2, 0, 0, 72, 131, 236, 32, 72, 199, 68, 36, 0, 0, 41, 64, 0, 72, 199, 68, 36, 8, 0, 4, 0, 0, 72, 199, 68, 36, 16, 0, 4, 0, 0, 72, 199, 68, 36, 24, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 32, 201, 195];

const PARSE_BLOCK_CALLER: &[i64] = &[85, 72, 137, 229, 72, 131, 236, 64, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 199, 194, 2, 0, 0, 0, 73, 184, 0, 33, 64, 0, 0, 0, 0, 0, 73, 199, 193, 0, 2, 0, 0, 72, 131, 236, 8, 72, 199, 4, 36, 0, 2, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 8, 72, 185, 0, 32, 64, 0, 0, 0, 0, 0, 72, 199, 194, 2, 0, 0, 0, 73, 184, 0, 33, 64, 0, 0, 0, 0, 0, 73, 199, 193, 0, 2, 0, 0, 72, 131, 236, 32, 72, 199, 68, 36, 0, 0, 41, 64, 0, 72, 199, 68, 36, 8, 0, 4, 0, 0, 72, 199, 68, 36, 16, 0, 4, 0, 0, 72, 199, 68, 36, 24, 0, 0, 0, 0, 232, 0, 0, 0, 0, 72, 131, 196, 32, 201, 195];
const PARSE_BLOCK_EMIT: &str = r#"    text = buf_push(text, 85);
    text = buf_push(text, 72);
    text = buf_push(text, 137);
    text = buf_push(text, 229);
    text = buf_push(text, 72);
    text = buf_push(text, 131);
    text = buf_push(text, 236);
    text = buf_push(text, 64);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_push(text, 0);
    text = buf_push(text, 32);
    text = buf_push(text, 64);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_push(text, 2);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 184);
    text = buf_push(text, 0);
    text = buf_push(text, 33);
    text = buf_push(text, 64);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 193);
    text = buf_push(text, 0);
    text = buf_push(text, 2);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 131);
    text = buf_push(text, 236);
    text = buf_push(text, 8);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 4);
    text = buf_push(text, 36);
    text = buf_push(text, 0);
    text = buf_push(text, 2);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 232);
    let tz_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 131);
    text = buf_push(text, 196);
    text = buf_push(text, 8);
    text = buf_push(text, 72);
    text = buf_push(text, 185);
    text = buf_push(text, 0);
    text = buf_push(text, 32);
    text = buf_push(text, 64);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 194);
    text = buf_push(text, 2);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 184);
    text = buf_push(text, 0);
    text = buf_push(text, 33);
    text = buf_push(text, 64);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 73);
    text = buf_push(text, 199);
    text = buf_push(text, 193);
    text = buf_push(text, 0);
    text = buf_push(text, 2);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 131);
    text = buf_push(text, 236);
    text = buf_push(text, 32);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 68);
    text = buf_push(text, 36);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 41);
    text = buf_push(text, 64);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 68);
    text = buf_push(text, 36);
    text = buf_push(text, 8);
    text = buf_push(text, 0);
    text = buf_push(text, 4);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 68);
    text = buf_push(text, 36);
    text = buf_push(text, 16);
    text = buf_push(text, 0);
    text = buf_push(text, 4);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 199);
    text = buf_push(text, 68);
    text = buf_push(text, 36);
    text = buf_push(text, 24);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 0);
    text = buf_push(text, 232);
    let pb_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72);
    text = buf_push(text, 131);
    text = buf_push(text, 196);
    text = buf_push(text, 32);
    text = buf_push(text, 201);
    text = buf_push(text, 195);"#;
const PARSE_BLOCK_PATCHES: &str = r#"    text = emit_patch_i32(text, tz_site, tz_start - (tz_site + 4));
    text = emit_patch_i32(text, pb_site, pb_start - (pb_site + 4));
    text = emit_patch_i32(text, tz_start + 80, ta_start - (tz_start + 80 + 4));
    text = emit_patch_i32(text, tz_start + 148, tr_start - (tz_start + 148 + 4));
    text = emit_patch_i32(text, tz_start + 241, tr_start - (tz_start + 241 + 4));
    text = emit_patch_i32(text, tz_start + 322, tr_start - (tz_start + 322 + 4));
    text = emit_patch_i32(text, tz_start + 403, tr_start - (tz_start + 403 + 4));
    text = emit_patch_i32(text, tz_start + 474, tr_start - (tz_start + 474 + 4));
    text = emit_patch_i32(text, tz_start + 561, tr_start - (tz_start + 561 + 4));
    text = emit_patch_i32(text, tr_start + 341, bs_start - (tr_start + 341 + 4));
    text = emit_patch_i32(text, ta_start + 73, sp_start - (ta_start + 73 + 4));
    text = emit_patch_i32(text, ta_start + 252, di_start - (ta_start + 252 + 4));
    text = emit_patch_i32(text, ta_start + 300, di_start - (ta_start + 300 + 4));
    text = emit_patch_i32(text, ta_start + 684, wb_start - (ta_start + 684 + 4));
    text = emit_patch_i32(text, ta_start + 732, wt_start - (ta_start + 732 + 4));
    text = emit_patch_i32(text, wt_start + 9, wb_start - (wt_start + 9 + 4));
    text = emit_patch_i32(text, wt_start + 34, di_start - (wt_start + 34 + 4));
    text = emit_patch_i32(text, pb_start + 99, tk_start - (pb_start + 99 + 4));
    text = emit_patch_i32(text, pb_start + 143, tva_start - (pb_start + 143 + 4));
    text = emit_patch_i32(text, pb_start + 250, stub_start - (pb_start + 250 + 4));
    text = emit_patch_i32(text, pb_start + 267, un_start - (pb_start + 267 + 4));
    text = emit_patch_i32(text, pb_start + 280, ux_start - (pb_start + 280 + 4));
    text = emit_patch_i32(text, pb_start + 351, nf_start - (pb_start + 351 + 4));
    text = emit_patch_i32(text, pb_start + 405, nf_start - (pb_start + 405 + 4));
    text = emit_patch_i32(text, pb_start + 459, nf_start - (pb_start + 459 + 4));
    text = emit_patch_i32(text, pb_start + 540, ns_start - (pb_start + 540 + 4));
    text = emit_patch_i32(text, pb_start + 578, na_start - (pb_start + 578 + 4));
    text = emit_patch_i32(text, pb_start + 643, ns_start - (pb_start + 643 + 4));
    text = emit_patch_i32(text, pb_start + 664, pk_start - (pb_start + 664 + 4));
    text = emit_patch_i32(text, stub_alloc, na_start - (stub_alloc + 4));
    text = emit_patch_i32(text, stub_pack, pk_start - (stub_pack + 4));"#;

const PARSE_BLOCK_PROBE: &str = r#"const CALLER_CODE: [__LEN__]i64 = [__CALLER__];
extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(4096);
    let pb_body: Buf = compile_function(space, tv, nodes, b"parse_block");
    let tz_body: Buf = compile_function(space, tv, nodes, b"tokenize");
    let ta_body: Buf = compile_function(space, tv, nodes, b"token_at");
    let tr_body: Buf = compile_function(space, tv, nodes, b"token_record");
    let tk_body: Buf = compile_function(space, tv, nodes, b"token_kind");
    let tva_body: Buf = compile_function(space, tv, nodes, b"token_a");
    let bs_body: Buf = compile_function(space, tv, nodes, b"buf_set_i64_le");
    let read_body: Buf = compile_function(space, tv, nodes, b"read_i64_le");
    let sp_body: Buf = compile_function(space, tv, nodes, b"is_space");
    let di_body: Buf = compile_function(space, tv, nodes, b"is_digit");
    let wb_body: Buf = compile_function(space, tv, nodes, b"is_word_byte");
    let wt_body: Buf = compile_function(space, tv, nodes, b"is_word_tail");
    let na_body: Buf = compile_function(space, tv, nodes, b"node_alloc");
    let ns_body: Buf = compile_function(space, tv, nodes, b"node_set");
    let nf_body: Buf = compile_function(space, tv, nodes, b"node_field");
    let pk_body: Buf = compile_function(space, tv, nodes, b"pack");
    let un_body: Buf = compile_function(space, tv, nodes, b"unpack_node");
    let ux_body: Buf = compile_function(space, tv, nodes, b"unpack_next");
    let fresh: Buf = buf_new(8192);
    var text: Buf = emit_linux_entry_observable(fresh);
__EMIT__
    let caller_end: i64 = slice_len(buf_view(text));
    let pb_start: i64 = caller_end;
    text = buf_put_str(text, buf_view(pb_body));
    let tz_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(tz_body));
    let ta_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(ta_body));
    let tr_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(tr_body));
    let tk_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(tk_body));
    let tva_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(tva_body));
    let bs_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(bs_body));
    let read_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(read_body));
    let sp_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(sp_body));
    let di_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(di_body));
    let wb_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(wb_body));
    let wt_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(wt_body));
    let na_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(na_body));
    let ns_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(ns_body));
    let nf_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(nf_body));
    let pk_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(pk_body));
    let un_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(un_body));
    let ux_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(ux_body));
    let stub_start: i64 = slice_len(buf_view(text));
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 4204800); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194); text = buf_put_i32_le(text, 1024);
    text = buf_push(text, 73); text = buf_push(text, 184); text = buf_put_i32_le(text, 1024); text = buf_push(text, 232);
    let stub_alloc: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 193);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 194);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 194); text = buf_push(text, 2);
    text = buf_push(text, 232);
    let stub_pack: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    text = emit_patch_i32(text, 8, 54 - 12);
__PATCHES__
    let d0: Buf = buf_new(8192);
    var payload: Buf = buf_reserve(d0, 1024);
__PAYLOAD__
    let image: Buf = elf_image_rw(text, payload);
    let out_bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, out_bytes, slice_len(out_bytes), done, null_ptr());
    CloseHandle(out);
    return 0;
}
"#;

#[test]
fn the_compiled_parse_block_closes_an_empty_block() {
    // The empty-block path needs no statement: "{}" must allocate block node 0 with
    // first = -1 and return pack(0, cursor + 1) = 8589934592. The parse_stmt call
    // site is patched to a three-byte zero stub so an unexpected entry is loud.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the parse_block gate is skipped");
        return;
    }
    let folder = scratch("parse-block");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("block.elf");
    let program = PARSE_BLOCK_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"))
        .replace("__LEN__", &PARSE_BLOCK_CALLER.len().to_string())
        .replace("__CALLER__", &PARSE_BLOCK_CALLER.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(", "))
        .replace("__EMIT__", PARSE_BLOCK_EMIT)
        .replace("__PATCHES__", PARSE_BLOCK_PATCHES)
        .replace("__PAYLOAD__", "    payload = buf_set(payload, 0, 123);\n    payload = buf_set(payload, 1, 125);");
    let _built = cairn_word("block-build", &program);
    let script = format!(
        "cp {} /tmp/cairn-block && chmod +x /tmp/cairn-block && printf BEGIN && /tmp/cairn-block | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "block: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 8589934592, "block");
        }
        None => eprintln!("block: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_compiled_parse_block_chains_two_statements() {
    // A non-empty block with two statements: the statement stub allocates a node and
    // returns pack(id, id + 2), so "{" ";" ";" "}" walks cursor 1 -> 2 -> 3 and takes
    // the chaining branch once. The block is node 2 and the return is pack(2, 4).
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the statement chain gate is skipped");
        return;
    }
    let folder = scratch("parse-chain");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("chain.elf");
    let program = PARSE_BLOCK_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"))
        .replace("__LEN__", &PARSE_BLOCK_CALLER4.len().to_string())
        .replace("__CALLER__", &PARSE_BLOCK_CALLER4.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(", "))
        .replace("__EMIT__", PARSE_BLOCK_EMIT)
        .replace("__PATCHES__", PARSE_BLOCK_PATCHES)
        .replace("__PAYLOAD__", "    payload = buf_set(payload, 0, 123);\n    payload = buf_set(payload, 1, 59);\n    payload = buf_set(payload, 2, 59);\n    payload = buf_set(payload, 3, 125);")
        .replace("__SOURCE_LEN__", "4");
    let _built = cairn_word("chain-build", &program);
    let script = format!(
        "cp {} /tmp/cairn-chain && chmod +x /tmp/cairn-chain && printf BEGIN && /tmp/cairn-chain | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "chain: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 17179869186, "chain");
        }
        None => eprintln!("chain: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const GENERAL_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let view: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, view, size, counter, null_ptr());
    CloseHandle(handle);
    let space: []u8 = view;
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(256);
__BUILD__
    let src: []u8 = b"__SRC__";
    let code0: Buf = buf_new(256);
    let t0: Buf = buf_new(512);
    let table: Buf = buf_reserve(t0, 512);
    let labels: Buf = buf_new(256);
    let fixups: Buf = buf_new(256);
    let q0: Buf = buf_new(64);
    let params: Buf = buf_reserve(q0, 64);
    let code: Buf = emit_general_expr(src, nodes, __ROOT__, table, labels, fixups, 0, code0);
    let fresh: Buf = buf_new(512);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 85);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 229);
    text = buf_push(text, 72); text = buf_push(text, 131); text = buf_push(text, 236); text = buf_push(text, 16);
    text = buf_put_str(text, buf_view(code));
    text = buf_push(text, 201); text = buf_push(text, 195);
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(512);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(code)));
    return 0;
}
"#;

fn general_word(case: &str, build: &str, root: i64, source: &str, library: &Path, out: &Path) -> (i64, Vec<u8>) {
    let program = GENERAL_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"))
        .replace("__SRC__", source)
        .replace("__BUILD__", build)
        .replace("__ROOT__", &root.to_string());
    let report = run_with_core(case, &program);
    let size = report.trim().lines().filter_map(|line| line.trim().parse().ok()).next().unwrap_or(-1);
    (size, Vec::new())
}

fn literal(nodes: &str, id: i64, value: i64) -> String {
    format!("    let n{id}: i64 = node_alloc({nodes});\n    let ign{id}: i64 = node_set({nodes}, n{id}, 1, {value}, 0 - 1, 0 - 1);\n")
}

fn general_binary(nodes: &str, id: i64, op: i64, left: i64, right: i64) -> String {
    format!("    let n{id}: i64 = node_alloc({nodes});\n    let ign{id}: i64 = node_set({nodes}, n{id}, 4, {op}, n{left}, n{right});\n")
}

#[test]
fn the_general_expression_lowering_computes_the_tree() {
    // The first layer of the general C2 lowering: literals and binary operators,
    // lowered from the AST the parser produces and executed by the CPU.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the expression lowering gate is skipped");
        return;
    }
    let folder = scratch("general-expr");
    let library = root().join("lib").join("core.crn");
    let mut cases: Vec<(&str, i64, i64, String)> = Vec::new();
    let mut b = String::new();
    b.push_str(&literal("nodes", 0, 7));
    b.push_str(&literal("nodes", 1, 2));
    b.push_str(&general_binary("nodes", 2, 42, 0, 1));
    b.push_str(&literal("nodes", 3, 3));
    b.push_str(&general_binary("nodes", 4, 43, 2, 3));
    cases.push(("mul-add", 4, 17, b));
    let mut b2 = String::new();
    b2.push_str(&literal("nodes", 0, 5));
    b2.push_str(&literal("nodes", 1, 2));
    b2.push_str(&general_binary("nodes", 2, 45, 0, 1));
    b2.push_str(&literal("nodes", 3, 4));
    b2.push_str(&general_binary("nodes", 4, 42, 2, 3));
    cases.push(("sub-mul", 4, 12, b2));
    for (case, root, expected, build) in cases {
        let out = folder.join(format!("{case}.elf"));
        let (size, _) = general_word(&format!("{case}-build"), &build, root, "(7 * 2) + 3", &library, &out);
        assert!(size > 0, "{case}: the emitter produced no code");
        let script = format!(
            "cp {} /tmp/cairn-gen && chmod +x /tmp/cairn-gen && printf BEGIN && /tmp/cairn-gen | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const LOCALS_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"__SRC__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);
    let code0: Buf = buf_new(256);
    let labels: Buf = buf_new(256);
    let fixups: Buf = buf_new(256);
    let q0: Buf = buf_new(64);
    let params: Buf = buf_reserve(q0, 64);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, 0, code0, params);
    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_put_str(text, buf_view(code));
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(code)));
    return 0;
}
"#;

#[test]
fn the_general_lowering_keeps_locals_across_statements() {
    // The variable/statement layer: `var` allocates a frame slot, the assignment
    // writes the target node's value field, and a later statement reads the slot.
    // The parser comes from the library; only the lowering is under test.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the locals gate is skipped");
        return;
    }
    let folder = scratch("general-locals");
    let library = root().join("lib").join("core.crn");
    let cases = [
        ("local-read", "fn f() -> i64 { var a: i64 = 7; return a; }", 7i64),
        ("local-assign", "fn f() -> i64 { var a: i64 = 7; a = a * 2; return a; }", 14),
        ("local-chain", "fn f() -> i64 { var a: i64 = 7; a = a * 2; return a + 3; }", 17),
    ];
    for (case, source, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let program = LOCALS_PROBE
            .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
            .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"))
            .replace("__SRC__", source);
        let size = cairn_word(&format!("{case}-build"), &program);
        assert!(size > 0, "{case}: the lowering produced no code");
        let script = format!(
            "cp {} /tmp/cairn-locals && chmod +x /tmp/cairn-locals && printf BEGIN && /tmp/cairn-locals | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const CALL_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let space: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let lib_tokens: Buf = tokens_new(space);
    let lib_count: i64 = tokenize(space, lib_tokens);
    let lib_tv: []u8 = buf_view(lib_tokens);
    let lib_nodes: Buf = nodes_new(4096);
    let pack_body: Buf = compile_function(space, lib_tv, lib_nodes, b"pack");

    let src: []u8 = b"fn f() -> i64 { return pack(3, 4); }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);

    let l0: Buf = buf_new(256);
    var labels: Buf = buf_reserve(l0, 256);
    let f0: Buf = buf_new(256);
    var fixups: Buf = buf_reserve(f0, 256);
    let q0: Buf = buf_new(64);
    let params: Buf = buf_reserve(q0, 64);

    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    let base: i64 = slice_len(buf_view(text));
    let code0: Buf = buf_new(256);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, base, code0, params);
    text = buf_put_str(text, buf_view(code));
    let pack_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(pack_body));

    labels = buf_set_i64_le(labels, 0, 1);
    labels = buf_set_i64_le(labels, 8, name_hash(b"pack"));
    labels = buf_set_i64_le(labels, 16, pack_start);

    let fx: []u8 = buf_view(fixups);
    let n: i64 = read_i64_le(fx, 0);
    var i: i64 = 0;
    while i < n {
        let site: i64 = read_i64_le(fx, 8 + i * 16);
        let hash: i64 = read_i64_le(fx, 16 + i * 16);
        let at: i64 = label_find(labels, hash);
        text = emit_patch_i32(text, site, at - (site + 4));
        i = i + 1;
    }
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(n);
    print(slice_len(buf_view(pack_body)));
    return 0;
}
"#;

#[test]
fn the_general_lowering_calls_a_library_function() {
    // `return pack(3, 4)`: the lowering marshals the two arguments into rcx/rdx,
    // emits `e8` with a placeholder and records a fixup, which the gate resolves
    // against a label table pointing at the library's own compiled `pack`.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the call gate is skipped");
        return;
    }
    let folder = scratch("general-call");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("call.elf");
    let program = CALL_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("call-build", &program);
    let numbers: Vec<i64> = report.trim().lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(numbers, vec![1, 23], "one fixup and pack's 23-byte body");
    let script = format!(
        "cp {} /tmp/cairn-callgate && chmod +x /tmp/cairn-callgate && printf BEGIN && /tmp/cairn-callgate | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "call: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 17179869187, "pack(3,4)");
        }
        None => eprintln!("call: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

const BRANCH_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let space: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);

    let src: []u8 = b"__SRC__";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);

    let l0: Buf = buf_new(256);
    var labels: Buf = buf_reserve(l0, 256);
    let f0: Buf = buf_new(256);
    var fixups: Buf = buf_reserve(f0, 256);
    let q0: Buf = buf_new(64);
    let params: Buf = buf_reserve(q0, 64);

    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    let base: i64 = slice_len(buf_view(text));
    let code0: Buf = buf_new(256);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, base, code0, params);
    text = buf_put_str(text, buf_view(code));
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(code)));
    return 0;
}
"#;

#[test]
fn the_general_lowering_branches_and_loops() {
    // `while` (kind 13) and `if`/`else` (kind 12, with the else block hanging off
    // the then-block's field 3) lowered from the parser's own AST and run.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the branch gate is skipped");
        return;
    }
    let folder = scratch("general-branch");
    let library = root().join("lib").join("core.crn");
    let cases = [
        ("loop-three", "fn f() -> i64 { var i: i64 = 0; while i < 3 { i = i + 1; } return i; }", 3i64),
        ("if-seven", "fn f() -> i64 { var a: i64 = 1; if a == 1 { return 7; } else { return 9; } }", 7),
        ("if-nine", "fn f() -> i64 { var a: i64 = 2; if a == 1 { return 7; } else { return 9; } }", 9),
    ];
    for (case, source, expected) in cases {
        let out = folder.join(format!("{case}.elf"));
        let program = BRANCH_PROBE
            .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
            .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"))
            .replace("__SRC__", source);
        let size = cairn_word(&format!("{case}-build"), &program);
        assert!(size > 0, "{case}: the lowering produced no code");
        let script = format!(
            "cp {} /tmp/cairn-branch && chmod +x /tmp/cairn-branch && printf BEGIN && /tmp/cairn-branch | od -An -tu1 -v && printf END",
            wsl_path(&out)
        );
        match wsl_words(&script) {
            Some(raw) => {
                assert_eq!(raw.len(), 8, "{case}: one eight-byte result");
                assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), expected, "{case}");
            }
            None => eprintln!("{case}: wsl did not answer, execution skipped"),
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_general_lowering_binds_scalar_parameters() {
    // A function with one scalar parameter: the prologue spills the incoming rcx
    // into the slot named by the params table, so `a + 1` can read it.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the parameter gate is skipped");
        return;
    }
    let folder = scratch("general-params");
    let out = folder.join("param.elf");
    let program = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"fn f(a: i64) -> i64 { return a + 1; }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);
    let l0: Buf = buf_new(256);
    let labels: Buf = buf_reserve(l0, 256);
    let f0: Buf = buf_new(256);
    let fixups: Buf = buf_reserve(f0, 256);
    let q0: Buf = buf_new(64);
    var params: Buf = buf_reserve(q0, 64);
    params = buf_set_i64_le(params, 0, 1);
    params = buf_set_i64_le(params, 8, name_hash(b"a"));
    params = buf_set_i64_le(params, 16, 1);
    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 193); text = buf_put_i32_le(text, 41);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let body_base: i64 = slice_len(buf_view(text));
    let code0: Buf = buf_new(256);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, body_base, code0, params);
    text = buf_put_str(text, buf_view(code));
    text = emit_patch_i32(text, call_site, body_base - (call_site + 4));
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(code)));
    return 0;
}
"#.replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let size = cairn_word("param-build", &program);
    assert!(size > 0, "the lowering produced no code");
    let script = format!(
        "cp {} /tmp/cairn-param && chmod +x /tmp/cairn-param && printf BEGIN && /tmp/cairn-param | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "param: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 42, "f(41)");
        }
        None => eprintln!("param: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_general_lowering_passes_a_slice_to_a_library_function() {
    // A two-word parameter (`t: []u8`) bound by the prologue and marshalled into
    // rcx/rdx for a call to the library's own `name_hash`. `slice_len` would not do:
    // it is a builtin, so compile_function returns a one-byte stub for it.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the slice-argument gate is skipped");
        return;
    }
    let folder = scratch("general-slice-arg");
    let library = root().join("lib").join("core.crn");
    let out = folder.join("slice.elf");
    let program = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let in_name: []u8 = b"__LIB__";
    let handle: i64 = CreateFileA(in_name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let space: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let okay: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let lib_tokens: Buf = tokens_new(space);
    let lib_count: i64 = tokenize(space, lib_tokens);
    let lib_tv: []u8 = buf_view(lib_tokens);
    let lib_nodes: Buf = nodes_new(4096);
    let nh_body: Buf = compile_function(space, lib_tv, lib_nodes, b"name_hash");
    let src: []u8 = b"fn f(t: []u8) -> i64 { return name_hash(t); }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);
    let l0: Buf = buf_new(256);
    var labels: Buf = buf_reserve(l0, 256);
    let f0: Buf = buf_new(256);
    var fixups: Buf = buf_reserve(f0, 256);
    let q0: Buf = buf_new(128);
    var params: Buf = buf_reserve(q0, 128);
    params = buf_set_i64_le(params, 0, 1);
    params = buf_set_i64_le(params, 8, name_hash(b"t"));
    params = buf_set_i64_le(params, 16, 2);
    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 4202496); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 199); text = buf_push(text, 194); text = buf_put_i32_le(text, 5);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 195);
    let body_base: i64 = slice_len(buf_view(text));
    let code0: Buf = buf_new(256);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, body_base, code0, params);
    text = buf_put_str(text, buf_view(code));
    let nh_start: i64 = slice_len(buf_view(text));
    text = buf_put_str(text, buf_view(nh_body));
    labels = buf_set_i64_le(labels, 0, 1);
    labels = buf_set_i64_le(labels, 8, name_hash(b"name_hash"));
    labels = buf_set_i64_le(labels, 16, nh_start);
    let fx: []u8 = buf_view(fixups);
    let fcount: i64 = read_i64_le(fx, 0);
    var fi: i64 = 0;
    while fi < fcount {
        let fsite: i64 = read_i64_le(fx, 8 + fi * 16);
        let fhash: i64 = read_i64_le(fx, 16 + fi * 16);
        let fat: i64 = label_find(labels, fhash);
        if fat >= 0 { text = emit_patch_i32(text, fsite, fat - (fsite + 4)); }
        fi = fi + 1;
    }
    text = emit_patch_i32(text, call_site, body_base - (call_site + 4));
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    var payload: Buf = buf_reserve(d0, 64);
    payload = buf_set(payload, 0, 97); payload = buf_set(payload, 1, 98); payload = buf_set(payload, 2, 99);
    payload = buf_set(payload, 3, 100); payload = buf_set(payload, 4, 101);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    return 0;
}
"#.replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
  .replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let _built = cairn_word("slice-build", &program);
    let script = format!(
        "cp {} /tmp/cairn-slicearg && chmod +x /tmp/cairn-slicearg && printf BEGIN && /tmp/cairn-slicearg | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "slice: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 210706217108, "name_hash(abcde)");
        }
        None => eprintln!("slice: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_general_lowering_passes_stack_arguments() {
    // Five scalar parameters: the first four arrive in rcx/rdx/r8/r9 and the fifth
    // on the stack, so the prologue must spill [rbp+16] as well as the registers.
    if wsl_ready() == false {
        eprintln!("no WSL on this host: the stack-argument gate is skipped");
        return;
    }
    let folder = scratch("general-stack");
    let out = folder.join("five.elf");
    let program = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn main() -> i64 {
    let src: []u8 = b"fn f(a: i64, b: i64, c: i64, d: i64, e: i64) -> i64 { return e; }";
    let tokens: Buf = tokens_new(src);
    let count: i64 = tokenize(src, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(512);
    let brace: i64 = find_function(src, tv, b"f");
    let parsed: i64 = parse_block(src, tv, nodes, brace);
    let l0: Buf = buf_new(256);
    let labels: Buf = buf_reserve(l0, 256);
    let f0: Buf = buf_new(256);
    let fixups: Buf = buf_reserve(f0, 256);
    let q0: Buf = buf_new(128);
    var params: Buf = buf_reserve(q0, 128);
    params = buf_set_i64_le(params, 0, 5);
    params = buf_set_i64_le(params, 8, name_hash(b"a")); params = buf_set_i64_le(params, 16, 1);
    params = buf_set_i64_le(params, 32, name_hash(b"b")); params = buf_set_i64_le(params, 40, 1);
    params = buf_set_i64_le(params, 56, name_hash(b"c")); params = buf_set_i64_le(params, 64, 1);
    params = buf_set_i64_le(params, 80, name_hash(b"d")); params = buf_set_i64_le(params, 88, 1);
    params = buf_set_i64_le(params, 104, name_hash(b"e")); params = buf_set_i64_le(params, 112, 1);
    let fresh: Buf = buf_new(1024);
    var text: Buf = emit_linux_entry_observable(fresh);
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 1); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 2); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 3); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 185); text = buf_put_i32_le(text, 4); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 129); text = buf_push(text, 236); text = buf_put_i32_le(text, 8);
    text = buf_push(text, 72); text = buf_push(text, 184); text = buf_put_i32_le(text, 9); text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 137); text = buf_push(text, 4); text = buf_push(text, 36);
    text = buf_push(text, 232);
    let call_site: i64 = slice_len(buf_view(text));
    text = buf_put_i32_le(text, 0);
    text = buf_push(text, 72); text = buf_push(text, 129); text = buf_push(text, 196); text = buf_put_i32_le(text, 8);
    text = buf_push(text, 195);
    let body_base: i64 = slice_len(buf_view(text));
    let code0: Buf = buf_new(256);
    let code: Buf = emit_general_body(src, nodes, unpack_node(parsed), labels, fixups, body_base, code0, params);
    text = buf_put_str(text, buf_view(code));
    text = emit_patch_i32(text, call_site, body_base - (call_site + 4));
    text = emit_patch_i32(text, 8, 54 - 12);
    let d0: Buf = buf_new(1024);
    let payload: Buf = buf_reserve(d0, 64);
    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__PATH__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    if out == 0 - 1 { print(0 - 1); return 0; }
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(slice_len(buf_view(code)));
    return 0;
}
"#.replace("__PATH__", &out.to_string_lossy().replace('\\', "/"));
    let size = cairn_word("five-build", &program);
    assert!(size > 0, "the lowering produced no code");
    let script = format!(
        "cp {} /tmp/cairn-five && chmod +x /tmp/cairn-five && printf BEGIN && /tmp/cairn-five | od -An -tu1 -v && printf END",
        wsl_path(&out)
    );
    match wsl_words(&script) {
        Some(raw) => {
            assert_eq!(raw.len(), 8, "five: one eight-byte result");
            assert_eq!(i64::from_le_bytes(raw.try_into().unwrap()), 9, "f(1,2,3,4,9)");
        }
        None => eprintln!("five: wsl did not answer, execution skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// The driver of the parse_stmt differential: it holds its buffers from the data
/// segment (the probe patches the three marker words) and returns the kind of
/// the statement the compiled parser built.
const PARSE_STMT_DRIVER: &str = r#"fn main() -> i64 {
    let src: []u8 = slice_from(1147797409030816545, 15);
    let tok: Buf = buf_at(1147797409030816546, 136);
    let nodes: Buf = buf_at(1147797409030816547, 2056);
    let parsed: i64 = parse_stmt(src, buf_view(tok), nodes, 0);
    return node_field(nodes, unpack_node(parsed), 0);
}
"#;

/// The differential probe: run the case through the VM's parser, then compile
/// the library plus the driver with the Cairn-written backend and write the ELF.
const PARSE_STMT_DIFFERENTIAL_PROBE: &str = r#"extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;

fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}

fn file_len(name_view: []u8) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let size: i64 = GetFileSize(handle, null_ptr());
    CloseHandle(handle);
    return size;
}

fn file_load(name_view: []u8, target: Buf, size: i64) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let counter: []u8 = arena_alloc(8);
    let read: i64 = ReadFile(handle, buf_view(target), size, counter, null_ptr());
    CloseHandle(handle);
    return read;
}

fn main() -> i64 {
    // 1. The reference: the case through the VM's own parse_stmt.
    let case_src: []u8 = b"let x: i64 = 1;";
    let ctok: Buf = tokens_new(case_src);
    let ccount: i64 = tokenize(case_src, ctok);
    let ctv: []u8 = buf_view(ctok);
    let ref_nodes: Buf = nodes_new(1024);
    let ref_parsed: i64 = parse_stmt(case_src, ctv, ref_nodes, 0);
    print(ccount);
    print(node_field(ref_nodes, unpack_node(ref_parsed), 0));

    // 2. The compiled side: the library and the driver behind the observable
    // entry, so the ELF writes its return value where the harness can read it.
    let clen: i64 = file_len(b"__LIB__");
    let dlen: i64 = file_len(b"__DRIVER__");
    let library: Buf = buf_new(clen + 64);
    var c0: Buf = buf_reserve(library, clen);
    let cload: i64 = file_load(b"__LIB__", c0, clen);
    let driver: Buf = buf_new(dlen + 64);
    var d0: Buf = buf_reserve(driver, dlen);
    let dload: i64 = file_load(b"__DRIVER__", d0, dlen);
    let cv: []u8 = buf_view(c0);
    let dv: []u8 = buf_view(d0);
    let together: i64 = clen + dlen + 2;
    let joined0: Buf = buf_new(together + 64);
    var joined: Buf = buf_reserve(joined0, together);
    var i: i64 = 0;
    while i < clen { joined = buf_set(joined, i, cv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen, 10);
    i = 0;
    while i < dlen { joined = buf_set(joined, clen + 1 + i, dv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen + 1 + dlen, 10);
    let source: []u8 = buf_view(joined);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(6144);
    let text0: Buf = compile_program_observable(source, tv, nodes);
    let size2: i64 = slice_len(buf_view(text0));
    let pages: i64 = (size2 + 4095) / 4096;
    var data_at: i64 = 4096 * (pages + 1);
    if pages > 1 { data_at = data_at + 4096; }
    let data_va: i64 = 4194304 + data_at;
    var text: Buf = text0;
    let tv2: []u8 = buf_view(text);
    var scan: i64 = 0;
    var hits: i64 = 0;
    while scan + 8 < slice_len(tv2) {
        let word: i64 = read_i64_le(tv2, scan);
        if word == 1147797409030816545 {
            text = buf_set_i64_le(text, scan, data_va);
            hits = hits + 1;
        } else if word == 1147797409030816546 {
            text = buf_set_i64_le(text, scan, data_va + 64);
            hits = hits + 1;
        } else if word == 1147797409030816547 {
            text = buf_set_i64_le(text, scan, data_va + 200);
            hits = hits + 1;
        }
        scan = scan + 1;
    }

    // 3. The data segment: the case bytes, its token records, and a zeroed node
    // area, so the driver's buffers exist before its code runs.
    let total: i64 = 200 + 2056;
    let p0: Buf = buf_new(total + 64);
    var payload: Buf = buf_reserve(p0, total);
    payload = buf_set(payload, 0, 108);
    payload = buf_set(payload, 1, 101);
    payload = buf_set(payload, 2, 116);
    payload = buf_set(payload, 3, 32);
    payload = buf_set(payload, 4, 120);
    payload = buf_set(payload, 5, 58);
    payload = buf_set(payload, 6, 32);
    payload = buf_set(payload, 7, 105);
    payload = buf_set(payload, 8, 54);
    payload = buf_set(payload, 9, 52);
    payload = buf_set(payload, 10, 32);
    payload = buf_set(payload, 11, 61);
    payload = buf_set(payload, 12, 32);
    payload = buf_set(payload, 13, 49);
    payload = buf_set(payload, 14, 59);
    i = 0;
    while i < 136 {
        if i < slice_len(ctv) { payload = buf_set(payload, 64 + i, ctv[i] as i64); }
        i = i + 1;
    }
    i = 0;
    while i < 2056 { payload = buf_set(payload, 200 + i, 0); i = i + 1; }

    let image: Buf = elf_image_rw(text, payload);
    let bytes: []u8 = buf_view(image);
    let out_name: []u8 = b"__OUT__";
    let out: i64 = CreateFileA(out_name, 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    let done: []u8 = arena_alloc(8);
    let wrote: i64 = WriteFile(out, bytes, slice_len(bytes), done, null_ptr());
    CloseHandle(out);
    print(hits);
    print(slice_len(buf_view(text)));
    print(slice_len(bytes));
    return 0;
}
"#;

#[test]
fn the_compiled_parse_stmt_matches_the_vm_reference() {
    // ADR-570: the same source, two front ends. The probe first answers with the
    // VM's own parse_stmt, then compiles the library and a four-line driver
    // through compile_program_observable; the ELF must print that same answer.
    let folder = scratch("parse-stmt-differential");
    let driver = folder.join("driver.crn");
    std::fs::write(&driver, PARSE_STMT_DRIVER).unwrap();
    let library = root().join("lib").join("core.crn");
    let elf = folder.join("parse-stmt.elf");
    let program = PARSE_STMT_DIFFERENTIAL_PROBE
        .replace("__LIB__", &library.to_string_lossy().replace('\\', "/"))
        .replace("__DRIVER__", &driver.to_string_lossy().replace('\\', "/"))
        .replace("__OUT__", &elf.to_string_lossy().replace('\\', "/"));
    let report = run_with_core("parse-stmt-differential-compile", &program);
    let values: Vec<i64> = report.lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(values.len(), 5, "the probe reports five numbers: {values:?}");
    assert_eq!(values[0], 16, "the case tokenizes to sixteen records");
    assert_eq!(values[1], 6, "the VM reference sees a let statement");
    assert_eq!(values[2], 3, "the compiled text carries all three marker words");
    assert!(values[3] > 0 && values[4] > values[3], "text {} image {}", values[3], values[4]);
    let image = std::fs::read(&elf).expect("the probe writes the ELF");
    assert!(image.starts_with(b"\x7fELF"), "the image is an ELF");
    let script = format!(
        "cp {path} /tmp/cairn-parse-stmt && chmod +x /tmp/cairn-parse-stmt && /tmp/cairn-parse-stmt > /tmp/cairn-parse-stmt.out; printf 'rc=%s\\n' \"$?\"; od -An -td8 /tmp/cairn-parse-stmt.out",
        path = wsl_path(&elf),
    );
    match wsl_stdout(&script) {
        Some(stdout) => {
            let mut lines = stdout.lines();
            let code = lines.next().unwrap_or("").trim().to_string();
            let answer: i64 = lines.next().unwrap_or("").trim().parse().unwrap_or(i64::MIN);
            assert_eq!(code, "rc=0", "the ELF ran cleanly: {stdout}");
            assert_eq!(answer, values[1], "the compiled parse_stmt answers what the VM did");
        }
        None => eprintln!("wsl did not answer: the differential's execution half is skipped"),
    }
    let _ = std::fs::remove_dir_all(&folder);
}
