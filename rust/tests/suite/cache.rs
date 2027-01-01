//! P7: the incremental build cache (ADR-424).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-cache-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn build(source: &Path, out: &Path, cache: &Path, extra: &[&str]) -> String {
    let mut command = std::process::Command::new(binary());
    command.arg("build").arg(source).arg("-o").arg(out)
        .arg("--cache").arg(cache).arg("--json").args(extra);
    let output = command.output().expect("build the Rust binary before running this test");
    assert!(output.status.success(), "build failed: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_second_build_is_a_cache_hit() {
    let folder = scratch("hit");
    let cache = folder.join("cache");
    let source = root().join("examples").join("hello.crn");
    let first = build(&source, &folder.join("one.exe"), &cache, &[]);
    let second = build(&source, &folder.join("two.exe"), &cache, &[]);
    assert!(first.contains("\"cached\": false"), "first build: {first}");
    assert!(second.contains("\"cached\": true"), "second build: {second}");
    assert_eq!(std::fs::read(folder.join("one.exe")).unwrap(),
               std::fs::read(folder.join("two.exe")).unwrap());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_changed_source_invalidates_the_entry() {
    let folder = scratch("edit");
    let cache = folder.join("cache");
    let source = folder.join("program.crn");
    std::fs::write(&source, "fn main() -> i64 { print(1); return 0; }\n").unwrap();
    assert!(build(&source, &folder.join("a.exe"), &cache, &[]).contains("\"cached\": false"));
    assert!(build(&source, &folder.join("b.exe"), &cache, &[]).contains("\"cached\": true"));
    std::fs::write(&source, "fn main() -> i64 { print(2); return 0; }\n").unwrap();
    assert!(build(&source, &folder.join("c.exe"), &cache, &[]).contains("\"cached\": false"));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_changed_target_uses_a_different_entry() {
    let folder = scratch("target");
    let cache = folder.join("cache");
    let source = folder.join("program.crn");
    std::fs::write(&source, "fn main() -> i64 { print(3); return 0; }\n").unwrap();
    assert!(build(&source, &folder.join("win.exe"), &cache, &[]).contains("\"cached\": false"));
    let linux = build(&source, &folder.join("linux"), &cache, &["--target", "linux"]);
    assert!(linux.contains("\"cached\": false"), "linux build: {linux}");
    assert_eq!(&std::fs::read(folder.join("linux")).unwrap()[..4], b"\x7fELF");
    let again = build(&source, &folder.join("linux2"), &cache, &["--target", "linux"]);
    assert!(again.contains("\"cached\": true"), "linux rebuild: {again}");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_changed_import_invalidates_the_entry() {
    let folder = scratch("import");
    let cache = folder.join("cache");
    let source = folder.join("program.crn");
    let library = folder.join("library.crn");
    std::fs::write(&source, "import \"library.crn\";\nfn main() -> i64 { print(answer()); return 0; }\n").unwrap();
    std::fs::write(&library, "fn answer() -> i64 { return 1; }\n").unwrap();
    assert!(build(&source, &folder.join("a.exe"), &cache, &[]).contains("\"cached\": false"));
    assert!(build(&source, &folder.join("b.exe"), &cache, &[]).contains("\"cached\": true"));
    std::fs::write(&library, "fn answer() -> i64 { return 2; }\n").unwrap();
    let edited = build(&source, &folder.join("c.exe"), &cache, &[]);
    assert!(edited.contains("\"cached\": false"), "stale image after an import changed: {edited}");
    assert_ne!(std::fs::read(folder.join("a.exe")).unwrap(),
               std::fs::read(folder.join("c.exe")).unwrap());
    let _ = std::fs::remove_dir_all(&folder);
}
