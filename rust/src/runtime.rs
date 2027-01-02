//! Runtime helpers emitted into every executable.
//!
//! There is no runtime library to link: the printers, input builtins and divide trap are machine
//! code written here into the same `.text` section as the user's functions.

use crate::image::{ReadOnlyData, WritableData};
use crate::machine::Assembler;

/// The divide-by-zero message written to stderr before exiting with code 3.
pub const DIV_ZERO_MESSAGE: &[u8] = b"cairn: runtime error: divide by zero\n";
/// The prefix of every named runtime trap line (ADR-743): the full line reads
/// `cairn: runtime error at <file>:<line>: <kind>`.
pub const TRAP_MESSAGE_PREFIX: &str = "cairn: runtime error at ";

/// A runtime trap parsed from a program's stderr (ADR-744): the file base
/// name, the line and the kind a trap message named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapReport {
    pub file: String,
    pub line: u32,
    pub kind: String,
}

/// Parse the last `cairn: runtime error at <file>:<line>: <kind>` line of a
/// program's stderr; None when there is none (no trap, a legacy fixed-message
/// trap, or an ordinary message). The kind is everything after the first
/// `": "` that follows the line number, so a kind may contain spaces.
pub fn parse_trap(stderr: &str) -> Option<TrapReport> {
    let line = stderr
        .lines()
        .rev()
        .find(|candidate| candidate.starts_with(TRAP_MESSAGE_PREFIX))?;
    let rest = line.strip_prefix(TRAP_MESSAGE_PREFIX)?;
    let (head, kind) = rest.rsplit_once(": ")?;
    let (file, line_text) = head.rsplit_once(':')?;
    if file.is_empty() || kind.is_empty() {
        return None;
    }
    let line: u32 = line_text.parse().ok()?;
    Some(TrapReport {
        file: file.to_string(),
        line,
        kind: kind.to_string(),
    })
}
/// The arena: one writable region plus a byte cursor, bump-allocated (ADR-399).
pub const ARENA_LABEL: &str = "cairn.arena";
pub const ARENA_CURSOR_LABEL: &str = "cairn.arena.cursor";
pub const ARENA_SIZE: i64 = 16 << 20;

pub const PRINT_LABEL: &str = "cairn.runtime.print_i64";
pub const PRINT_FLOAT_LABEL: &str = "cairn.runtime.print_float";
pub const PRINT_FLOAT_SCALE_LABEL: &str = "cairn.runtime.print_float_scale";
pub const PRINT_FLOAT_HALF_LABEL: &str = "cairn.runtime.print_float_half";
pub const PRINT_FLOAT_NEG_HALF_LABEL: &str = "cairn.runtime.print_float_neg_half";
pub const PRINT_FLOAT_ZERO_LABEL: &str = "cairn.runtime.print_float_zero";
pub const PRINT_FLOAT_INF_LABEL: &str = "cairn.runtime.print_float_inf";
pub const PRINT_FLOAT_NINF_LABEL: &str = "cairn.runtime.print_float_ninf";
pub const PRINT_CHAR_LABEL: &str = "cairn.runtime.print_char";
pub const PRINT_HEX_LABEL: &str = "cairn.runtime.print_hex";
pub const PRINT_HEX_LINE_LABEL: &str = "cairn.runtime.print_hex_line";
pub const POPCOUNT_LABEL: &str = "cairn.runtime.popcount";
pub const CLZ_LABEL: &str = "cairn.runtime.clz";
pub const DIV_ZERO_LABEL: &str = "cairn.runtime.div_zero";
/// Shared trap reporter (ADR-743): stderr message at rsi of length rdx, flush
/// stdout, exit 3. Emitted only when a program has a named trap site.
pub const TRAP_REPORT_LABEL: &str = "cairn.runtime.trap_report";
/// The debug-info shadow call stack (ADR-747): `cairn.runtime.backtrace_depth`
/// holds the number of live frames (8 bytes) and `cairn.runtime.backtrace_stack`
/// holds one NUL-terminated frame-string pointer per frame (8 bytes each, up to
/// `BACKTRACE_FRAMES`). Reserved only for `--debug-info` images.
pub const BACKTRACE_DEPTH_LABEL: &str = "cairn.runtime.backtrace_depth";
pub const BACKTRACE_STACK_LABEL: &str = "cairn.runtime.backtrace_stack";
pub const BACKTRACE_FRAMES: usize = 1024;
/// The debug-info trap backtrace printer (ADR-747): writes every recorded
/// frame string to stderr, innermost first. Called from the trap reporter.
pub const TRAP_BACKTRACE_LABEL: &str = "cairn.runtime.trap_backtrace";
/// The guarded heap (ADR-754): a fixed quarantine table of freed regions, a
/// generation counter for the eviction order, and the fault handler that
/// names a use of a quarantined block. Reserved and emitted only for
/// `--check-heap` images.
pub const HEAP_QUARANTINE_LABEL: &str = "cairn.heap.quarantine";
pub const HEAP_QUARANTINE_COUNT_LABEL: &str = "cairn.heap.quarantine.count";
pub const HEAP_GENERATION_LABEL: &str = "cairn.heap.quarantine.generation";
pub const HEAP_QUARANTINE_ENTRIES: i64 = 128;
/// Each quarantine slot holds base, region size and generation (8 bytes each).
pub const HEAP_QUARANTINE_SLOT: i64 = 24;
/// The block states an 8-byte magic before the payload can hold, and the
/// canary constant after the payload.
pub const HEAP_ALLOC_MAGIC: i64 = 0x41484C4C4F434148; // "HACOLLHA" little-endian
pub const HEAP_FREE_MAGIC: i64 = 0x4545524641484341; // "ACHAFREE" little-endian
pub const HEAP_CANARY: i64 = 0x5952414E41435248; // "HRCANARY" little-endian
pub const HEAP_DOUBLE_FREE_LABEL: &str = "cairn.runtime.heap_double_free";
pub const HEAP_CORRUPTED_LABEL: &str = "cairn.runtime.heap_corrupted";
pub const HEAP_UAF_MSG_LABEL: &str = "cairn.runtime.heap_uaf_message";
pub const HEAP_FAULT_LABEL: &str = "cairn.runtime.heap_fault";
pub const STR_CONCAT_LABEL: &str = "cairn.runtime.str_concat";
pub const STR_FROM_BYTES_LABEL: &str = "cairn.runtime.str_from_bytes";
pub const STR_FROM_I64_LABEL: &str = "cairn.runtime.str_from_i64";
pub const STR_FROM_F64_LABEL: &str = "cairn.runtime.str_from_f64";
pub const STR_SLICE_LABEL: &str = "cairn.runtime.str_slice";
pub const HEAP_SIGACTION_LABEL: &str = "cairn.heap.sigaction";
pub const HEAP_SIGRETURN_LABEL: &str = "cairn.runtime.heap_sigreturn";
/// The use-after-free trap message: the location names the heap because a
/// fault carries no source line, and the shape stays `parse_trap`-compatible.
pub const HEAP_USE_AFTER_FREE_MESSAGE: &str =
    "cairn: runtime error at heap:0: heap use after free\n";
pub const ARGC_LABEL: &str = "cairn.runtime.argc";
pub const ARG_BYTE_LABEL: &str = "cairn.runtime.arg_byte";
pub const READ_CHAR_LABEL: &str = "cairn.runtime.read_char";
pub const PRINT_STR_LABEL: &str = "cairn.runtime.print_str";
pub const STR_LEN_LABEL: &str = "cairn.runtime.str_len";
pub const STR_BYTE_LABEL: &str = "cairn.runtime.str_byte";
pub const ARG_FILL_LABEL: &str = "cairn.runtime.arg_fill";
pub const ARGV_CACHE_LABEL: &str = "cairn.runtime.argv_cache";
pub const ARGV_ARENA_LABEL: &str = "cairn.runtime.argv_arena";
pub const ARGV_PTR0_LABEL: &str = "cairn.runtime.argv_ptr0";
/// The initial stack pointer, saved by the Linux entry stub for `argc`/`arg_byte`.
pub const INITIAL_STACK_LABEL: &str = "cairn.runtime.initial_stack";
pub const ARGV_LEN0_LABEL: &str = "cairn.runtime.argv_len0";
pub const STDIN_BUFFER_LABEL: &str = "cairn.runtime.stdin_buffer";
pub const STDIN_CURSOR_LABEL: &str = "cairn.runtime.stdin_cursor";
pub const STDIN_COUNT_LABEL: &str = "cairn.runtime.stdin_count";
pub const STDIN_HANDLE_LABEL: &str = "cairn.runtime.stdin_handle";
pub const STDOUT_BUFFER_LABEL: &str = "cairn.runtime.stdout_buffer";
pub const STDOUT_CURSOR_LABEL: &str = "cairn.runtime.stdout_cursor";
pub const STDOUT_HANDLE_LABEL: &str = "cairn.runtime.stdout_handle";
pub const OUT_FLUSH_LABEL: &str = "cairn.runtime.out_flush";
pub const OUT_FLUSH_WORK_LABEL: &str = "cairn.runtime.out_flush_work";
pub const OUT_APPEND_LABEL: &str = "cairn.runtime.out_append";
pub const BUF_GROW_LABEL: &str = "cairn.runtime.buf_grow";
pub const BUF_ENSURE_LABEL: &str = "cairn.runtime.buf_ensure";
pub const NEWLINE_LABEL: &str = "cairn.runtime.newline";
pub const DIV_ZERO_DATA_LABEL: &str = "cairn.runtime.div_zero_text";

