//! The `--debug-info` side-car line map (ADR-748).
//!
//! `build --debug-info -o OUT` writes `OUT.cairn-debug` next to the executable:
//! a deterministic JSON document (`format: cairn-debug-map/1`) mapping every
//! function's code offset in `.text` to its name, source file, declaration line
//! and label. The map is never embedded in the image, so the verifier section
//! contract (V0004) is unchanged and a debug image verifies like any other.

use crate::diagnostics::json_string;
use crate::image::DebugFunction;
use std::path::{Path, PathBuf};

/// Appended to the executable path to name the side-car file.
pub const SIDE_CAR_SUFFIX: &str = ".cairn-debug";

/// The side-car path for an executable: `<output>.cairn-debug`.
pub fn side_car_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_os_string();
    name.push(SIDE_CAR_SUFFIX);
    PathBuf::from(name)
}

/// Render the line map as deterministic JSON: fixed field order, one line per
/// function, functions already ordered by code offset.
pub fn render(source: &str, target: &str, functions: &[DebugFunction]) -> String {
    let mut out = String::with_capacity(128 + functions.len() * 96);
    out.push_str("{\n");
    out.push_str("  \"format\": \"cairn-debug-map/1\",\n");
    out.push_str(&format!("  \"source\": {},\n", json_string(source)));
    out.push_str(&format!("  \"target\": {},\n", json_string(target)));
    out.push_str("  \"functions\": [\n");
    for (index, function) in functions.iter().enumerate() {
        out.push_str(&format!(
            "    {{\"name\": {}, \"file\": {}, \"line\": {}, \"label\": {}, \"offset\": {}, \"size\": {}}}{}\n",
            json_string(&function.name),
            json_string(&function.file),
            function.line,
            json_string(&function.label),
            function.offset,
            function.size,
            if index + 1 == functions.len() { "" } else { "," },
        ));
    }
    out.push_str("  ]\n}\n");
    out
}

/// Write the side-car next to `output`: create the parent, write a temporary
/// sibling and rename it into place.
pub fn write(output: &Path, source: &str, target: &str, functions: &[DebugFunction])
    -> std::io::Result<PathBuf> {
    let path = side_car_path(output);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("cairn-debug.tmp");
    std::fs::write(&temporary, render(source, target, functions))?;
    match std::fs::rename(&temporary, &path) {
        Ok(()) => Ok(path),
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}
