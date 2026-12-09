//! The build certificate (ADR-390, ADR-413): the identity, source, target,
//! flags, output and test-result digests for one compiler build.
//!
//! The certificate is not a parallel artifact. `scripts/seed-manifest.ps1`
//! embeds its object under "certificate" in `bootstrap/manifest.json`, so the
//! seed record and the proof about it travel together.
//!
//! Everything here is standard-library only: SHA-256 is implemented in this
//! module because a certificate that trusted an outside hasher would break the
//! no-dependency rule it exists to record.

use crate::diagnostics::json_string;
use crate::version::{LANGUAGE_VERSION, VERSION};
use std::path::{Path, PathBuf};

/// The pinned toolchain every recorded build uses.
pub const TOOLCHAIN: &str = "stable-x86_64-pc-windows-gnu";

/// The release profile facts this crate records. The test suite reads
/// `rust/Cargo.toml` and fails if any of these drift from it.
pub const EDITION: &str = "2021";
pub const LTO: &str = "thin";
pub const CODE_GEN_UNITS: u32 = 1;
pub const PANIC: &str = "abort";

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 of a byte buffer (FIPS 180-4).
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bits = (bytes.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(bytes.len() + 72);
    padded.extend_from_slice(bytes);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bits.to_be_bytes());

    let mut schedule = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for word in 0..16 {
            let at = word * 4;
            schedule[word] = u32::from_be_bytes([
                chunk[at],
                chunk[at + 1],
                chunk[at + 2],
                chunk[at + 3],
            ]);
        }
        for word in 16..64 {
            let x = schedule[word - 15];
            let y = schedule[word - 2];
            let small0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let small1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            schedule[word] = schedule[word - 16]
                .wrapping_add(small0)
                .wrapping_add(schedule[word - 7])
                .wrapping_add(small1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for round in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(K[round])
                .wrapping_add(schedule[round]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        let add = [a, b, c, d, e, f, g, h];
        for (slot, value) in state.iter_mut().zip(add) {
            *slot = slot.wrapping_add(value);
        }
    }

    let mut out = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Lowercase hex of a byte buffer.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0xF) as usize] as char);
    }
    out
}

/// SHA-256 of a byte buffer as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&sha256(bytes))
}

/// One file's digest and size.
pub struct Digest {
    pub sha256: String,
    pub bytes: u64,
}

/// Digest a file on disk.
pub fn digest_file(path: &Path) -> Result<Digest, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {}", path.display(), error))?;
    Ok(Digest { sha256: sha256_hex(&bytes), bytes: bytes.len() as u64 })
}

/// Digest the compiler sources: every `.rs` file under `rust/src` plus
/// `rust/Cargo.toml`, hashed as sorted "path, digest" lines so a rename or an
/// edit changes the result.
pub fn digest_sources(root: &Path) -> Result<(usize, Digest), String> {
    let mut files: Vec<PathBuf> = Vec::new();
    collect(&root.join("rust").join("src"), &mut files)?;
    let manifest = root.join("rust").join("Cargo.toml");
    if manifest.is_file() {
        files.push(manifest);
    }
    files.sort_by_key(|path| relative(root, path));

    let mut listing = String::new();
    let mut total = 0u64;
    for path in &files {
        let bytes = std::fs::read(path)
            .map_err(|error| format!("cannot read {}: {}", path.display(), error))?;
        total += bytes.len() as u64;
        listing.push_str(&relative(root, path));
        listing.push('\n');
        listing.push_str(&sha256_hex(&bytes));
        listing.push('\n');
    }
    Ok((files.len(), Digest { sha256: sha256_hex(listing.as_bytes()), bytes: total }))
}

fn collect(directory: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => return Err(format!("cannot list {}: {}", directory.display(), error)),
    };
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("cannot read {}: {}", directory.display(), error))?;
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// A path relative to the project root with forward slashes, or the absolute
/// path in the same shape when it lives outside the tree.
fn relative(root: &Path, path: &Path) -> String {
    let shown = path.strip_prefix(root).unwrap_or(path);
    shown.to_string_lossy().replace('\\', "/")
}

