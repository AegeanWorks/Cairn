//! The test runner (ADR-390, ADR-415): a file's `fn test_...() -> i64` functions.
//!
//! Cairn has no attributes and no module system, so a test is recognised by
//! its name: a function whose name starts with `test_`, takes no parameters
//! and returns `i64`. Zero means pass, anything else means fail. The runner
//! appends one generated `main` that calls each test in declaration order,
//! prints `ok <name>` or `FAIL <name>`, and exits 1 if any test failed.

use crate::parser::parse;
use crate::syntax::Program;

/// The harness prints this last. Without it the program stopped early, so its
/// exit code is a trap or an `exit`, not the number of failed tests.
pub const COMPLETED: &str = "cairn-test: completed\n";

/// The tests of one program and the `main` that drives them.
pub struct Plan {
    pub names: Vec<String>,
    pub harness: String,
}

/// Parse `source` and plan its tests.
pub fn plan(source: &str, path: &str) -> Result<Plan, String> {
    let program = parse(source, path).map_err(|error| error.render(None))?;
    plan_for(&program)
}

/// Plan the tests of an already parsed program.
pub fn plan_for(program: &Program) -> Result<Plan, String> {
    let mut names = Vec::new();
    for function in &program.functions {
        if function.name == "main" {
            return Err("a test file must not define main: the runner supplies it".to_string());
        }
        if !function.name.starts_with("test_") {
            continue;
        }
        if !function.parameters.is_empty() || function.return_type != "i64" {
            return Err(format!(
                "test '{}' must take no parameters and return i64",
                function.name
            ));
        }
        names.push(function.name.to_string());
    }
    if names.is_empty() {
        return Err("no tests: name a test 'fn test_something() -> i64'".to_string());
    }

    let mut harness = String::new();
    harness.push_str("\nfn main() -> i64 {\n");
    harness.push_str("    var failures: i64 = 0;\n");
    for name in &names {
        harness.push_str(&format!(
            "    if {name}() == 0 {{ print_str(b\"ok {name}\\n\"); }} else {{ print_str(b\"FAIL {name}\\n\"); failures = failures + 1; }}\n"
        ));
    }
    harness.push_str(&format!("    print_str(b\"{}\");\n", COMPLETED.escape_default()));
    // The failure count leaves the program as its exit code: 255 is the
    // largest code Windows reports, and a run that fails 255 tests is already
    // a red gate.
    harness.push_str("    if failures > 254 { return 255; }\n");
    harness.push_str("    return failures;\n");
    harness.push_str("}\n");

    Ok(Plan { names, harness })
}
