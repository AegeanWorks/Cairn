//! Build pipeline: source text to executable bytes.
//!
//! The stages are separate and each has one entry point, so a failing stage names itself: lex and
//! parse, analyse, lower, generate, link. The write step is the I/O edge and is atomic.

use std::path::{Path, PathBuf};

use crate::diagnostics::DiagnosticError;
use crate::generator::CodeGenerator;
use crate::image::Artifact;
use crate::optimize;
use crate::parser::{parse, parse_owned};
use crate::pe::link;
use crate::pipeline::Pipeline;
use crate::sema::analyze;
use crate::syntax::Program;

/// One successful build: the parsed program, the linked artifact and the image bytes.
pub struct Build {
    pub program: Program,
    pub image: Vec<u8>,
    pub artifact: Artifact,
    pub folded: usize,
}

/// True when a program uses a slice, an enum, a `match` or the predeclared
/// `Outcome`; the optimizer does not yet understand those slot shapes, so the
/// frame path runs instead. `Outcome` is not in `program.enums`, so its uses
/// (return, parameter, binding, variant return, `?`) are matched by name.
pub fn has_aggregates(program: &Program) -> bool {
    fn walk(block: &crate::syntax::Block) -> bool {
        block.statements.iter().any(|statement| match statement {
            crate::syntax::Stmt::Let { type_name, .. } => {
                type_name.starts_with("[]") || type_name == "Outcome"
            }
            crate::syntax::Stmt::Match { .. } => true,
            crate::syntax::Stmt::If { then_block, else_block, .. } => walk(then_block) || else_block.as_ref().is_some_and(|b| walk(b)),
            crate::syntax::Stmt::While { body, .. } | crate::syntax::Stmt::For { body, .. } => walk(body),
            crate::syntax::Stmt::Block(inner) => walk(inner),
            _ => false,
        })
    }
    !program.enums.is_empty()
        || !program.structs.is_empty()
        || program.functions.iter().any(|function| {
        function.return_type == "Outcome"
            || function.return_type.starts_with("[]")
            || function.parameters.iter().any(|p| {
                p.type_name.starts_with("[]") || p.type_name == "Outcome"
            })
            || walk(&function.body)
    })
}

/// Run every stage over one source text and return the executable image for
/// the Windows target.
pub fn compile_source(source: &str, path: &str, optimise: bool) -> Result<Build, DiagnosticError> {
    compile_source_for(source, path, optimise, crate::target::Target::Windows)
}

