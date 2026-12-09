//! P7: the build certificate (ADR-390) - SHA-256 vectors, the `certify`
//! command, and the certificate carried by `bootstrap/manifest.json`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-cert-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn certify(arguments: &[String]) -> String {
    let output = Command::new(binary())
        .arg("certify")
        .args(arguments)
        .output()
        .expect("build the Rust binary before running this test");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The value after `"key":` in a JSON object: a quoted string or a number.
fn value_after<'a>(text: &'a str, key: &str) -> &'a str {
    let pattern = format!("\"{}\":", key);
    let at = text.find(&pattern).unwrap_or_else(|| panic!("no key {} in:\n{}", key, text));
    let rest = text[at + pattern.len()..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        &stripped[..stripped.find('"').unwrap()]
    } else {
        let end = rest.find(|ch: char| !ch.is_ascii_digit() && ch != '-').unwrap_or(rest.len());
        &rest[..end]
    }
}

#[test]
fn sha256_matches_the_published_vectors() {
    use cairn_rs::certify::sha256_hex;
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // 56 bytes: the padding boundary where the length field needs a new block.
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        sha256_hex(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn test_totals_sum_every_result_line() {
    use cairn_rs::certify::test_totals;
    let log = "\
running 3 tests
test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out
";
    assert_eq!(test_totals(log), (5, 1, 1, 3));
    assert_eq!(test_totals("no results here"), (0, 0, 0, 0));
}

#[test]
fn certificate_records_source_output_and_tests() {
    let folder = scratch("record");
    std::fs::create_dir_all(folder.join("rust").join("src")).unwrap();
    std::fs::write(folder.join("rust").join("Cargo.toml"), "[package]\nname = \"fake\"\n").unwrap();
    std::fs::write(folder.join("rust").join("src").join("lib.rs"), "pub fn one() -> i64 { 1 }\n").unwrap();
    std::fs::write(folder.join("seed.exe"), b"MZ fake seed bytes").unwrap();
    std::fs::write(
        folder.join("tests.log"),
        "test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n",
    )
    .unwrap();

    let arguments = vec![
        "--root".to_string(),
        folder.to_string_lossy().into_owned(),
        "--output".to_string(),
        folder.join("seed.exe").to_string_lossy().into_owned(),
        "--tests".to_string(),
        folder.join("tests.log").to_string_lossy().into_owned(),
    ];
    let first = certify(&arguments);
    let second = certify(&arguments);
    assert_eq!(first, second, "the certificate must be deterministic");

    assert_eq!(value_after(&first, "files"), "2");
    let output_block = &first[first.find("\"output\"").expect("output block")..];
    assert_eq!(value_after(output_block, "path"), "seed.exe");
    assert_eq!(
        value_after(output_block, "sha256"),
        cairn_rs::certify::sha256_hex(b"MZ fake seed bytes")
    );
    assert_eq!(value_after(&first, "passed"), "2");
    assert_eq!(value_after(&first, "failed"), "0");
    assert_eq!(value_after(&first, "ignored"), "1");
    assert_eq!(value_after(&first, "suite"), "cargo test");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn source_digest_follows_content_and_file_count() {
    let folder = scratch("source");
    std::fs::create_dir_all(folder.join("rust").join("src")).unwrap();
    std::fs::write(folder.join("rust").join("Cargo.toml"), "[package]\n").unwrap();
    std::fs::write(folder.join("rust").join("src").join("a.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(folder.join("seed.exe"), b"seed").unwrap();
    let arguments = vec![
        "--root".to_string(),
        folder.to_string_lossy().into_owned(),
        "--output".to_string(),
        folder.join("seed.exe").to_string_lossy().into_owned(),
    ];
    let before = certify(&arguments);
    std::fs::write(folder.join("rust").join("src").join("a.rs"), "pub fn a() { }\n").unwrap();
    let edited = certify(&arguments);
    assert_ne!(value_after(&before, "sha256"), value_after(&edited, "sha256"));

    std::fs::write(folder.join("rust").join("src").join("b.rs"), "pub fn b() {}\n").unwrap();
    let added = certify(&arguments);
    assert_eq!(value_after(&before, "files"), "2");
    assert_eq!(value_after(&added, "files"), "3");
    assert_ne!(value_after(&edited, "sha256"), value_after(&added, "sha256"));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn certified_flags_match_cargo_toml() {
    use cairn_rs::certify;
    let toml = std::fs::read_to_string(root().join("rust").join("Cargo.toml")).unwrap();
    assert!(toml.contains(&format!("edition = \"{}\"", certify::EDITION)), "edition drift");
    assert!(toml.contains(&format!("lto = \"{}\"", certify::LTO)), "lto drift");
    assert!(
        toml.contains(&format!("codegen-units = {}", certify::CODE_GEN_UNITS)),
        "codegen-units drift"
    );
    assert!(toml.contains(&format!("panic = \"{}\"", certify::PANIC)), "panic drift");
}

#[test]
fn bootstrap_manifest_carries_a_matching_certificate() {
    let text = std::fs::read_to_string(root().join("bootstrap").join("manifest.json")).unwrap();
    let start = text.find("\"certificate\"").expect("the manifest must carry a certificate");
    let certificate = &text[start..];

    let output_block = &certificate[certificate.find("\"output\"").expect("output block")..];
    assert_eq!(value_after(output_block, "path"), value_after(&text[..start], "path"));
    assert_eq!(value_after(output_block, "sha256"), value_after(&text[..start], "sha256"));
    assert_eq!(value_after(output_block, "bytes"), value_after(&text[..start], "bytes"));
    assert_eq!(value_after(certificate, "version"), value_after(&text[..start], "version"));
    assert_eq!(value_after(certificate, "language_version"), value_after(&text[..start], "language_version"));
    assert_eq!(value_after(certificate, "format"), "PE32+ console");
    assert_eq!(value_after(certificate, "toolchain"), "stable-x86_64-pc-windows-gnu");
    assert_eq!(value_after(certificate, "failed"), "0");

    let files: usize = value_after(certificate, "files").parse().unwrap();
    assert!(files >= 20, "the source digest must cover the compiler sources");
    let sha = value_after(output_block, "sha256");
    assert_eq!(sha.len(), 64, "a certificate digest is 64 hex characters");
    assert!(sha.chars().all(|ch| ch.is_ascii_hexdigit()));
}