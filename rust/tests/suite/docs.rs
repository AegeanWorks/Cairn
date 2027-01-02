//! The written contract and the machine contract must agree.
//!
//! `SPEC.md` is the law an agent reads; `capabilities` is what the compiler
//! publishes. These checks fail when one drifts from the other.

use std::path::Path;

fn project_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crate lives under the project root")
        .to_path_buf()
}

fn spec() -> String {
    std::fs::read_to_string(project_root().join("SPEC.md"))
        .expect("SPEC.md is part of the contract")
}

#[test]
fn spec_names_every_compiler_type() {
    let spec = spec();
    for name in cairn_rs::parser::TYPE_NAMES {
        assert!(
            spec.contains(&format!("`{name}`")),
            "SPEC.md does not name the compiler type `{name}`"
        );
    }
}

#[test]
fn spec_does_not_claim_a_retired_oracle() {
    let spec = spec();
    assert!(
        !spec.contains("Python standard library only"),
        "SPEC.md still claims the retired Python compiler"
    );
    assert!(
        !spec.contains("../cairn/"),
        "SPEC.md still points at the absent Python reference"
    );
}

#[test]
fn capabilities_publish_the_spec_types() {
    let json = cairn_rs::capabilities::capabilities_json();
    for name in cairn_rs::parser::TYPE_NAMES {
        assert!(
            json.contains(&format!("\"{name}\"")),
            "capabilities omits the type `{name}`"
        );
    }
    assert!(
        !json.contains("Float arrays are not supported"),
        "capabilities still denies the float arrays the compiler accepts"
    );
}

#[test]
fn every_registered_code_is_documented_and_published() {
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    let json = cairn_rs::capabilities::capabilities_json();
    for entry in cairn_rs::codes::REGISTRY {
        assert!(
            readme.contains(&format!("| {} |", entry.code)),
            "README.md does not document the registered code {}",
            entry.code
        );
        assert!(
            json.contains(&format!("\"code\": \"{}\"", entry.code)),
            "capabilities omits the registered code {}",
            entry.code
        );
        assert!(
            json.contains(&format!("\"summary\": \"{}\"", entry.summary)),
            "capabilities omits the summary of {}",
            entry.code
        );
    }
}

#[test]
fn spec_matches_the_shipped_surface() {
    let spec = spec();
    for stale in [
        "One target only",
        "no structs",
        "No `match`",
        "Two files are never joined",
        "no `use`, no import",
        "8 parameters",
        "eight parameters",
    ] {
        assert!(
            !spec.contains(stale),
            "SPEC.md still carries the stale claim {stale:?}"
        );
    }
    for shipped in [
        "sixteen parameters",
        "ELF64",
        "`--target linux`",
        "mod name { ... }",
        "import \"relative/path.crn\";",
        "match value { Variant(a, b) => { ... } ... }",
        "struct Name { field: T, ... }",
        "enum Name { Variant, Variant(T, ...) }",
    ] {
        assert!(
            spec.contains(shipped),
            "SPEC.md does not describe the shipped surface {shipped:?}"
        );
    }
}

#[test]
fn llm_system_matches_the_shipped_surface() {
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    for stale in [
        "At most 8 parameters",
        "Elements are 8 bytes",
        "array element sizes are not part of 0.2.0",
        "String variables, structs",
        "any import",
    ] {
        assert!(
            !card.contains(stale),
            "LLM_SYSTEM.md still carries the stale claim {stale:?}"
        );
    }
    for shipped in [
        "At most 16 parameters",
        "compact array element sizes",
        "Inline `mod name { ... }`",
        "extern fn",
        "`match`",
        "`struct`",
        "`import \"relative/path.crn\";`",
    ] {
        assert!(
            card.contains(shipped),
            "LLM_SYSTEM.md does not describe the shipped surface {shipped:?}"
        );
    }
    let forbidden = card
        .lines()
        .find(|line| line.starts_with("`function func def"))
        .expect("LLM_SYSTEM.md names its forbidden keyword list");
    assert!(!forbidden.contains(" match"), "match is a shipped keyword");
    assert!(!forbidden.contains(" extern"), "extern is a shipped keyword");
}

