//! P7: the canonical formatter (ADR-390, ADR-414).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-fmt-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn collect(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "crn") {
            out.push(path);
        }
    }
}

/// Every Cairn source the project ships: library, examples, specs, benchmarks.
fn corpus() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for part in ["lib", "examples", "benchmarks", "parity/specs"] {
        collect(&root().join(part), &mut files);
    }
    files.sort();
    files
}

#[test]
fn formatting_is_idempotent_across_the_corpus() {
    let files = corpus();
    assert!(files.len() >= 50, "the corpus shrank to {} files", files.len());
    for path in files {
        let source = std::fs::read_to_string(&path).unwrap();
        let shown = path.to_string_lossy().into_owned();
        let once = cairn_rs::format::format_source(&source, &shown)
            .unwrap_or_else(|error| panic!("{}: {}", shown, error.render(None)));
        let twice = cairn_rs::format::format_source(&once, &shown).unwrap();
        assert_eq!(once, twice, "{} is not idempotent", shown);
        assert!(once.ends_with('\n'), "{} lost its final newline", shown);
        assert!(!once.contains('\r'), "{} kept a carriage return", shown);
    }
}

#[test]
fn formatting_preserves_the_compiled_image() {
    // Whitespace cannot change the generated code or data. Canonical layout
    // rewrites line breaks, and a named runtime trap message records its
    // source line (ADR-743), so reformatting may change the line numbers
    // inside trap messages; the image keeps its size, its code size, its data
    // label layout, its fixups and its writable state. Prove it on the first
    // sources that compile on their own; fragments are measured by the
    // idempotence test.
    let mut checked = 0;
    for path in corpus() {
        let source = std::fs::read_to_string(&path).unwrap();
        let shown = path.to_string_lossy().into_owned();
        let Ok(original) = cairn_rs::builder::compile_source(&source, &shown, true) else {
            continue;
        };
        let formatted = cairn_rs::format::format_source(&source, &shown).unwrap();
        let reformatted = cairn_rs::builder::compile_source(&formatted, &shown, true).unwrap();
        assert_eq!(original.image.len(), reformatted.image.len(),
                   "{} changed image size", shown);
        assert_eq!(original.artifact.text.len(), reformatted.artifact.text.len(),
                   "{} changed code size", shown);
        let labels = |build: &cairn_rs::builder::Build| -> Vec<String> {
            build.artifact.rodata.labels.keys().cloned().collect()
        };
        assert_eq!(labels(&original), labels(&reformatted),
                   "{} changed its data label layout", shown);
        assert_eq!(original.artifact.writable, reformatted.artifact.writable,
                   "{} changed writable data", shown);
        assert_eq!(original.artifact.writable_size, reformatted.artifact.writable_size,
                   "{} changed writable size", shown);
        assert_eq!(original.artifact.fixups.len(), reformatted.artifact.fixups.len(),
                   "{} changed its fixups", shown);
        checked += 1;
        if checked == 8 {
            break;
        }
    }
    assert_eq!(checked, 8, "only {} corpus programs compiled", checked);
}

#[test]
fn formatting_only_moves_the_line_numbers_in_trap_messages() {
    // Reformatting a one-line program into the canonical multi-line layout
    // keeps the single-digit line count, so the named trap message (ADR-743)
    // keeps its length: the generated code is byte-identical and both images
    // print the same result.
    let source = "fn main() -> i64 { var a: [3]i64 = [1, 2, 3]; var i: i64 = 1; print(a[i]); return 0; }";
    let formatted = cairn_rs::format::format_source(source, "sample.crn").unwrap();
    let original = cairn_rs::builder::compile_source(source, "sample.crn", true).unwrap();
    let reformatted = cairn_rs::builder::compile_source(&formatted, "sample.crn", true).unwrap();
    assert_eq!(original.artifact.text, reformatted.artifact.text,
               "formatting must not change the generated code");
    assert_eq!(original.image.len(), reformatted.image.len());
    let mut outputs = Vec::new();
    for (index, image) in [&original.image, &reformatted.image].iter().enumerate() {
        let folder = scratch(&format!("traps{index}"));
        let exe = folder.join(if cfg!(windows) { "prog.exe" } else { "prog" });
        std::fs::write(&exe, image).unwrap();
        let output = std::process::Command::new(&exe).output().unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        outputs.push((output.status.code(), String::from_utf8_lossy(&output.stdout).into_owned()));
    }
    assert_eq!(outputs[0], outputs[1], "formatting changed program behaviour");
    assert_eq!(outputs[0], (Some(0), String::from("2\n")));
}

#[test]
fn format_produces_one_canonical_layout() {
    let input = "fn main()->i64{let x:i64=1+2;if x>2{print(x);}else{print(0);}return 0;}";
    let expected = "\
fn main() -> i64 {
    let x: i64 = 1 + 2;
    if x > 2 {
        print(x);
    } else {
        print(0);
    }
    return 0;
}
";
    assert_eq!(cairn_rs::format::format_source(input, "sample.crn").unwrap(), expected);
}

#[test]
fn format_keeps_every_comment_in_order() {
    let input = "\
// head
fn main() -> i64 {   // entry
let x:i64=1;// one
// between
return x; // two
}
";
    let expected = "\
// head
fn main() -> i64 {
    // entry
    let x: i64 = 1;
    // one
    // between
    return x;
    // two
}
";
    let formatted = cairn_rs::format::format_source(input, "comments.crn").unwrap();
    assert_eq!(formatted, expected);
    assert_eq!(formatted.matches("//").count(), 5, "a comment was lost");
}

#[test]
fn format_keeps_a_struct_literal_on_one_line() {
    let input = "struct P{x:i64,y:i64}\nfn main()->i64{var p:P=P{x:1,y:2};return p.x;}";
    let expected = "\
struct P {
    x: i64,
    y: i64
}

fn main() -> i64 {
    var p: P = P { x: 1, y: 2 };
    return p.x;
}
";
    assert_eq!(cairn_rs::format::format_source(input, "literal.crn").unwrap(), expected);
}

#[test]
fn format_escapes_strings_and_byte_literals() {
    let input = "fn main() -> i64 { let s: []u8 = b\"a\\tb\"; print_str(s); return 0; }";
    let formatted = cairn_rs::format::format_source(input, "literal-bytes.crn").unwrap();
    assert!(formatted.contains("b\"a\\tb\""), "escapes were lost: {}", formatted);
    let again = cairn_rs::format::format_source(&formatted, "literal-bytes.crn").unwrap();
    assert_eq!(formatted, again);
}

#[test]
fn fmt_check_and_write_modes_agree_with_the_library() {
    let folder = scratch("cli");
    let path = folder.join("program.crn");
    let source = "fn main()->i64{print(1);return 0;}\n";
    std::fs::write(&path, source).unwrap();

    let check = |path: &Path| {
        std::process::Command::new(binary())
            .arg("fmt").arg(path).arg("--check")
            .output().expect("build the Rust binary before running this test")
    };
    assert_eq!(check(&path).status.code(), Some(1), "a loose layout must fail --check");

    let write = std::process::Command::new(binary())
        .arg("fmt").arg(&path).arg("--write")
        .output().unwrap();
    assert!(write.status.success());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        cairn_rs::format::format_source(source, "program.crn").unwrap()
    );
    assert_eq!(check(&path).status.code(), Some(0), "the written file must be canonical");
    let _ = std::fs::remove_dir_all(&folder);
}