# Codebase Map & Symbol Catalog 🗺️

> **AUTO-GENERATED & VERIFIED BY `aikit update-kb`**
> This document catalogues source modules, types, and exported functions. See Map Coverage for any stack it does not index. Line counts exclude inline `#[cfg(test)]` modules at the end of Rust files.
<!-- codebase-map-format: 1 -->

---

## 📊 Codebase Metrics
- **Total Python Modules**: `8`
- **Total Rust Modules**: `83`
- **Total Python Classes**: `1`
- **Total Python Top-Level Functions**: `51`
- **Total Python Class Methods**: `0`
- **Total Python Source Lines**: `1932`
- **Total Rust Types**: `55`
- **Total Rust Public Functions**: `376`
- **Total Rust Source Lines**: `53267`

## 🧭 Map Coverage
- **Indexed**: python (`8` module(s)), rust (`83` module(s))
- **Not indexed by this map**: cpp (`94` file(s)), rust test sources (`51` file(s) under `tests/`, skipped by design)

> Only the languages listed under Indexed are catalogued. A language above is reported as not indexed, never as verified by this map.

---

## 📦 Modules & Exported Symbols

### [`benchmarks/__init__.py`](benchmarks/__init__.py)
> *Benchmarks for Cairn: case sources and the harness that measures them.*

**Size**: `1` lines

---

### [`benchmarks/cycles.py`](benchmarks/cycles.py)
> *Cycle-count evidence for the benchmark registry, resistant to window drift.*

**Size**: `184` lines

**Functions:**
- `def open_for_query(pid)` - *A queryable handle to a live child, independent of subprocess internals.*
- `def close_handle(handle)`
- `def cycles_of(executable, stdin)` - *Process cycle time of one run, in cycles (Windows only).*
- `def interleave(timers, rounds)` - *Sample every timer in alternating order across the same rounds.*
- `def band(samples, fraction)` - *The central 80 percent of an identical-binary control run.*
- `def verdict(ratio, control)` - *A win only when the ratio is outside the identical-binary band.*
- `def measure(case, folder, rounds)` - *Control band and Cairn/C ratios for one case, or None without a twin.*
- `def main(argv)`

---

### [`benchmarks/paired.py`](benchmarks/paired.py)
> *Deterministic paired A/B verdict for the benchmark registry.*

**Size**: `183` lines

**Functions:**
- `def timed(executable, stdin)` - *One wall-clock run; returns milliseconds and an empty stdout.*
- `def gap(left, right, rounds, stdin)` - *Median ratio left/right and its samples (lower = left faster).*
- `def band(samples)` - *The central 80 percent of an identical-binary control run.*
- `def verdict(gap_value, control_band)` - *Win only when the gap is clearly outside the control band.*
- `def measure_interleaved(timers, rounds)` - *Sample every timer in alternating order across the same rounds.*
- `def verdicts_from_samples(samples, baselines)` - *Derive the control band and baseline verdicts from interleaved samples.*
- `def measure_case(case, folder, rounds)` - *Build every twin for one case and measure all gaps in one interleaved window.*
- `def main(argv)`

---

### [`benchmarks/run_benchmarks.py`](benchmarks/run_benchmarks.py)
> *Benchmark harness: measure Cairn executables and, when one exists, C, C++ and Rust baselines.*

**Size**: `871` lines

**Classes:**
- `class Case` - *One benchmark: a Cairn source, equivalent C, C++ and Rust sources, and its unit.*

