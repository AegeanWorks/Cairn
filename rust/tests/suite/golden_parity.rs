//! Rust-only verification against frozen reference-output hashes.
//!
//! `parity/golden.sha256` was captured once from the Python compiler after the Rust
//! implementation was proven byte-identical over the whole corpus. This test regenerates
//! every canonical dump with the Rust binary and compares SHA-256 digests; no Python
//! process is involved in ongoing verification.

use crate::common::sha256;
use std::path::{Path, PathBuf};
use std::process::Command;

const REJECTED: &[&str] = &[
    "let x: i64 = 9223372036854775809;",
    "fn main() -> u128 { return 0; }",
    "fn main() -> i64 { 1; return 0; }",
    "fn main() -> i64 { return 0 }",
    "fn main() -> i64 { for i in 0 10 { } return 0; }",
    "fn main() -> i64 { var a: [4]i64 = [0; n]; return 0; }",
    "fn main() -> i64 { return -9223372036854775808; }",
    "let caf\u{e9}: i64 = 1;",
    "print_str(\"bad\\q\");",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() {
        return base;
    }
    base.with_extension("exe")
}

/// The checkout the manifest was frozen in. The JSON envelopes print the absolute
/// source path, so their digests cover this root.
const FROZEN_ROOT: &str = r"E:\CodingWorkspace\ProgramFiles\AIKit\projects\cairn";

/// Rewrite this checkout's root to the frozen one in a JSON envelope, so the
/// digest does not depend on where the repository was cloned. Every other
/// command is path-free and stays compared byte for byte.
fn with_frozen_root(command: &str, stdout: Vec<u8>) -> Vec<u8> {
    if !matches!(command, "check" | "listjson" | "verifyjson" | "runjson") {
        return stdout;
    }
    let escaped = |path: &str| {
        let quoted = cairn_rs::diagnostics::json_string(&path.replace('/', "\\"));
        quoted[1..quoted.len() - 1].to_string()
    };
    let text = String::from_utf8(stdout).expect("a JSON envelope is UTF-8");
    text.replace(&escaped(&root().to_string_lossy()), &escaped(FROZEN_ROOT)).into_bytes()
}

fn source_path(name: &str) -> Option<PathBuf> {
    let base = root();
    for folder in ["examples", "benchmarks", "parity/specs/codegen", "parity/specs"] {
        let candidate = base.join(folder).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}


#[test]
fn rust_output_matches_frozen_reference_hashes() {
    let manifest = std::fs::read_to_string(root().join("parity").join("golden.sha256"))
        .expect("parity/golden.sha256 is required");
    let bin = binary();
    assert!(bin.is_file(), "build the Rust binary before running this test");
    // Every line pays one CLI process, so the manifest splits across the
    // cores with std::thread::scope; each worker hashes its chunk and the
    // joined failures sort back into manifest order, keeping the reported
    // list byte-identical to the serial run.
    let lines: Vec<&str> = manifest.lines().collect();
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let per_worker = lines.len().div_ceil(workers);
    let mut results: Vec<Option<String>> = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (chunk_id, chunk) in lines.chunks(per_worker).enumerate() {
            let bin = &bin;
            handles.push(scope.spawn(move || {
                let mut local: Vec<Option<String>> = Vec::new();
                for line in chunk {
                    let (expected, key) = line.split_once("  ").expect("malformed golden manifest");
                    let (command, filename) = key.split_once('/').expect("malformed golden key");
                    let mut args: Vec<String> = vec![command.to_string()];
                    let source: Option<PathBuf> = if filename == "runtime.txt"
                        || filename == "capabilities.txt" {
                        None
                    } else if filename.starts_with("rejected-") {
                        let digits: String = filename
                            .trim_start_matches("rejected-")
                            .chars()
                            .take_while(|c| c.is_ascii_digit())
                            .collect();
                        let index: usize = digits.parse().unwrap();
                        // The name carries the worker chunk: two chunks can
                        // hash the same rejected program (one per pipeline
                        // command), and sharing one path let one chunk's
                        // truncate-then-write race the other's compiler read,
                        // feeding it a partial file and failing the digest.
                        let path = std::env::temp_dir().join(format!(
                            "cairn-golden-rejected-{}-{}.crn", index, chunk_id));
                        std::fs::write(&path, REJECTED[index]).unwrap();
                        Some(path)
                    } else {
                        Some(source_path(filename).unwrap_or_else(|| panic!("missing source {}", filename)))
                    };
                    if let Some(path) = source {
                        args.push(path.to_string_lossy().into_owned());
                    }
                    let output = Command::new(bin).args(&args).output().expect("failed to run cairn-rs");
                    let actual = crate::common::sha256(&with_frozen_root(command, output.stdout));
                    if actual != expected {
                        local.push(Some(format!("{}: expected {} got {}", key, expected, actual)));
                    } else {
                        local.push(None);
                    }
                }
                local
            }));
        }
        for handle in handles {
            results.extend(handle.join().unwrap());
        }
    });
    let checked = results.len();
    let failures: Vec<String> = results.into_iter().flatten().collect();
    assert!(failures.is_empty(), "{} of {} golden checks failed:
{}",
            failures.len(), checked, failures.join("
"));
    assert_eq!(checked, 591, "unexpected golden manifest size");
}
