//! Package manifests (`cairn.toml`) and local path dependencies (ADR-741).
//!
//! The manifest format is a strict TOML subset: a `[package]` table with
//! `name` and `version`, and a `[dependencies]` table whose lines are
//! `name = { path = "relative/dir" }` or
//! `name = { path = "relative/dir", version = "x.y.z" }`. Every error carries
//! a message and a fix; the builder reports them as `E2007`.

use std::path::{Path, PathBuf};

/// The manifest file every package directory carries.
pub const MANIFEST_FILE: &str = "cairn.toml";

/// One parsed manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub dependencies: Vec<Dependency>,
}

/// One `[dependencies]` entry in declaration order.
#[derive(Debug, Clone, PartialEq)]
pub struct Dependency {
    pub name: String,
    pub path: String,
    /// Optional exact version the dependency must declare.
    pub version: Option<String>,
}

/// A dependency resolved to its directory and root source file, ready for the
/// builder to wrap as a top-level `mod name { ... }` block.
#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub root: PathBuf,
    pub display: String,
}

/// A manifest or dependency failure, reported as `E2007`.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageError {
    pub message: String,
    pub fix: String,
}

impl PackageError {
    pub(crate) fn new(message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { message: message.into(), fix: fix.into() }
    }
}

/// The `cairn.toml` beside `source` (its parent directory), if one exists.
pub fn manifest_beside(source: &Path) -> Option<PathBuf> {
    let parent = source.parent()?;
    let candidate = if parent.as_os_str().is_empty() {
        PathBuf::from(MANIFEST_FILE)
    } else {
        parent.join(MANIFEST_FILE)
    };
    candidate.is_file().then_some(candidate)
}

pub(crate) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Strip a `#` comment that is not inside a string literal.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, c) in line.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '#' {
            return &line[..index];
        }
    }
    line
}

/// Read one `"..."` string starting at the beginning of `text`, answering the
/// unescaped value and the remaining text after the closing quote.
fn take_string(text: &str) -> Option<(String, &str)> {
    let rest = text.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' => {
                let (_, next) = chars.next()?;
                out.push(match next {
                    'n' => '\n',
                    't' => '\t',
                    '"' => '"',
                    '\\' => '\\',
                    _ => return None,
                });
            }
            '"' => return Some((out, &rest[index + 1..])),
            other => out.push(other),
        }
    }
    None
}

/// Parse one `[dependencies]` line: `name = { path = "...", version = "..." }`.
fn parse_dependency_line(name: &str, value: &str) -> Result<Dependency, PackageError> {
    if !is_identifier(name) {
        return Err(PackageError::new(
            format!("invalid dependency name '{name}' in {MANIFEST_FILE}"),
            "Use an identifier such as 'mathlib' as the dependency name.",
        ));
    }
    if crate::lexer::is_keyword(name) {
        return Err(PackageError::new(
            format!("dependency name '{name}' is a keyword in {MANIFEST_FILE}"),
            "Rename the dependency; keywords cannot name a module.",
        ));
    }
    let inner = value
        .strip_prefix('{')
        .and_then(|rest| rest.trim_end().strip_suffix('}'))
        .map(str::trim)
        .ok_or_else(|| PackageError::new(
            format!("dependency '{name}' must be a table: {name} = {{ path = \"../dir\" }}"),
            "Write the path inside braces.",
        ))?;
    let mut path: Option<String> = None;
    let mut version: Option<String> = None;
    if !inner.is_empty() {
        for part in inner.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let Some((key, raw)) = part.split_once('=') else {
                return Err(PackageError::new(
                    format!("invalid field '{part}' in dependency '{name}' of {MANIFEST_FILE}"),
                    "Use key = \"value\" pairs inside the braces.",
                ));
            };
            let key = key.trim();
            let raw = raw.trim();
            let (text, tail) = take_string(raw).ok_or_else(|| PackageError::new(
                format!("field '{key}' of dependency '{name}' must be a quoted string"),
                "Wrap the value in double quotes.",
            ))?;
            if !tail.trim().is_empty() {
                return Err(PackageError::new(
                    format!("unexpected text after the '{key}' value of dependency '{name}'"),
                    "Keep one quoted value per field.",
                ));
            }
            match key {
                "path" => path = Some(text),
                "version" => version = Some(text),
                other => {
                    return Err(PackageError::new(
                        format!("unknown field '{other}' in dependency '{name}' of {MANIFEST_FILE}"),
                        "Dependencies accept only 'path' and an optional 'version'.",
                    ));
                }
            }
        }
    }
    let path = path.ok_or_else(|| PackageError::new(
        format!("dependency '{name}' has no path in {MANIFEST_FILE}"),
        "Add path = \"relative/dir\" inside the braces.",
    ))?;
    Ok(Dependency { name: name.to_string(), path, version })
}

