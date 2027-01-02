//! The diagnostic code registry: one record per code the compiler can emit.
//!
//! Codes are a contract (ADR-003), so they live in one place instead of only inside the raise site.
//! Families: E1xxx lexer, E2xxx parser, E3xxx semantics, E4xxx linker, Vxxxx verification of a built artifact.

use std::collections::BTreeSet;

/// One diagnostic code: its stage family and a one-line statement of what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code {
    pub code: &'static str,
    pub stage: &'static str,
    pub summary: &'static str,
}

impl Code {
    pub const fn new(code: &'static str, stage: &'static str, summary: &'static str) -> Self {
        Self { code, stage, summary }
    }
}

/// Every registered code, in registry order.
pub const REGISTRY: &[Code] = &[
    Code::new("E1001", "lexer", "Unexpected character"),
    Code::new("E1004", "lexer", "Unterminated string or unknown escape"),
    Code::new("E1003", "lexer", "Integer literal does not fit in i64"),
    Code::new("E1005", "lexer", "Float literal malformed or out of range"),
    Code::new("E1006", "lexer", "Malformed integer literal prefix"),
    Code::new("E2001", "parser", "Grammar expected a specific token"),
    Code::new("E2002", "parser", "Unknown type"),
    Code::new("E2003", "parser", "Assignment target is not a name"),
    Code::new("E2004", "parser", "Expression statement with no effect"),
    Code::new("E2005", "parser", "For range missing '..' or '..='"),
    Code::new("E2006", "parser", "Expression nests too deeply"),
    Code::new("E2007", "parser", "Package manifest or dependency error"),
    Code::new("E3001", "semantics", "Duplicate function"),
    Code::new("E3003", "semantics", "Unknown function"),
    Code::new("E3004", "semantics", "Wrong argument count"),
    Code::new("E3005", "semantics", "Assignment to an immutable binding"),
    Code::new("E3006", "semantics", "Duplicate binding or parameter"),
    Code::new("E3007", "semantics", "Undeclared name"),
    Code::new("E3008", "semantics", "break or continue outside a loop"),
    Code::new("E3009", "semantics", "Function can finish without returning"),
    Code::new("E3010", "semantics", "More than sixteen parameters"),
    Code::new("E3011", "semantics", "Missing or ill-formed main"),
    Code::new("E3012", "semantics", "Builtin redefined or used as a value"),
    Code::new("E3013", "semantics", "exit used inside an expression instead of as a statement"),
    Code::new("E3014", "semantics", "Array binding initializer is not a matching array literal"),
    Code::new("E3015", "semantics", "Indexed value is not an array"),
    Code::new("E3016", "semantics", "Array name used as a value (must be indexed)"),
    Code::new("E3017", "semantics", "Static array index is out of the declared range"),
    Code::new("E3018", "semantics", "Call argument does not match an array parameter"),
    Code::new("E3019", "semantics", "i64 and f64 mixed without a cast"),
    Code::new("E3020", "semantics", "Float value where i64 is required"),
    Code::new("E3022", "semantics", "Negative value in an unsigned type"),
    Code::new("E3023", "semantics", "Integer literal does not fit the unsigned type"),
    Code::new("E3024", "semantics", "A struct field cannot initialize a binding"),
    Code::new("E3025", "semantics", "Struct name collides with a type, function or builtin"),
    Code::new("E3026", "semantics", "Duplicate struct field"),
    Code::new("E3027", "semantics", "Struct field type is not a scalar, f64, slice or aggregate"),
    Code::new("E3028", "semantics", "Struct initializer or constructor does not match a struct"),
    Code::new("E3029", "semantics", "Field access or assignment needs a struct binding and field"),
    Code::new("E3031", "semantics", "Enum name, variant name or payload type conflict"),
    Code::new("E3033", "semantics", "Enum match or initializer error"),
    Code::new("E3034", "semantics", "Variant belongs to another enum"),
    Code::new("E3036", "semantics", "Aggregate literal must be bound before use"),
    Code::new("E3037", "semantics", "Aggregate return exceeds four words"),
    Code::new("E3038", "semantics", "Aggregate return value is not a binding or call"),
    Code::new("E3039", "semantics", "Constant declaration or assignment error"),
    Code::new("E3040", "semantics", "Constant table used as a scalar or written"),
    Code::new("E3041", "semantics", "Aggregate assigned from a mismatched value"),
    Code::new("E3042", "semantics", "Extern declaration, name or call error"),
    Code::new("E3043", "semantics", "Aggregate argument passed to a pointer parameter"),
    Code::new("E3044", "semantics", "Propagation operator outside a binding initializer"),
    Code::new("E3045", "semantics", "Propagation needs a function returning Outcome"),
    Code::new("E3046", "semantics", "Propagation operand is not an Outcome value"),
    Code::new("E3047", "semantics", "Binding initialized with propagation is not i64"),
    Code::new("E3048", "semantics", "Struct pointer argument needs a matching struct binding"),
    Code::new("E3049", "semantics", "Function value signature or type mismatch"),
    Code::new("E3050", "semantics", "Generic type parameter cannot be inferred or is misused"),
    Code::new("E3051", "semantics", "Declaration is private to its module"),
    Code::new("E3052", "semantics", "Module is declared twice or collides with another declaration"),
    Code::new("E3053", "semantics", "heap_free block does not trace to a heap_alloc"),
    Code::new("E3054", "semantics", "str value used where another type is required"),
    Code::new("E3055", "semantics", "scalar value used where str is required"),
    Code::new("E4001", "linker", "Linker could not build the image for the target"),

    Code::new("V0001", "verify", "DOS or PE signature is missing"),
    Code::new("V0002", "verify", "COFF header does not describe an amd64 image"),
    Code::new("V0003", "verify", "Optional header is not PE32+ console"),
    Code::new("V0004", "verify", "Section table is not .text, .rdata, .data"),
    Code::new("V0005", "verify", "Section alignment or raw pointer is wrong"),
    Code::new("V0006", "verify", "Entry point is outside .text"),
    Code::new("V0007", "verify", "Import directory is missing or outside .rdata"),
    Code::new("V0008", "verify", "Image size does not match the section layout"),
    Code::new("V0009", "verify", "A section has the wrong permissions"),
    Code::new("V0010", "verify", "The file is shorter than its section table claims"),
];

