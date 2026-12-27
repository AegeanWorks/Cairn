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

/// True when a program uses a slice, an enum or a `match`; the optimizer does
/// not yet understand those slot shapes, so the frame path runs instead.
pub fn has_aggregates(program: &Program) -> bool {
    fn walk(block: &crate::syntax::Block) -> bool {
        block.statements.iter().any(|statement| match statement {
            crate::syntax::Stmt::Let { type_name, .. } => type_name.starts_with("[]"),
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
        function.return_type.starts_with("[]")
            || function.parameters.iter().any(|p| p.type_name.starts_with("[]"))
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

/// Where each file's text sits in an expanded source, in order. Empty when the
/// program has no imports.
#[derive(Default)]
pub struct Origins {
    files: Vec<Origin>,
}

struct Origin {
    path: String,
    offset: u32,
    lines_before: u32,
}

impl Origins {
    /// Move diagnostics from the expanded source back to the file they are in.
    pub fn locate(&self, mut error: DiagnosticError) -> DiagnosticError {
        for diagnostic in &mut error.diagnostics {
            let span = &mut diagnostic.span;
            let next = self.files.partition_point(|file| file.offset <= span.start);
            let Some(file) = next.checked_sub(1).map(|index| &self.files[index]) else { continue };
            if self.files.get(next).is_some_and(|following| span.end > following.offset) {
                // A span that runs into the next file keeps only its start.
                (span.end, span.end_line, span.end_column) = (span.start, span.line, span.column);
            }
            span.start -= file.offset;
            span.end -= file.offset;
            span.line -= file.lines_before;
            span.end_line -= file.lines_before;
            diagnostic.path.clone_from(&file.path);
        }
        error
    }
}

fn expand_recursive(
    source: &str,
    current_path: &Path,
    display_path: &str,
    active: &mut Vec<PathBuf>,
    visited: &mut Vec<PathBuf>,
    out: &mut String,
    origins: &mut Origins,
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
                expand_recursive(&cleaned, &target, &target_display, active, visited, out, origins)?;
            }
            // Blank the directive: the rest of the file keeps its lines and offsets.
            let text = line.trim_end_matches('\n');
            body.extend(std::iter::repeat(' ').take(text.len()));
            body.push_str(&line[text.len()..]);
        } else {
            body.push_str(line);
        }
        offset += line.len();
    }
    active.pop();
    visited.push(canon);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    origins.files.push(Origin {
        path: display_path.to_string(),
        offset: out.len() as u32,
        lines_before: out.matches('\n').count() as u32,
    });
    out.push_str(&body);
    Ok(())
}

/// Expand top-level `import "path.crn";` directives with diamond deduplication
/// and cycle detection. Returns `source` untouched with zero allocation when no
/// import directive is present.
pub fn expand_imports_owned(source: String, path: &str) -> Result<String, DiagnosticError> {
    expand_imports_with_origins(source, path).map(|(expanded, _)| expanded)
}

/// `expand_imports_owned`, plus the map that locates later diagnostics.
pub fn expand_imports_with_origins(source: String, path: &str) -> Result<(String, Origins), DiagnosticError> {
    let mut origins = Origins::default();
    if !has_import_directive(&source) {
        return Ok((source, origins));
    }
    let mut active = Vec::new();
    let mut visited = Vec::new();
    let mut out = String::with_capacity(source.len());
    expand_recursive(&source, Path::new(path), path, &mut active, &mut visited, &mut out, &mut origins)?;
    Ok((out, origins))
}

/// Run every stage for one target. The parser, the analysis and the code
/// generator are identical; only the runtime and the linker differ.
pub fn compile_source_for(source: &str, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    if has_import_directive(source) {
        return compile_source_for_owned(source.to_string(), path, optimise, target);
    }
    compile_program(parse(source, path)?, path, optimise, target, &Origins::default())
}

/// Compile an owned source, transferring its buffer to the parser.
pub fn compile_source_for_owned(source: String, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    let (source, origins) = expand_imports_with_origins(source, path)?;
    let program = parse_owned(source, path).map_err(|error| origins.locate(error))?;
    compile_program(program, path, optimise, target, &origins)
}

fn compile_program(mut program: Program, path: &str, optimise: bool, target: crate::target::Target, origins: &Origins) -> Result<Build, DiagnosticError> {
    analyze(&mut program, path).map_err(|error| origins.locate(error))?;
    let folded = if optimise && !has_aggregates(&program) {
        Pipeline::new().run(&mut program, path).folded
    } else {
        optimize::lower_for_loops_mut(&mut program);
        0
    };
    let artifact = CodeGenerator::new().for_target(target).generate(&program);
    let image = (match target {
        crate::target::Target::Windows => link(&artifact),
        crate::target::Target::Linux => crate::elf::link(&artifact),
    }).map_err(|message| DiagnosticError {
        diagnostics: vec![crate::diagnostics::Diagnostic::new(
            "V0008", &message, "Fix the artifact layout.",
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