/// Parse the text of a `cairn.toml`.
pub fn parse_manifest(text: &str) -> Result<Manifest, PackageError> {
    let mut section = "";
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut dependencies: Vec<Dependency> = Vec::new();
    let mut seen_keys: Vec<String> = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            let Some(section_name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) else {
                return Err(PackageError::new(
                    format!("malformed section header on line {line_no} of {MANIFEST_FILE}"),
                    "Write '[package]' or '[dependencies]'.",
                ));
            };
            section = match section_name.trim() {
                "package" => "package",
                "dependencies" => "dependencies",
                other => {
                    return Err(PackageError::new(
                        format!("unknown section '[{other}]' on line {line_no} of {MANIFEST_FILE}"),
                        format!("{MANIFEST_FILE} accepts only [package] and [dependencies]."),
                    ));
                }
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(PackageError::new(
                format!("line {line_no} of {MANIFEST_FILE} is not a key = value entry"),
                "Write keys as name = \"value\" under a [package] or [dependencies] section.",
            ));
        };
        let key = key.trim();
        let value = value.trim();
        match section {
            "" => {
                return Err(PackageError::new(
                    format!("key '{key}' on line {line_no} of {MANIFEST_FILE} is outside a section"),
                    "Start the file with [package].",
                ));
            }
            "package" => {
                if key != "name" && key != "version" {
                    return Err(PackageError::new(
                        format!("unknown key '{key}' on line {line_no} of {MANIFEST_FILE}"),
                        "[package] accepts only 'name' and 'version'.",
                    ));
                }
                if seen_keys.iter().any(|seen| seen == key) {
                    return Err(PackageError::new(
                        format!("key '{key}' is declared twice in {MANIFEST_FILE}"),
                        "Keep one entry per key.",
                    ));
                }
                let Some((text, tail)) = take_string(value) else {
                    return Err(PackageError::new(
                        format!("'{key}' on line {line_no} of {MANIFEST_FILE} must be a quoted string"),
                        "Write it as name = \"value\".",
                    ));
                };
                if !tail.trim().is_empty() {
                    return Err(PackageError::new(
                        format!("unexpected text after '{key}' on line {line_no} of {MANIFEST_FILE}"),
                        "Keep one quoted string per key.",
                    ));
                }
                if key == "name" && !is_identifier(&text) {
                    return Err(PackageError::new(
                        format!("package name '{text}' in {MANIFEST_FILE} is not an identifier"),
                        "Use letters, digits and underscores, starting with a letter or underscore.",
                    ));
                }
                if key == "name" { name = Some(text); } else { version = Some(text); }
                seen_keys.push(key.to_string());
            }
            "dependencies" => {
                if seen_keys.iter().any(|seen| seen == key) {
                    return Err(PackageError::new(
                        format!("dependency '{key}' is declared twice in {MANIFEST_FILE}"),
                        "Keep one line per dependency name.",
                    ));
                }
                let dependency = parse_dependency_line(key, value)?;
                seen_keys.push(key.to_string());
                dependencies.push(dependency);
            }
            _ => unreachable!(),
        }
    }
    let name = name.ok_or_else(|| PackageError::new(
        format!("[package] name is missing from {MANIFEST_FILE}"),
        "Add name = \"your-package\" under [package].",
    ))?;
    let version = version.ok_or_else(|| PackageError::new(
        format!("[package] version is missing from {MANIFEST_FILE}"),
        "Add version = \"0.1.0\" under [package].",
    ))?;
    Ok(Manifest { name, version, dependencies })
}

