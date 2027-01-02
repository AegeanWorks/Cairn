//! P5: `extern fn` imports of Win32 functions with scalar arguments (ADR-403).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-externs-{}-{}", std::process::id(), name));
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
fn extern_calls_marshal_scalar_arguments() {
    // GetLastError is deterministic once SetLastError has run, so this pins the
    // argument register and the shadow space at once.
    assert_eq!(
        run_source(
            "last-error",
            "extern fn SetLastError(code: i64);\n\
            extern fn GetLastError() -> i64;\n\
            fn main() -> i64 {\n\
                SetLastError(1234);\n\
                print(GetLastError());\n\
                SetLastError(7);\n\
                print(GetLastError());\n\
                return 0;\n\
            }",
        ),
        "1234\n7\n"
    );
}

#[test]
fn extern_without_arguments_returns_a_value() {
    assert_eq!(
        run_source(
            "pid",
            "extern fn GetCurrentProcessId() -> i64;\n\
            fn main() -> i64 {\n\
                let id: i64 = GetCurrentProcessId();\n\
                if id > 0 {\n\
                    print(1);\n\
                }\n\
                return 0;\n\
            }",
        ),
        "1\n"
    );
}

#[test]
fn extern_arity_is_checked() {
    let error = diagnostic_of(concat!(
        "extern fn GetLastError() -> i64;\n",
        "fn main() -> i64 { return GetLastError(1); }",
    ));
    assert_eq!(error.code, "E3004");
}

#[test]
fn void_extern_cannot_initialize_a_binding() {
    let error = diagnostic_of(concat!(
        "extern fn SetLastError(code: i64);\n",
        "fn main() -> i64 { let x: i64 = SetLastError(1); return x; }",
    ));
    assert_eq!(error.code, "E3042");
}

#[test]
fn extern_with_too_many_parameters_is_refused() {
    let error = diagnostic_of(concat!(
        "extern fn Wide(a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64, i: i64, j: i64, k: i64, l: i64, m: i64, n: i64, o: i64, p: i64, q: i64) -> i64;\n",
        "fn main() -> i64 { return 0; }",
    ));
    assert_eq!(error.code, "E3042");
}

#[test]
fn extern_accepts_literals_and_slices_as_pointers() {
    assert_eq!(
        run_source(
            "pointers",
            "extern fn lstrlenA(text: *u8) -> i64;\n\
            fn main() -> i64 {\n\
                print(lstrlenA(b\"hello\"));\n\
                print(lstrlenA(\"world\"));\n\
                var b: Buf = buf_new(8);\n\
                b = buf_push(b, 97);\n\
                b = buf_push(b, 98);\n\
                b = buf_push(b, 99);\n\
                b = buf_push(b, 0);\n\
                let v: []u8 = buf_view(b);\n\
                print(lstrlenA(v));\n\
                return 0;\n\
            }",
        ),
        "5\n5\n3\n"
    );
}

#[test]
fn extern_writes_into_arena_memory() {
    // GetModuleFileNameA takes a destination pointer and a length, and returns
    // the number of bytes it wrote: a pointer argument plus a size argument.
    assert_eq!(
        run_source(
            "module-path",
            "extern fn GetModuleFileNameA(module: *u8, path: *u8, size: i64) -> i64;\n\
            fn main() -> i64 {\n\
                let space: []u8 = arena_alloc(64);\n\
                let written: i64 = GetModuleFileNameA(slice_from(0, 0), space, 64);\n\
                if written > 0 {\n\
                    print(1);\n\
                }\n\
                let first: i64 = space[0] as i64;\n\
                if first >= 65 && first <= 90 {\n\
                    print(1);\n\
                }\n\
                return 0;\n\
            }",
        ),
        "1\n1\n"
    );
}

#[test]
fn aggregate_is_refused_for_a_pointer_parameter() {
    let error = diagnostic_of(concat!(
        "extern fn lstrlenA(text: *u8) -> i64;\n",
        "fn main() -> i64 {\n",
        "    var b: Buf = buf_new(8);\n",
        "    return lstrlenA(b);\n",
        "}",
    ));
    assert_eq!(error.code, "E3043");
}

/// Read one little-endian u32 from a built image.
fn u32_at(image: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([image[offset], image[offset + 1], image[offset + 2], image[offset + 3]])
}