**Functions:**
- `def find_c_compiler()` - *The first C compiler already installed, or None when the machine has none.*
- `def find_rust_compiler()` - *The first Rust compiler already installed, or None when the machine has none.*
- `def find_cpp_compiler()` - *The first C++ compiler already installed, or None when the machine has none.*
- `def decode_output(raw)` - *Decode captured bytes with the universal newlines of a text-mode run.*
- `def pin_process(core)` - *Pin this process, and therefore every child it spawns, to one CPU.*
- `def run_command(argv, timeout, cwd, stdin, drain)` - *Run one command with a hard limit, capturing text.*
- `def cairn_build_command(source, destination, optimise)` - *The exact Rust `cairn-rs buildexe` command for one case.*
- `def build_cairn(source, destination, optimise)` - *Compile one Cairn case and return the compile time in milliseconds.*
- `def build_c(compiler, source, destination)` - *Compile one C case; None when this compiler does not produce an executable.*
- `def build_rust(compiler, source, destination)` - *Compile one Rust case; None when this compiler does not produce an executable.*
- `def build_cpp(compiler, source, destination)` - *Compile one C++ case; None when this compiler does not produce an executable.*
- `def measure(executable, rounds, stdin)` - *Wall-clock milliseconds for each run of one executable.*
- `def summarise(samples, iterations)` - *Best, median and per-unit cost from one set of wall-clock samples.*
- `def measure_floors(folder, compiler, cpp_compiler, rust_compiler, rounds, optimise)` - *Each language's startup floor, in ms: an empty program's best time.*
- `def compute_adjusted(reports, floors)` - *One line per case: each language's best minus that language's startup floor.*
- `def verdict(best_cairn, best_c)` - *The measured standing against one baseline: `faster`, `slower`, `tie` or `unavailable`.*
- `def compare_runs(current, previous, noise)` - *Per-case best-time deltas against a saved run; (readable lines, any regression).*
- `def window_note(record)` - *A warning when a saved record was measured in a loaded window, else None.*
- `def latest_history_record(path)` - *The newest valid JSONL record in the history file, or None without one.*
- `def record_from_reports(reports, compiler, rust_compiler, rounds, optimise, cpp_compiler)` - *One history record: the commit this run measured and each best time by language.*
- `def stalled_cases(record, previous)` - *Cases where any language's best blew up against a quiet previous record.*
- `def save_record(path, record)` - *Append one record as a single JSONL line.*
- `def benchmark_case(case, compiler, rounds, folder, optimise, rust_compiler, cpp_compiler)` - *Measure one case in Cairn and, when available, in C, C++ and Rust.*
- `def render(reports, compiler, optimise, rust_compiler, cpp_compiler)` - *The human table; one line per case and per measured language.*
- `def _goal_lines(reports, label, compiler, verdict_key, install_hint)` - *The scoreboard line for one baseline, decided only by measurements from this run.*
- `def _number(text)` - *A positive sample count from the command line.*
- `def main(argv)` - *Parse options, run every case and print the report.*

---

### [`scripts/arena_budget.py`](scripts/arena_budget.py)
> *Arena budget gate for the Cairn front end.*

**Size**: `151` lines

**Functions:**
- `def fail(why, fix)`
- `def main()`

---

### [`scripts/c3_smoke.py`](scripts/c3_smoke.py)
> *C3 smoke harness: one fixed configuration, printed once.*

**Size**: `351` lines

**Functions:**
- `def run(source)`
- `def main(argv)`

---

### [`scripts/parse_stmt_differential.py`](scripts/parse_stmt_differential.py)
> *Differential gate: the compiled parse_stmt must answer what the VM does.*

**Size**: `54` lines

**Functions:**
- `def main()`

---

### [`scripts/speed_budget.py`](scripts/speed_budget.py)
> *Speed budget gate for the Cairn front end.*

**Size**: `137` lines

**Functions:**
- `def fail(why, fix)`
- `def timed(probe)`
- `def main()`

---

## 🦀 Rust Modules

### `benchmarks/abs.rs` (12 lines)

### `benchmarks/abs_diff.rs` (12 lines)

### `benchmarks/ackermann.rs` (16 lines)

### `benchmarks/argv_walk.rs` (15 lines)

### `benchmarks/array_sum.rs` (13 lines)

### `benchmarks/binary_gcd.rs` (39 lines)

### `benchmarks/bswap.rs` (9 lines)

### `benchmarks/call_chain.rs` (24 lines)

### `benchmarks/cbits.rs` (28 lines)

