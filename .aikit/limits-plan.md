# Cairn limits-fix plan

Written 2026-12-11 after modules wave 2 (ADR-605). Each milestone follows the house wave pattern:
ADR first, failing-first test, implementation in both compilers, ladder + suite gates, commits
`docs` / `feat` / `test`. No milestone starts until the previous one's suite is green.

## Milestone 1 - Memory that fits the program (arena size + file-backed Buf)

- **Limit today**: arena allocation is capped by the 4 MiB `ARENA_SIZE` baked into the Rust
  runtime (`rust/src/runtime.rs`); the library compiler's whole-library probes already had to
  move to chunked writes because a materialised image no longer fits beside the source.
- **Change**: make arena size a single named constant with one step up (4 MiB -> 16 MiB),
  audit every gate that implicitly sizes buffers against it (probes in `bootstrap.rs`,
  `scripts/arena_budget.py`), and add library-level whole-file read/write helpers over `Buf`
  in `lib/core.crn` (the pattern the probes hand-roll today) so big inputs stream from disk
  instead of the arena.
- **Gate**: a driver that reads a >4 MiB file through the library helpers and checksums it,
  in both compilers; arena-budget gate re-based; suite green.
- **Risk**: ELF/PE data-segment layouts and probe size pins move with the constant; the
  chunked writers stay regardless (they are the right shape).

## Milestone 2 - Structs done right (width, fields, standalone compile)

- **Limits today** (ADR-605): construction/field access stage at most 4 words
  (rax/rdx/r8/r9); field resolution is heuristic (first struct with matching field count
  containing the name - two same-shape structs can misresolve); standalone `compile_function`
  has an empty registry, so struct construction there falls through to the call path.
- **Change**: (a) factor the `compile_program_into` pre-scan into a shared
  `scan_struct_registry` helper that also runs under `compile_function` with a labels buffer
  sized for the registry (offset 8200+), closing the standalone gap;
  (b) track each slot's declared type hash in the slot table so field access resolves
  against that struct's registry entry exactly, replacing the width heuristic;
  (c) stage more than 4 fields through a frame temporary (words beyond r9 spill to the
  outgoing area), and mirror the same cap in the Rust backend if it binds there.
- **Gate**: two same-shape structs with different field names resolve correctly in both
  compilers; a 6-field struct constructs and reads back; the same program compiled via
  standalone `compile_function` agrees.
- **Risk**: slot-table row layout changes touch every emitter path that reads it; the
  self-compile fixed point is the guardrail.

## Milestone 3 - More than eight parameters

- **Limit today**: `E3010` caps functions at 8 parameters (SPEC.md); the register/stack
  split already exists, so this is a limit raise, not a mechanism.
- **Change**: raise the cap in sema and the library checker together, widen the outgoing
  stack area and `signature_params` handling, and update E3010's registered text.
- **Gate**: a 12-parameter function called in both compilers sums correctly; >cap still
  diagnoses.
- **Risk**: calling-convention edge cases (aggregate params past the register boundary);
  the differential gates cover the emitter paths.

## Milestone 4 - Enums inside modules

- **Limit today**: `parse_mod` rejects enum declarations; qualified enum types
  (`geo::Outcome`) do not exist (ADR-605).
- **Change**: accept enum decls in `mod` in the Rust parser with qualified variant names;
  library pre-scan registers variants under `hash_qualified`; construction and `match`
  resolve the qualified hash in both emitters; checker seeds qualified variants.
- **Gate**: `mod geo { enum Shape { Dot(i64), Seg(i64, i64) } ... }` constructs and matches
  in both compilers, including a value returned across the module boundary.
- **Risk**: variant-name collisions between modules are the point of the hash; test two
  modules declaring same-named variants.

## Milestone 5 - Strings and floats as library surface (no language change)

- **Limits today**: strings are byte slices / NUL-terminated literals with a thin helper set;
  `print_float` truncates at six decimals; float support is `+ - * /`, comparisons, casts.