/// Read one little-endian u64 from a built image.
fn u64_at(image: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(image[offset..offset + 8].try_into().unwrap())
}

/// The (directory size, [(dll, [function, ...]), ...]) of a built PE image,
/// walked descriptor by descriptor until the null terminator or the directory
/// size runs out, whichever comes first.
fn import_groups(image: &[u8]) -> (u32, Vec<(String, Vec<String>)>) {
    let optional = 0x98usize;
    let directory_rva = u32_at(image, optional + 120);
    let directory_size = u32_at(image, optional + 124);
    let sections = u16_count(image);
    let rva_to_offset = |rva: u32| -> usize {
        for index in 0..sections {
            let header = optional + 0xF0 + index * 40;
            let virtual_size = u32_at(image, header + 8).max(1);
            let virtual_address = u32_at(image, header + 12);
            let raw_pointer = u32_at(image, header + 20) as usize;
            if (virtual_address..virtual_address + virtual_size).contains(&rva) {
                return raw_pointer + (rva - virtual_address) as usize;
            }
        }
        panic!("RVA {rva:#x} is in no section");
    };
    let cstr = |rva: u32| -> String {
        let start = rva_to_offset(rva);
        let end = image[start..].iter().position(|byte| *byte == 0).unwrap();
        String::from_utf8_lossy(&image[start..start + end]).into_owned()
    };
    let mut groups = Vec::new();
    let mut at = directory_rva;
    while (at - directory_rva) < directory_size {
        let offset = rva_to_offset(at);
        let (ilt_rva, dll_rva, iat_rva) = (u32_at(image, offset), u32_at(image, offset + 12), u32_at(image, offset + 16));
        if ilt_rva == 0 && dll_rva == 0 && iat_rva == 0 {
            break;
        }
        let mut functions = Vec::new();
        let mut entry = rva_to_offset(ilt_rva);
        loop {
            let hint_rva = u64_at(image, entry);
            if hint_rva == 0 {
                break;
            }
            functions.push(cstr(hint_rva as u32 + 2));
            entry += 8;
        }
        // The IAT run must terminate after the same number of entries.
        let mut iat = rva_to_offset(iat_rva);
        for _ in 0..functions.len() {
            assert_ne!(u64_at(image, iat), 0, "IAT of {} ended early", cstr(dll_rva));
            iat += 8;
        }
        assert_eq!(u64_at(image, iat), 0, "IAT of {} has no null terminator", cstr(dll_rva));
        groups.push((cstr(dll_rva), functions));
        at += 20;
    }
    (directory_size, groups)
}

fn u16_count(image: &[u8]) -> usize {
    u16::from_le_bytes([image[0x86], image[0x87]]) as usize
}

#[test]
fn dll_qualified_extern_resolves_a_second_dll_at_runtime() {
    // WSAStartup lives in ws2_32.dll, not kernel32: both descriptors must be
    // loaded by the Windows loader for this program to start at all.
    assert_eq!(
        run_source(
            "second-dll",
            "extern \"ws2_32.dll\" fn WSAStartup(version: i64, data: *u8) -> i64;\n\
            extern fn GetCurrentProcessId() -> i64;\n\
            fn main() -> i64 {\n\
                let space: []u8 = arena_alloc(512);\n\
                print(WSAStartup(514, space));\n\
                if GetCurrentProcessId() > 0 { print(1); }\n\
                return 0;\n\
            }",
        ),
        "0\n1\n"
    );
}