### `benchmarks/char_stream.rs` (14 lines)

### `benchmarks/clamp.rs` (14 lines)

### `benchmarks/clz.rs` (9 lines)

### `benchmarks/cmath.rs` (67 lines)

### `benchmarks/cminmax.rs` (23 lines)

### `benchmarks/collatz.rs` (24 lines)

### `benchmarks/ctz.rs` (9 lines)

### `benchmarks/farray.rs` (18 lines)

### `benchmarks/fib30.rs` (11 lines)

### `benchmarks/folded_math.rs` (11 lines)

### `benchmarks/gcd.rs` (23 lines)

### `benchmarks/hex_io.rs` (13 lines)

### `benchmarks/isqrt.rs` (30 lines)

### `benchmarks/lcm.rs` (29 lines)

### `benchmarks/mandelbrot.rs` (36 lines)

### `benchmarks/mandelbrot_f.rs` (34 lines)

### `benchmarks/many_params.rs` (21 lines)

### `benchmarks/max.rs` (12 lines)

### `benchmarks/min.rs` (12 lines)

### `benchmarks/mulhi.rs` (13 lines)

### `benchmarks/nqueens.rs` (22 lines)

### `benchmarks/popcount.rs` (9 lines)

### `benchmarks/pow.rs` (12 lines)

### `benchmarks/primes.rs` (29 lines)

### `benchmarks/quicksort.rs` (45 lines)

### `benchmarks/rotl.rs` (9 lines)

### `benchmarks/rotr.rs` (9 lines)

### `benchmarks/sieve.rs` (15 lines)

### `benchmarks/sign.rs` (14 lines)

### `benchmarks/sort.rs` (28 lines)

### `benchmarks/splitmix.rs` (18 lines)

### `benchmarks/str_chr.rs` (22 lines)

### `benchmarks/str_cmp.rs` (25 lines)

### `benchmarks/str_len.rs` (13 lines)

### `benchmarks/str_scan.rs` (19 lines)

### `benchmarks/str_str.rs` (21 lines)

### `benchmarks/tak.rs` (13 lines)

### `benchmarks/xorshift.rs` (13 lines)

### `rust/src/builder.rs` (405 lines)
> Build pipeline: source text to executable bytes.
- **Types**: `Build`
- **Functions**: `has_aggregates`, `compile_source`, `expand_imports_owned`, `compile_source_for`, `compile_source_for_debug`, `compile_source_for_owned`, `compile_source_for_owned_debug`, `compile_source_for_owned_debug_heap`, `output_path`, `write_executable`

### `rust/src/cache.rs` (76 lines)
> The incremental build cache (ADR-424).
- **Functions**: `key`, `key_with`, `entry`, `lookup`, `store`

### `rust/src/capabilities.rs` (750 lines)
> The machine-readable description of the compiler surface.
- **Functions**: `capabilities_json`

### `rust/src/certify.rs` (293 lines)
> The build certificate (ADR-390, ADR-413): the identity, source, target,
- **Types**: `Digest`
- **Functions**: `sha256`, `hex`, `sha256_hex`, `digest_file`, `digest_sources`, `test_totals`, `certificate_json`

### `rust/src/cli.rs` (174 lines)
> The command-line core: pure functions that produce canonical envelopes.
- **Functions**: `check_json`, `check_json_owned`, `verify_json`, `listing_json`, `diagnose`

### `rust/src/codegen.rs` (187 lines)
> Code generation helpers: the pure layer before the `CodeGenerator` class.
- **Functions**: `function_label`, `slot_offset`, `array_element_base`, `align16`, `slot_of`, `is_leaf`, `has_lowering_call`, `shape_equal`, `rotate_count`, `is_plus_step`, `magic_division_parameters`

### `rust/src/codes.rs` (150 lines)
> The diagnostic code registry: one record per code the compiler can emit.
- **Types**: `Code`
- **Functions**: `by_code`, `codes_by_stage`, `codes_in_source`

