//! The package CLI (ADR-749): `cairn-rs package new NAME [--dir DIR] [--force]`
//! and `cairn-rs package list [PATH]`.
//!
//! `new` scaffolds a buildable package (manifest, root module, demo main);
//! `list` prints the manifest and its dependency closure, dependency-first.
//! Every failure is a `PackageError` with a message and a fix, reported as
//! E2007 with exit code 2.

use crate::manifest::{is_identifier, load_manifest, resolve_dependencies, PackageError, MANIFEST_FILE};
use std::path::{Path, PathBuf};

/// The root module a fresh package carries; the demo main prints its call.
pub const SCAFFOLD_ROOT: &str = "pub fn greeting() -> i64 {\n    return 42;\n}\n";

/// `cairn-rs package new NAME [--dir DIR] [--force]`: write the scaffold into
/// `DIR/NAME` (default `./NAME`). An existing scaffold refuses without
/// `--force`; with `--force` the three scaffold files are rewritten and any
/// other files in the directory are kept.
pub fn new(name: &str, base: &Path, force: bool) -> Result<PathBuf, PackageError> {
    if name.is_empty() {
        return Err(PackageError::new(
            "package name is empty",
            "Pass an identifier such as 'hello_pkg' as the package name.",
        ));
    }
    if !is_identifier(name) {
        return Err(PackageError::new(
            format!("package name '{name}' is not an identifier"),
            "Use letters, digits and underscores, starting with a letter or underscore.",
        ));
    }
    if crate::lexer::is_keyword(name) {
        return Err(PackageError::new(
            format!("package name '{name}' is a keyword"),
            "Rename the package; keywords cannot name a module.",
        ));
    }
    let folder = base.join(name);
    let manifest = folder.join(MANIFEST_FILE);
    if manifest.exists() && !force {
        return Err(PackageError::new(
            format!("package directory '{}' already exists", folder.display()),
            "Pick another name, or pass --force to rewrite the scaffold files (other files are kept).",
        ));
    }
    std::fs::create_dir_all(&folder).map_err(|error| PackageError::new(
        format!("cannot create package directory '{}': {}", folder.display(), error),
        "Check the parent directory is writable.",
    ))?;
    let root_name = format!("{name}.crn");
    let main = format!(
        "import \"{name}.crn\";\n\nfn main() -> i64 {{\n    print(greeting());\n    return 0;\n}}\n"
    );
    let files: [(&str, String); 3] = [
        (MANIFEST_FILE, format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n")),
        (root_name.as_str(), SCAFFOLD_ROOT.to_string()),
        ("main.crn", main),
    ];
    for (file, contents) in &files {
        let path = folder.join(file);
        if path.exists() && !force {
            continue;
        }
        std::fs::write(&path, contents).map_err(|error| PackageError::new(
            format!("cannot write '{}': {}", path.display(), error),
            "Check the package directory is writable.",
        ))?;
    }
    Ok(folder)
}

/// The `cairn.toml` for a path: a file is taken as the manifest itself, a
/// directory is searched for `cairn.toml` directly inside it.
pub fn find_manifest(path: &Path) -> Result<PathBuf, PackageError> {
    let candidate = if path.is_file() {
        path.to_path_buf()
    } else {
        path.join(MANIFEST_FILE)
    };
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(PackageError::new(
        format!("no {MANIFEST_FILE} in '{}'", path.display()),
        "Point package list at a package directory, or create one with 'cairn-rs package new NAME'.",
    ))
}

/// The `package list` report for a manifest: name, version and the dependency
/// closure in resolution order (dependencies before their dependents).
pub fn describe(manifest_path: &Path) -> Result<String, PackageError> {
    let manifest = load_manifest(manifest_path)?;
    let dependencies = resolve_dependencies(manifest_path, &manifest)?;
    let mut out = format!("name: {}\nversion: {}\n", manifest.name, manifest.version);
    if dependencies.is_empty() {
        out.push_str("dependencies: (none)\n");
        return Ok(out);
    }
    out.push_str("dependencies:\n");
    for package in &dependencies {
        out.push_str(&format!("  {} {}\n", package.name, package.version));
    }
    Ok(out)
}