#[test]
fn multi_dll_image_has_one_descriptor_per_dll_grouped_by_dll() {
    let build = cairn_rs::builder::compile_source(
        "extern \"ws2_32.dll\" fn AlphaOne() -> i64;\n\
         extern fn BetaKernel() -> i64;\n\
         extern \"WS2_32.DLL\" fn AlphaTwo(x: i64) -> i64;\n\
         extern \"user32.dll\" fn GammaUser() -> i64;\n\
         fn main() -> i64 { return BetaKernel() + AlphaOne() + AlphaTwo(1) + GammaUser(); }",
        "<multi-dll>",
        true,
    )
    .unwrap();
    assert!(cairn_rs::verify::verify_image(&build.image).is_empty(),
            "{:?}", cairn_rs::verify::verify_image(&build.image));
    let (directory_size, groups) = import_groups(&build.image);
    // Three DLL groups plus the null descriptor, at the real 20-byte
    // IMAGE_IMPORT_DESCRIPTOR stride the loader walks.
    assert_eq!(directory_size, 4 * 20);
    let dlls: Vec<&str> = groups.iter().map(|(dll, _)| dll.as_str()).collect();
    assert_eq!(dlls, ["kernel32.dll", "ws2_32.dll", "user32.dll"]);
    // Interleaved declarations group by DLL (case-insensitively), in
    // first-appearance order inside the group.
    assert_eq!(groups[1].1, ["AlphaOne", "AlphaTwo"]);
    assert_eq!(groups[2].1, ["GammaUser"]);
    assert!(groups[0].1.contains(&"BetaKernel".to_string()));
    assert!(groups[0].1.contains(&"WriteFile".to_string()));
}

#[test]
fn single_dll_image_keeps_the_legacy_import_directory() {
    let build = cairn_rs::builder::compile_source(
        "extern fn GetCurrentProcessId() -> i64;\n\
         fn main() -> i64 { return GetCurrentProcessId(); }",
        "<single-dll>",
        true,
    )
    .unwrap();
    let (directory_size, groups) = import_groups(&build.image);
    assert_eq!(directory_size, 40);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, "kernel32.dll");
}

#[test]
fn an_invalid_dll_qualifier_is_refused() {
    for source in [
        "extern \"ws2_32\" fn Foo() -> i64;\nfn main() -> i64 { return 0; }",
        "extern \"dir/ws2_32.dll\" fn Foo() -> i64;\nfn main() -> i64 { return 0; }",
        "extern \"\" fn Foo() -> i64;\nfn main() -> i64 { return 0; }",
    ] {
        assert_eq!(diagnostic_of(source).code, "E3042", "source: {source}");
    }
}

#[test]
fn dll_qualified_extern_inside_a_module_keeps_its_dll() {
    // The parser qualifies the extern under its module; the generator must
    // still map `net::WSAStartup` to ws2_32.dll rather than the kernel32 default.
    assert_eq!(
        run_source(
            "module-second-dll",
            "mod net {\n\
                pub extern \"ws2_32.dll\" fn WSAStartup(version: i64, data: *u8) -> i64;\n\
                pub extern fn GetCurrentProcessId() -> i64;\n\
            }\n\
            fn main() -> i64 {\n\
                let space: []u8 = arena_alloc(512);\n\
                print(net::WSAStartup(514, space));\n\
                if net::GetCurrentProcessId() > 0 { print(1); }\n\
                return 0;\n\
            }",
        ),
        "0\n1\n"
    );
}

#[test]
fn a_struct_pointer_parameter_requires_a_matching_struct_binding() {
    let wrong_literal = diagnostic_of(
        "struct Sample { a: i64, b: i64 }\n\
        extern fn twin_score(s: *Sample) -> i64;\n\
        fn main() -> i64 { return twin_score(5); }",
    );
    assert_eq!(wrong_literal.code, "E3048");
    let wrong_struct = diagnostic_of(
        "struct Sample { a: i64, b: i64 }\n\
        struct Other { x: i64 }\n\
        extern fn twin_score(s: *Sample) -> i64;\n\
        fn main() -> i64 { let o: Other = Other(1); return twin_score(o); }",
    );
    assert_eq!(wrong_struct.code, "E3048");
    let wrong_scalar = diagnostic_of(
        "struct Sample { a: i64, b: i64 }\n\
        extern fn twin_score(s: *Sample) -> i64;\n\
        fn main() -> i64 { let n: i64 = 3; return twin_score(n); }",
    );
    assert_eq!(wrong_scalar.code, "E3048");
    let binding_ok = cairn_rs::parser::parse(
        "struct Sample { a: i64, b: i64 }\n\
        extern fn twin_score(s: *Sample) -> i64;\n\
        fn main() -> i64 { let s: Sample = Sample(1, 2); return twin_score(s); }",
        "<test>",
    )
    .and_then(|mut program| cairn_rs::sema::analyze(&mut program, "<test>").map(|_| program));
    assert!(binding_ok.is_ok(), "a matching binding is accepted: {:?}", binding_ok.err());
}