/// The registered code with this name, if any.
pub fn by_code(code: &str) -> Option<&'static Code> {
    REGISTRY.iter().find(|entry| entry.code == code)
}

/// Registered codes grouped by stage, in registry order, for the capabilities manifest.
pub fn codes_by_stage() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut grouped: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    for entry in REGISTRY {
        if let Some((_, codes)) = grouped.iter_mut().find(|(stage, _)| *stage == entry.stage) {
            codes.push(entry.code);
        } else {
            grouped.push((entry.stage, vec![entry.code]));
        }
    }
    grouped
}

/// Every `[EV]dddd` code literal in quoted source text, which is what the compiler emits.
///
/// This mirrors `cairn.codes.codes_in_source` without a regex dependency: only quoted spans are
/// inspected, and a code is an `E` or `V` followed by exactly four ASCII digits.
pub fn codes_in_source(texts: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for text in texts {
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            let quote = bytes[index];
            if quote != b'\'' && quote != b'"' {
                index += 1;
                continue;
            }
            index += 1;
            let start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            let inner = &text[start..index];
            let chars: Vec<char> = inner.chars().collect();
            if chars.len() == 5
                && (chars[0] == 'E' || chars[0] == 'V')
                && chars[1..].iter().all(|c| c.is_ascii_digit())
            {
                found.insert(inner.to_string());
            }
            index += 1;
        }
    }
    found
}
