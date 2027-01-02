//! Literal-spelling tests: base prefixes and `_` digit separators.
//!
//! `0x`/`0o`/`0b` prefixes and `_` separators fold to the same integer token the
//! decimal path produces, so values, ranges and codegen are unchanged; these tests
//! pin the accepted spellings, the diagnostics for malformed forms, and that both
//! compiler pipelines agree.

use cairn_rs::lexer::{tokenize, Token};
use cairn_rs::parser::parse;
use cairn_rs::sema::analyze;
use std::path::Path;

fn tokens(source: &str) -> Vec<Token> {
    tokenize(source, "<source>").unwrap()
}

fn int_values(source: &str) -> Vec<u64> {
    tokens(source)
        .into_iter()
        .filter(|t| t.kind == "int")
        .map(|t| t.value)
        .collect()
}

fn error_of<T>(result: Result<T, cairn_rs::diagnostics::DiagnosticError>) -> cairn_rs::diagnostics::Diagnostic {
    let error = result.err().expect("expected a diagnostic error");
    error.diagnostics[0].clone()
}

fn codes(source: &str) -> Vec<String> {
    let mut program = match parse(source, "<source>") {
        Ok(program) => program,
        Err(error) => return error.diagnostics.into_iter().map(|item| item.code).collect(),
    };
    match analyze(&mut program, "<source>") {
        Ok(()) => Vec::new(),
        Err(error) => error.diagnostics.into_iter().map(|item| item.code).collect(),
    }
}

fn run(source: &str, name: &str, optimise: bool) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let binary = root.join("rust/target/debug/cairn-rs").with_extension("exe");
    let folder = std::env::temp_dir().join(format!("cairn-literals-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{name}.crn"));
    std::fs::write(&path, source).unwrap();
    let mut command = std::process::Command::new(binary);
    command.arg("run").arg(&path);
    if !optimise {
        command.arg("--no-optimize");
    }
    let output = command.output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_file(&path);
    String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn assert_both(source: &str, name: &str, expected: &str) {
    assert_eq!(run(source, name, false), expected, "{name} without optimisation");
    assert_eq!(run(source, name, true), expected, "{name} optimised");
}

#[test]
fn hex_octal_binary_literals_lex_to_values() {
    assert_eq!(int_values("0x0202 0o777 0b1010;"), vec![514, 511, 10]);
}

#[test]
fn separators_and_capital_hex_digits_lex_to_values() {
    assert_eq!(
        int_values("0xDEAD_BEEF 0b1010_1010 1_000_000;"),
        vec![3_735_928_559, 170, 1_000_000]
    );
}

#[test]
fn hex_e_stays_a_digit_not_a_float_start() {
    let tokens = tokens("0x1e3;");
    assert_eq!(tokens.iter().filter(|t| t.kind == "int").count(), 1);
    assert_eq!(int_values("0x1e3;"), vec![483]);
}

#[test]
fn hex_u64_max_lexes_so_unary_minus_can_spell_it() {
    assert_eq!(int_values("0xFFFFFFFFFFFFFFFF;"), vec![u64::MAX]);
}

#[test]
fn hex_overflow_is_e1003_with_the_spelling() {
    let diagnostic = error_of(tokenize("0x1FFFFFFFFFFFFFFFF;", "<source>"));
    assert_eq!(diagnostic.code, "E1003");
    assert!(diagnostic.message.contains("0x1FFFFFFFFFFFFFFFF"), "{}", diagnostic.message);
}

#[test]
fn a_base_prefix_needs_its_first_digit() {
    for source in ["0x", "0x_", "0b", "0b2", "0o8"] {
        let diagnostic = error_of(tokenize(source, "<source>"));
        assert_eq!(diagnostic.code, "E1006", "{source}");
    }
}

#[test]
fn a_separator_between_float_digits_keeps_the_value() {
    let only = tokens("1_000.5;").into_iter().find(|t| t.kind == "float").unwrap();
    assert_eq!(f64::from_bits(only.value), 1000.5);
}

#[test]
fn unsigned_ranges_apply_to_prefixed_spellings() {
    assert_eq!(
        codes("fn main() -> i64 { let x: u32 = 0x1FFFFFFFF; return 0; }"),
        vec!["E3023"]
    );
    assert!(codes("fn main() -> i64 { let x: u32 = 0xFFFFFFFF; return 0; }").is_empty());
    assert!(codes("fn main() -> i64 { let x: i64 = -0x8000000000000000; return 0; }").is_empty());
}

#[test]
fn prefixed_literals_compile_and_run_in_both_pipelines() {
    let source = "fn main() -> i64 { print(0x0202 + 0b101 + 1_000); return 0; }";
    assert_both(source, "prefixed-literals", "1519");
}
