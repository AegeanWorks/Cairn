//! M5b: package manifests (`cairn.toml`) and local path dependencies (ADR-741).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-packages-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn write_project(folder: &PathBuf, files: &[(&str, &str)]) {
    for (relative, contents) in files {
        let path = folder.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, contents).unwrap();
    }
}

fn run_output(name: &str, files: &[(&str, &str)], main: &str, optimize: bool) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    write_project(&folder, files);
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

fn assert_both(name: &str, files: &[(&str, &str)], main: &str, expected: &str) {
    let (code, stdout, stderr) = run_output(&format!("{name}-opt"), files, main, true);
    assert_eq!(code, Some(0), "optimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} optimised");
    let (code, stdout, stderr) = run_output(&format!("{name}-raw"), files, main, false);
    assert_eq!(code, Some(0), "unoptimised stderr: {stderr}");
    assert_eq!(stdout, expected, "{name} unoptimised");
}

fn first_error(name: &str, files: &[(&str, &str)], main: &str) -> (String, String) {
    let folder = scratch(name);
    write_project(&folder, files);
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
        return ("ok".to_string(), text);
    }
    let code = match text.find("\"code\": \"") {
        Some(start) => text[start + 9..].chars().take_while(|c| *c != '"').collect(),
        None => format!("no-code: {text}"),
    };
    let message = match text.find("\"message\": \"") {
        Some(start) => text[start + 12..].chars().take_while(|c| *c != '"').collect(),
        None => String::new(),
    };
    (code, message)
}

const MATH_CARGO: &str = "[package]\nname = \"mathlib\"\nversion = \"0.1.0\"\n";
const MATH_SOURCE: &str = "fn secret() -> i64 { return 99; }\n\
    pub fn add(a: i64, b: i64) -> i64 { return a + b; }\n\
    pub fn twice(n: i64) -> i64 { return add(n, n) + 0 * secret(); }\n";
const APP_CARGO: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
    [dependencies]\nmathlib = { path = \"../mathlib\" }\n";

#[test]
fn a_local_path_dependency_is_available_as_a_module() {
    let files = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", MATH_SOURCE),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "use mathlib::add;\n\
            fn main() -> i64 {\n\
                print(mathlib::add(2, 3));\n\
                print(add(4, 5));\n\
                print(mathlib::twice(6));\n\
                return 0;\n\
            }"),
    ];
    assert_both("pkg-local", &files, "app/main.crn", "5\n9\n12\n");
}

#[test]
fn a_dependency_keeps_its_private_members_private() {
    let files = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", MATH_SOURCE),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "fn main() -> i64 { print(mathlib::secret()); return 0; }"),
    ];
    let (code, message) = first_error("pkg-private", &files, "app/main.crn");
    assert_eq!(code, "E3051", "{message}");
    assert!(message.contains("mathlib::secret"), "{message}");
}

#[test]
fn transitive_dependencies_resolve() {
    let base_cargo = "[package]\nname = \"base\"\nversion = \"0.1.0\"\n";
    let base_source = "pub fn inc(v: i64) -> i64 { return v + 1; }\n";
    let mid_cargo = "[package]\nname = \"mid\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\nbase = { path = \"../base\" }\n";
    let mid_source = "use base::inc;\n\
        fn step(v: i64) -> i64 { return inc(v); }\n\
        pub fn twice_inc(v: i64) -> i64 { return step(step(v)); }\n";
    let app_cargo = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\nmid = { path = \"../mid\" }\nbase = { path = \"../base\" }\n";
    let files = [
        ("base/cairn.toml", base_cargo),
        ("base/base.crn", base_source),
        ("mid/cairn.toml", mid_cargo),
        ("mid/mid.crn", mid_source),
        ("app/cairn.toml", app_cargo),
        ("app/main.crn", "fn main() -> i64 {\n\
            print(mid::twice_inc(10));\n\
            print(base::inc(1));\n\
            return 0;\n\
        }"),
    ];
    assert_both("pkg-transitive", &files, "app/main.crn", "12\n2\n");
}

#[test]
fn a_dependency_can_have_file_modules_and_relative_sources() {
    let math_cargo = "[package]\nname = \"mathlib\"\nversion = \"0.1.0\"\n";
    let math_source = "pub mod inner;\n\
        pub fn combined() -> i64 { return inner::value() + 1; }\n";
    let inner_source = "pub fn value() -> i64 { return 41; }\n";
    let files = [
        ("mathlib/cairn.toml", math_cargo),
        ("mathlib/mathlib.crn", math_source),
        ("mathlib/inner.crn", inner_source),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "fn main() -> i64 {\n\
            print(mathlib::inner::value());\n\
            print(mathlib::combined());\n\
            return 0;\n\
        }"),
    ];
    assert_both("pkg-file-module", &files, "app/main.crn", "41\n42\n");
}