### `rust/src/debug_map.rs` (65 lines)
> The `--debug-info` side-car line map (ADR-748).
- **Functions**: `side_car_path`, `render`, `write`

### `rust/src/diagnostics.rs` (190 lines)
> Diagnostics: every failure carries a stable code, a span and a fix.
- **Types**: `Span`, `Diagnostic`, `DiagnosticError`
- **Functions**: `new`, `point`, `join`, `new`, `to_json`, `render`, `json_string`, `write_json_string`, `message`, `render`, `fail`

### `rust/src/dump.rs` (302 lines)
> A canonical text dump of the front end, used by `parity.py` to prove that the Rust compiler
- **Functions**: `program_dump`, `token_dump`, `dump_source`

### `rust/src/elf.rs` (169 lines)
> The ELF64 writer: the Linux target's linker.
- **Functions**: `link`, `verify`

### `rust/src/format.rs` (361 lines)
> The canonical formatter (ADR-390, ADR-414): one layout, no options.
- **Functions**: `format_source`, `normalize`

### `rust/src/generator.rs` (27829 lines)
> Code generation, first slice: the entry stub and frameless functions with simple expressions.
- **Types**: `CodeGenerator`
- **Functions**: `for_target`, `with_debug_info`, `with_check_heap`, `with_source`, `new`, `generate_size`, `generate`

### `rust/src/image.rs` (491 lines)
> Image pieces shared by the backend: read-only data, writable state and the linked artifact.
- **Types**: `FnvHasher`, `Import`, `ReadOnlyData`, `WritableData`, `DebugFunction`, `Artifact`
- **Functions**: `new`, `kernel32`, `iat_label`, `iat_label_for`, `label`, `add`, `align`, `len`, `is_empty`, `label`, `reserve`, `align`, `writable_file_len`, `writable_len`

### `rust/src/lexer.rs` (577 lines)
> Lexer: source text to a flat token list.
- **Types**: `Token`, `Lexer`
- **Functions**: `is_symbol`, `is_keyword`, `new`, `eof_token`, `next_token_result`, `tokenize`, `tokenize`

### `rust/src/lib.rs` (42 lines)
> The Cairn compiler.

### `rust/src/listing.rs` (63 lines)
> Machine-code listing: the emitted bytes, grouped by the label that owns them.
- **Functions**: `render_listing`

### `rust/src/lsp.rs` (492 lines)
> The language server (`cairn-rs lsp`, ADR-750).
- **Types**: `Json`
- **Functions**: `parse_json`, `uri_to_path`, `serve`

