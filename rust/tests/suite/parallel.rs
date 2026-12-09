//! P7: process-parallel builds (ADR-425).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-par-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// A directory of independent programs.
fn sources(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    for (index, value) in [11, 22, 33, 44].iter().enumerate() {
        std::fs::write(folder.join(format!("p{}.crn", index)),
                       format!("fn main() -> i64 {{ print({}); return 0; }}\n", value)).unwrap();
    }
}

fn build_all(folder: &Path, cache: &Path, jobs: usize) -> String {
    let mut command = std::process::Command::new(binary());
    command.arg("build");
    for index in 0..4 {
        command.arg(folder.join(format!("p{}.crn", index)));
    }
    command.arg("--cache").arg(cache).arg("--jobs").arg(jobs.to_string());
    let output = command.output().expect("build the Rust binary before running this test");
    assert!(output.status.success(), "builds failed: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn images(folder: &Path) -> Vec<Vec<u8>> {
    (0..4).map(|index| std::fs::read(folder.join(format!("p{}.exe", index))).unwrap()).collect()
}

#[test]
fn parallel_builds_produce_the_same_bytes_as_serial_builds() {
    let folder = scratch("same");
    let serial = folder.join("serial");
    let parallel = folder.join("parallel");
    let cache = folder.join("cache");
    sources(&serial);
    sources(&parallel);
    build_all(&serial, &cache, 1);
    let report = build_all(&parallel, &cache, 4);
    // The cache is shared, so the parallel run is served the serial images.
    assert!(report.matches("(cached)").count() >= 4, "report: {report}");
    assert_eq!(images(&serial), images(&parallel), "parallel bytes differ from serial");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_cached_parallel_run_equals_the_serial_run() {
    let folder = scratch("cached");
    let once = folder.join("once");
    let again = folder.join("again");
    let cache = folder.join("cache");
    sources(&once);
    sources(&again);
    build_all(&once, &cache, 4);
    let first = images(&once);
    // Rebuilding the same sources with a different worker count is all hits.
    let report = build_all(&again, &cache, 2);
    assert_eq!(report.matches("(cached)").count(), 4, "report: {report}");
    assert_eq!(first, images(&again), "cached parallel build differs");
    let _ = std::fs::remove_dir_all(&folder);
}