#[test]
fn manifest_and_dependency_errors_report_e2007() {
    let app = ("app/cairn.toml", APP_CARGO);
    let main = ("app/main.crn", "fn main() -> i64 { return 0; }");
    // Missing dependency directory.
    let (code, message) = first_error("pkg-missing-dir", &[app, main], "app/main.crn");
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("../mathlib"), "{message}");
    // Dependency without a manifest.
    let (code, message) = first_error(
        "pkg-missing-manifest",
        &[app, main, ("mathlib/mathlib.crn", MATH_SOURCE)],
        "app/main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("cairn.toml"), "{message}");
    // Dependency without its root source file.
    let (code, message) = first_error(
        "pkg-missing-root",
        &[app, main, ("mathlib/cairn.toml", MATH_CARGO)],
        "app/main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("mathlib.crn"), "{message}");
    // Dependency package name mismatch.
    let wrong_name = "[package]\nname = \"other\"\nversion = \"0.1.0\"\n";
    let (code, message) = first_error(
        "pkg-name-mismatch",
        &[app, main, ("mathlib/cairn.toml", wrong_name), ("mathlib/mathlib.crn", MATH_SOURCE)],
        "app/main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("other"), "{message}");
    // Version pin mismatch.
    let pinned = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\nmathlib = { path = \"../mathlib\", version = \"9.9.9\" }\n";
    let (code, message) = first_error(
        "pkg-version-mismatch",
        &[("app/cairn.toml", pinned), main, ("mathlib/cairn.toml", MATH_CARGO), ("mathlib/mathlib.crn", MATH_SOURCE)],
        "app/main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("9.9.9"), "{message}");
}

#[test]
fn a_dependency_cycle_and_malformed_manifests_report_e2007() {
    let a_cargo = "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\nb = { path = \"../b\" }\n";
    let b_cargo = "[package]\nname = \"b\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\na = { path = \"../a\" }\n";
    let app_cargo = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\na = { path = \"../a\" }\n";
    let files = [
        ("a/cairn.toml", a_cargo),
        ("a/a.crn", "pub fn f() -> i64 { return 1; }\n"),
        ("b/cairn.toml", b_cargo),
        ("b/b.crn", "pub fn g() -> i64 { return 2; }\n"),
        ("app/cairn.toml", app_cargo),
        ("app/main.crn", "fn main() -> i64 { return 0; }"),
    ];
    let (code, message) = first_error("pkg-cycle", &files, "app/main.crn");
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("cycle") || message.contains("circular"), "{message}");

    // A manifest without [package]/version.
    let no_version = "[package]\nname = \"app\"\n";
    let (code, message) = first_error(
        "pkg-no-version",
        &[("cairn.toml", no_version), ("main.crn", "fn main() -> i64 { return 0; }")],
        "main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("version"), "{message}");
    // A malformed dependency line.
    let bad_line = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
        [dependencies]\nmathlib = \"../mathlib\"\n";
    let (code, message) = first_error(
        "pkg-bad-line",
        &[("cairn.toml", bad_line), ("main.crn", "fn main() -> i64 { return 0; }")],
        "main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    // An unknown section.
    let bad_section = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[scripts]\nbuild = \"x\"\n";
    let (code, message) = first_error(
        "pkg-bad-section",
        &[("cairn.toml", bad_section), ("main.crn", "fn main() -> i64 { return 0; }")],
        "main.crn",
    );
    assert_eq!(code, "E2007", "{message}");
    assert!(message.contains("scripts") || message.contains("unknown"), "{message}");
}

#[test]
fn a_dependency_module_name_must_not_collide_with_a_local_module() {
    let files = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", MATH_SOURCE),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "mod mathlib { pub fn add(a: i64, b: i64) -> i64 { return a + b; } }\n\
            fn main() -> i64 { print(mathlib::add(1, 2)); return 0; }"),
    ];
    let (code, message) = first_error("pkg-collide", &files, "app/main.crn");
    assert_eq!(code, "E3052", "{message}");
}

#[test]
fn a_program_without_a_manifest_is_unaffected() {
    let files = [("main.crn", "fn main() -> i64 { print(7); return 0; }")];
    assert_both("pkg-no-manifest", &files, "main.crn", "7\n");
    // A manifest without dependencies is accepted and changes nothing.
    let files = [
        ("cairn.toml", "[package]\nname = \"solo\"\nversion = \"0.1.0\"\n"),
        ("main.crn", "fn main() -> i64 { print(8); return 0; }"),
    ];
    assert_both("pkg-no-deps", &files, "main.crn", "8\n");
}

#[test]
fn a_dependency_source_is_checked_in_its_own_module() {
    // A dependency body is type-checked inside `mod name { ... }`: a call to an
    // undeclared helper reports E3003.
    let files_missing = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", "pub fn f() -> i64 { return helper_missing(); }\n"),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "fn main() -> i64 { print(mathlib::f()); return 0; }"),
    ];
    let (code, message) = first_error("pkg-missing-helper", &files_missing, "app/main.crn");
    assert_eq!(code, "E3003", "{message}");
    assert!(message.contains("helper_missing"), "{message}");
    // The wrapping module follows the ordinary module scope chain, so a
    // top-level declaration of the including package is visible inside it.
    let files_visible = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", "pub fn f() -> i64 { return helper_from_app(); }\n"),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "fn helper_from_app() -> i64 { return 1; }\n\
            fn main() -> i64 { print(mathlib::f()); return 0; }"),
    ];
    assert_both("pkg-outer-visible", &files_visible, "app/main.crn", "1\n");
}

#[test]
fn a_package_build_is_deterministic() {
    let files = [
        ("mathlib/cairn.toml", MATH_CARGO),
        ("mathlib/mathlib.crn", MATH_SOURCE),
        ("app/cairn.toml", APP_CARGO),
        ("app/main.crn", "fn main() -> i64 { print(mathlib::twice(3)); return 0; }"),
    ];
    let folder = scratch("pkg-deterministic");
    write_project(&folder, &files);
    let main_path = folder.join("app").join("main.crn");
    let first = folder.join("first.exe");
    let second = folder.join("second.exe");
    for output in [&first, &second] {
        let built = std::process::Command::new(binary())
            .arg("build").arg(&main_path).arg("-o").arg(output)
            .output().expect("cairn build runs");
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    }
    let a = std::fs::read(&first).unwrap();
    let b = std::fs::read(&second).unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(a, b, "two builds of the same package must produce identical bytes");
}

// ADR-749: the package CLI (`cairn-rs package new NAME [--dir DIR]`,
// `cairn-rs package list [PATH]`).
fn run_package(name: &str, files: &[(&str, &str)], cwd: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    write_project(&folder, files);
    let output = std::process::Command::new(binary())
        .arg("package")
        .args(args)
        .current_dir(folder.join(cwd))
        .output()
        .expect("build the Rust binary before running this test");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn package_new_scaffolds_a_buildable_package() {
    let folder = scratch("pkg-new");
    std::fs::create_dir_all(folder.join("parent")).unwrap();
    let output = std::process::Command::new(binary())
        .arg("package").arg("new").arg("hello_pkg")
        .current_dir(folder.join("parent"))
        .output()
        .expect("build the Rust binary before running this test");
    assert_eq!(output.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let created = folder.join("parent").join("hello_pkg");
    let manifest = std::fs::read_to_string(created.join("cairn.toml")).expect("cairn.toml");
    assert_eq!(
        manifest,
        "[package]\nname = \"hello_pkg\"\nversion = \"0.1.0\"\n"
    );
    let root = std::fs::read_to_string(created.join("hello_pkg.crn")).expect("hello_pkg.crn");
    assert_eq!(root, "pub fn greeting() -> i64 {\n    return 42;\n}\n");
    let main = std::fs::read_to_string(created.join("main.crn")).expect("main.crn");
    assert_eq!(
        main,
        "import \"hello_pkg.crn\";\n\nfn main() -> i64 {\n    print(greeting());\n    return 0;\n}\n"
    );
    let run = std::process::Command::new(binary())
        .arg("run").arg("main.crn")
        .current_dir(&created)
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    let check = std::process::Command::new(binary())
        .arg("check").arg("main.crn").arg("--json")
        .current_dir(&created)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&check.stdout).contains("\"ok\": true"));
    // Running again refuses to overwrite without --force.
    let again = std::process::Command::new(binary())
        .arg("package").arg("new").arg("hello_pkg")
        .current_dir(folder.join("parent"))
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(2), "a second new without --force exits 2");
    let stderr = String::from_utf8_lossy(&again.stderr);
    assert!(stderr.contains("already exists"), "{stderr}");
    assert!(stderr.contains("  fix: "), "{stderr}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn package_new_honours_dir_and_force() {
    let folder = scratch("pkg-new-force");
    std::fs::create_dir_all(folder.join("workspace")).unwrap();
    let first = std::process::Command::new(binary())
        .arg("package").arg("new").arg("demo").arg("--dir").arg("workspace")
        .current_dir(&folder)
        .output()
        .unwrap();
    assert_eq!(first.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&first.stderr));
    let created = folder.join("workspace").join("demo");
    assert!(created.join("cairn.toml").is_file());
    std::fs::write(created.join("notes.txt"), "keep me").unwrap();
    let second = std::process::Command::new(binary())
        .arg("package").arg("new").arg("demo").arg("--dir").arg("workspace").arg("--force")
        .current_dir(&folder)
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&second.stderr));
    assert_eq!(std::fs::read_to_string(created.join("notes.txt")).unwrap(), "keep me");
    assert_eq!(std::fs::read_to_string(created.join("demo.crn")).unwrap(),
        "pub fn greeting() -> i64 {\n    return 42;\n}\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn package_new_rejects_bad_names_with_usage_exit() {
    for (name, label) in [
        ("1bad", "digit"),
        ("bad name", "space"),
        ("fn", "keyword"),
        ("", "empty"),
        ("a-b", "hyphen"),
    ] {
        let folder = scratch(&format!("pkg-new-bad-{}", label));
        let output = std::process::Command::new(binary())
            .arg("package").arg("new").arg(name)
            .current_dir(&folder)
            .output()
            .expect("build the Rust binary before running this test");
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(output.status.code(), Some(2), "{label}: {}", String::from_utf8_lossy(&output.stderr));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("E2007"), "{label}: {stderr}");
        assert!(stderr.contains("  fix: "), "{label}: {stderr}");
    }
    let missing = std::process::Command::new(binary())
        .args(["package", "new"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing package name"));
    let unknown = std::process::Command::new(binary())
        .args(["package", "frobnicate"])
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown package subcommand"));
}

#[test]
fn package_list_prints_manifest_and_dependency_closure() {
    let base = "[package]\nname = \"base\"\nversion = \"0.2.0\"\n";
    let mid_cargo = "[package]\nname = \"mid\"\nversion = \"0.1.0\"\n\n[dependencies]\nbase = { path = \"../base\" }\n";
    let app_cargo = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nmid = { path = \"../mid\" }\n";
    let files = [
        ("base/cairn.toml", base),
        ("base/base.crn", "pub fn inc(v: i64) -> i64 { return v + 1; }\n"),
        ("mid/cairn.toml", mid_cargo),
        ("mid/mid.crn", "pub fn step(v: i64) -> i64 { return base::inc(v); }\n"),
        ("app/cairn.toml", app_cargo),
        ("app/main.crn", "fn main() -> i64 { return 0; }\n"),
    ];
    let (code, stdout, stderr) = run_package("pkg-list", &files, "app", &["list"]);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert_eq!(
        stdout,
        "name: app\nversion: 0.1.0\ndependencies:\n  base 0.2.0\n  mid 0.1.0\n",
        "package list prints dependency-first closure"
    );
    let (code, stdout, stderr) = run_package("pkg-list-dir", &files, ".", &["list", "app"]);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    assert!(stdout.starts_with("name: app\nversion: 0.1.0\ndependencies:\n  base 0.2.0\n  mid 0.1.0\n"), "{stdout}");
    // A directory without a manifest is a usage error.
    let (code, _stdout, stderr) = run_package("pkg-list-none", &files, "base", &["list", ".."]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("cairn.toml") && stderr.contains("  fix: "), "{stderr}");
    let folder = scratch("pkg-list-missing");
    let output = std::process::Command::new(binary())
        .arg("package").arg("list").arg(&folder)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cairn.toml") && stderr.contains("  fix: "), "{stderr}");
}

#[test]
fn package_list_reports_a_broken_dependency_as_e2007() {
    let app = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nmissing = { path = \"../missing\" }\n";
    let files = [
        ("app/cairn.toml", app),
        ("app/main.crn", "fn main() -> i64 { return 0; }\n"),
    ];
    let (code, _stdout, stderr) = run_package("pkg-list-broken", &files, "app", &["list"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("E2007"), "{stderr}");
    assert!(stderr.contains("missing") && stderr.contains("  fix: "), "{stderr}");
}
