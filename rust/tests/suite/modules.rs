//! M5a-1: module visibility (`pub`), nested inline modules, scoped member
//! references and duplicate module paths (ADR-739).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-modules-{}-{}", std::process::id(), name));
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

fn parse_error_code(source: &str) -> String {
    match cairn_rs::parser::parse(source, "<test>") {
        Ok(_) => panic!("expected a parse error"),
        Err(error) => error.diagnostics[0].code.clone(),
    }
}

// ADR-739: `pub fn` is the module's API; a non-pub helper stays callable from
// inside its own module, unqualified or qualified.
#[test]
fn pub_functions_are_callable_from_outside_while_helpers_resolve_inside() {
    let source = "mod math {\n\
        pub fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
        fn twice(n: i64) -> i64 { return add(n, n); }\n\
        pub fn quadruple(n: i64) -> i64 { return twice(twice(n)) + math::twice(0); }\n\
    }\n\
    fn main() -> i64 {\n\
        print(math::add(1, 2));\n\
        print(math::quadruple(3));\n\
        return 0;\n\
    }";
    assert_both("mod-pub-fn", source, "3\n12\n");
}

#[test]
fn a_private_function_is_refused_from_outside_its_module() {
    let error = first_error(
        "mod math {\n\
            fn helper(n: i64) -> i64 { return n + 1; }\n\
            pub fn entry(n: i64) -> i64 { return helper(n); }\n\
        }\n\
        fn main() -> i64 { print(math::helper(1)); return 0; }",
    );
    assert_eq!(error.code, "E3051", "{}", error.message);
    assert!(error.message.contains("math::helper"), "{}", error.message);
    assert!(error.message.contains("private"), "{}", error.message);
}

#[test]
fn nested_inline_modules_qualify_members_and_keep_visibility() {
    let source = "mod a {\n\
        fn secret() -> i64 { return 1; }\n\
        pub mod b {\n\
            pub fn open() -> i64 { return 10; }\n\
            fn hidden() -> i64 { return 2; }\n\
            pub fn both() -> i64 { return open() + hidden() + a::secret(); }\n\
        }\n\
        pub fn top() -> i64 { return b::open(); }\n\
    }\n\
    fn main() -> i64 {\n\
        print(a::b::open());\n\
        print(a::top());\n\
        print(a::b::both());\n\
        return 0;\n\
    }";
    assert_both("mod-nested", source, "10\n10\n13\n");
}