/// Parse a top-level `import "relative/path.crn";` directive line.
fn parse_import_line(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("import")?;
    if !rest.starts_with(|c: char| c == ' ' || c == '\t') {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end_quote = rest.find('"')?;
    let path = &rest[..end_quote];
    let after = rest[end_quote + 1..].trim_start();
    let after = after.strip_prefix(';')?;
    let tail = after.trim();
    if tail.is_empty() || tail.starts_with("//") {
        Some(path)
    } else {
        None
    }
}

fn has_import_directive(source: &str) -> bool {
    source.contains("import") && source.lines().any(|line| parse_import_line(line).is_some())
}

/// Parse a `mod name;` or `pub mod name;` directive line (any indentation, so
/// file modules may sit inside an inline module body; ADR-740). Answers
/// `(leading whitespace, is_pub, module name)`.
fn parse_mod_line(line: &str) -> Option<(&str, bool, &str)> {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let (public, rest) = match trimmed.strip_prefix("pub") {
        Some(after) if after.starts_with(|c: char| c == ' ' || c == '\t') => {
            (true, after.trim_start())
        }
        _ => (false, trimmed),
    };
    let rest = rest.strip_prefix("mod")?;
    if !rest.starts_with(|c: char| c == ' ' || c == '\t') {
        return None;
    }
    let rest = rest.trim_start();
    let semi = rest.find(';')?;
    let name = &rest[..semi];
    let valid = !name.is_empty()
        && name.as_bytes()[0] != b'0'
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && !crate::lexer::is_keyword(name);
    if !valid {
        return None;
    }
    let tail = rest[semi + 1..].trim();
    if tail.is_empty() || tail.starts_with("//") {
        Some((indent, public, name))
    } else {
        None
    }
}

fn has_module_directive(source: &str) -> bool {
    source.contains("mod") && source.lines().any(|line| parse_mod_line(line).is_some())
}

fn expand_recursive(
    source: &str,
    current_path: &Path,
    display_path: &str,
    active: &mut Vec<PathBuf>,
    visited: &mut Vec<PathBuf>,
    out: &mut String,
) -> Result<(), DiagnosticError> {
    let canon = std::fs::canonicalize(current_path).unwrap_or_else(|_| current_path.to_path_buf());
    active.push(canon.clone());
    let mut body = String::with_capacity(source.len());
    let mut offset = 0usize;
    for (index, line) in source.split_inclusive('\n').enumerate() {
        let line_no = index + 1;
        if let Some(rel) = parse_import_line(line) {
            let base_dir = current_path.parent().unwrap_or_else(|| Path::new("."));
            let target = base_dir.join(rel);
            let target_canon = std::fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
            if active.contains(&target_canon) {
                return Err(DiagnosticError {
                    diagnostics: vec![crate::diagnostics::Diagnostic::new(
                        "E2001",
                        &format!("circular import detected: '{}'", rel),
                        "Break the import cycle between these files.",
                        crate::diagnostics::Span::point(offset, line_no, 1),
                        display_path,
                    )],
                });
            }
            if !visited.contains(&target_canon) {
                let raw = std::fs::read_to_string(&target).map_err(|_| DiagnosticError {
                    diagnostics: vec![crate::diagnostics::Diagnostic::new(
                        "E2001",
                        &format!("cannot read imported file '{}'", rel),
                        "Check the relative path in the import directive.",
                        crate::diagnostics::Span::point(offset, line_no, 1),
                        display_path,
                    )],
                })?;
                let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
                let target_display = target.to_string_lossy().to_string();
                expand_recursive(&cleaned, &target, &target_display, active, visited, out)?;
            }
        } else if let Some((indent, public, name)) = parse_mod_line(line) {
            // `mod name;` reads `name.crn` (or `name/mod.crn`) beside the file
            // that names it and expands it inline as `mod name { ... }`, so the
            // whole module system stays one namespace of inline modules
            // (ADR-740). Cycle detection shares the import `active` stack.
            let base_dir = current_path.parent().unwrap_or_else(|| Path::new("."));
            let flat = base_dir.join(format!("{name}.crn"));
            let nested = base_dir.join(name).join("mod.crn");
            let target = if flat.is_file() {
                flat
            } else if nested.is_file() {
                nested
            } else {
                return Err(DiagnosticError {
                    diagnostics: vec![crate::diagnostics::Diagnostic::new(
                        "E2001",
                        &format!("cannot read module file '{name}.crn'"),
                        &format!("Create '{name}.crn' (or '{name}/mod.crn') beside the source."),
                        crate::diagnostics::Span::point(offset, line_no, 1),
                        display_path,
                    )],
                });
            };
            let target_canon = std::fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
            if active.contains(&target_canon) {
                return Err(DiagnosticError {
                    diagnostics: vec![crate::diagnostics::Diagnostic::new(
                        "E2001",
                        &format!("circular module inclusion: '{name}'"),
                        "Break the cycle between these module files.",
                        crate::diagnostics::Span::point(offset, line_no, 1),
                        display_path,
                    )],
                });
            }
            let raw = std::fs::read_to_string(&target).map_err(|_| DiagnosticError {
                diagnostics: vec![crate::diagnostics::Diagnostic::new(
                    "E2001",
                    &format!("cannot read module file '{name}.crn'"),
                    "Check the file permissions and encoding.",
                    crate::diagnostics::Span::point(offset, line_no, 1),
                    display_path,
                )],
            })?;
            let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
            let target_display = target.to_string_lossy().to_string();
            let mut content = String::new();
            expand_recursive(&cleaned, &target, &target_display, active, visited, &mut content)?;
            body.push_str(indent);
            if public {
                body.push_str("pub ");
            }
            body.push_str(&format!("mod {name} {{\n"));
            body.push_str(&content);
            body.push_str(indent);
            body.push_str("}\n");
        } else {
            body.push_str(line);
        }
        offset += line.len();
    }
    active.pop();
    visited.push(canon);
    out.push_str(&body);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(())
}

fn package_diagnostic(error: &crate::manifest::PackageError, path: &str) -> DiagnosticError {
    DiagnosticError {
        diagnostics: vec![crate::diagnostics::Diagnostic::new(
            "E2007",
            &error.message,
            &error.fix,
            crate::diagnostics::Span::point(0, 1, 1),
            path,
        )],
    }
}

/// Expand top-level `import "path.crn";` directives with diamond deduplication
/// and cycle detection, `mod name;` directives into inline module blocks
/// (ADR-740), and, when a `cairn.toml` sits beside the source, each local path
/// dependency into a top-level `pub mod name { ... }` block wrapping the
/// dependency's root source `<name>.crn` (ADR-741). Returns `source` untouched
/// with zero allocation when no directive and no manifest are present.
pub fn expand_imports_owned(source: String, path: &str) -> Result<String, DiagnosticError> {
    let source_path = Path::new(path);
    let manifest_path = crate::manifest::manifest_beside(source_path);
    let has_directives = has_import_directive(&source) || has_module_directive(&source);
    if !has_directives && manifest_path.is_none() {
        return Ok(source);
    }
    let mut active = Vec::new();
    let mut visited = Vec::new();
    let mut out = String::with_capacity(source.len());
    if has_directives {
        expand_recursive(&source, source_path, path, &mut active, &mut visited, &mut out)?;
    } else {
        out.push_str(&source);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    let Some(manifest_path) = manifest_path else { return Ok(out) };
    let manifest = crate::manifest::load_manifest(&manifest_path)
        .map_err(|error| package_diagnostic(&error, path))?;
    let packages = crate::manifest::resolve_dependencies(&manifest_path, &manifest)
        .map_err(|error| package_diagnostic(&error, path))?;
    if packages.is_empty() {
        return Ok(out);
    }
    // Dependency modules go first, in dependency-first order: each is an
    // ordinary top-level `mod name { ... }` block, so a dependency's private
    // members stay private and its `pub` members are reachable as
    // `name::member` (ADR-741).
    let mut combined = String::with_capacity(out.len() + 4096);
    for package in &packages {
        let raw = std::fs::read_to_string(&package.root).map_err(|error| package_diagnostic(
            &crate::manifest::PackageError {
                message: format!("cannot read dependency '{}' root '{}': {}", package.name, package.display, error),
                fix: "Check that the dependency's root source is readable UTF-8 text.".to_string(),
            },
            path,
        ))?;
        let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
        let mut dep_active = Vec::new();
        let mut dep_visited = Vec::new();
        let mut content = String::new();
        expand_recursive(&cleaned, &package.root, &package.display,
                         &mut dep_active, &mut dep_visited, &mut content)?;
        combined.push_str(&format!("pub mod {} {{\n", package.name));
        combined.push_str(&content);
        combined.push_str("}\n");
    }
    combined.push_str(&out);
    Ok(combined)
}

/// Run every stage for one target. The parser, the analysis and the code
/// generator are identical; only the runtime and the linker differ.
pub fn compile_source_for(source: &str, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    compile_source_for_debug(source, path, optimise, target, false)
}

/// Compile one borrowed source with the opt-in debug-info shadow call stack
/// (ADR-747). Debug builds skip the folding pipeline so backtraces keep the
/// source call structure.
pub fn compile_source_for_debug(source: &str, path: &str, optimise: bool, target: crate::target::Target, debug_info: bool) -> Result<Build, DiagnosticError> {
    compile_source_for_owned_debug(source.to_string(), path, optimise, target, debug_info)
}

/// Compile an owned source, transferring its buffer to the parser.
pub fn compile_source_for_owned(source: String, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    compile_source_for_owned_debug(source, path, optimise, target, false)
}

/// Compile an owned source with the opt-in debug-info shadow call stack (ADR-747).
pub fn compile_source_for_owned_debug(source: String, path: &str, optimise: bool, target: crate::target::Target, debug_info: bool) -> Result<Build, DiagnosticError> {
    compile_source_for_owned_debug_heap(source, path, optimise, target, debug_info, false)
}

/// Compile an owned source with the guarded heap checks and quarantine
/// (ADR-754): the flag changes heap lowering and the image, so builds under
/// it must never meet the cache.
pub fn compile_source_for_owned_debug_heap(source: String, path: &str, optimise: bool, target: crate::target::Target, debug_info: bool, check_heap: bool) -> Result<Build, DiagnosticError> {
    let source = expand_imports_owned(source, path)?;
    compile_program(parse_owned(source, path)?, path, optimise, target, debug_info, check_heap)
}

fn compile_program(mut program: Program, path: &str, optimise: bool, target: crate::target::Target, debug_info: bool, check_heap: bool) -> Result<Build, DiagnosticError> {
    analyze(&mut program, path)?;
    let folded = if optimise && !debug_info && !has_aggregates(&program) {
        Pipeline::new().run(&mut program, path).folded
    } else {
        optimize::lower_for_loops_mut(&mut program);
        0
    };
    let artifact = CodeGenerator::new().for_target(target).with_source(path).with_debug_info(debug_info).with_check_heap(check_heap).generate(&program);
    let image = (match target {
        crate::target::Target::Windows => link(&artifact),
        crate::target::Target::Linux => crate::elf::link(&artifact),
    }).map_err(|message| DiagnosticError {
        diagnostics: vec![crate::diagnostics::Diagnostic::new(
            "E4001", &message, "Fix the source or target so the image can be linked.",
            crate::diagnostics::Span::point(0, 1, 1), path,
        )],
    })?;
    Ok(Build { program, image, artifact, folded })
}

/// The executable path: `-o` when given, otherwise the source stem plus `.exe`.
pub fn output_path(source: &Path, requested: Option<&Path>) -> PathBuf {
    requested.map_or_else(|| source.with_extension("exe"), Path::to_path_buf)
}

/// A sibling path no other thread or process is writing.
fn temporary_path(destination: &Path) -> PathBuf {
    let name = format!(
        "{}.tmp_{}_{:?}",
        destination.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        std::thread::current().id(),
    );
    destination.with_file_name(name)
}

/// Write the image to a temporary sibling, then rename it into place in one step.
pub fn write_executable(destination: &Path, image: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = temporary_path(destination);
    match std::fs::write(&temporary, image) {
        Ok(()) => {
            let mut last = None;
            for _ in 0..3 {
                match std::fs::rename(&temporary, destination) {
                    Ok(()) => return Ok(()),
                    Err(error) => {
                        last = Some(error);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
            }
            let _ = std::fs::remove_file(&temporary);
            Err(last.unwrap_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::Other, "rename failed")
            }))
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}