- **Change**: grow the slice-based string library in `lib/core.crn` (trim, split/join over an
  output `Buf`, find/replace, case folding) and register the new builtins in both checkers;
  add correctly-rounded fixed-precision float formatting and `sqrt`/`floor`/`ceil` float
  intrinsics (x86 `sqrtsd`/`roundsd`) in the Rust backend with library fallbacks where the
  shape system allows. A true `string` type stays deferred until a memory model for it is
  decided - recorded as its own ADR when taken up.
- **Gate**: string-processing driver (parse a line, transform, print) and float-format
  vectors, byte-identical in both compilers.
- **Risk**: formatting rounding is the classic trap; pin vectors from an independent
  implementation, not from Cairn's own output.

## Milestone 6 - Platform reach (sockets first, threads second)

- **Limit today**: no networking or threading builtins. Windows PE programs can already
  `extern` into Win32 (the probes use kernel32); the Linux ELF target has no extern
  mechanism, which blocks any syscall-level I/O beyond what the runtime emits.
- **Change**: (a) a `syscall` intrinsic (number + up to 3 args) in the Rust ELF backend with
  the matching library lowering, gated by a file read/write round-trip on Linux;
  (b) socket helpers in the library over that intrinsic (Linux) and over `extern` Winsock
  (Windows), gated by a loopback echo test under WSL/Windows respectively;
  (c) threads last: PE via `extern CreateThread` with an arena-safety note (the arena is
  per-process bump allocation - shared mutable `Buf`s across threads are the caller's
  problem, documented as such); Linux `clone` only if (a) proves out.
- **Gate**: loopback echo answers in both targets; thread gate is PE-only until Linux
  support lands, and says so.
- **Risk**: this is the largest blast radius (new intrinsic = sema + generator + library
  emitter + capabilities manifest + golden hash). It goes last deliberately.

## Sequencing notes

- Milestones 2b and 3 both touch the slot/params table; run 2 before 3.
- Milestone 1 should land before 6 (file helpers are the warm-up for syscalls).
- 4 and 5 are independent of everything and can slot in anywhere.
- Total: 6 milestones, each independently shippable; stop after any milestone and the
  language is strictly stronger than today.

## Verification (2026-12-11) - claim-by-claim against the code

Empirical probes run: ELF build with an `extern` (hard error V0008, "imports are not
available"); Rust 5-field struct construction/parameter/field read (works: 150/50) vs
5-field struct return (E3037); direct enum construction + match through the library
compiler via the c3_smoke ladder (ELF answers 42).

**Accurate as written**
- `ARENA_SIZE` is one constant (4 MiB, `rust/src/runtime.rs:14`); the bump traps exit 3
  (`generator.rs` emit_arena_bump); probe chunking rationale is real.
- Params >8: the mechanism is generic on both sides (Rust outgoing area,
  `generator.rs:2750`; library stages all arg words, `lib/core.crn:4964`). The library
  checker has no 8-cap. It is a limit raise, as planned - plus the extern cap E3042
  (`sema.rs:637`), SPEC.md:36/104, `codes.rs` text, and the capabilities manifest
  (`parameters_per_function`, fed by `MAX_PARAMETERS`) all move together.
- The <=4-word struct limit is library-emitter-only for construction (kind3 loads only
  rax/rdx/r8/r9 from the staged frame, `lib/core.crn:4903-4914`); the heuristic field
  resolution and the empty standalone registry (`labels_new(1)`, line 5903) are as ADR-605
  records.
- Lib enum construction is general: any uppercase call boxes (tag = name_hash,
  `lib/core.crn:4917`), and match is lowered generally with slice-hash tags
  (`emit_general_stmt` kind 16, line 4263). Milestone 4 is more feasible than feared.
- `print_float` truncates (scale + cvtt in `runtime.rs` emit_print_float); `sqrtsd` is
  already emitted for `isqrt` (`generator.rs:7445`), so a float `sqrt` is cheap on the
  Rust side.

**Wrong or understated - corrections**
1. **M1 arena bump inflates files.** `WritableData::reserve` writes real zero bytes
   (`image.rs:67`); both writers use `writable.len()` for file size and memory size
   (`elf.rs:119`, `pe.rs:212`). 4 MiB -> 16 MiB adds 12 MiB to every arena-using binary.
   M1's core change is therefore a BSS split (ELF filesz < memsz; PE VirtualSize >
   SizeOfRawData; `verify.rs` V-code updates), *then* the constant raise.