/// The totals of a `cargo test` log: (passed, failed, ignored, result lines).
pub fn test_totals(log: &str) -> (u64, u64, u64, usize) {
    let (mut passed, mut failed, mut ignored, mut lines) = (0u64, 0u64, 0u64, 0usize);
    for line in log.lines() {
        let line = line.trim();
        if !line.starts_with("test result:") {
            continue;
        }
        lines += 1;
        passed += count_before(line, "passed");
        failed += count_before(line, "failed");
        ignored += count_before(line, "ignored");
    }
    (passed, failed, ignored, lines)
}

fn count_before(line: &str, label: &str) -> u64 {
    match line.find(label) {
        Some(at) => line[..at]
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .next_back()
            .and_then(|part| part.parse().ok())
            .unwrap_or(0),
        None => 0,
    }
}

/// Render the certificate object for one build rooted at `root`.
///
/// `output` defaults to the release seed; `tests` names an optional captured
/// test log whose totals and digest are recorded.
pub fn certificate_json(
    root: &Path,
    output: Option<&Path>,
    tests: Option<&Path>,
) -> Result<String, String> {
    let root = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("cannot resolve the working directory: {}", error))?
            .join(root)
    };
    if !root.is_dir() {
        return Err(format!("project root not found: {}", root.display()));
    }
    let (file_count, source) = digest_sources(&root)?;

    let seed = match output {
        Some(path) => path.to_path_buf(),
        None => root.join("rust").join("target").join("release").join("cairn-rs.exe"),
    };
    let built = digest_file(&seed)?;

    let mut json = String::new();
    json.push_str("{\n");
    json.push_str("  \"source\": {\n");
    json.push_str(&format!("    \"files\": {},\n", file_count));
    json.push_str(&format!("    \"bytes\": {},\n", source.bytes));
    json.push_str(&format!("    \"sha256\": {}\n", json_string(&source.sha256)));
    json.push_str("  },\n");
    json.push_str("  \"compiler\": {\n");
    json.push_str("    \"name\": \"cairn\",\n");
    json.push_str(&format!("    \"version\": {},\n", json_string(VERSION)));
    json.push_str(&format!("    \"language_version\": {}\n", json_string(LANGUAGE_VERSION)));
    json.push_str("  },\n");
    json.push_str("  \"target\": {\n");
    json.push_str("    \"os\": \"windows\",\n");
    json.push_str("    \"arch\": \"x86-64\",\n");
    json.push_str("    \"format\": \"PE32+ console\"\n");
    json.push_str("  },\n");
    json.push_str("  \"flags\": {\n");
    json.push_str("    \"profile\": \"release\",\n");
    json.push_str(&format!("    \"toolchain\": {},\n", json_string(TOOLCHAIN)));
    json.push_str("    \"rustflags\": \"\",\n");
    json.push_str(&format!("    \"edition\": {},\n", json_string(EDITION)));
    json.push_str(&format!("    \"lto\": {},\n", json_string(LTO)));
    json.push_str(&format!("    \"codegen_units\": {},\n", CODE_GEN_UNITS));
    json.push_str(&format!("    \"panic\": {}\n", json_string(PANIC)));
    json.push_str("  },\n");
    json.push_str("  \"output\": {\n");
    json.push_str(&format!("    \"path\": {},\n", json_string(&relative(&root, &seed))));
    json.push_str(&format!("    \"bytes\": {},\n", built.bytes));
    json.push_str(&format!("    \"sha256\": {}\n", json_string(&built.sha256)));
    json.push_str("  }");
    if let Some(log_path) = tests {
        let text = std::fs::read_to_string(log_path)
            .map_err(|error| format!("cannot read {}: {}", log_path.display(), error))?;
        let (passed, failed, ignored, lines) = test_totals(&text);
        if lines == 0 {
            return Err(format!("no 'test result:' lines in {}", log_path.display()));
        }
        json.push_str(",\n");
        json.push_str("  \"tests\": {\n");
        json.push_str("    \"suite\": \"cargo test\",\n");
        json.push_str(&format!("    \"log\": {},\n", json_string(&relative(&root, log_path))));
        json.push_str(&format!("    \"results\": {},\n", lines));
        json.push_str(&format!("    \"passed\": {},\n", passed));
        json.push_str(&format!("    \"failed\": {},\n", failed));
        json.push_str(&format!("    \"ignored\": {},\n", ignored));
        json.push_str(&format!("    \"sha256\": {}\n", json_string(&sha256_hex(text.as_bytes()))));
        json.push_str("  }");
    }
    json.push_str("\n}\n");
    Ok(json)
}