#[test]
fn a_struct_pointer_parameter_names_a_declared_struct() {
    // `*Missing` fails in the parser (the name is not a declared type).
    let missing = diagnostic_of(
        "extern fn twin_score(s: *Missing) -> i64;\nfn main() -> i64 { return 0; }",
    );
    assert_eq!(missing.code, "E2002");
    assert!(missing.message.contains("*Missing"), "{}", missing.message);
    // `*EnumName`, `*Buf` and `*Map` parse as type names but are not user structs.
    for source in [
        "enum Kind { A, B }\nextern fn twin_score(s: *Kind) -> i64;\nfn main() -> i64 { return 0; }",
        "extern fn twin_score(s: *Buf) -> i64;\nfn main() -> i64 { return 0; }",
        "extern fn twin_score(s: *Map) -> i64;\nfn main() -> i64 { return 0; }",
    ] {
        let error = diagnostic_of(source);
        assert_eq!(error.code, "E3042", "source: {source}");
    }
}

#[test]
fn a_struct_pointer_argument_matches_a_c_twin_on_windows() {
    // ADR-732: the C-facing layout of a declared struct is one 8-byte field
    // per field in declaration order (integers as 64-bit values, f64 as its
    // IEEE-754 bits), so a C struct with int64_t/double fields of the same
    // shape reads the same bytes. A gcc-built DLL and a gcc-built twin exe
    // compute the same numbers from the same struct.
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        eprintln!("no gcc on this host: the C-twin struct layout test is skipped");
        return;
    }
    let folder = scratch("c-twin-struct");
    let source_c = r#"