#[test]
fn nested_private_members_and_private_modules_are_refused_from_outside() {
    let hidden = first_error(
        "mod a { pub mod b { fn hidden() -> i64 { return 2; } pub fn open() -> i64 { return 1; } } }\n\
        fn main() -> i64 { print(a::b::hidden()); return 0; }",
    );
    assert_eq!(hidden.code, "E3051", "{}", hidden.message);
    let private_module = first_error(
        "mod a { mod b { pub fn open() -> i64 { return 1; } } }\n\
        fn main() -> i64 { print(a::b::open()); return 0; }",
    );
    assert_eq!(private_module.code, "E3051", "{}", private_module.message);
    // A private member of a nested module is not visible to its parent or to
    // a sibling module; a child module may use the parent's private members.
    let sibling = first_error(
        "mod a { pub mod b { fn hidden() -> i64 { return 2; } } pub mod c { pub fn peek() -> i64 { return a::b::hidden(); } } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(sibling.code, "E3051", "{}", sibling.message);
    let child_reads_parent = "mod a {\n\
        fn secret() -> i64 { return 1; }\n\
        pub mod b { pub fn use_it() -> i64 { return a::secret(); } }\n\
    }\n\
    fn main() -> i64 { print(a::b::use_it()); return 0; }";
    assert_both("mod-child-reads-parent", child_reads_parent, "1\n");
    let parent_of_hidden = first_error(
        "mod a { pub mod b { fn hidden() -> i64 { return 2; } } pub fn peek() -> i64 { return b::hidden(); } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(parent_of_hidden.code, "E3051", "{}", parent_of_hidden.message);
}

// ADR-739: inside a module an unqualified member name resolves to the
// enclosing module first: types, constructors, variants, consts and match arms.
#[test]
fn module_members_resolve_unqualified_inside_their_module() {
    let source = "mod geo {\n\
        pub struct Point { x: i64, y: i64 }\n\
        pub const SCALE: i64 = 3;\n\
        pub enum Shape { Dot(i64), Seg(i64, i64) }\n\
        pub fn make(a: i64, b: i64) -> Point {\n\
            let p: Point = Point(a * SCALE, b);\n\
            return p;\n\
        }\n\
        pub fn origin() -> Shape {\n\
            let s: Shape = Dot(41);\n\
            return s;\n\
        }\n\
        pub fn size(s: Shape) -> i64 {\n\
            match s {\n\
                Dot(v) => { return v; }\n\
                Seg(a, b) => { return a + b; }\n\
            }\n\
        }\n\
        pub fn sum(p: Point) -> i64 { return p.x + p.y; }\n\
    }\n\
    fn main() -> i64 {\n\
        let p: geo::Point = geo::make(2, 5);\n\
        print(p.x);\n\
        print(geo::sum(p));\n\
        let s: geo::Shape = geo::origin();\n\
        print(geo::size(s));\n\
        let t: geo::Shape = geo::Seg(20, 22);\n\
        print(geo::size(t));\n\
        print(geo::SCALE);\n\
        let q: geo::Point = geo::Point(1, 2);\n\
        print(q.y);\n\
        return 0;\n\
    }";
    assert_both("mod-self-resolve", source, "6\n11\n41\n42\n3\n2\n");
}

#[test]
fn private_types_consts_tables_and_variants_are_refused_from_outside() {
    let private_struct = first_error(
        "mod geo { struct Hidden { x: i64 } }\n\
        fn main() -> i64 { let h: geo::Hidden = geo::Hidden(1); return 0; }",
    );
    assert_eq!(private_struct.code, "E3051", "{}", private_struct.message);
    let private_enum = first_error(
        "mod geo { enum Shape { Dot(i64) } }\n\
        fn main() -> i64 { let s: geo::Shape = geo::Dot(1); return 0; }",
    );
    assert_eq!(private_enum.code, "E3051", "{}", private_enum.message);
    let private_const = first_error(
        "mod math { const K: i64 = 5; }\nfn main() -> i64 { print(math::K); return 0; }",
    );
    assert_eq!(private_const.code, "E3051", "{}", private_const.message);
    let private_table = first_error(
        "mod math { const T: [3]i64 = [1, 2, 3]; }\nfn main() -> i64 { print(math::T[0]); return 0; }",
    );
    assert_eq!(private_table.code, "E3051", "{}", private_table.message);
    let private_parameter = first_error(
        "mod geo { struct Hidden { x: i64 } }\n\
        fn take(h: geo::Hidden) -> i64 { return 0; }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(private_parameter.code, "E3051", "{}", private_parameter.message);
    let private_internal = first_error(
        "mod math { fn helper(n: i64) -> i64 { return n + 1; } }\n\
        fn main() -> i64 { let f: fn(i64) -> i64 = math::helper; return 0; }",
    );
    assert_eq!(private_internal.code, "E3051", "{}", private_internal.message);
}

#[test]
fn duplicate_and_colliding_module_paths_are_refused() {
    let duplicate = first_error(
        "mod math { pub fn a() -> i64 { return 1; } }\n\
        mod math { pub fn b() -> i64 { return 2; } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(duplicate.code, "E3052", "{}", duplicate.message);
    assert!(duplicate.message.contains("math"), "{}", duplicate.message);
    let nested_duplicate = first_error(
        "mod a { mod b { fn f() -> i64 { return 1; } } mod b { fn g() -> i64 { return 2; } } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(nested_duplicate.code, "E3052", "{}", nested_duplicate.message);
    assert!(nested_duplicate.message.contains("a::b"), "{}", nested_duplicate.message);
    let function_collision = first_error(
        "fn math() -> i64 { return 1; }\n\
        mod math { pub fn a() -> i64 { return 2; } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(function_collision.code, "E3052", "{}", function_collision.message);
    let struct_collision = first_error(
        "struct geo { x: i64 }\n\
        mod geo { pub fn a() -> i64 { return 2; } }\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(struct_collision.code, "E3052", "{}", struct_collision.message);
}

// Top-level declarations are visible program-wide, so `pub` there is accepted
// and changes nothing.
#[test]
fn top_level_pub_is_accepted_as_a_no_op() {
    let source = "pub fn twice(x: i64) -> i64 { return x * 2; }\n\
        pub struct Pair { a: i64, b: i64 }\n\
        pub const BASE: i64 = 5;\n\
        pub enum Kind { One, Two }\n\
        pub fn main() -> i64 {\n\
            let p: Pair = Pair(BASE, twice(3));\n\
            let k: Kind = One();\n\
            match k { One() => { print(p.a + p.b); } Two() => { print(0); } }\n\
            return 0;\n\
        }";
    assert_both("mod-top-pub", source, "11\n");
}

#[test]
fn pub_requires_a_declaration_after_it() {
    assert_eq!(
        parse_error_code("pub let x: i64 = 1;\nfn main() -> i64 { return 0; }"),
        "E2001"
    );
    assert_eq!(
        parse_error_code("mod m { pub 5 }\nfn main() -> i64 { return 0; }"),
        "E2001"
    );
}

// ---------------------------------------------------------------------------
// M5a-2 (ADR-740): file-based modules (`mod name;`) and `use` aliases.
// ---------------------------------------------------------------------------

/// Write `files` into a scratch folder and run `main` through the compiler
/// binary, answering `(exit code, stdout, stderr)`.
fn run_files(name: &str, files: &[(&str, &str)], main: &str, optimize: bool) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    for (relative, contents) in files {
        let path = folder.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
    }
    let main_path = folder.join(main);
    let mut command = std::process::Command::new(binary());
    command.arg("run").arg(&main_path);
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

fn assert_files_both(name: &str, files: &[(&str, &str)], main: &str, expected: &str) {
    let (code, stdout, stderr) = run_files(&format!("{name}-opt"), files, main, true);
    assert_eq!(code, Some(0), "optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_files(&format!("{name}-raw"), files, main, false);
    assert_eq!(code, Some(0), "unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

/// Run `check --json` on `main` and return the first diagnostic code (or
/// "ok" when the source compiles).
fn check_files_code(name: &str, files: &[(&str, &str)], main: &str) -> String {
    let folder = scratch(name);
    for (relative, contents) in files {
        let path = folder.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
    }
    let main_path = folder.join(main);
    let output = std::process::Command::new(binary())
        .arg("check")
        .arg(&main_path)
        .arg("--json")
        .output()
        .expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if text.contains("\"ok\": true") {
        return "ok".to_string();
    }
    match text.find("\"code\": \"") {
        Some(start) => text[start + 9..].chars().take_while(|c| *c != '"').collect(),
        None => format!("no-code: {text}"),
    }
}

#[test]
fn a_file_module_resolves_beside_its_source() {
    let math = "pub fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
        fn helper(n: i64) -> i64 { return n * 2; }\n\
        pub fn twice(n: i64) -> i64 { return helper(n); }\n";
    let main = "mod math;\n\
        fn main() -> i64 {\n\
            print(math::add(2, 3));\n\
            print(math::twice(4));\n\
            return 0;\n\
        }";
    assert_files_both("file-mod-basic", &[("math.crn", math), ("main.crn", main)], "main.crn", "5\n8\n");
}

#[test]
fn a_file_module_resolves_from_a_directory_mod_crn() {
    let tools = "pub mod deep { pub fn f() -> i64 { return 7; } }\n\
        pub fn g() -> i64 { return deep::f() + 1; }\n";
    let main = "mod tools;\n\
        fn main() -> i64 {\n\
            print(tools::deep::f());\n\
            print(tools::g());\n\
            return 0;\n\
        }";
    assert_files_both(
        "file-mod-dir",
        &[("tools/mod.crn", tools), ("main.crn", main)],
        "main.crn",
        "7\n8\n",
    );
}

#[test]
fn a_file_module_can_nest_inside_an_inline_module() {
    let b = "pub fn open() -> i64 { return 42; }\n";
    // The nested directive is assembled with a placeholder so the test-wiring
    // scanner does not read the sample source as a Rust module declaration.
    let directive = format!("            {} b;\n", "pub mod");
    let main = format!(
        "mod a {{\n{directive}            pub fn top() -> i64 {{ return b::open(); }}\n\
         }}\n\
         fn main() -> i64 {{\n\
             print(a::top());\n\
             print(a::b::open());\n\
             return 0;\n\
         }}"
    );
    assert_files_both("file-mod-nested", &[("b.crn", b), ("main.crn", &main)], "main.crn", "42\n42\n");
}

#[test]
fn a_file_module_keeps_private_members_private() {
    let math = "fn hidden() -> i64 { return 1; }\n\
        pub fn entry() -> i64 { return hidden(); }\n";
    let files = [("math.crn", math), ("main.crn", "mod math;\nfn main() -> i64 { print(math::hidden()); return 0; }")];
    assert_eq!(check_files_code("file-mod-private", &files, "main.crn"), "E3051");
    let ok_main = "mod math;\nfn main() -> i64 { print(math::entry()); return 0; }";
    let files_ok = [("math.crn", math), ("main.crn", ok_main)];
    assert_files_both("file-mod-private-ok", &files_ok, "main.crn", "1\n");
}

#[test]
fn a_missing_or_circular_module_file_is_refused() {
    let missing = [("main.crn", "mod nope;\nfn main() -> i64 { return 0; }")];
    assert_eq!(check_files_code("file-mod-missing", &missing, "main.crn"), "E2001");
    let a = "mod b;\npub fn f() -> i64 { return 1; }\n";
    let b = "mod a;\npub fn g() -> i64 { return 2; }\n";
    let cycle = [("a.crn", a), ("b.crn", b), ("main.crn", "mod a;\nfn main() -> i64 { return 0; }")];
    assert_eq!(check_files_code("file-mod-cycle", &cycle, "main.crn"), "E2001");
}

#[test]
fn use_brings_members_into_scope() {
    let source = "mod math {\n\
        pub fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
        pub const K: i64 = 5;\n\
        pub const T: [3]i64 = [1, 2, 3];\n\
        fn hidden() -> i64 { return 0; }\n\
    }\n\
    use math::add;\n\
    use math::add as plus;\n\
    use math::K;\n\
    use math::T;\n\
    fn main() -> i64 {\n\
        print(add(1, 2));\n\
        print(plus(2, 2));\n\
        print(K);\n\
        print(T[1]);\n\
        return 0;\n\
    }";
    assert_both("use-basic", source, "3\n4\n5\n2\n");
}

#[test]
fn use_aliases_types_constructors_and_variants() {
    let source = "mod geo {\n\
        pub struct Point { x: i64, y: i64 }\n\
        pub enum Shape { Dot(i64) }\n\
        pub fn sum(p: Point) -> i64 { return p.x + p.y; }\n\
    }\n\
    use geo::Point;\n\
    use geo::Shape;\n\
    use geo::Dot;\n\
    fn main() -> i64 {\n\
        let p: Point = Point(3, 4);\n\
        print(geo::sum(p));\n\
        let s: Shape = Dot(41);\n\
        match s { Dot(v) => { print(v); } }\n\
        return 0;\n\
    }";
    assert_both("use-types", source, "7\n41\n");
}

#[test]
fn use_inside_a_module_is_inherited_by_nested_modules() {
    let source = "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        mod app {\n\
            use math::add;\n\
            pub fn run() -> i64 { return add(1, 2); }\n\
            pub mod inner { pub fn deep() -> i64 { return add(10, 20); } }\n\
        }\n\
        fn main() -> i64 {\n\
            print(app::run());\n\
            print(app::inner::deep());\n\
            return 0;\n\
        }";
    assert_both("use-module-scope", source, "3\n30\n");
}

#[test]
fn use_module_alias_qualifies_paths() {
    let source = "mod geo {\n\
        pub struct Point { x: i64 }\n\
        pub fn get(p: Point) -> i64 { return p.x; }\n\
    }\n\
    use geo as g;\n\
    fn main() -> i64 {\n\
        let p: g::Point = g::Point(9);\n\
        print(g::get(p));\n\
        return 0;\n\
    }";
    assert_both("use-module-alias", source, "9\n");
}

#[test]
fn use_diagnostics_cover_privacy_unknown_and_collisions() {
    let private = first_error(
        "mod math { fn hidden() -> i64 { return 0; } pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        use math::hidden;\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(private.code, "E3051", "{}", private.message);
    let unknown = first_error(
        "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        use math::nope;\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(unknown.code, "E3007", "{}", unknown.message);
    assert!(unknown.message.contains("math::nope"), "{}", unknown.message);
    let duplicate = first_error(
        "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } pub fn sub(a: i64, b: i64) -> i64 { return a - b; } }\n\
        use math::add;\n\
        use math::sub as add;\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(duplicate.code, "E3006", "{}", duplicate.message);
    let collision = first_error(
        "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
        use math::add;\n\
        fn main() -> i64 { return 0; }",
    );
    assert_eq!(collision.code, "E3006", "{}", collision.message);
}

#[test]
fn a_local_binding_shadows_a_use_alias() {
    let source = "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        use math::add;\n\
        fn main() -> i64 {\n\
            let add: i64 = 5;\n\
            print(add);\n\
            return 0;\n\
        }";
    assert_both("use-shadow", source, "5\n");
}

#[test]
fn a_use_is_scoped_to_its_module() {
    let error = first_error(
        "mod math { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
        mod app { use math::add; pub fn run() -> i64 { return add(1, 2); } }\n\
        fn main() -> i64 { print(add(1, 2)); return 0; }",
    );
    assert_eq!(error.code, "E3003", "{}", error.message);
}

#[test]
fn pub_use_is_not_supported_yet() {
    assert_eq!(
        parse_error_code("mod m { pub use math::add; }\nfn main() -> i64 { return 0; }"),
        "E2001"
    );
}
