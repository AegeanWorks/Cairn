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
