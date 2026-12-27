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