pub const FRAME_SIZE: i64 = 96;
pub const SHELL_FRAME: i64 = 32;
pub const READ_FRAME: i64 = 48;
pub const STR_FRAME: i64 = 48;
pub const PTR_SLOT: i64 = -48;
pub const BUFFER_TOP: i64 = -1;
pub const BUFFER_SLOT: i64 = -48;
pub const COUNT_SLOT: i64 = -56;
pub const BYTE_SLOT: i64 = -8;

pub const MAX_ARGS: i64 = 63;
pub const ARGV_CACHE_SIZE: usize = 16 + 16 * 63;
pub const ARGV_ARENA_SIZE: i64 = 1024;
pub const STDIN_BUFFER_SIZE: i64 = 65536;
pub const STDOUT_BUFFER_SIZE: i64 = 65536;

/// Emit `arg_fill`: tokenize the ANSI command line into the static table once.
pub fn emit_arg_fill(asm: &mut Assembler) {
    asm.label(ARG_FILL_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(SHELL_FRAME);
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.mov_load("rax", "r10");
    asm.test("rax");
    asm.jcc("nz", "arg_fill.done");
    asm.call_indirect_iat("GetCommandLineA");
    asm.push("rbx");
    asm.mov_reg_reg("rcx", "rax");
    asm.lea_rip("rbx", ARGV_ARENA_LABEL);
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.lea_imm("r9", "r10", 8);
    asm.store_qword("r9", "rax");
    asm.mov_reg_reg("rdx", "rbx");
    asm.xor_zero("r11");
    asm.xor_zero("r9");
    asm.label("arg_fill.token");
    asm.label("arg_fill.skip");
    asm.movzx_load8("rax", "rcx");
    asm.cmp_imm("rax", 32);
    asm.jcc("e", "arg_fill.whitespace");
    asm.cmp_imm("rax", 9);
    asm.jcc("ne", "arg_fill.start");
    asm.label("arg_fill.whitespace");
    asm.add_imm("rcx", 1);
    asm.jmp("arg_fill.skip");
    asm.label("arg_fill.start");
    asm.movzx_load8("rax", "rcx");
    asm.test("rax");
    asm.jcc("z", "arg_fill.finish");
    asm.mov_reg_reg("r8", "rdx");
    asm.label("arg_fill.scan");
    asm.movzx_load8("rax", "rcx");
    asm.test("rax");
    asm.jcc("z", "arg_fill.store");
    asm.cmp_imm("rax", 34);
    asm.jcc("e", "arg_fill.quote");
    asm.test("r9");
    asm.jcc("nz", "arg_fill.copy");
    asm.cmp_imm("rax", 32);
    asm.jcc("e", "arg_fill.store");
    asm.cmp_imm("rax", 9);
    asm.jcc("e", "arg_fill.store");
    asm.label("arg_fill.copy");
    asm.lea_imm("rax", "rdx", -ARGV_ARENA_SIZE);
    asm.cmp_reg_reg("rax", "rbx");
    asm.jcc("ge", "arg_fill.step");
    asm.movzx_load8("rax", "rcx");
    asm.store_byte("rdx", "al");
    asm.add_imm("rdx", 1);
    asm.label("arg_fill.step");
    asm.add_imm("rcx", 1);
    asm.jmp("arg_fill.scan");
    asm.label("arg_fill.quote");
    asm.arith_imm(6, "r9", 1);
    asm.jmp("arg_fill.step");
    asm.label("arg_fill.store");
    asm.mov_reg_reg("rax", "rdx");
    asm.binary(0x29, "rax", "r8");
    asm.cmp_imm("r11", MAX_ARGS);
    asm.jcc("ge", "arg_fill.counted");
    asm.mov_reg_reg("rdx", "rax");
    asm.mov_reg_reg("rax", "r11");
    asm.shift_imm(4, "rax", 4);
    asm.lea_scale("r9", "r10", "rax", 0, 16);
    asm.store_qword("r9", "r8");
    asm.lea_imm("r9", "r9", 8);
    asm.store_qword("r9", "rdx");
    asm.binary(0x01, "rdx", "r8");
    asm.label("arg_fill.counted");
    asm.xor_zero("r9");
    asm.add_imm("r11", 1);
    asm.mov_reg_reg("r8", "rdx");
    asm.movzx_load8("rax", "rcx");
    asm.test("rax");
    asm.jcc("z", "arg_fill.finish");
    asm.add_imm("rcx", 1);
    asm.jmp("arg_fill.token");
    asm.label("arg_fill.finish");
    asm.mov_imm64("rax", 1);
    asm.store_qword("r10", "rax");
    asm.lea_imm("r9", "r10", 8);
    asm.store_qword("r9", "r11");
    asm.lea_imm("r9", "r10", 16);
    asm.mov_load("rax", "r9");
    asm.lea_rip("r8", ARGV_PTR0_LABEL);
    asm.store_qword("r8", "rax");
    asm.lea_imm("r9", "r9", 8);
    asm.mov_load("rax", "r9");
    asm.lea_rip("r8", ARGV_LEN0_LABEL);
    asm.store_qword("r8", "rax");
    asm.pop("rbx");
    asm.label("arg_fill.done");
    asm.add_rsp(SHELL_FRAME);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `argc()`: the token count, filling and caching the table on the first call.
pub fn emit_argc(asm: &mut Assembler) {
    asm.label(ARGC_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(SHELL_FRAME);
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.mov_load("rax", "r10");
    asm.test("rax");
    asm.jcc("nz", "argc.ready");
    asm.call(ARG_FILL_LABEL);
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.label("argc.ready");
    asm.lea_imm("r10", "r10", 8);
    asm.mov_load("rax", "r10");
    asm.add_rsp(SHELL_FRAME);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `arg_byte(i, j)`: byte j of argument i's content, or -1.
pub fn emit_arg_byte(asm: &mut Assembler) {
    asm.label(ARG_BYTE_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(SHELL_FRAME);
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.mov_load("rax", "r10");
    asm.test("rax");
    asm.jcc("nz", "arg_byte.ready");
    asm.test("rcx");
    asm.jcc("s", "arg_byte.miss");
    asm.test("rdx");
    asm.jcc("s", "arg_byte.miss");
    asm.push("rcx");
    asm.push("rdx");
    asm.call(ARG_FILL_LABEL);
    asm.pop("rdx");
    asm.pop("rcx");
    asm.lea_rip("r10", ARGV_CACHE_LABEL);
    asm.label("arg_byte.ready");
    asm.lea_imm("r9", "r10", 8);
    asm.mov_load("rax", "r9");
    asm.cmp_reg_reg("rax", "rcx");
    asm.jcc("le", "arg_byte.miss");
    asm.cmp_imm("rcx", MAX_ARGS);
    asm.jcc("ge", "arg_byte.miss");
    asm.mov_reg_reg("rax", "rcx");
    asm.shift_imm(4, "rax", 4);
    asm.lea_scale("r9", "r10", "rax", 0, 16);
    asm.mov_load("r8", "r9");
    asm.lea_imm("r9", "r9", 8);
    asm.mov_load("rax", "r9");
    asm.test("r8");
    asm.jcc("z", "arg_byte.miss");
    asm.test("rdx");
    asm.jcc("s", "arg_byte.miss");
    asm.cmp_reg_reg("rax", "rdx");
    asm.jcc("le", "arg_byte.miss");
    asm.lea_scale("r9", "r8", "rdx", 0, 0);
    asm.movzx_load8("rax", "r9");
    asm.add_rsp(SHELL_FRAME);
    asm.pop("rbp");
    asm.ret();
    asm.label("arg_byte.miss");
    asm.mov_imm64("rax", -1);
    asm.add_rsp(SHELL_FRAME);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `read_char()`: the next stdin byte, or -1 at end of stream.
pub fn emit_read_char(asm: &mut Assembler) {
    asm.label(READ_CHAR_LABEL);
    asm.lea_rip("r10", STDIN_CURSOR_LABEL);
    asm.mov_load("rax", "r10");
    asm.lea_rip("r11", STDIN_COUNT_LABEL);
    asm.mov_load("rdx", "r11");
    asm.cmp_reg_reg("rdx", "rax");
    asm.jcc("g", "read_char.have");
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(READ_FRAME);
    asm.lea_rip("rax", STDIN_HANDLE_LABEL);
    asm.mov_load("rax", "rax");
    asm.test("rax");
    asm.jcc("z", "read_char.handle");
    asm.mov_reg_reg("rcx", "rax");
    asm.jmp("read_char.handle_ok");
    asm.label("read_char.handle");
    asm.mov_imm32("rcx", -10);
    asm.call_indirect_iat("GetStdHandle");
    asm.mov_reg_reg("rcx", "rax");
    asm.lea_rip("rax", STDIN_HANDLE_LABEL);
    asm.store_qword("rax", "rcx");
    asm.label("read_char.handle_ok");
    asm.lea_rip("rdx", STDIN_BUFFER_LABEL);
    asm.mov_imm32("r8", STDIN_BUFFER_SIZE);
    asm.lea_rip("r9", STDIN_COUNT_LABEL);
    asm.mov_store_rsp_imm32(32, 0);
    asm.call_indirect_iat("ReadFile");
    asm.xor_zero("rax");
    asm.lea_rip("r10", STDIN_CURSOR_LABEL);
    asm.store_qword("r10", "rax");
    asm.add_rsp(READ_FRAME);
    asm.pop("rbp");
    asm.lea_rip("r10", STDIN_CURSOR_LABEL);
    asm.mov_load("rax", "r10");
    asm.lea_rip("r11", STDIN_COUNT_LABEL);
    asm.mov_load("rdx", "r11");
    asm.cmp_reg_reg("rdx", "rax");
    asm.jcc("le", "read_char.empty");
    asm.label("read_char.have");
    asm.lea_rip("r9", STDIN_BUFFER_LABEL);
    asm.lea_scale("r8", "r9", "rax", 0, 0);
    asm.add_imm("rax", 1);
    asm.store_qword("r10", "rax");
    asm.movzx_load8("rax", "r8");
    asm.ret();
    asm.label("read_char.empty");
    asm.mov_imm64("rax", -1);
    asm.ret();
}

/// Emit `flush()`: drain the shared stdout buffer, answering the drained count.
pub fn emit_out_flush(asm: &mut Assembler) {
    asm.label(OUT_FLUSH_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(32);
    asm.call(OUT_FLUSH_WORK_LABEL);
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `out_append`: rax carries the source bytes, rdx their count.
pub fn emit_out_append(asm: &mut Assembler) {
    asm.label(OUT_APPEND_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(32);
    asm.test("rdx");
    asm.jcc("z", "out_append.done");
    asm.label("out_append.top");
    asm.lea_rip("r10", STDOUT_CURSOR_LABEL);
    asm.mov_load("r9", "r10");
    asm.mov_imm32("rcx", STDOUT_BUFFER_SIZE);
    asm.binary(0x29, "rcx", "r9");
    asm.jcc("nz", "out_append.space");
    asm.push("rax");
    asm.push("rdx");
    asm.call(OUT_FLUSH_WORK_LABEL);
    asm.pop("rdx");
    asm.pop("rax");
    asm.jmp("out_append.top");
    asm.label("out_append.space");
    asm.mov_reg_reg("r11", "rdx");
    asm.cmp_reg_reg("r11", "rcx");
    asm.jcc("le", "out_append.copy");
    asm.mov_reg_reg("r11", "rcx");
    asm.label("out_append.copy");
    asm.lea_rip("r8", STDOUT_BUFFER_LABEL);
    asm.lea_scale("r8", "r8", "r9", 0, 0);
    asm.mov_reg_reg("r10", "r11");
    asm.label("out_append.byte");
    asm.movzx_load8("rcx", "rax");
    asm.store_byte("r8", "cl");
    asm.step("rax", false);
    asm.step("r8", false);
    asm.step("r10", true);
    asm.jcc("nz", "out_append.byte");
    asm.binary(0x01, "r9", "r11");
    asm.lea_rip("rcx", STDOUT_CURSOR_LABEL);
    asm.store_qword("rcx", "r9");
    asm.binary(0x29, "rdx", "r11");
    asm.test("rdx");
    asm.jcc("nz", "out_append.top");
    asm.label("out_append.done");
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
}

/// Linux `out_flush.work`: write(2) until the kernel has taken every byte.
pub fn emit_out_flush_work_linux(asm: &mut Assembler) {
    asm.label(OUT_FLUSH_WORK_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(32);
    asm.lea_rip("r10", STDOUT_CURSOR_LABEL);
    asm.mov_load("r8", "r10");
    asm.test("r8");
    asm.jcc("z", "out_flush.fresh");
    asm.xor_zero("r9");
    asm.label("out_flush.write");
    asm.mov_imm32("rax", 1);
    asm.mov_imm32("rdi", 1);
    asm.lea_rip("rsi", STDOUT_BUFFER_LABEL);
    asm.lea_scale("rsi", "rsi", "r9", 0, 0);
    asm.mov_reg_reg("rdx", "r8");
    asm.binary(0x29, "rdx", "r9");
    asm.syscall();
    asm.test("rax");
    asm.jcc("le", "out_flush.done");
    asm.binary(0x01, "r9", "rax");
    asm.cmp_reg_reg("r9", "r8");
    asm.jcc("b", "out_flush.write");
    asm.label("out_flush.done");
    asm.lea_rip("r10", STDOUT_CURSOR_LABEL);
    asm.xor_zero("rdx");
    asm.store_qword("r10", "rdx");
    asm.mov_reg_reg("rax", "r8");
    asm.jmp("out_flush.ret");
    asm.label("out_flush.fresh");
    asm.xor_zero("rax");
    asm.label("out_flush.ret");
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
}

/// Linux divide-by-zero trap: write(2) the message, then exit(3).
pub fn emit_div_zero_linux(asm: &mut Assembler) {
    asm.label(DIV_ZERO_LABEL);
    asm.mov_imm32("rax", 1);
    asm.mov_imm32("rdi", 2);
    asm.lea_rip("rsi", DIV_ZERO_DATA_LABEL);
    asm.mov_imm32("rdx", DIV_ZERO_MESSAGE.len() as i64);
    asm.syscall();
    asm.mov_imm32("rdi", 3);
    asm.mov_imm32("rax", 60);
    asm.syscall();
    asm.hlt();
}

/// Linux has no stdin or argv yet: every reader reports end of input and the
/// argument list is empty, rather than calling an import that does not exist.
pub fn emit_linux_stubs(asm: &mut Assembler) {
    asm.label(ARG_FILL_LABEL);
    asm.ret();
    emit_read_char_linux(asm);
}

pub fn emit_argc_linux(asm: &mut Assembler) {
    asm.label(ARGC_LABEL);
    asm.lea_rip("r10", INITIAL_STACK_LABEL);
    asm.mov_load("r10", "r10");
    asm.mov_load("rax", "r10");
    asm.ret();
}
pub fn emit_arg_byte_linux(asm: &mut Assembler) {
    asm.label(ARG_BYTE_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(32);
    asm.lea_rip("r10", INITIAL_STACK_LABEL);
    asm.mov_load("r10", "r10");
    asm.mov_load("r8", "r10");
    asm.test("rcx");
    asm.jcc("s", "arg_byte.miss");
    asm.cmp_reg_reg("rcx", "r8");
    asm.jcc("ge", "arg_byte.miss");
    asm.test("rdx");
    asm.jcc("s", "arg_byte.miss");
    asm.mov_reg_reg("rax", "rcx");
    asm.shift_imm(4, "rax", 3);
    asm.lea_scale("r9", "r10", "rax", 0, 8);
    asm.mov_load("r9", "r9");
    asm.xor_zero("r11");
    asm.label("arg_byte.scan");
    asm.lea_scale("r8", "r9", "r11", 0, 0);
    asm.movzx_load8("rax", "r8");
    asm.test("rax");
    asm.jcc("z", "arg_byte.miss");
    asm.cmp_reg_reg("r11", "rdx");
    asm.jcc("e", "arg_byte.hit");
    asm.add_imm("r11", 1);
    asm.jmp("arg_byte.scan");
    asm.label("arg_byte.hit");
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
    asm.label("arg_byte.miss");
    asm.mov_imm64("rax", -1);
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
}

/// Linux `read_char`: one read(0, ...) fills the buffer, then bytes are served
/// from it. End of input is -1, exactly as on Windows.
pub fn emit_read_char_linux(asm: &mut Assembler) {
    asm.label(READ_CHAR_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(32);
    asm.label("read_char.top");
    asm.lea_rip("r10", STDIN_CURSOR_LABEL);
    asm.mov_load("rax", "r10");
    asm.lea_rip("r11", STDIN_COUNT_LABEL);
    asm.mov_load("rdx", "r11");
    asm.cmp_reg_reg("rdx", "rax");
    asm.jcc("le", "read_char.fill");
    asm.lea_rip("r9", STDIN_BUFFER_LABEL);
    asm.lea_scale("r8", "r9", "rax", 0, 0);
    asm.add_imm("rax", 1);
    asm.store_qword("r10", "rax");
    asm.movzx_load8("rax", "r8");
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
    asm.label("read_char.fill");
    asm.xor_zero("rax");
    asm.xor_zero("rdi");
    asm.lea_rip("rsi", STDIN_BUFFER_LABEL);
    asm.mov_imm32("rdx", STDIN_BUFFER_SIZE);
    asm.syscall();
    asm.test("rax");
    asm.jcc("le", "read_char.empty");
    asm.lea_rip("r11", STDIN_COUNT_LABEL);
    asm.store_qword("r11", "rax");
    asm.lea_rip("r10", STDIN_CURSOR_LABEL);
    asm.xor_zero("rdx");
    asm.store_qword("r10", "rdx");
    asm.jmp("read_char.top");
    asm.label("read_char.empty");
    asm.mov_imm64("rax", -1);
    asm.add_rsp(32);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `out_flush.work`: one WriteFile for everything the cursor holds.
pub fn emit_out_flush_work(asm: &mut Assembler) {
    asm.label(OUT_FLUSH_WORK_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(64);
    asm.lea_rip("r10", STDOUT_CURSOR_LABEL);
    asm.mov_load("r8", "r10");
    asm.lea_rip("rcx", STDOUT_HANDLE_LABEL);
    asm.mov_load("rcx", "rcx");
    asm.test("rcx");
    asm.jcc("nz", "out_flush.handle");
    asm.mov_imm32("rcx", -11);
    asm.call_indirect_iat("GetStdHandle");
    asm.mov_reg_reg("rcx", "rax");
    asm.lea_rip("rax", STDOUT_HANDLE_LABEL);
    asm.store_qword("rax", "rcx");
    asm.label("out_flush.handle");
    asm.test("r8");
    asm.jcc("z", "out_flush.fresh");
    asm.mov_store_rbp(-24, "r8");
    asm.lea_rip("rdx", STDOUT_BUFFER_LABEL);
    asm.lea_rbp("r9", -8);
    asm.mov_store_rsp_imm32(32, 0);
    asm.call_indirect_iat("WriteFile");
    asm.mov_load_rbp("rax", -24);
    asm.lea_rip("r10", STDOUT_CURSOR_LABEL);
    asm.xor_zero("rdx");
    asm.store_qword("r10", "rdx");
    asm.jmp("out_flush.ret");
    asm.label("out_flush.fresh");
    asm.xor_zero("rax");
    asm.label("out_flush.ret");
    asm.add_rsp(64);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `print_i64`: write rax in decimal plus a newline.
pub fn emit_print_i64(asm: &mut Assembler) {
    asm.label(PRINT_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.lea_rbp("rcx", BUFFER_TOP);
    asm.mov_imm32("r10", 10);
    asm.xor_zero("r11");
    asm.xor_zero("r9");
    asm.test("rax");
    asm.jcc("ns", "print.digits");
    asm.mov_imm32("r9", 1);
    asm.unary(3, "rax");
    asm.label("print.digits");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm8("dl", 0x30);
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.test("rax");
    asm.jcc("nz", "print.digits");
    asm.test("r9");
    asm.jcc("z", "print.write");
    asm.step("rcx", true);
    asm.store_byte_imm("rcx", 0x2D);
    asm.step("r11", false);
    asm.label("print.write");
    asm.mov_store_rbp(BUFFER_SLOT, "rcx");
    asm.mov_store_rbp(COUNT_SLOT, "r11");
    asm.mov_load_rbp("rax", BUFFER_SLOT);
    asm.mov_load_rbp("rdx", COUNT_SLOT);
    asm.call(OUT_APPEND_LABEL);
    asm.lea_rip("rax", NEWLINE_LABEL);
    asm.mov_imm32("rdx", 1);
    asm.call(OUT_APPEND_LABEL);
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `print_char`: write the low byte of rax to stdout, no newline.
pub fn emit_print_char(asm: &mut Assembler) {
    asm.label(PRINT_CHAR_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.lea_rbp("rcx", BYTE_SLOT);
    asm.mov_reg_reg("rdx", "rax");
    asm.arith_imm(4, "rdx", 0xFF);
    asm.store_byte("rcx", "dl");
    asm.lea_rbp("rax", BYTE_SLOT);
    asm.mov_imm32("rdx", 1);
    asm.call(OUT_APPEND_LABEL);
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// Emit a lowercase-hex printer, with the newline riding in the same buffer on request.
pub fn emit_print_hex(asm: &mut Assembler, label: &str, with_newline: bool) {
    let digits_label = if with_newline { "print_hex_line.digits" } else { "print_hex.digits" };
    asm.label(label);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.lea_rbp("rcx", BUFFER_TOP);
    asm.xor_zero("r11");
    asm.label(digits_label);
    asm.mov_reg_reg("rdx", "rax");
    asm.arith_imm(4, "rdx", 15);
    asm.shift_imm(5, "rax", 4);
    asm.mov_reg_reg("r9", "rdx");
    asm.add_imm8("dl", 0x30);
    asm.add_imm8("r9b", 0x57);
    asm.cmp_imm("rdx", 58);
    asm.cmov("ge", "rdx", "r9");
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.test("rax");
    asm.jcc("nz", digits_label);
    if with_newline {
        asm.lea_rbp("r8", BUFFER_TOP);
        asm.mov_imm32("r9", 0x0A);
        asm.store_byte("r8", "r9b");
        asm.step("r11", false);
    }
    asm.mov_reg_reg("rax", "rcx");
    asm.mov_reg_reg("rdx", "r11");
    asm.call(OUT_APPEND_LABEL);
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `popcount`: one POPCNT instruction.
pub fn emit_popcount(asm: &mut Assembler) {
    asm.label(POPCOUNT_LABEL);
    asm.popcnt("rax", "rax");
    asm.ret();
}

/// Emit `clz`: one LZCNT instruction.
pub fn emit_clz(asm: &mut Assembler) {
    asm.label(CLZ_LABEL);
    asm.lzcnt("rax", "rax");
    asm.ret();
}

/// Emit `print_str`: write the NUL-terminated text at rax to stdout, no newline.
pub fn emit_print_str(asm: &mut Assembler) {
    asm.label(PRINT_STR_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(STR_FRAME);
    asm.mov_store_rbp(PTR_SLOT, "rax");
    asm.mov_reg_reg("rcx", "rax");
    asm.xor_zero("r8");
    asm.label("print_str.scan");
    asm.movzx_load8("rdx", "rcx");
    asm.test("rdx");
    asm.jcc("z", "print_str.write");
    asm.step("rcx", false);
    asm.step("r8", false);
    asm.jmp("print_str.scan");
    asm.label("print_str.write");
    asm.mov_reg_reg("rdx", "r8");
    asm.call(OUT_APPEND_LABEL);
    asm.mov_load_rbp("rax", PTR_SLOT);
    asm.add_rsp(STR_FRAME);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `str_len`: the number of bytes in the NUL-terminated text at rax.
pub fn emit_str_len(asm: &mut Assembler) {
    asm.label(STR_LEN_LABEL);
    // SIMD scan: r9 keeps the start, xmm0 is the zero broadcast, and each
    // pcmpeqb/pmovmskb step tests 16 bytes for the terminator. The 16-byte
    // load may overread up to 15 bytes past the terminator, the same accepted
    // class as the str_chr SIMD scan.
    asm.mov_reg_reg("r9", "rax");
    asm.pxor("xmm0", "xmm0");
    asm.label("str_len.scan");
    asm.movdqu_load_base("xmm1", "rax");
    asm.pcmpeqb("xmm1", "xmm0");
    asm.movmskb("rdx", "xmm1");
    asm.test("rdx");
    asm.jcc("nz", "str_len.found");
    asm.add_imm("rax", 16);
    asm.jmp("str_len.scan");
    asm.label("str_len.found");
    asm.tzcnt("rcx", "rdx");
    asm.binary(0x29, "rax", "r9");
    asm.lea_scale("rax", "rax", "rcx", 0, 0);
    asm.ret();
}

/// Emit `str_byte(s, j)`: byte j of the text at rcx, or -1.
pub fn emit_str_byte(asm: &mut Assembler) {
    asm.label(STR_BYTE_LABEL);
    asm.test("rdx");
    asm.jcc("s", "str_byte.miss");
    asm.lea_scale("r8", "rcx", "rdx", 0, 0);
    asm.movzx_load8("rax", "r8");
    asm.test("rax");
    asm.jcc("z", "str_byte.miss");
    asm.ret();
    asm.label("str_byte.miss");
    asm.mov_imm64("rax", -1);
    asm.ret();
}

/// Emit the trap taken when a divisor is zero: message on stderr, exit code 3.
pub fn emit_div_zero(asm: &mut Assembler) {
    asm.label(DIV_ZERO_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.align_rsp();
    asm.sub_rsp(48);
    asm.mov_imm32("rcx", -12);
    asm.call_indirect_iat("GetStdHandle");
    asm.mov_reg_reg("rcx", "rax");
    asm.lea_rip("rdx", DIV_ZERO_DATA_LABEL);
    asm.mov_imm32("r8", DIV_ZERO_MESSAGE.len() as i64);
    asm.lea_rbp("r9", -8);
    asm.mov_store_rsp_imm32(32, 0);
    asm.call_indirect_iat("WriteFile");
    asm.mov_imm32("rcx", 3);
    asm.call_indirect_iat("ExitProcess");
    asm.hlt();
}

/// Emit the trap taken when a slice index is out of bounds.

/// Emit the shared trap reporter (ADR-743): `jmp` here with the message
/// pointer in rsi and its length in rdx. Buffered stdout is flushed first,
/// the message is written to stderr, and the process exits with code 3.
/// Emitted only for programs that contain a named trap site.
pub fn emit_trap_report(asm: &mut Assembler, target: crate::target::Target, backtrace: bool) {
    asm.label(TRAP_REPORT_LABEL);
    // The trap is entered by `jmp`, so align rsp here before the call; parking
    // the message keeps it across OUT_FLUSH's register use.
    asm.align_rsp();
    asm.push("rsi");
    asm.push("rdx");
    asm.call(OUT_FLUSH_LABEL);
    asm.pop("rdx");
    asm.pop("rsi");
    if target == crate::target::Target::Linux {
        asm.mov_imm32("rax", 1);
        asm.mov_imm32("rdi", 2);
        asm.syscall();
        if backtrace {
            asm.call(TRAP_BACKTRACE_LABEL);
        }
        asm.mov_imm32("rdi", 3);
        asm.mov_imm32("rax", 60);
        asm.syscall();
    } else {
        asm.push("rbp");
        asm.mov_reg_reg("rbp", "rsp");
        asm.align_rsp();
        asm.sub_rsp(48);
        asm.push("rsi");
        asm.push("rdx");
        asm.mov_imm32("rcx", -12);
        asm.call_indirect_iat("GetStdHandle");
        asm.mov_reg_reg("rcx", "rax");
        asm.pop("r8");
        asm.pop("rdx");
        asm.lea_rbp("r9", -8);
        asm.mov_store_rsp_imm32(32, 0);
        asm.call_indirect_iat("WriteFile");
        if backtrace {
            asm.call(TRAP_BACKTRACE_LABEL);
        }
        asm.mov_imm32("rcx", 3);
        asm.call_indirect_iat("ExitProcess");
    }
    asm.hlt();
}

/// Print the debug-info shadow call stack to stderr, innermost frame first
/// (ADR-747). Every frame string is NUL-terminated and carries its own
/// newline, so the printer only measures it and writes it. r12, r13, r14 and
/// r15 are preserved by Win32 calls and Linux syscalls, so they carry the loop
/// counter, the stack base, the frame pointer and its end across writes.
pub fn emit_trap_backtrace(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(TRAP_BACKTRACE_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(64);
    asm.mov_load_rip("r12", BACKTRACE_DEPTH_LABEL);
    asm.lea_rip("r13", BACKTRACE_STACK_LABEL);
    asm.label("backtrace.loop");
    asm.test("r12");
    asm.jcc("z", "backtrace.done");
    asm.sub_imm("r12", 1);
    asm.mov_load_indexed("r14", "r13", "r12", 3, 0);
    asm.mov_reg_reg("r15", "r14");
    asm.label("backtrace.scan");
    asm.movzx_load8("rax", "r15");
    asm.test("rax");
    asm.jcc("z", "backtrace.scanned");
    asm.add_imm("r15", 1);
    asm.jmp("backtrace.scan");
    asm.label("backtrace.scanned");
    if target == crate::target::Target::Linux {
        asm.mov_reg_reg("rdx", "r15");
        asm.binary(0x29, "rdx", "r14");
        asm.mov_reg_reg("rsi", "r14");
        asm.mov_imm32("rax", 1);
        asm.mov_imm32("rdi", 2);
        asm.syscall();
        asm.jmp("backtrace.loop");
    } else {
        asm.sub_rsp(32);
        asm.mov_imm32("rcx", -12);
        asm.call_indirect_iat("GetStdHandle");
        asm.mov_reg_reg("rcx", "rax");
        asm.mov_reg_reg("rdx", "r14");
        asm.mov_reg_reg("r8", "r15");
        asm.binary(0x29, "r8", "r14");
        asm.lea_rbp("r9", -8);
        asm.mov_store_rsp_imm32(32, 0);
        asm.call_indirect_iat("WriteFile");
        asm.add_rsp(32);
        asm.jmp("backtrace.loop");
    }
    asm.label("backtrace.done");
    asm.add_rsp(64);
    asm.pop("rbp");
    asm.ret();
}

/// Bump the arena inside a runtime helper: `rcx` bytes are claimed, the result
/// is `rax`, and exhaustion flushes stdout and exits 3 silently (the same
/// shape as `buf_grow`'s growth trap).
fn helper_arena_bump(asm: &mut Assembler, target: crate::target::Target, tag: &str) {
    asm.mov_load_rip("rax", ARENA_CURSOR_LABEL);
    asm.lea_scale("rdx", "rax", "rcx", 0, 0);
    asm.mov_imm32("rsi", ARENA_SIZE);
    asm.cmp_reg_reg("rdx", "rsi");
    let ok = format!("str.arena.ok.{tag}");
    let ok = ok.as_str();
    asm.jcc("be", ok);
    asm.align_rsp();
    asm.call(OUT_FLUSH_LABEL);
    if target == crate::target::Target::Linux {
        asm.mov_imm32("rdi", 3);
        asm.mov_imm32("rax", 60);
        asm.syscall();
    } else {
        asm.mov_imm32("rcx", 3);
        asm.call_indirect_iat("ExitProcess");
    }
    asm.hlt();
    asm.label(ok);
    asm.mov_store_rip("rdx", ARENA_CURSOR_LABEL);
    asm.lea_rip("rdx", ARENA_LABEL);
    asm.lea_scale("rax", "rdx", "rax", 0, 0);
}

/// `str_concat(s, t)`: rax = s, rdx = t, answers rax. The arena block holds
/// s's bytes, then t's bytes, then the NUL (ADR-755).
pub fn emit_str_concat(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(STR_CONCAT_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    // rdi and rsi are callee-saved (ADR-405) and the generator keeps variable
    // homes in them; every helper below preserves the pair around its work.
    asm.push("rdi");
    asm.push("rsi");
    asm.mov_store_rbp(-48, "rax");
    asm.mov_store_rbp(-56, "rdx");
    asm.mov_load_rbp("rax", -48);
    asm.call(STR_LEN_LABEL);
    asm.mov_store_rbp(-64, "rax");
    asm.mov_load_rbp("rax", -56);
    asm.call(STR_LEN_LABEL);
    asm.mov_store_rbp(-72, "rax");
    asm.mov_load_rbp("rcx", -64);
    asm.mov_load_rbp("rax", -72);
    asm.binary(0x01, "rcx", "rax");
    asm.add_imm("rcx", 1);
    helper_arena_bump(asm, target, "concat");
    asm.mov_store_rbp(-80, "rax");
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_load_rbp("rsi", -48);
    asm.mov_load_rbp("rcx", -64);
    asm.rep_movsb();
    asm.mov_load_rbp("rsi", -56);
    asm.mov_load_rbp("rcx", -72);
    asm.rep_movsb();
    asm.store_byte_imm("rdi", 0);
    asm.mov_load_rbp("rax", -80);
    asm.pop("rsi");
    asm.pop("rdi");
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// `str_from_bytes(b)`: rax = data, rdx = len, answers rax. The slice's bytes
/// are copied and NUL-terminated; an embedded NUL truncates the logical
/// length because `str_len` counts to the first NUL (ADR-755).
pub fn emit_str_from_bytes(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(STR_FROM_BYTES_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.push("rdi");
    asm.push("rsi");
    asm.mov_store_rbp(-48, "rax");
    asm.mov_store_rbp(-56, "rdx");
    asm.mov_load_rbp("rcx", -56);
    asm.add_imm("rcx", 1);
    helper_arena_bump(asm, target, "bytes");
    asm.mov_store_rbp(-64, "rax");
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_load_rbp("rsi", -48);
    asm.mov_load_rbp("rcx", -56);
    asm.rep_movsb();
    asm.store_byte_imm("rdi", 0);
    asm.mov_load_rbp("rax", -64);
    asm.pop("rsi");
    asm.pop("rdi");
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// `str_from_i64(n)`: rax = n, answers rax. Decimal with a minus sign; the
/// magnitude walks unsigned divides so i64::MIN renders exactly (the
/// `print_i64` shape, ADR-755).
pub fn emit_str_from_i64(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(STR_FROM_I64_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.push("rdi");
    asm.push("rsi");
    asm.mov_store_rbp(-48, "rax");
    // Count digits in the magnitude (unsigned divides after negation).
    asm.xor_zero("r8");
    asm.test("rax");
    asm.jcc("ns", "str_i64.positive");
    asm.mov_imm32("r8", 1);
    asm.unary(3, "rax");
    asm.label("str_i64.positive");
    asm.xor_zero("rcx");
    asm.mov_imm32("r10", 10);
    asm.test("rax");
    asm.jcc("nz", "str_i64.count");
    asm.jmp("str_i64.counted");
    asm.label("str_i64.count");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm("rcx", 1);
    asm.test("rax");
    asm.jcc("nz", "str_i64.count");
    asm.label("str_i64.counted");
    asm.test("rcx");
    asm.jcc("nz", "str_i64.have");
    asm.mov_imm32("rcx", 1);
    asm.label("str_i64.have");
    asm.mov_store_rbp(-56, "rcx");
    asm.binary(0x01, "rcx", "r8");
    asm.add_imm("rcx", 1);
    helper_arena_bump(asm, target, "i64");
    asm.mov_store_rbp(-64, "rax");
    asm.mov_reg_reg("rdi", "rax");
    // Render: sign, then the most significant digit first via a shrinking divisor.
    asm.mov_load_rbp("rax", -48);
    asm.test("rax");
    asm.jcc("ns", "str_i64.digits");
    asm.store_byte_imm("rdi", 0x2D);
    asm.add_imm("rdi", 1);
    asm.unary(3, "rax");
    asm.label("str_i64.digits");
    asm.test("rax");
    asm.jcc("nz", "str_i64.rend");
    asm.store_byte_imm("rdi", 0x30);
    asm.add_imm("rdi", 1);
    asm.jmp("str_i64.nul");
    asm.label("str_i64.rend");
    asm.mov_imm32("r11", 1);
    asm.mov_load_rbp("rcx", -56);
    asm.step("rcx", true);
    asm.label("str_i64.pow");
    asm.test("rcx");
    asm.jcc("z", "str_i64.write");
    asm.imul_imm("r11", "r11", 10);
    asm.step("rcx", true);
    asm.jmp("str_i64.pow");
    asm.label("str_i64.write");
    asm.xor_zero("rdx");
    asm.divide("r11", false);
    asm.add_imm("rax", 0x30);
    asm.store_byte("rdi", "al");
    asm.add_imm("rdi", 1);
    asm.mov_reg_reg("rax", "rdx");
    asm.push("rax");
    asm.mov_reg_reg("rax", "r11");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.mov_reg_reg("r11", "rax");
    asm.pop("rax");
    asm.test("r11");
    asm.jcc("nz", "str_i64.write");
    asm.label("str_i64.nul");
    asm.store_byte_imm("rdi", 0);
    asm.mov_load_rbp("rax", -64);
    asm.pop("rsi");
    asm.pop("rdi");
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// `str_from_f64(x, decimals)`: xmm0 = x, rax = decimals (0..15, validated by
/// the caller), answers rax. The value is scaled by 10^decimals, rounded half
/// away from zero (ADR-611's rule), and rendered as integer part, optional
/// point and exactly `decimals` fraction digits into the arena (ADR-755).
pub fn emit_str_from_f64(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(STR_FROM_F64_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.push("rdi");
    asm.push("rsi");
    asm.mov_store_rbp(-48, "rax");
    // Non-finite inputs never reach the conversions: NaN compares unordered
    // against itself and an infinity equals the infinity constant. The old
    // single scaled cvttsd2si turned |x| * 10^decimals >= 2^63 into I64::MIN
    // and printed -(I64::MAX)/10^decimals for every large magnitude (ADR-756).
    asm.ucomisd("xmm0", "xmm0");
    asm.jcc("p", "str_f64.nan");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_INF_LABEL);
    asm.jcc("e", "str_f64.pinf");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_NINF_LABEL);
    asm.jcc("e", "str_f64.ninf");
    // Magnitude only: the sign is decided before the conversion, so the
    // fraction rounding below is half away from zero by construction.
    asm.xor_zero("r9");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_ZERO_LABEL);
    asm.jcc("ae", "str_f64.magnitude");
    asm.mov_imm32("r9", 1);
    asm.movsd_load_rip("xmm1", PRINT_FLOAT_ZERO_LABEL);
    asm.arithsd(0x5C, "xmm1", "xmm0");
    asm.movsd_reg("xmm0", "xmm1");
    asm.label("str_f64.magnitude");
    // Integer part: |x| < 2^63 now, so the conversion cannot go indefinite.
    asm.cvttsd2si("rax", "xmm0");
    asm.mov_store_rbp(-72, "rax");
    // Fraction: (|x| - int) * 10^decimals, rounded half away from zero. The
    // product stays below 10^decimals <= 10^15, far inside i64.
    asm.cvtsi2sd("xmm1", "rax");
    asm.arithsd(0x5C, "xmm0", "xmm1");
    asm.mov_imm32("rax", 1);
    asm.mov_load_rbp("rcx", -48);
    asm.label("str_f64.pow");
    asm.test("rcx");
    asm.jcc("z", "str_f64.scaled");
    asm.imul_imm("rax", "rax", 10);
    asm.step("rcx", true);
    asm.jmp("str_f64.pow");
    asm.label("str_f64.scaled");
    asm.mov_store_rbp(-80, "rax");
    asm.cvtsi2sd("xmm1", "rax");
    asm.arithsd(0x59, "xmm0", "xmm1");
    asm.movsd_load_rip("xmm1", PRINT_FLOAT_HALF_LABEL);
    asm.arithsd(0x58, "xmm0", "xmm1");
    asm.cvttsd2si("rdx", "xmm0");
    asm.mov_load_rbp("rcx", -80);
    asm.cmp_reg_reg("rdx", "rcx");
    asm.jcc("b", "str_f64.nocarry");
    // The fraction rounded up into the scale: carry one into the integer part.
    asm.xor_zero("rdx");
    asm.mov_load_rbp("rax", -72);
    asm.add_imm("rax", 1);
    asm.mov_store_rbp(-72, "rax");
    asm.label("str_f64.nocarry");
    asm.mov_store_rbp(-64, "rdx");
    asm.jmp("str_f64.render");
    asm.label("str_f64.nan");
    asm.mov_imm64("rax", 0x006C6C756E);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 4);
    asm.jmp("str_f64.copy");
    asm.label("str_f64.pinf");
    asm.mov_imm64("rax", 0x003939396531);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 5);
    asm.jmp("str_f64.copy");
    asm.label("str_f64.ninf");
    asm.mov_imm64("rax", 0x0039393965312D);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 6);
    asm.jmp("str_f64.copy");
    asm.label("str_f64.render");
    // Render backwards from the frame buffer's top, then copy forward.
    asm.lea_rbp("rcx", BUFFER_TOP);
    asm.mov_imm32("r10", 10);
    asm.mov_load_rbp("r8", -48);
    asm.xor_zero("r11");
    asm.mov_load_rbp("rax", -64);
    asm.test("r8");
    asm.jcc("z", "str_f64.integer");
    asm.label("str_f64.fraction");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm8("dl", 0x30);
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.step("r8", true);
    asm.test("r8");
    asm.jcc("nz", "str_f64.fraction");
    asm.step("rcx", true);
    asm.store_byte_imm("rcx", 0x2E);
    asm.step("r11", false);
    asm.label("str_f64.integer");
    asm.mov_load_rbp("rax", -72);
    asm.label("str_f64.digits");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm8("dl", 0x30);
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.test("rax");
    asm.jcc("nz", "str_f64.digits");
    asm.test("r9");
    asm.jcc("z", "str_f64.copy");
    asm.step("rcx", true);
    asm.store_byte_imm("rcx", 0x2D);
    asm.step("r11", false);
    asm.label("str_f64.copy");
    asm.mov_store_rbp(-56, "rcx");
    asm.mov_reg_reg("rcx", "r11");
    asm.add_imm("rcx", 1);
    helper_arena_bump(asm, target, "f64");
    asm.mov_store_rbp(-40, "rax");
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_load_rbp("rsi", -56);
    asm.mov_reg_reg("rcx", "r11");
    asm.rep_movsb();
    asm.store_byte_imm("rdi", 0);
    asm.mov_load_rbp("rax", -40);
    asm.pop("rsi");
    asm.pop("rdi");
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// `str_slice(s, start, end)`: rax = s, rdx = start, rcx = end, answers rax.
/// The indices are non-negative (validated by the caller); `end` clamps to
/// the length, `start > end` yields the empty string (ADR-755).
pub fn emit_str_slice(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(STR_SLICE_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    asm.push("rdi");
    asm.push("rsi");
    asm.mov_store_rbp(-48, "rax");
    asm.mov_store_rbp(-56, "rdx");
    asm.mov_store_rbp(-64, "rcx");
    asm.mov_load_rbp("rax", -48);
    asm.call(STR_LEN_LABEL);
    asm.mov_store_rbp(-72, "rax");
    asm.mov_load_rbp("rcx", -64);
    asm.mov_load_rbp("rax", -72);
    asm.cmp_reg_reg("rcx", "rax");
    asm.jcc("be", "str_slice.end_ok");
    asm.mov_load_rbp("rcx", -72);
    asm.mov_store_rbp(-64, "rcx");
    asm.label("str_slice.end_ok");
    asm.mov_load_rbp("rdx", -56);
    asm.mov_load_rbp("rax", -72);
    asm.cmp_reg_reg("rdx", "rax");
    asm.jcc("be", "str_slice.start_ok");
    asm.mov_load_rbp("rdx", -72);
    asm.mov_store_rbp(-56, "rdx");
    asm.label("str_slice.start_ok");
    asm.mov_load_rbp("rcx", -64);
    asm.mov_load_rbp("rdx", -56);
    asm.cmp_reg_reg("rcx", "rdx");
    asm.jcc("ae", "str_slice.range");
    // Empty: a one-byte block holding just the NUL.
    asm.mov_imm32("rcx", 1);
    helper_arena_bump(asm, target, "slice.empty");
    asm.mov_store_rbp(-40, "rax");
    asm.store_byte_imm("rax", 0);
    asm.jmp("str_slice.fin");
    asm.label("str_slice.range");
    asm.binary(0x29, "rcx", "rdx");
    asm.add_imm("rcx", 1);
    helper_arena_bump(asm, target, "slice.range");
    asm.mov_store_rbp(-40, "rax");
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_load_rbp("rsi", -48);
    asm.mov_load_rbp("r8", -56);
    asm.binary(0x01, "rsi", "r8");
    asm.mov_load_rbp("rcx", -64);
    asm.mov_load_rbp("r8", -56);
    asm.binary(0x29, "rcx", "r8");
    asm.rep_movsb();
    asm.store_byte_imm("rdi", 0);
    asm.label("str_slice.fin");
    asm.mov_load_rbp("rax", -40);
    asm.pop("rsi");
    asm.pop("rdi");
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// Emit `print_float`: write the double in xmm0 as a fixed six-decimal figure
/// with a newline, in the shape of C's `%f`. The value is scaled by 10^6 and
/// truncated, then the digits are laid out with the same backwards walk the
/// integer printer uses; figures beyond i64/10^6 (about 9.2e12) are out of
/// range and print as their wrapped scale, which the language documents.
pub fn emit_print_float(asm: &mut Assembler) {
    asm.label(PRINT_FLOAT_LABEL);
    asm.push("rbp");
    asm.mov_reg_reg("rbp", "rsp");
    asm.sub_rsp(FRAME_SIZE);
    // Non-finite guards before any conversion: NaN compares unordered against
    // itself, infinities equal the infinity constants. The old single scaled
    // cvttsd2si overflowed into I64::MIN for |x| >= 2^63 / 10^6 and printed
    // -(I64::MAX)/10^6 for every large magnitude (ADR-756).
    asm.ucomisd("xmm0", "xmm0");
    asm.jcc("p", "print_float.nan");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_INF_LABEL);
    asm.jcc("e", "print_float.pinf");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_NINF_LABEL);
    asm.jcc("e", "print_float.ninf");
    // Magnitude only: the sign is decided before the conversion, so the
    // fraction rounding below stays half away from zero (ADR-611).
    asm.xor_zero("r9");
    asm.ucomisd_mem("xmm0", PRINT_FLOAT_ZERO_LABEL);
    asm.jcc("ae", "print_float.magnitude");
    asm.mov_imm32("r9", 1);
    asm.movsd_load_rip("xmm1", PRINT_FLOAT_ZERO_LABEL);
    asm.arithsd(0x5C, "xmm1", "xmm0");
    asm.movsd_reg("xmm0", "xmm1");
    asm.label("print_float.magnitude");
    // Integer part: |x| < 2^63 now, so the conversion cannot go indefinite.
    asm.cvttsd2si("rax", "xmm0");
    asm.mov_store_rbp(-72, "rax");
    // Fraction: (|x| - int) * 10^6, rounded half away from zero; the product
    // stays below 10^6 + 1, far inside i64. A fraction that rounds up into
    // the scale carries one into the integer part.
    asm.cvtsi2sd("xmm1", "rax");
    asm.arithsd(0x5C, "xmm0", "xmm1");
    asm.movsd_load_rip("xmm1", PRINT_FLOAT_SCALE_LABEL);
    asm.arithsd(0x59, "xmm0", "xmm1");
    asm.movsd_load_rip("xmm1", PRINT_FLOAT_HALF_LABEL);
    asm.arithsd(0x58, "xmm0", "xmm1");
    asm.cvttsd2si("rdx", "xmm0");
    asm.mov_imm32("rcx", 1_000_000);
    asm.cmp_reg_reg("rdx", "rcx");
    asm.jcc("b", "print_float.nocarry");
    asm.xor_zero("rdx");
    asm.mov_load_rbp("rax", -72);
    asm.add_imm("rax", 1);
    asm.mov_store_rbp(-72, "rax");
    asm.label("print_float.nocarry");
    asm.mov_store_rbp(-64, "rdx");
    asm.jmp("print_float.render");
    asm.label("print_float.nan");
    asm.mov_imm64("rax", 0x006C6C756E);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 4);
    asm.jmp("print_float.write");
    asm.label("print_float.pinf");
    asm.mov_imm64("rax", 0x003939396531);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 5);
    asm.jmp("print_float.write");
    asm.label("print_float.ninf");
    asm.mov_imm64("rax", 0x0039393965312D);
    asm.lea_rbp("rcx", -16);
    asm.store_qword("rcx", "rax");
    asm.mov_imm32("r11", 6);
    asm.jmp("print_float.write");
    asm.label("print_float.render");
    asm.lea_rbp("rcx", BUFFER_TOP);
    asm.xor_zero("r11");
    asm.mov_imm32("r10", 10);
    asm.mov_imm32("r8", 6);
    asm.mov_load_rbp("rax", -64);
    asm.label("print_float.fraction");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm8("dl", 0x30);
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.step("r8", true);
    asm.test("r8");
    asm.jcc("nz", "print_float.fraction");
    asm.step("rcx", true);
    asm.store_byte_imm("rcx", 0x2E);
    asm.step("r11", false);
    asm.mov_load_rbp("rax", -72);
    asm.label("print_float.integer");
    asm.xor_zero("rdx");
    asm.divide("r10", false);
    asm.add_imm8("dl", 0x30);
    asm.step("rcx", true);
    asm.store_byte("rcx", "dl");
    asm.step("r11", false);
    asm.test("rax");
    asm.jcc("nz", "print_float.integer");
    asm.test("r9");
    asm.jcc("z", "print_float.write");
    asm.step("rcx", true);
    asm.store_byte_imm("rcx", 0x2D);
    asm.step("r11", false);
    asm.label("print_float.write");
    asm.mov_store_rbp(BUFFER_SLOT, "rcx");
    asm.mov_store_rbp(COUNT_SLOT, "r11");
    asm.mov_load_rbp("rax", BUFFER_SLOT);
    asm.mov_load_rbp("rdx", COUNT_SLOT);
    asm.call(OUT_APPEND_LABEL);
    asm.lea_rip("rax", NEWLINE_LABEL);
    asm.mov_imm32("rdx", 1);
    asm.call(OUT_APPEND_LABEL);
    asm.add_rsp(FRAME_SIZE);
    asm.pop("rbp");
    asm.ret();
}

/// Emit every helper routine and the data they reference, in a stable order.
/// `needs_trap_report` adds the shared reporter for programs with a named trap
/// site (ADR-743); the runtime golden (`emit_all`) leaves it out.
pub fn emit_runtime(asm: &mut Assembler, rodata: &mut ReadOnlyData, writable: &mut WritableData, needs_arena: bool, target: crate::target::Target, needs_trap_report: bool, needs_backtrace: bool, needs_heap_guard: bool, needs_str: bool) {
    rodata.add(NEWLINE_LABEL, b"\n");
    rodata.add(PRINT_FLOAT_SCALE_LABEL, &1_000_000_f64.to_bits().to_le_bytes());
    rodata.add(PRINT_FLOAT_HALF_LABEL, &0.5_f64.to_bits().to_le_bytes());
    rodata.add(PRINT_FLOAT_NEG_HALF_LABEL, &(-0.5_f64).to_bits().to_le_bytes());
    rodata.add(PRINT_FLOAT_ZERO_LABEL, &0.0_f64.to_bits().to_le_bytes());
    rodata.add(PRINT_FLOAT_INF_LABEL, &f64::INFINITY.to_bits().to_le_bytes());
    rodata.add(PRINT_FLOAT_NINF_LABEL, &f64::NEG_INFINITY.to_bits().to_le_bytes());
    rodata.add(DIV_ZERO_DATA_LABEL, DIV_ZERO_MESSAGE);
    writable.reserve(ARGV_CACHE_LABEL, ARGV_CACHE_SIZE);
    if needs_arena {
        writable.reserve(ARENA_LABEL, ARENA_SIZE as usize);
        writable.reserve(ARENA_CURSOR_LABEL, 8);
    }
    writable.reserve(ARGV_ARENA_LABEL, ARGV_ARENA_SIZE as usize);
    writable.reserve(STDIN_BUFFER_LABEL, STDIN_BUFFER_SIZE as usize);
    writable.reserve(STDIN_CURSOR_LABEL, 8);
    writable.reserve(STDIN_COUNT_LABEL, 8);
    writable.reserve(ARGV_PTR0_LABEL, 8);
    if target == crate::target::Target::Linux {
        // Linux reads argc and argv straight from the initial stack, so it needs
        // one private slot for it; the Windows layout is left untouched.
        writable.reserve(INITIAL_STACK_LABEL, 8);
    }
    writable.reserve(ARGV_LEN0_LABEL, 8);
    writable.reserve(STDIN_HANDLE_LABEL, 8);
    writable.reserve(STDOUT_BUFFER_LABEL, STDOUT_BUFFER_SIZE as usize);
    writable.reserve(STDOUT_CURSOR_LABEL, 8);
    writable.reserve(STDOUT_HANDLE_LABEL, 8);
    if needs_backtrace {
        writable.reserve(BACKTRACE_DEPTH_LABEL, 8);
        writable.reserve(BACKTRACE_STACK_LABEL, BACKTRACE_FRAMES * 8);
    }
    if needs_heap_guard {
        writable.reserve(HEAP_QUARANTINE_COUNT_LABEL, 8);
        writable.reserve(HEAP_GENERATION_LABEL, 8);
        writable.reserve(HEAP_QUARANTINE_LABEL, (HEAP_QUARANTINE_ENTRIES * HEAP_QUARANTINE_SLOT) as usize);
        if target == crate::target::Target::Linux {
            writable.reserve(HEAP_SIGACTION_LABEL, 32);
        }
    }
    emit_out_flush(asm);
    emit_out_append(asm);
    if needs_arena {
        emit_buf_grow(asm, target);
        emit_buf_ensure(asm, target);
    }
    if target == crate::target::Target::Linux {
        emit_out_flush_work_linux(asm);
    } else {
        emit_out_flush_work(asm);
    }
    if needs_str {
        emit_str_concat(asm, target);
        emit_str_from_bytes(asm, target);
        emit_str_from_i64(asm, target);
        emit_str_from_f64(asm, target);
        emit_str_slice(asm, target);
    }
    emit_print_i64(asm);
    emit_print_float(asm);
    emit_print_char(asm);
    emit_print_hex(asm, PRINT_HEX_LABEL, false);
    emit_print_hex(asm, PRINT_HEX_LINE_LABEL, true);
    emit_print_str(asm);
    emit_popcount(asm);
    emit_str_len(asm);
    emit_str_byte(asm);
    if target == crate::target::Target::Linux {
        emit_div_zero_linux(asm);
        emit_argc_linux(asm);
        emit_arg_byte_linux(asm);
        emit_linux_stubs(asm);
    } else {
        emit_div_zero(asm);
        emit_arg_fill(asm);
        emit_argc(asm);
        emit_arg_byte(asm);
        emit_read_char(asm);
    }
    if needs_trap_report || needs_heap_guard {
        if needs_backtrace {
            emit_trap_backtrace(asm, target);
        }
        emit_trap_report(asm, target, needs_backtrace);
    }
    if needs_heap_guard {
        emit_heap_guard(asm, rodata, target);
    }
}

/// The guarded heap's runtime side (ADR-754): the two named-trap sites the
/// guarded free jumps to, and the fault handler that walks the quarantine
/// table and names a use of a quarantined block. Everything else in the
/// program's faults continues past the handler untouched.
fn emit_heap_guard(asm: &mut Assembler, rodata: &mut ReadOnlyData, target: crate::target::Target) {
    // The two direct trap sites of the guarded free: the message carries a
    // numeric line so `parse_trap` keeps reading the shape (ADR-744).
    for (site, kind) in [
        (HEAP_DOUBLE_FREE_LABEL, "double free"),
        (HEAP_CORRUPTED_LABEL, "heap block corrupted"),
    ] {
        let message = format!("{TRAP_MESSAGE_PREFIX}heap:0: {kind}\n");
        let message_label = format!("{site}.message");
        rodata.add(message_label.as_str(), message.as_bytes());
        asm.label(site);
        asm.lea_rip("rsi", message_label.as_str());
        asm.mov_imm32("rdx", message.len() as i64);
        asm.jmp(TRAP_REPORT_LABEL);
    }
    rodata.add(HEAP_UAF_MSG_LABEL, HEAP_USE_AFTER_FREE_MESSAGE.as_bytes());
    let message_len = HEAP_USE_AFTER_FREE_MESSAGE.len() as i64;
    if target == crate::target::Target::Linux {
        // The SIGSEGV handler: rsi = siginfo, si_addr at +16.
        asm.label(HEAP_FAULT_LABEL);
        asm.mov_load_disp("rax", "rsi", 16); // the faulting address
        emit_heap_quarantine_walk(asm);
        asm.lea_rip("rsi", HEAP_UAF_MSG_LABEL);
        asm.mov_imm32("rdx", message_len);
        asm.jmp(TRAP_REPORT_LABEL);
        // Nothing named the fault: restore the default action and re-raise,
        // so non-heap faults keep their kernel behaviour.
        asm.mov_imm32("rax", 13); // SYS_rt_sigaction
        asm.mov_imm32("rdi", 11); // SIGSEGV
        asm.xor_zero("rsi"); // SIG_DFL
        asm.xor_zero("rdx");
        asm.mov_imm32("r10", 8);
        asm.syscall();
        asm.mov_imm32("rax", 15); // SYS_rt_sigreturn
        asm.syscall();
        return;
    }
    // The handler for a quarantined access: the OS dispatches it with the
    // exception context in rcx; the faulting address rides at
    // ExceptionRecord + 0x28.
    asm.label(HEAP_FAULT_LABEL);
    asm.mov_load("rdx", "rcx"); // EXCEPTION_POINTERS -> ExceptionRecord
    asm.mov_load32("rax", "rdx", 0); // ExceptionCode
    asm.mov_imm64("r9", 0xC0000005); // EXCEPTION_ACCESS_VIOLATION
    asm.cmp_reg_reg("rax", "r9");
    let miss = format!("{HEAP_FAULT_LABEL}.miss");
    asm.jcc("ne", miss.as_str());
    asm.mov_load_disp("rax", "rdx", 0x28); // the faulting address
    emit_heap_quarantine_walk(asm);
    asm.lea_rip("rsi", HEAP_UAF_MSG_LABEL);
    asm.mov_imm32("rdx", message_len);
    asm.jmp(TRAP_REPORT_LABEL);
    asm.label(&miss);
    asm.xor_zero("rax"); // EXCEPTION_CONTINUE_SEARCH
    asm.ret();
}

/// The quarantine walk shared by both fault handlers: the address in rax, the
/// table base in r11, the entry count in r10. The body only touches registers
/// the Windows vectored-handler ABI lets a handler clobber, because on Linux
/// the same body rides the kernel's saved context. A hit jumps to the trap
/// report (which never returns); a miss falls through to the miss label.
fn emit_heap_quarantine_walk(asm: &mut Assembler) {
    asm.mov_load_rip("r10", HEAP_QUARANTINE_COUNT_LABEL);
    asm.lea_rip("r11", HEAP_QUARANTINE_LABEL);
    asm.mov_imm32("rcx", 0);
    let walk = format!("{HEAP_FAULT_LABEL}.walk");
    let walk_next = format!("{HEAP_FAULT_LABEL}.walk.next");
    let miss = format!("{HEAP_FAULT_LABEL}.miss");
    asm.label(&walk);
    asm.cmp_reg_reg("rcx", "r10");
    asm.jcc("ae", &miss);
    asm.lea_scale("r8", "rcx", "rcx", 1, 0); // index * 3
    asm.lea_scale("r8", "r11", "r8", 3, 0); // table + index * 24
    asm.mov_load("r9", "r8"); // the quarantined base
    asm.cmp_reg_reg("rax", "r9");
    asm.jcc("b", &walk_next); // below the base
    asm.mov_load_disp("rdx", "r8", 8); // the region size
    asm.binary(0x01, "r9", "rdx"); // the end: base + size
    asm.cmp_reg_reg("rax", "r9");
    asm.jcc("ae", &walk_next); // at or past the end: not this region
    // A fault in a block's header can only be the free path re-checking a
    // freed block: a double free. A fault in the payload is a use.
    asm.mov_load("r9", "r8"); // the quarantined base
    asm.binary(0x29, "rax", "r9"); // the offset: address - base
    asm.cmp_imm("rax", 16);
    asm.jcc("b", HEAP_DOUBLE_FREE_LABEL);
    // Inside the region: the fault names itself and exits 3. The trap report
    // never returns, so the handler may clobber anything from here on.
    asm.lea_rip("rsi", HEAP_UAF_MSG_LABEL);
    asm.mov_imm32("rdx", HEAP_USE_AFTER_FREE_MESSAGE.len() as i64);
    asm.jmp(TRAP_REPORT_LABEL);
    asm.label(&walk_next);
    asm.add_imm("rcx", 1);
    asm.jmp(&walk);
}

/// The out-of-line slow path of `buf_push` (ADR-636): rcx data, rdx len, r8 cap,
/// r9 byte. When len == cap, grow the run (8 then double), copy the old bytes,
/// append the byte and return the Buf in rax/rdx/r8. The push trap flushes and
/// exits 3 like the inlined trap; rdi is the only callee home touched (saved)
/// and r10/r11 are left to the caller.
fn emit_buf_grow(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(BUF_GROW_LABEL);
    asm.push("rcx");
    asm.push("rdx");
    asm.mov_imm32("rcx", 8);
    asm.test("r8");
    let have = "buf_grow.have";
    asm.jcc("e", have);
    asm.lea_scale("rcx", "r8", "r8", 0, 0);
    asm.label(have);
    asm.mov_load_rip("rax", ARENA_CURSOR_LABEL);
    asm.lea_scale("rdx", "rax", "rcx", 0, 0);
    asm.mov_imm32("rsi", ARENA_SIZE);
    asm.cmp_reg_reg("rdx", "rsi");
    let ok = "buf_grow.ok";
    asm.jcc("be", ok);
    asm.align_rsp();
    asm.call(OUT_FLUSH_LABEL);
    if target == crate::target::Target::Linux {
        asm.mov_imm32("rdi", 3);
        asm.mov_imm32("rax", 60);
        asm.syscall();
    } else {
        asm.mov_imm32("rcx", 3);
        asm.call_indirect_iat("ExitProcess");
    }
    asm.hlt();
    asm.label(ok);
    asm.mov_store_rip("rdx", ARENA_CURSOR_LABEL);
    asm.lea_rip("rdx", ARENA_LABEL);
    asm.lea_scale("rax", "rdx", "rax", 0, 0);
    asm.mov_reg_reg("r8", "rcx");
    asm.pop("rdx");
    asm.pop("rsi");
    asm.push("rdi");
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_reg_reg("rcx", "rdx");
    asm.rep_movsb();
    asm.pop("rdi");
    asm.mov_reg_reg("rcx", "rax");
    asm.binary(0x01, "rax", "rdx");
    asm.mov_store8("rax", 0, "r9");
    asm.mov_reg_reg("rax", "rcx");
    asm.add_imm("rdx", 1);
    asm.ret();
}

/// Grow a buffer until it holds `needed` bytes (ADR-637): rcx data, rdx len,
/// r8 cap, r9 needed. Returns rax data, rdx len, r8 cap. Each step doubles the
/// run (starting at 8) and copies the current `len` bytes, matching the
/// capacity sequence and arena consumption of byte-by-byte pushes.
fn emit_buf_ensure(asm: &mut Assembler, target: crate::target::Target) {
    asm.label(BUF_ENSURE_LABEL);
    let again = "buf_ensure.again";
    let cap_ok = "buf_ensure.cap";
    let have = "buf_ensure.have";
    let room = "buf_ensure.room";
    let trap = "buf_ensure.trap";
    asm.label(again);
    asm.cmp_reg_reg("r8", "r9");
    asm.jcc("ae", &have);
    asm.mov_imm32("r10", 8);
    asm.test("r8");
    asm.jcc("e", &cap_ok);
    asm.lea_scale("r10", "r8", "r8", 0, 0);
    asm.label(&cap_ok);
    asm.mov_load_rip("rax", ARENA_CURSOR_LABEL);
    asm.lea_scale("r11", "rax", "r10", 0, 0);
    asm.mov_imm32("rsi", ARENA_SIZE);
    asm.cmp_reg_reg("r11", "rsi");
    asm.jcc("be", &room);
    asm.label(&trap);
    asm.align_rsp();
    asm.call(OUT_FLUSH_LABEL);
    if target == crate::target::Target::Linux {
        asm.mov_imm32("rdi", 3);
        asm.mov_imm32("rax", 60);
        asm.syscall();
    } else {
        asm.mov_imm32("rcx", 3);
        asm.call_indirect_iat("ExitProcess");
    }
    asm.hlt();
    asm.label(&room);
    asm.mov_store_rip("r11", ARENA_CURSOR_LABEL);
    asm.lea_rip("r11", ARENA_LABEL);
    asm.push("rdi");
    asm.mov_reg_reg("rsi", "rcx");
    asm.lea_scale("rax", "r11", "rax", 0, 0);
    asm.mov_reg_reg("rdi", "rax");
    asm.mov_reg_reg("rcx", "rdx");
    asm.rep_movsb();
    asm.pop("rdi");
    asm.mov_reg_reg("rcx", "rax");
    asm.mov_reg_reg("r8", "r10");
    asm.jmp(&again);
    asm.label(&have);
    asm.mov_reg_reg("rax", "rcx");
    asm.ret();
}

/// A convenience: emit all helpers into a fresh assembler with fresh data blobs.
pub fn emit_all() -> (Assembler, ReadOnlyData, WritableData) {
    let mut asm = Assembler::new();
    let mut rodata = ReadOnlyData::default();
    let mut writable = WritableData::default();
    emit_runtime(&mut asm, &mut rodata, &mut writable, false, crate::target::Target::Windows, false, false, false, false);
    (asm, rodata, writable)
}