### `rust/src/machine.rs` (1668 lines)
> x86-64 emitter: the instruction subset Cairn lowers to, written as bytes.
- **Types**: `Assembler`, `LabelName`
- **Functions**: `register`, `eight_bit`, `xmm_register`, `condition`, `cmov_condition`, `new`, `reserve`, `here`, `label`, `intern_generated`, `rel32`, `call`, `call_indirect`, `call_reg`, `call_indirect_iat`, `call_indirect_iat_for`, `jmp`, `jcc`, `push`, `pop`, `lea_imm`, `lea_scale`, `lea_index`, `mov_reg_reg`, `mov_reg_reg32`, `mov_imm64`, `mov_imm32`, `mov_load_rbp`, `mov_store_rbp`, `binary_store_rbp`, `group1_store_rbp_imm`, `mov_store_rsp_imm32`, `mov_store_rsp`, `mov_load_rsp`, `mov_store_rsp_disp`, `mov_load_rsp_disp`, `lea_rbp`, `lea_rip`, `mov_load_rip`, `mov_store_rip`, `cmp_reg_rip`, `mov_load`, `mov_store_reg`, `binary_store_reg`, `group1_store_reg_imm`, `mov_load8_zx`, `mov_load32`, `mov_store8`, `mov_store32`, `mov_store_disp`, `mov_load_disp`, `lock_xadd`, `lock_cmpxchg`, `exchange`, `mov_load_indexed`, `binary_store_indexed`, `mov_store_indexed`, `mov_store_indexed_imm`, `group1_store_indexed_imm`, `movzx_load8`, `movzx_load8_sib`, `movzx_from8`, `movzx_from16`, `xor_zero`, `binary`, `cmp_reg_reg`, `add_imm`, `sub_imm`, `adc_imm`, `cmov`, `cmp_imm`, `arith_imm`, `imul`, `imul_imm`, `imul_high`, `test`, `test_imm`, `setcc`, `cqo`, `divide`, `divide32`, `unary`, `shift_cl`, `shift_cl_reg`, `rotate_cl_reg`, `rotate_cl`, `shift_imm`, `add_imm8`, `nop_pad`, `store_byte`, `store_byte_imm`, `store_qword`, `step`, `add_rsp`, `sub_rsp`, `align_rsp`, `leave_ret`, `ret`, `movq_from_reg`, `pxor`, `cvtsi2sd`, `sqrtsd`, `cvtsd2ss`, `cvtss2sd`, `roundsd`, `minsd`, `maxsd`, `cvttsd2si`, `movsd_reg`, `movapd_reg`, `movsd_load_rbp`, `movsd_store_rbp`, `movsd_store_reg`, `movsd_load_rip`, `movupd_load_rbp_disp`, `movupd_store_rbp_disp`, `movupd_store_rsp_disp`, `movupd_load_rsp_disp`, `movupd_load_sib`, `movupd_store_sib`, `packed_arith`, `unpcklpd`, `movsd_load_indexed`, `movsd_store_indexed`, `arithsd`, `ucomisd`, `ucomisd_mem`, `setcc_reg`, `and8`, `setcc_ah`, `and_al_ah`, `or_al_ah`, `or8`, `movsd_store_rsp`, `movsd_load_rsp`, `movzx_from_al`, `movq_to_reg`, `punpcklqdq`, `paddq_reg`, `movdqu_load_indexed`, `movdqu_store_indexed`, `punpcklbw`, `punpcklwd`, `punpckldq`, `pcmpeqb`, `movmskb`, `movdqu_load_base`, `repz_cmpsb`, `rep_stosb`, `rep_movsb`, `repne_scasb`, `popcnt`, `lzcnt`, `bsr`, `tzcnt`, `bswap`, `binary32`, `ror32_imm`, `shr32_imm`, `ror64_imm`, `bswap32`, `syscall`, `hlt`

### `rust/src/main.rs` (1468 lines)
> Entry point for the Rust compiler: the user-facing commands and the canonical

### `rust/src/manifest.rs` (393 lines)
> Package manifests (`cairn.toml`) and local path dependencies (ADR-741).
- **Types**: `Manifest`, `Dependency`, `ResolvedPackage`, `PackageError`
- **Functions**: `manifest_beside`, `parse_manifest`, `load_manifest`, `resolve_dependencies`

### `rust/src/optimize.rs` (4813 lines)
> Optimiser core: constant folding and provably safe algebraic identities.
- **Types**: `Optimizer`
- **Functions**: `wrap`, `truncate_division`, `constant`, `peel_parens`, `fold_constant`, `fold_unary`, `has_call`, `contains_index`, `may_trap`, `flatten`, `reachable`, `new`, `fold_program`, `fold_program_mut`, `fold`, `lower_for_loops`, `lower_for_loops_mut`, `apply_copy_propagation`, `apply_algebraic_simplification`, `apply_countdown_latches`, `apply_counted_loop_duplication`, `apply_constant_loop_unrolling`, `apply_shift_loop_unrolling`, `apply_pure_inlining`, `apply_odd_pair_fusion`, `apply_bottom_test_rotation`, `apply_loop_invariant_hoisting`, `apply_induction_strength_reduction`, `apply_float_pair_rotation`

### `rust/src/package.rs` (104 lines)
> The package CLI (ADR-749): `cairn-rs package new NAME [--dir DIR] [--force]`
- **Functions**: `new`, `find_manifest`, `describe`

