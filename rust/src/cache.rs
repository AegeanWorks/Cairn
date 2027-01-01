//! The incremental build cache (ADR-424).
//!
//! A build is identified by everything that can change its bytes: the compiler
//! version, the target, the optimisation flag and the normalized source. The
//! key is a SHA-256 over exactly those, so a changed source or target is a
//! different key and a stale image can never be reused.
//!
//! The cache is opt-in (`--cache DIR`) and holds one file per key. Writes go to
//! a temporary name and are renamed into place, so a crash cannot leave a
//! truncated image that a later build would trust.

use crate::target::Target;
use std::path::{Path, PathBuf};

/// The cache format version. Bump it when the key recipe changes.
pub const VERSION: &str = "cairn-cache/1";

/// The cache key for one build.
pub fn key(source: &str, target: Target, optimise: bool) -> String {
    let mut material = String::with_capacity(source.len() + 128);
    material.push_str(VERSION);
    material.push('\n');
    material.push_str(crate::version::VERSION);
    material.push('\n');
    material.push_str(crate::version::LANGUAGE_VERSION);
    material.push('\n');
    material.push_str(target.name());
    material.push('\n');
    material.push_str(if optimise { "fold" } else { "raw" });
    material.push('\n');
    material.push_str(source);
    crate::certify::sha256_hex(material.as_bytes())
}

/// The cache key for a debug-info build (ADR-747): the same recipe as `key`
/// with a `debug` flag line before the source, so a backtrace image is never
/// served for a default build (and `key` itself stays byte-for-byte the same).
pub fn key_with(source: &str, target: Target, optimise: bool, debug_info: bool) -> String {
    if !debug_info {
        return key(source, target, optimise);
    }
    let mut material = String::with_capacity(source.len() + 136);
    material.push_str(VERSION);
    material.push('\n');
    material.push_str(crate::version::VERSION);
    material.push('\n');
    material.push_str(crate::version::LANGUAGE_VERSION);
    material.push('\n');
    material.push_str(target.name());
    material.push('\n');
    material.push_str(if optimise { "fold" } else { "raw" });
    material.push_str("\ndebug\n");
    material.push_str(source);
    crate::certify::sha256_hex(material.as_bytes())
}

/// The file that holds one cached image.
pub fn entry(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{}.exe", key))
}

/// A cached image, or None when the entry is absent.
pub fn lookup(dir: &Path, key: &str) -> Option<Vec<u8>> {
    std::fs::read(entry(dir, key)).ok()
}

/// Store one image. The rename is what makes the entry atomic.
pub fn store(dir: &Path, key: &str, image: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {}", dir.display(), error))?;
    let target = entry(dir, key);
    let temporary = dir.join(format!("{}.tmp", key));
    std::fs::write(&temporary, image)
        .map_err(|error| format!("cannot write {}: {}", temporary.display(), error))?;
    std::fs::rename(&temporary, &target)
        .map_err(|error| format!("cannot move {} into place: {}", target.display(), error))
}