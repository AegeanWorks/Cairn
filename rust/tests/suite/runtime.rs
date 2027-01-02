//! Runtime emitter tests: every helper label and the reserved writable state.

use cairn_rs::runtime;

#[test]
fn every_runtime_label_is_emitted() {
    let (asm, _, _) = runtime::emit_all();
    for label in [
        runtime::PRINT_LABEL,
        runtime::PRINT_CHAR_LABEL,
        runtime::PRINT_HEX_LABEL,
        runtime::PRINT_HEX_LINE_LABEL,
        runtime::POPCOUNT_LABEL,
        runtime::DIV_ZERO_LABEL,
        runtime::ARGC_LABEL,
        runtime::ARG_BYTE_LABEL,
        runtime::READ_CHAR_LABEL,
        runtime::PRINT_STR_LABEL,
        runtime::STR_LEN_LABEL,
        runtime::STR_BYTE_LABEL,
        runtime::OUT_APPEND_LABEL,
        runtime::OUT_FLUSH_LABEL,
        runtime::OUT_FLUSH_WORK_LABEL,
    ] {
        assert!(asm.labels.contains_key(label), "missing {}", label);
    }
}

#[test]
fn the_runtime_reserves_all_static_state() {
    let (_, rodata, writable) = runtime::emit_all();
    // The float printer's constants sit between the newline and the
    // divide-by-zero text: the 10^6 scale, the half-rounding pair, and the
    // zero and infinity guards the overflow-safe renderer compares against.
    assert_eq!(
        rodata.data,
        [b"\n" as &[u8], &1_000_000_f64.to_bits().to_le_bytes(),
         &0.5_f64.to_bits().to_le_bytes(), &(-0.5_f64).to_bits().to_le_bytes(),
         &0.0_f64.to_bits().to_le_bytes(),
         &f64::INFINITY.to_bits().to_le_bytes(),
         &f64::NEG_INFINITY.to_bits().to_le_bytes(),
         b"cairn: runtime error: divide by zero\n" as &[u8]].concat()
    );
    assert_eq!(writable.len(),
               runtime::ARGV_CACHE_SIZE + runtime::ARGV_ARENA_SIZE as usize
                   + runtime::STDIN_BUFFER_SIZE as usize + 8 + 8 + 8 + 8 + 8
                   + runtime::STDOUT_BUFFER_SIZE as usize + 8 + 8);
    for label in [runtime::ARGV_CACHE_LABEL, runtime::ARGV_ARENA_LABEL,
                  runtime::STDIN_BUFFER_LABEL, runtime::STDOUT_BUFFER_LABEL] {
        assert!(writable.labels.contains_key(label), "missing {}", label);
    }
}

#[test]
fn every_fixup_names_a_bound_label() {
    let (asm, rodata, writable) = runtime::emit_all();
    for (_, target) in &asm.fixups {
        assert!(asm.labels.contains_key(target.as_ref()) || rodata.labels.contains_key(target.as_ref())
                    || writable.labels.contains_key(target.as_ref()) || target.starts_with("iat."),
                "unresolved {}", target);
    }
}

#[test]
fn parse_trap_reads_the_last_trap_line() {
    // ADR-744: the shared parser behind the `run --json` trap object.
    let one = runtime::parse_trap("cairn: runtime error at bounds.crn:4: index out of range\n")
        .expect("a bounds trap parses");
    assert_eq!(one.file, "bounds.crn");
    assert_eq!(one.line, 4);
    assert_eq!(one.kind, "index out of range");
    // Kinds with spaces, and earlier stdout/stderr lines before the trap.
    let mixed = runtime::parse_trap(
        "some warning\ncairn: runtime error at win.crn:2: syscall is not available on the windows target\n",
    )
    .expect("a multi-word kind parses");
    assert_eq!(mixed.kind, "syscall is not available on the windows target");
    // The last trap line wins when several appear.
    let two = runtime::parse_trap(
        "cairn: runtime error at first.crn:1: runtime error\ncairn: runtime error at second.crn:9: divide by zero\n",
    )
    .expect("the last trap line wins");
    assert_eq!((two.file.as_str(), two.line), ("second.crn", 9));
    assert_eq!(two.kind, "divide by zero");
    // No trap, a legacy fixed-message trap, and malformed lines answer None.
    for text in [
        "",
        "hello\n",
        "cairn: runtime error: divide by zero\n",
        "cairn: runtime error at bounds.crn: index out of range\n",
        "cairn: runtime error at bounds.crn:xx: index out of range\n",
        "cairn: runtime error at :4: index out of range\n",
        "cairn: runtime error at bounds.crn:4: \n",
    ] {
        assert!(runtime::parse_trap(text).is_none(), "{text:?} must not parse");
    }
}