### `rust/src/parallel.rs` (122 lines)
> Process-parallel builds (ADR-425).
- **Types**: `Job`, `Outcome`
- **Functions**: `run`

### `rust/src/parser.rs` (2164 lines)
> Parser: recursive descent over the token list.
- **Types**: `Parser`
- **Functions**: `new`, `from_source`, `parse_program`, `parse`, `parse_owned`

### `rust/src/pe.rs` (425 lines)
> PE writer: link an artifact and emit a Windows PE32+ console executable.
- **Types**: `GroupedImport`, `ImportGroup`, `ImportLayout`
- **Functions**: `align`, `directory_size`, `iat_bytes`, `import_blob`, `patch_imports`, `headers`, `linked_size`, `link`, `image_magic`, `image_section_count`

### `rust/src/pipeline.rs` (288 lines)
> Explicit state machine for the compiler pipeline (architectural directive).
- **Types**: `Stage`, `PipelineFacts`, `StageOutcome`, `Pipeline`
- **Functions**: `next`, `is_terminal`, `label`, `apply`, `scan`, `new`, `advance`, `run`

### `rust/src/runtime.rs` (1739 lines)
> Runtime helpers emitted into every executable.
- **Types**: `TrapReport`
- **Functions**: `parse_trap`, `emit_arg_fill`, `emit_argc`, `emit_arg_byte`, `emit_read_char`, `emit_out_flush`, `emit_out_append`, `emit_out_flush_work_linux`, `emit_div_zero_linux`, `emit_linux_stubs`, `emit_argc_linux`, `emit_arg_byte_linux`, `emit_read_char_linux`, `emit_out_flush_work`, `emit_print_i64`, `emit_print_char`, `emit_print_hex`, `emit_popcount`, `emit_clz`, `emit_print_str`, `emit_str_len`, `emit_str_byte`, `emit_div_zero`, `emit_trap_report`, `emit_trap_backtrace`, `emit_str_concat`, `emit_str_from_bytes`, `emit_str_from_i64`, `emit_str_from_f64`, `emit_str_slice`, `emit_print_float`, `emit_runtime`, `emit_all`

### `rust/src/sema.rs` (5443 lines)
> Semantic analysis: names, arity, mutability and return-path checks.
- **Types**: `Analyzer`
- **Functions**: `builtin_arity`, `return_uses_sret`, `new`, `analyze`, `emitted_return`, `analyze`, `analyze_source`

### `rust/src/spec.rs` (94 lines)
> A tiny artifact spec used by the byte-level parity check. Both implementations read the same
- **Functions**: `load`, `dump`

### `rust/src/syntax.rs` (411 lines)
> Syntax tree: one variant per construct, each carrying its source span.
- **Types**: `Op`, `ExprPair`, `Expr`, `Block`, `Stmt`, `Parameter`, `Function`, `FieldDecl`, `StructDecl`, `VariantDecl`, `EnumDecl`, `MatchArm`, `ConstDecl`, `ExternDecl`, `UseDecl`, `Program`
- **Functions**: `new`, `as_str`, `span`, `as_int`, `as_name`, `unwrap_parens`, `unwrap_parens_mut`, `span`

### `rust/src/target.rs` (27 lines)
> The executable target a build is for.
- **Types**: `Target`
- **Functions**: `parse`, `name`

### `rust/src/testrunner.rs` (62 lines)
> The test runner (ADR-390, ADR-415): a file's `fn test_...() -> i64` functions.
- **Types**: `Plan`
- **Functions**: `plan`, `plan_for`

### `rust/src/values.rs` (82 lines)
> The six core values, each bound to the command and the test that prove it.
- **Types**: `Value`
- **Functions**: `by_key`, `values_manifest`

### `rust/src/verify.rs` (414 lines)
> Verification of a built artifact: structural checks that need no execution.
- **Types**: `Problem`
- **Functions**: `render`, `verify_image`

### `rust/src/version.rs` (7 lines)
> The one place the compiler version is written.
