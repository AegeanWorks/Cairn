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

/// Run every stage for one target. The parser, the analysis and the code
/// generator are identical; only the runtime and the linker differ.
pub fn compile_source_for(source: &str, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    compile_program(parse(source, path)?, path, optimise, target)
}

/// Compile an owned source, transferring its buffer to the parser.
pub fn compile_source_for_owned(source: String, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    compile_program(parse_owned(source, path)?, path, optimise, target)
}

fn compile_program(mut program: Program, path: &str, optimise: bool, target: crate::target::Target) -> Result<Build, DiagnosticError> {
    analyze(&mut program, path)?;
    let folded = if optimise && !has_aggregates(&program) {
        Pipeline::new().run(&mut program, path).folded
    } else {
        program = optimize::lower_for_loops(&program);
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