#include <stdint.h>
typedef struct { int64_t tag; double weight; int64_t small; int64_t mid; int64_t extra; } Sample;
typedef struct { int64_t a; int64_t b; } Pair;
static int64_t score(const Sample *s) {
    return s->tag * 10000 + (int64_t)(s->weight * 100.0) * 100 + s->small * 10 + s->mid + s->extra;
}
static int64_t pair_score(const Pair *p, int64_t n, const Sample *s) {
    return p->a * 100 + p->b * 10 + n + s->tag;
}
#ifdef TWIN_MAIN
#include <stdio.h>
int main(void) {
    Sample s;
    s.tag = 7; s.weight = 2.5; s.small = 200; s.mid = 70000; s.extra = 5;
    Pair p;
    p.a = 4; p.b = 6;
    printf("%lld\n%lld\n%lld\n", (long long)sizeof(Sample), (long long)score(&s), (long long)pair_score(&p, 3, &s));
    return 0;
}
#else
__declspec(dllexport) int64_t twin_size(void) { return (int64_t)sizeof(Sample); }
__declspec(dllexport) int64_t twin_score(const Sample *s) { return score(s); }
__declspec(dllexport) int64_t twin_pair(const Pair *p, int64_t n, const Sample *s) { return pair_score(p, n, s); }
#endif
"#;
    let c_path = folder.join("twin.c");
    std::fs::write(&c_path, source_c).unwrap();
    let dll = folder.join("cairn_twin.dll");
    let built = std::process::Command::new("gcc")
        .arg("-shared").arg("-O2").arg("-o").arg(&dll).arg(&c_path)
        .output().expect("gcc builds the twin DLL");
    assert!(built.status.success(), "gcc -shared failed: {}", String::from_utf8_lossy(&built.stderr));
    let twin_exe = folder.join("twin.exe");
    let built = std::process::Command::new("gcc")
        .arg("-O2").arg("-DTWIN_MAIN").arg("-o").arg(&twin_exe).arg(&c_path)
        .output().expect("gcc builds the twin exe");
    assert!(built.status.success(), "gcc twin exe failed: {}", String::from_utf8_lossy(&built.stderr));
    let expected = std::process::Command::new(&twin_exe)
        .output().expect("the C twin exe runs");
    assert_eq!(expected.status.code(), Some(0), "C twin failed: {}", String::from_utf8_lossy(&expected.stderr));
    // Windows stdio writes CRLF in text mode; Cairn prints LF.
    let expected = String::from_utf8_lossy(&expected.stdout).replace("\r\n", "\n");
    assert!(expected.starts_with("40\n"), "the C twin reports its own sizeof(Sample): {expected:?}");
    let source = "struct Sample { tag: i64, weight: f64, small: u8, mid: u32, extra: i64 }\n\
        struct Pair { a: i64, b: i64 }\n\
        extern \"cairn_twin.dll\" fn twin_size() -> i64;\n\
        extern \"cairn_twin.dll\" fn twin_score(s: *Sample) -> i64;\n\
        extern \"cairn_twin.dll\" fn twin_pair(p: *Pair, n: i64, s: *Sample) -> i64;\n\
        fn main() -> i64 {\n\
            let s: Sample = Sample(7, 2.5, 200, 70000, 5);\n\
            let p: Pair = Pair(4, 6);\n\
            print(twin_size());\n\
            print(twin_score(s));\n\
            print(twin_pair(p, 3, s));\n\
            return 0;\n\
        }";
    let program = folder.join("program.crn");
    std::fs::write(&program, source).unwrap();
    let exe = folder.join("program.exe");
    let built = std::process::Command::new(binary())
        .arg("build").arg(&program).arg("-o").arg(&exe)
        .output().expect("the Cairn compiler builds the program");
    assert!(built.status.success(), "cairn build failed: {}", String::from_utf8_lossy(&built.stderr));
    let ran = std::process::Command::new(&exe)
        .current_dir(&folder)
        .output().expect("the built program runs next to the twin DLL");
    let ran_out = String::from_utf8_lossy(&ran.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(ran.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(ran_out, expected, "the Cairn program and the C twin must agree");
}

// ADR-757: extern declarations may declare fn-typed callback parameters.

#[test]
fn extern_callback_parameter_takes_a_matching_function() {
    let mut program = cairn_rs::parser::parse(
        "extern fn set_callback(cb: fn(i64) -> i64);\n\
         fn double(x: i64) -> i64 { return x + x; }\n\
         fn main() -> i64 { set_callback(double); return 0; }",
        "<test>",
    )
    .unwrap();
    assert!(
        cairn_rs::sema::analyze(&mut program, "<test>").is_ok(),
        "a matching callback parameter must analyze"
    );
}

#[test]
fn extern_callback_signature_mismatch_is_e3049() {
    let diagnostic = diagnostic_of(
        "extern fn set_callback(cb: fn(i64) -> i64);\n\
         fn loud(x: i64, y: i64) -> i64 { return x + y; }\n\
         fn main() -> i64 { set_callback(loud); return 0; }",
    );
    assert_eq!(diagnostic.code, "E3049");
}

#[test]
fn extern_callback_position_refuses_a_non_function() {
    let diagnostic = diagnostic_of(
        "extern fn set_callback(cb: fn(i64) -> i64);\n\
         fn main() -> i64 { set_callback(3); return 0; }",
    );
    assert_eq!(diagnostic.code, "E3049");
}

// ADR-757: a fn value is the address of a Win64 trampoline, not the raw body.

#[test]
fn address_taken_functions_get_a_trampoline() {
    let mut program = cairn_rs::parser::parse(
        "extern fn set_callback(cb: fn(i64) -> i64);\n\
         fn double(x: i64) -> i64 { return x + x; }\n\
         fn main() -> i64 { set_callback(double); return 0; }",
        "<test>",
    )
    .unwrap();
    cairn_rs::sema::analyze(&mut program, "<test>").unwrap();
    let artifact = cairn_rs::generator::CodeGenerator::new().generate(&program);
    let listing = cairn_rs::listing::render_listing(&artifact).unwrap();
    assert!(listing.contains("<fn.double>"), "{listing}");
    assert!(listing.contains("<fn.double.trap>"), "{listing}");
}

#[test]
fn functions_never_used_as_values_get_no_trampoline() {
    let mut program = cairn_rs::parser::parse(
        "fn double(x: i64) -> i64 { return x + x; }\n\
         fn main() -> i64 { print(double(3)); return 0; }",
        "<test>",
    )
    .unwrap();
    cairn_rs::sema::analyze(&mut program, "<test>").unwrap();
    let artifact = cairn_rs::generator::CodeGenerator::new().generate(&program);
    let listing = cairn_rs::listing::render_listing(&artifact).unwrap();
    assert!(listing.contains("<fn.double>"), "{listing}");
    assert!(!listing.contains(".trap>"), "{listing}");
}

// ADR-757: the foreign entry path end to end - msvcrt's qsort calls the
// comparator through the trampoline.

#[test]
fn extern_callback_sorts_through_msvcrt_qsort() {
    let source = "extern \"msvcrt.dll\" fn qsort(base: *u8, count: usize, width: usize, cmp: fn(usize, usize) -> i64);\n\
        fn cmp(a: usize, b: usize) -> i64 {\n\
            let left: i64 = atomic_load(slice_from(a, 8), 0);\n\
            let right: i64 = atomic_load(slice_from(b, 8), 0);\n\
            if left < right { return 0 - 1; }\n\
            if left > right { return 1; }\n\
            return 0;\n\
        }\n\
        fn main() -> i64 {\n\
            let data: []u8 = heap_alloc(32);\n\
            atomic_store(data, 0, 42);\n\
            atomic_store(data, 8, 7);\n\
            atomic_store(data, 16, 99);\n\
            atomic_store(data, 24, 13);\n\
            qsort(data, 4, 8, cmp);\n\
            print(atomic_load(data, 0));\n\
            print(atomic_load(data, 8));\n\
            print(atomic_load(data, 16));\n\
            print(atomic_load(data, 24));\n\
            heap_free(data);\n\
            return 0;\n\
        }";
    assert_eq!(run_source("qsort-callback", source), "7\n13\n42\n99\n");
}

// ADR-757: a gcc-built twin holds a live double across the callback and calls
// it five times, so the Win64 non-volatile state must survive the round trip.

#[test]
fn extern_callback_survives_foreign_nonvolatile_state() {
    if std::process::Command::new("gcc").arg("--version").output().is_err() {
        eprintln!("no gcc on this host: the C-twin callback test is skipped");
        return;
    }
    let folder = scratch("c-twin-callback");
    let source_c = r#"
#include <stdint.h>
__declspec(dllexport) int64_t twin_each(int64_t (*cb)(int64_t), int64_t arg) {
    int64_t sum = 0;
    for (int64_t i = 0; i < 5; i++) { sum += cb(arg + i); }
    return sum;
}
__declspec(dllexport) double twin_live(double seed, int64_t (*cb)(int64_t), int64_t arg) {
    double live = seed * 1000000.0;
    int64_t a = cb(arg);
    int64_t b = cb(arg + 1);
    return live + (double)(a + b);
}
"#;
    let c_path = folder.join("twin_cb.c");
    std::fs::write(&c_path, source_c).unwrap();
    let dll = folder.join("cairn_twin.dll");
    let built = std::process::Command::new("gcc")
        .arg("-shared").arg("-O2").arg("-o").arg(&dll).arg(&c_path)
        .output().expect("gcc builds the twin DLL");
    assert!(built.status.success(), "gcc -shared failed: {}", String::from_utf8_lossy(&built.stderr));
    let source = "extern \"cairn_twin.dll\" fn twin_each(cb: fn(i64) -> i64, arg: i64) -> i64;\n\
        extern \"cairn_twin.dll\" fn twin_live(seed: f64, cb: fn(i64) -> i64, arg: i64) -> f64;\n\
        fn scale(x: i64) -> i64 {\n\
            let half: f64 = x as f64 * 0.5;\n\
            return ftrunc(half) as i64;\n\
        }\n\
        fn main() -> i64 {\n\
            print(twin_each(scale, 10));\n\
            print_float(twin_live(2.5, scale, 10));\n\
            return 0;\n\
        }";
    let program = folder.join("program.crn");
    std::fs::write(&program, source).unwrap();
    let exe = folder.join("program.exe");
    let built = std::process::Command::new(binary())
        .arg("build").arg(&program).arg("-o").arg(&exe)
        .output().expect("the Cairn compiler builds the program");
    assert!(built.status.success(), "cairn build failed: {}", String::from_utf8_lossy(&built.stderr));
    let ran = std::process::Command::new(&exe)
        .current_dir(&folder)
        .output().expect("the built program runs next to the twin DLL");
    let ran_out = String::from_utf8_lossy(&ran.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(ran.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&ran.stderr));
    assert_eq!(ran_out, "29\n2500010.000000\n", "the callback result and the guarded double must match");
}
