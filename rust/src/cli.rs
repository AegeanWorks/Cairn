//! The command-line core: pure functions that produce canonical envelopes.
//!
//! All file reading and printing stays in `main.rs`; this module only maps a source string to a
//! JSON report or a structured command result.

use crate::diagnostics::json_string;
use crate::generator::CodeGenerator;
use crate::parser::parse_owned;
use crate::pipeline::Pipeline;
use crate::sema::analyze;

/// The `check --json` envelope for one source string and its display path,
/// plus whether the source passed: the caller turns false into exit 1
/// (ADR-003's exit contract, which the check arm had dropped).
pub fn check_json(source: &str, path: &str) -> (String, bool) {
    match crate::builder::expand_imports_owned(source.to_string(), path) {
        Ok(expanded) => check_parsed(parse_owned(expanded, path), path),
        Err(error) => (compile_error(path, &error.diagnostics), false),
    }
}

/// Check an owned source, transferring its buffer to the parser.
pub fn check_json_owned(source: String, path: &str) -> (String, bool) {
    match crate::builder::expand_imports_owned(source, path) {
        Ok(expanded) => check_parsed(parse_owned(expanded, path), path),
        Err(error) => (compile_error(path, &error.diagnostics), false),
    }
}

fn check_parsed(parsed: Result<crate::syntax::Program, crate::diagnostics::DiagnosticError>, path: &str) -> (String, bool) {
    let mut program = match parsed {
        Ok(program) => program,
        Err(error) => return (compile_error(path, &error.diagnostics), false),
    };
    if let Err(error) = analyze(&mut program, path) {
        return (compile_error(path, &error.diagnostics), false);
    }
    let functions = program.functions.len();
    let folded = if crate::builder::has_aggregates(&program) {
        program = crate::optimize::lower_for_loops(&program);
        0
    } else {
        Pipeline::new().run(&mut program, path).folded
    };
    let image_bytes = match crate::pe::linked_size(&CodeGenerator::new().with_source(path).generate_size(&program)) {
        Ok(size) => size,
        Err(_) => 0,
    };
    let diagnostics_field = if program.warnings.is_empty() {
        "[]".to_string()
    } else {
        let items = program
            .warnings
            .iter()
            .map(|item| {
                format!(
                    "    {{\n      \"code\": {},\n      \"severity\": {},\n      \"path\": {},\n      \"line\": {},\n      \"column\": {},\n      \"end_line\": {},\n      \"end_column\": {},\n      \"message\": {},\n      \"fix\": {}\n    }}",
                    json_string(&item.code),
                    json_string(&item.severity),
                    json_string(&item.path),
                    item.span.line,
                    item.span.column,
                    item.span.end_line,
                    item.span.end_column,
                    json_string(&item.message),
                    json_string(&item.fix)
                )
            })
            .collect::<Vec<_>>()
            .join(",\n");
        format!("[\n{}\n  ]", items)
    };
    let report = format!(
        "{{\n  \"ok\": true,\n  \"path\": {},\n  \"functions\": {},\n  \"folded\": {},\n  \"image_bytes\": {},\n  \"diagnostics\": {}\n}}\n",
        json_string(path), functions, folded, image_bytes, diagnostics_field
    );
    // 'check' is a one-shot CLI command: the process exits immediately, so
    // the OS reclaims the AST. Skipping an explicit teardown of tens of
    // thousands of nodes is safe and removes work from the critical path.
    std::mem::forget(program);
    (report, true)
}

/// The `verify --json` envelope for a source compiled in memory.
pub fn verify_json(source: &str, path: &str) -> String {
    let build = match crate::builder::compile_source(source, path, true) {
        Ok(build) => build,
        Err(error) => return compile_error(path, &error.diagnostics),
    };
    let problems = crate::verify::verify_image(&build.image);
    let problems_json = if problems.is_empty() {
        "[]".to_string()
    } else {
        let items = problems
            .iter()
            .map(|problem| {
                format!(
                    "    {{\n      \"code\": {},\n      \"detail\": {}\n    }}",
                    json_string(problem.code), json_string(&problem.detail)
                )
            })
            .collect::<Vec<_>>()
            .join(",\n");
        format!("[\n{}\n  ]", items)
    };
    format!(
        "{{\n  \"ok\": true,\n  \"path\": {},\n  \"kind\": \"source\",\n  \"image_bytes\": {},\n  \"problems\": {},\n  \"diagnostics\": []\n}}\n",
        json_string(path), build.image.len(), problems_json
    )
}

/// The `listing --json` envelope: text size, sorted labels and the rendered listing.
pub fn listing_json(source: &str, path: &str) -> String {
    let build = match crate::builder::compile_source(source, path, true) {
        Ok(build) => build,
        Err(error) => return compile_error(path, &error.diagnostics),
    };
    let listing = crate::listing::render_listing(&build.artifact).unwrap_or_default();
    let mut labels: Vec<&str> = build.artifact.text_labels.keys().map(|name| name.as_ref()).collect();
    labels.sort_unstable();
    let labels_json = labels
        .iter()
        .map(|label| format!("    {}", json_string(label)))
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"ok\": true,\n  \"path\": {},\n  \"text_bytes\": {},\n  \"labels\": [\n{}\n  ],\n  \"listing\": {},\n  \"diagnostics\": []\n}}\n",
        json_string(path),
        build.artifact.text.len(),
        labels_json,
        json_string(&listing),
    )
}

/// Diagnostics for one source string, computed the way `check` does: imports
/// expanded, parsed and analysed; an empty vector means the source is clean
/// (ADR-750, used by the language server).
pub fn diagnose(source: &str, path: &str) -> Vec<crate::diagnostics::Diagnostic> {
    match crate::builder::expand_imports_owned(source.to_string(), path) {
        Ok(expanded) => match parse_owned(expanded, path) {
            Ok(mut program) => match analyze(&mut program, path) {
                Ok(()) => Vec::new(),
                Err(error) => error.diagnostics,
            },
            Err(error) => error.diagnostics,
        },
        Err(error) => error.diagnostics,
    }
}

fn compile_error(path: &str, diagnostics: &[crate::diagnostics::Diagnostic]) -> String {
    let items = diagnostics
        .iter()
        .map(|item| {
            format!(
                "    {{\n      \"code\": {},\n      \"severity\": {},\n      \"path\": {},\n      \"line\": {},\n      \"column\": {},\n      \"end_line\": {},\n      \"end_column\": {},\n      \"message\": {},\n      \"fix\": {}\n    }}",
                json_string(&item.code),
                json_string(&item.severity),
                json_string(&item.path),
                item.span.line,
                item.span.column,
                item.span.end_line,
                item.span.end_column,
                json_string(&item.message),
                json_string(&item.fix),
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"ok\": false,\n  \"path\": {},\n  \"error\": \"compile-error\",\n  \"diagnostics\": [\n{}\n  ]\n}}\n",
        json_string(path), items
    )
}