#[test]
fn capabilities_publish_the_stability_contract() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"stability\": {"), "capabilities omits the stability object");
    assert!(json.contains("\"status\": \"stable\""));
    assert!(json.contains("\"policy\": \"ADR-727\""));
    assert!(json.contains("\"reserved_codes\": ["));
    assert!(json.contains("\"E1002\""));
    assert!(json.contains("\"E3002\""));
    assert!(json.contains("one minor version"));
    let spec = spec();
    assert!(spec.contains("## 17. Stability and deprecation"));
    assert!(spec.contains("`E1002` and `E3002` are reserved and never emitted"));
    assert!(spec.contains("capabilities.stability"));
}

#[test]
fn capabilities_publish_dynamic_array_bounds_checks() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(
        json.contains("dynamic indices checked at run time"),
        "capabilities arrays.index must describe the runtime bounds check"
    );
    assert!(
        json.contains("\"array_bounds\": \"a dynamic fixed-array index out of range traps with exit code 3, like a slice index; the message names the source file and line\""),
        "capabilities semantics must publish the array bounds trap"
    );
    assert!(
        json.contains("array and slice indices trap with exit code 3 when out of range"),
        "the no-undefined-behaviour guarantee must cover array bounds"
    );
    let spec = spec();
    assert!(spec.contains("checked at run time against `N` with one unsigned comparison"));
    assert!(spec.contains("| Array or slice index out of range | Trap: `cairn: runtime error at <file>:<line>: index out of range`"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("dynamic indices are checked at run time"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_function_values() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"function_values\": {"), "capabilities omits the function_values object");
    assert!(json.contains("\"type\": \"fn(T, ...) -> R in a local, parameter or return type position: 0 to 4 scalar parameters and a scalar return, stored canonically as fn(a,b)->r (ADR-737)\""));
    assert!(json.contains("the pointer in r10, result in rax or xmm0"));
    assert!(json.contains("assigning, passing, returning or calling with a different signature is E3049"));
    assert!(json.contains("\"code\": \"E3049\""));
    assert!(json.contains("\"summary\": \"Function value signature or type mismatch\""));
    let spec = spec();
    assert!(spec.contains("### 6.6 Function values"));
    assert!(spec.contains("A function value type is written `fn(T, ...) -> R`"));
    assert!(spec.contains("| \"fn\" \"(\" [ scalar-type { \",\" scalar-type } ] \")\" \"->\" scalar-type"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Function values: `fn(T, ...) -> R` (0 to 4 scalar parameters, scalar return)"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_generic_functions() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"generics\": {"), "capabilities omits the generics object");
    assert!(json.contains("\"declaration\": \"fn name<T, ...>(a: T, ...) -> T: a generic function template over scalar type parameters, monomorphised per call (ADR-738);"));
    assert!(json.contains("one concrete function is emitted per distinct signature, named name$i64 or name$i64$f64 in the image"));
    assert!(json.contains("\"inference\": \"every type parameter must be the whole type of at least one parameter;"));
    assert!(json.contains("\"code\": \"E3050\""));
    assert!(json.contains("\"summary\": \"Generic type parameter cannot be inferred or is misused\""));
    let spec = spec();
    assert!(spec.contains("### 6.7 Generic functions"));
    assert!(spec.contains("A function declaration may take a non-empty type parameter list after its name:"));
    assert!(spec.contains("type-params  ::= \"<\" ident { \",\" ident } \">\""));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Generic functions (monomorphised): declare `fn max_of<T>(a: T, b: T) -> T"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_module_visibility() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"nested\": \"a mod block inside a mod block registers under outer::inner:: (a::b::member)"));
    assert!(json.contains("\"visibility\": \"pub makes a module member (function, constant, struct, enum, extern, nested module) visible outside its module;"));
    assert!(json.contains("a non-pub member is private to the defining module and the modules nested in it (E3051)"));
    assert!(json.contains("\"scoped_members\": \"inside a module an unqualified member name"));
    assert!(json.contains("\"duplicates\": \"a module path declared twice, or colliding with another declaration of the same name, is E3052\""));
    assert!(json.contains("\"code\": \"E3051\""));
    assert!(json.contains("\"summary\": \"Declaration is private to its module\""));
    assert!(json.contains("\"code\": \"E3052\""));
    assert!(json.contains("\"summary\": \"Module is declared twice or collides with another declaration\""));
    let spec = spec();
    assert!(spec.contains("| pub"));
    assert!(spec.contains("A member marked `pub` is the module's public surface"));
    assert!(spec.contains("A member without `pub` is private"));
    assert!(spec.contains("`E3051`. A private nested module hides its public members too."));
    assert!(spec.contains("A module path declared"));
    assert!(spec.contains("twice, or colliding with another declaration of the same name, is `E3052`"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Modules: `mod name { ... }` registers its members as `name::member`"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3051 | Declaration is private to its module |"));
    assert!(readme.contains("| E3052 | Module is declared twice or collides with another declaration |"));
    assert!(readme.contains("- **Modules**: `mod name { ... }` registers members as `name::member`"));
}

#[test]
fn capabilities_publish_the_strings_contract() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"str_concat\": \"str_concat(s, t) -> str;"), "capabilities omits str_concat");
    assert!(json.contains("\"str_from_bytes\": \"str_from_bytes(b) -> str;"), "capabilities omits str_from_bytes");
    assert!(json.contains("\"str_from_i64\": \"str_from_i64(n) -> str;"), "capabilities omits str_from_i64");
    assert!(json.contains("\"str_from_f64\": \"str_from_f64(x, decimals) -> str;"), "capabilities omits str_from_f64");
    assert!(json.contains("\"str_slice\": \"str_slice(s, start, end) -> str;"), "capabilities omits str_slice");
    let spec = spec();
    assert!(spec.contains("A `str` value is an `i64` handle to an immutable,"), "SPEC omits the str contract (ADR-755)");
    assert!(spec.contains("`E3054`") && spec.contains("`E3055`"), "SPEC omits the str mixing codes");
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("`str` is a scalar type (ADR-755)"), "LLM_SYSTEM omits the str bullet");
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("`str` is a scalar type (ADR-755)"), "README omits the str bullet");
    assert!(readme.contains("| E3054 |") && readme.contains("| E3055 |"), "README omits the str diagnostic rows");
}

#[test]
fn capabilities_publish_the_heap_contract() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"heap\": {"), "capabilities omits the heap object");
    assert!(json.contains("\"heap_alloc\": \"heap_alloc(n) -> []u8;"));
    assert!(json.contains("\"heap_free\": \"heap_free(s) -> i64;"));
    assert!(json.contains("null-failure convention"));
    assert!(json.contains("anonymous mmap/munmap syscalls"));
    assert!(
        json.contains("heap_free must receive a live pointer from heap_alloc, otherwise behaviour is undefined"),
        "the no-undefined-behaviour guarantee must state the heap ownership rule"
    );
    let spec = spec();
    assert!(spec.contains("Heap (ADR-729)"));
    assert!(spec.contains("`heap_alloc(n) -> []u8`"));
    assert!(spec.contains("`heap_free(s) -> i64`"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("`heap_alloc(n) -> []u8`"));
    assert!(card.contains("`heap_free(h) -> i64`"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("`heap_alloc(n)`"));
    assert!(
        json.contains("\"check_heap\": \"build with --check-heap"),
        "capabilities omits the guarded-heap surface"
    );
    assert!(
        json.contains("\"origin_lint\": \"always on: heap_free whose block provably cannot trace"),
        "capabilities omits the heap origin lint"
    );
    assert!(spec.contains("The heap ownership contract, checked and unchecked (ADR-754)"));
    assert!(spec.contains("traps: `double free`"));
    assert!(spec.contains("traps: `heap block corrupted`"));
    assert!(spec.contains("traps: `heap use after free`"));
    assert!(readme.contains("`--check-heap` guards every block"));
    assert!(card.contains("Built with `--check-heap`"));
    assert!(card.contains("The always-on lint `E3053`"));
    assert!(readme.contains("`heap_free(h)`"));
}

#[test]
fn capabilities_publish_both_targets_and_module_support() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"default\": \"windows\""));
    assert!(json.contains("\"targets\": ["));
    assert!(json.contains("\"name\": \"linux\""));
    assert!(json.contains("\"format\": \"ELF64 executable\""));
    assert!(json.contains("\"file_modules\""));
    assert!(json.contains("relative/path.crn"));
    let expected = format!(
        "one static .bss region ({} MiB) plus a byte cursor; no syscall",
        cairn_rs::runtime::ARENA_SIZE >> 20
    );
    assert!(
        json.contains(&expected),
        "capabilities must publish the real arena size: missing {:?}",
        expected
    );
}

#[test]
fn capabilities_and_docs_publish_the_outcome_contract() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"outcome\": {"), "capabilities omits the outcome object");
    assert!(json.contains("Outcome, Ok and Err are predeclared in every program; the three names are reserved (ADR-730)"));
    assert!(json.contains("return a binding, a call or a variant constructor of that enum"));
    assert!(json.contains("\"propagation\": \"let x: i64 = call(...)?;"));
    for code in ["E3044", "E3045", "E3046", "E3047"] {
        assert!(json.contains(&format!("\"code\": \"{code}\"")), "capabilities omits {code}");
    }
    let spec = spec();
    assert!(spec.contains("### 6.5 Outcome and propagation"));
    assert!(spec.contains("The one predeclared type is the enum `Outcome { Ok(i64), Err(i64) }`"));
    assert!(spec.contains("## 9. No dependency injection, one predeclared type"));
    assert!(spec.contains("A postfix `?` is a propagation"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Outcome: `Outcome` is predeclared"));
    assert!(card.contains("let x: i64 = call(...)?;"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("- **Outcome**: `Outcome` is predeclared"));
    assert!(readme.contains("| E3045 | Propagation needs a function returning Outcome |"));
}

#[test]
fn capabilities_and_docs_publish_float_fields_and_payloads() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"payload\": \"integer scalars, f64, a []T slice or a declared struct or enum in this wave; an f64 payload slot holds its bit pattern\""));
    assert!(json.contains("\"fields\": \"i64, usize, u8, f64, u32, u64, a []T slice, or a declared struct or enum in this wave\""));
    assert!(json.contains("\"layout\": \"declaration order, one 8-byte slot per scalar or f64 field, two slots (data, length) per []T slice field, the inner aggregate's slots per declared struct or enum field, no padding\""));
    assert!(json.contains("\"summary\": \"Struct field type is not a scalar, f64, slice or aggregate\""));
    let spec = spec();
    assert!(spec.contains("An `f64` field or payload occupies one slot holding its IEEE-754 bit pattern (ADR-731)"));
    assert!(spec.contains("Each payload `T` is an integer scalar, `f64` (ADR-731), a `[]T` slice (ADR-735) or a declared struct or enum (ADR-736)"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("each payload `T` is an integer scalar, `f64` or a `[]T` slice"));
    assert!(card.contains("record with integer, `f64` or `[]T` slice fields"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_slice_enum_payloads() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"payload\": \"integer scalars, f64, a []T slice or a declared struct or enum in this wave; an f64 payload slot holds its bit pattern\""));
    assert!(json.contains("\"slice_payloads\": \"a []T payload occupies two slots (data word, length) like a slice binding after the tag:"));
    assert!(json.contains("a match arm binding is a slice value (ADR-735)\""));
    let spec = spec();
    assert!(spec.contains("Each payload `T` is an integer scalar, `f64` (ADR-731), a `[]T` slice (ADR-735) or a declared struct or enum (ADR-736)"));
    assert!(spec.contains("(two slots per `[]T` slice payload, ADR-735; the inner slots per nested aggregate payload, ADR-736)"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("each payload `T` is an integer scalar, `f64` or a `[]T` slice"));
    assert!(card.contains("the match binding is a slice value"));
}

#[test]
fn capabilities_and_docs_publish_sret_and_the_c_facing_layout() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("wider returns write through a hidden destination pointer passed as argument word 0 (ADR-732)"));
    assert!(json.contains("C-facing layout: a struct's bytes are one little-endian 8-byte field per field in declaration order"));
    assert!(json.contains("\"struct_pointers\": \"*Name (Name a declared struct) takes a binding of that struct;"));
    assert!(json.contains("\"code\": \"E3048\""));
    assert!(json.contains("\"summary\": \"Struct pointer argument needs a matching struct binding\""));
    let spec = spec();
    assert!(spec.contains("C-facing layout (ADR-732, completing ADR-398)"));
    assert!(spec.contains("wider aggregate return uses the hidden destination pointer (ADR-732)"));
    assert!(spec.contains("`*Struct` pointers"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("A `*Struct` extern parameter (a declared struct) takes a binding of that struct"));
    assert!(card.contains("hidden destination pointer (argument word 0)"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_file_modules_and_use_aliases() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"file_modules\": \"a line 'mod name;' (or 'pub mod name;') at top level or inside a module body expands the file 'name.crn' (or 'name/mod.crn') beside the source into an inline 'mod name { ... }' block before parsing (ADR-740)"));
    assert!(json.contains("\"use\": \"'use path::to::member [as alias];' at top level or inside a mod body binds the alias"));
    assert!(json.contains("a bound name declared twice or colliding with a member of the same module is E3006"));
    assert!(json.contains("'pub use' re-exports are rejected (E2001)"));
    let spec = spec();
    assert!(spec.contains("| pub | use"));
    assert!(spec.contains("A line `mod name;` (optionally `pub mod name;`, any indentation) names a file module"));
    assert!(spec.contains("A line `use path::to::member [as alias];` at top level or inside a `mod` body (ADR-740)"));
    assert!(spec.contains("use-item     ::= \"use\" path [ \"as\" ident ] \";\""));
    assert!(spec.contains("\"mod\" ident \";\""));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("A line `mod name;` (or `pub mod name;`, any indent) reads `name.crn` (or"));
    assert!(card.contains("`use path::to::member [as alias];` (top level or inside a `mod` body)"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("`mod name;` reads `name.crn` or"));
    assert!(readme.contains("`use path [as alias];` binds a member or module alias"));
}

#[test]
fn capabilities_and_docs_publish_packages() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"packages\": {"), "capabilities omits the packages object");
    assert!(json.contains("\"manifest\": \"cairn.toml beside the main source: [package] name ="));
    assert!(json.contains("local path dependencies only: each dependency directory carries its own cairn.toml"));
    assert!(json.contains("\"errors\": \"a malformed manifest, missing dependency directory/manifest/root source, name or version mismatch, duplicate path or cycle is E2007\""));
    assert!(json.contains("\"code\": \"E2007\""));
    assert!(json.contains("\"summary\": \"Package manifest or dependency error\""));
    let spec = spec();
    assert!(spec.contains("A package is a directory carrying `cairn.toml` beside its sources (ADR-741)"));
    assert!(spec.contains("Declare local path dependencies only in `cairn.toml` beside the main source"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Packages: a `cairn.toml` beside the main source declares `[package]`"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E2007 | Package manifest or dependency error |"));
    assert!(readme.contains("- **Packages**: a `cairn.toml` beside the source declares `[package]` name/version"));
}

#[test]
fn capabilities_and_docs_publish_the_package_cli() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"package\": \"list or scaffold packages (ADR-749): 'package new NAME [--dir DIR] [--force]' writes cairn.toml, NAME.crn and main.crn; 'package list [PATH]' prints name, version and the dependency-first closure\""));
    assert!(json.contains("\"--dir\": \"package new: parent directory, default the working directory\""));
    assert!(json.contains("\"--force\": \"package new: rewrite the scaffold files in an existing package directory (other files are kept)\""));
    let spec = spec();
    assert!(spec.contains("rust/target/release/cairn-rs.exe package new NAME [--dir DIR] [--force]"));
    assert!(spec.contains("rust/target/release/cairn-rs.exe package list [PATH]"));
    assert!(spec.contains("`package new NAME [--dir DIR] [--force]` scaffolds a buildable package in `DIR/NAME`"));
    assert!(spec.contains("`package list [PATH]` (default the working directory) prints `name:`, `version:` and the dependency closure"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("Package CLI (ADR-749): `cairn-rs package new NAME [--dir DIR] [--force]` scaffolds"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("`package new NAME [--dir DIR] [--force]` scaffolds a"));
    assert!(readme.contains("`package list [PATH]` prints name, version and the dependency closure (ADR-749)."));
}

#[test]
fn capabilities_and_docs_publish_the_language_server() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"lsp\": \"serve the language server protocol over stdin/stdout (ADR-750)"));
    let spec = spec();
    assert!(spec.contains("rust/target/release/cairn-rs.exe lsp"));
    assert!(spec.contains("`lsp` serves the language server protocol over stdin/stdout"));
    assert!(spec.contains("an `exit` without `shutdown` answers `1`"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("Language server (ADR-750): `cairn-rs lsp` speaks"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("`cairn-rs lsp` serves the language server protocol over stdin/stdout"));
    assert!(readme.contains("│   │   ├── lsp.rs"));
}

#[test]
fn capabilities_and_docs_publish_the_stdlib_package() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"stdlib\": {"), "capabilities omits the stdlib object");
    assert!(json.contains("\"package\": \"lib/std is a local path-dependency package named 'std' (version 0.1.0, no dependencies) of ordinary Cairn modules written over the builtin surface (ADR-742)"));
    assert!(json.contains("\"scalar\": \"generic helpers max_of<T>, min_of<T>, clamp_of<T> over any scalar type"));
    assert!(json.contains("\"num\": \"i64 helpers is_even, is_odd, div_floor, div_ceil, mod_floor"));
    assert!(json.contains("\"outcome\": \"helpers over the predeclared Outcome: is_ok, unwrap_or, code_or\""));
    assert!(json.contains("\"bytes\": \"byte-slice helpers is_blank and trim_span_len over ASCII blank bytes"));
    assert!(json.contains("\"sync\": \"spin-lock helpers lock_acquire and lock_release over the atomic builtins"));
    assert!(json.contains("\"compiler_core\": \"separate from the stdlib: lib/core.crn is the Cairn-written compiler core"));
    let spec = spec();
    assert!(spec.contains("A user standard library package lives in `lib/std` (ADR-742)"));
    assert!(spec.contains("`lib/core.crn` used by the self-hosting smoke diagnostic is separate and is not part of"));
    assert!(spec.contains("package `std`."));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Stdlib package (user library over the builtins, `lib/std`, ADR-742): depend on it with"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_named_runtime_traps() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"runtime_traps\": \"a trap flushes buffered stdout, writes 'cairn: runtime error at <file>:<line>: <kind>' to stderr and exits 3 (ADR-743)"));
    assert!(json.contains("kinds: index out of range, slice index out of range, slice out of range, unaligned atomic access, divide by zero, arena exhausted, map is full, syscall is not available on the windows target, runtime error"));
    assert!(json.contains("\"division_by_zero\": \"integer division traps: stderr message naming the source file and line, exit code 3\""));
    let spec = spec();
    assert!(spec.contains("| Runtime trap report (ADR-743) | Every trap flushes buffered stdout first, writes `cairn: runtime error at <file>:<line>: <kind>` to stderr and exits 3"));
    assert!(spec.contains("| Integer division by zero | Trap: `cairn: runtime error at <file>:<line>: divide by zero` on stderr, exit code 3 |"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Runtime traps: flush buffered stdout, write `cairn: runtime error at <file>:<line>: <kind>`"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| Runtime trap message | `cairn: runtime error at <file>:<line>: <kind>` on stderr after flushing stdout; exit 3 |"));
}

#[test]
fn capabilities_and_docs_publish_bounds_check_elision() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"bounds_elision\": \"a counted loop (while i < N, N positive literal;"));
    assert!(json.contains("proves a[i] in bounds when N <= element count and skips the runtime check (ADR-733);"));
    assert!(json.contains("a guarded decrement loop (while j >= L && ..., L a non-negative literal as the first conjunct; j seeded from a proven slot minus a literal and only lowered by non-negative literal steps) proves its later conjuncts, body and post-loop accesses through j and j + K the same way (ADR-752)\""));
    let spec = spec();
    assert!(spec.contains("A counted loop proves `a[i]` in bounds without a runtime check (ADR-733)"));
    assert!(spec.contains("unless a counted loop proves `i < N <= count` (ADR-733)"));
    assert!(spec.contains("A guarded decrement loop proves its own indices (ADR-752)"));
    assert!(spec.contains("literal shift of a proven counter (`a[i + 1]`) inherits the shifted fact the same way (ADR-752)"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("proves `a[i]` in bounds and drops the check (ADR-733)"));
    assert!(card.contains("proves its `a[j]`/`a[j + K]` accesses"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("(a counted loop's proven `a[i]` is elided, ADR-733; a guard-bounded decrement loop's `a[j]`/`a[j + K]` too, ADR-752)"));
}

#[test]
fn capabilities_and_docs_publish_slice_struct_fields() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"fields\": \"i64, usize, u8, f64, u32, u64, a []T slice, or a declared struct or enum in this wave\""));
    assert!(json.contains("\"layout\": \"declaration order, one 8-byte slot per scalar or f64 field, two slots (data, length) per []T slice field, the inner aggregate's slots per declared struct or enum field, no padding\""));
    assert!(json.contains("\"slice_fields\": \"a []T field occupies two slots (data word, length) like a slice binding:"));
    assert!(json.contains("\"summary\": \"Struct field type is not a scalar, f64, slice or aggregate\""));
    let spec = spec();
    assert!(spec.contains("two slots (data word, then length) per `[]T` slice field"));
    assert!(spec.contains("A `[]T` slice field is a slice value (ADR-734)"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("a slice field takes two slots (data, length)"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_nested_aggregates() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"aggregate_fields\": \"a field naming a declared struct or enum (not Buf or Map) nests that aggregate's slots inline:"));
    assert!(json.contains("\"aggregate_payloads\": \"a payload naming a declared struct or enum (not Buf or Map) nests that aggregate's slots after the tag:"));
    assert!(json.contains("a struct or enum field or payload nests its inner aggregate's slots inline (ADR-736)\""));
    assert!(json.contains("\"struct\": \"one slot per scalar or f64 field, two per []T slice field, the inner aggregate's slots per nested struct or enum field, declaration order, no padding\""));
    assert!(json.contains("\"aggregate_words\": \"arguments move one word per slot;"));
    let spec = spec();
    assert!(spec.contains("struct- or enum-typed field (ADR-736)"));
    assert!(spec.contains("nested aggregate payload, ADR-736"));
    assert!(spec.contains("a recursive aggregate is refused (`E3027`)"));
    assert!(spec.contains("a recursive payload is refused (`E3031`)"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("nested slots after the tag"));
    assert!(card.contains("a declared struct or enum field nests the inner aggregate's slots inline"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| E3027 | Struct field type is not a scalar, f64, slice or aggregate |"));
}

#[test]
fn capabilities_and_docs_publish_atomics() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"atomics\": {"), "capabilities omits the atomics object");
    assert!(json.contains("atomic_load(s, offset), atomic_store(s, offset, value), atomic_add(s, offset, delta), atomic_swap(s, offset, value) and atomic_cas(s, offset, expected, desired)"));
    assert!(json.contains("LOCK XADD") && json.contains("LOCK CMPXCHG"));
    assert!(json.contains("unaligned atomic access"));
    assert!(json.contains("\"atomic_add\": {"), "capabilities omits the atomic_add builtin");
    assert!(json.contains("\"atomic_cas\": {"), "capabilities omits the atomic_cas builtin");
    let spec = spec();
    assert!(spec.contains("Atomics (ADR-745): `atomic_load(s, offset) -> i64`"));
    assert!(spec.contains("| Atomic word operations (ADR-745) | `atomic_load/store/add/swap/cas(s, offset, ...)` on an aligned 8-byte word"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- `atomic_load(s, offset)`, `atomic_store(s, offset, value)`, `atomic_add(s, offset, delta)`"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| Atomics (ADR-745) | `atomic_load/store/add/swap/cas(s, offset, ...)` on an aligned 8-byte word"));
}

#[test]
fn capabilities_and_docs_publish_threads() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"threads\": {"), "capabilities omits the threads object");
    assert!(json.contains("thread_spawn(entry, arg) -> i64 starts a new execution context running entry(arg)"));
    assert!(json.contains("CreateThread(NULL, 0, thunk, block, 0, NULL) from kernel32"));
    assert!(json.contains("raw clone(CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_CHILD_CLEARTID)"));
    assert!(json.contains("\"thread_spawn\": {"), "capabilities omits the thread_spawn builtin");
    assert!(json.contains("\"thread_join\": {"), "capabilities omits the thread_join builtin");
    let spec = spec();
    assert!(spec.contains("Threads (ADR-746): `thread_spawn(entry, arg) -> i64` starts a new execution context"));
    assert!(spec.contains("| Threads (ADR-746) | `thread_spawn(entry, arg)` runs a `fn(i64) -> i64` entry as an OS thread"));
    assert!(spec.contains("`std::sync` (`lock_acquire`, `lock_release`, a spin lock over the"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- `thread_spawn(entry, arg) -> i64` starts an OS thread running `entry(arg)`"));
    assert!(card.contains("std::sync::lock_acquire/lock_release"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| Threads (ADR-746) | `thread_spawn(entry, arg)` starts `fn(i64) -> i64` entry(arg)"));
    assert!(readme.contains("`std::sync` (`lock_acquire`/`lock_release`"));
}

#[test]
fn capabilities_and_docs_publish_debug_backtraces() {
    let json = cairn_rs::capabilities::capabilities_json();
    assert!(json.contains("\"debug_backtraces\": {"), "capabilities omits the debug_backtraces object");
    assert!(json.contains("\"side_car\": \"build --debug-info -o OUT writes OUT.cairn-debug (ADR-748)"));
    assert!(json.contains("--debug-info on build and run records a shadow call stack"));
    assert!(json.contains("a trap prints the usual 'cairn: runtime error at <file>:<line>: <kind>' line and then one '  at <function> (<file>:<line>)' line per live call, innermost first"));
    assert!(json.contains("\"--debug-info\": \"build/run: record a shadow call stack and print frames on a trap (ADR-747)\""));
    let spec = spec();
    assert!(spec.contains("`--debug-info` on `build` and `run` records a shadow call stack (ADR-747)"));
    assert!(spec.contains("| Trap backtrace (ADR-747) | `--debug-info` on `build`/`run` records a shadow call stack"));
    assert!(spec.contains("On `build --debug-info -o OUT` the compiler also writes a side-car line map `OUT.cairn-debug` (ADR-748)"));
    assert!(spec.contains("| Debug line map (ADR-748) | `build --debug-info -o OUT` writes `OUT.cairn-debug`"));
    let card = std::fs::read_to_string(project_root().join("LLM_SYSTEM.md"))
        .expect("LLM_SYSTEM.md is the agent card");
    assert!(card.contains("- Debug backtraces: `build --debug-info` / `run --debug-info` record a shadow call stack"));
    assert!(card.contains("`build --debug-info -o OUT` also writes a side-car line map `OUT.cairn-debug` (format"));
    let readme = std::fs::read_to_string(project_root().join("README.md"))
        .expect("README.md is part of the contract");
    assert!(readme.contains("| Trap backtrace (ADR-747) | `--debug-info` on `build`/`run` records a shadow call stack"));
    assert!(readme.contains("and `build` writes a"));
    assert!(readme.contains("`<output>.cairn-debug` line map."));
}