2. **M1 file helpers depend on M6's syscall intrinsic.** Library-compiled ELF has no
   extern path at all (V0008); helpers using `extern CreateFileA` would work only under
   the Rust/PE backend. The M1 gate as drafted (both compilers, >4 MiB file) is
   impossible until the syscall intrinsic exists. Move file helpers after it.
3. **M2 returns are a separate ABI decision.** Aggregate returns are capped at 4 words
   by design (E3037; `RETURN_REGISTERS` = rax/rdx/r8/r9). Frame-temp staging fixes lib
   construction; >4-word returns need an sret convention in both compilers or stay
   capped - record the decision in the milestone's ADR. Rust construction needs no
   mirroring (verified working).
4. **M2b slot-type tracking changes the row stride.** Rows are 24 bytes, fully packed
   (pack/index/width, `lib/core.crn:4044`); a type-hash word means stride 32 and a new
   tables layout (~20744 bytes vs today's 16648), with the magic numbers (12296/12552/
   16648/16392) scattered through the library and probes. Centralise layout constants
   first in the milestone. (Encoding the hash in the width word avoids the stride change
   but makes slot_width context-dependent; stride change is the honest path.)
5. **M2a has an arena cost**: `labels_new(512)` = 8200 bytes per standalone
   `compile_function` call; audit windows already halve on exhaustion, so this is
   budgeted, not free. The shared scan must be idempotent when the labels buffer already
   carries a registry (the `compile_program_into` path).
6. **M4 needs variant prefixing, not just parser acceptance.** Rust sema keeps variants
   in one global namespace (E3031, `sema.rs:423`). As with structs, the parser must
   register variants under qualified names (`geo::A`) inside a module, or same-named
   variants in two modules keep colliding. On the library side, `collect_signatures`'
   enum branch needs mod-prefix tracking; emitters then work by slice-hash contiguity.
   Enum *values* across compilers already differ in representation (Rust: tag+payload
   words; library: boxed pointer) - gates must not promise more than today's plain enums.
7. **M5 float work needs library natives.** The library emitter has no `print_float`
   native (checker entry only), so lib-compiled ELF cannot print floats today regardless
   of the Rust runtime fix. Each new float intrinsic needs a lib emitter native too.
8. **M6 PE sockets are blocked by single-DLL imports.** Every extern imports from
   kernel32.dll only (`IMPORT_DLL`, `image.rs:6`). Winsock needs multi-descriptor PE
   imports plus a dll-qualification convention for `extern` declarations - an explicit
   sub-step before sockets. Threads via kernel32 `CreateThread` are available today.

## Revised sequencing (supersedes the draft order)

- **Task A - memory, I/O, ABI**: (1) BSS arena + size raise; (2) syscall intrinsic
  (Rust + library natives) then file helpers in the library, gated on ELF; (3) structs
  done right (layout constants, slot type tracking, >4 construction staging, E3037
  decision recorded); (4) params >8 incl. extern cap and capabilities; (5) enums in mod
  with variant prefixing.
- **Task B - language surface, platform reach**: (1) strings/floats library incl. lib
  natives; (2) multi-DLL PE imports; (3) sockets (both targets) and threads (PE first).
- Dependencies: 3 before 4 (shared slot/params table); syscall (A2) before file helpers
  and sockets; multi-DLL imports (B2) before PE sockets. 5 (enums) is independent.