/// Read and parse a `cairn.toml` file.
pub fn load_manifest(path: &Path) -> Result<Manifest, PackageError> {
    let text = std::fs::read_to_string(path).map_err(|error| PackageError::new(
        format!("cannot read manifest '{}': {}", path.display(), error),
        "Check that the file is readable UTF-8 text.",
    ))?;
    let cleaned = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    parse_manifest(&cleaned)
}

/// Resolve the dependency graph of `manifest` into a deterministic
/// dependency-first list: every transitive dependency appears before the
/// package that names it, in declaration order. Local path dependencies only;
/// a missing directory, manifest or root source, a package name or version
/// mismatch, a duplicate name with a different directory, and a cycle are all
/// `E2007` failures.
pub fn resolve_dependencies(manifest_path: &Path, manifest: &Manifest) -> Result<Vec<ResolvedPackage>, PackageError> {
    let root_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut resolved: Vec<ResolvedPackage> = Vec::new();
    let mut visiting: Vec<PathBuf> = Vec::new();
    let mut done: Vec<PathBuf> = Vec::new();
    resolve_into(root_dir, manifest, &mut resolved, &mut visiting, &mut done)?;
    Ok(resolved)
}

fn resolve_into(
    base_dir: &Path,
    manifest: &Manifest,
    resolved: &mut Vec<ResolvedPackage>,
    visiting: &mut Vec<PathBuf>,
    done: &mut Vec<PathBuf>,
) -> Result<(), PackageError> {
    for dependency in &manifest.dependencies {
        let declared_dir = base_dir.join(&dependency.path);
        if !declared_dir.is_dir() {
            return Err(PackageError::new(
                format!("dependency '{}' path '{}' does not exist", dependency.name, dependency.path),
                "Set 'path' in cairn.toml to a directory that contains a cairn.toml.",
            ));
        }
        let dep_dir = std::fs::canonicalize(&declared_dir).unwrap_or_else(|_| declared_dir.clone());
        let dep_manifest_path = dep_dir.join(MANIFEST_FILE);
        if !dep_manifest_path.is_file() {
            return Err(PackageError::new(
                format!("dependency '{}' at '{}' has no {MANIFEST_FILE}", dependency.name, dependency.path),
                "Every dependency directory carries its own cairn.toml with [package] name and version.",
            ));
        }
        let dep_manifest = load_manifest(&dep_manifest_path)?;
        if dep_manifest.name != dependency.name {
            return Err(PackageError::new(
                format!("dependency '{}' names package '{}' in its {MANIFEST_FILE}", dependency.name, dep_manifest.name),
                "Align the dependency key with the package name, or fix the package's cairn.toml.",
            ));
        }
        if let Some(wanted) = &dependency.version {
            if wanted != &dep_manifest.version {
                return Err(PackageError::new(
                    format!("dependency '{}' wants version '{}' but the package is '{}'", dependency.name, wanted, dep_manifest.version),
                    "Update the version pin in cairn.toml or the dependency's version.",
                ));
            }
        }
        let root = dep_dir.join(format!("{}.crn", dependency.name));
        if !root.is_file() {
            return Err(PackageError::new(
                format!("dependency '{}' has no root source '{}.crn' beside its {MANIFEST_FILE}", dependency.name, dependency.name),
                "Create the module root source next to the dependency's cairn.toml.",
            ));
        }
        if visiting.contains(&dep_dir) {
            return Err(PackageError::new(
                format!("dependency cycle: '{}' includes itself through another dependency", dependency.name),
                "Break the cycle between the local path dependencies.",
            ));
        }
        if let Some(previous) = resolved.iter().find(|package| package.name == dependency.name) {
            if previous.root != root {
                return Err(PackageError::new(
                    format!("dependency '{}' is declared twice with different paths", dependency.name),
                    "Use one path per dependency name; packages share names only when they are the same directory.",
                ));
            }
            continue;
        }
        if done.contains(&dep_dir) {
            continue;
        }
        visiting.push(dep_dir.clone());
        resolve_into(&dep_dir, &dep_manifest, resolved, visiting, done)?;
        visiting.pop();
        done.push(dep_dir.clone());
        let display = root.to_string_lossy().to_string();
        resolved.push(ResolvedPackage {
            name: dep_manifest.name.clone(),
            version: dep_manifest.version.clone(),
            root,
            display,
        });
    }
    Ok(())
}
