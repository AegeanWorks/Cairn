# Cairn proper-language plan

Written 2027-01-02 after the gap analysis against SPEC 0.2.0 and the ADR register (ADR-727..753);
revised the same day after verifying the plan's assumptions against the code (corrections listed
in "Verification of this plan"). The verified distance to a general-purpose language, ranked:
memory safety, strings/data formats, closures, the threads/net platform gaps, ecosystem and reach.
Each milestone follows the house wave pattern: ADR first, failing-first test, implementation in
both compilers (Rust backend and the self-hosting `lib/core.crn`), ladder + suite gates, commits
`docs` / `feat` / `test`. No milestone starts until the previous one's suite is green. ADR numbers
below are placeholders; take the next free number at landing time (ADR-752 is in flight on the
bounds-elision branch).

## Verification of this plan (2027-01-02)

Two design holes were found and fixed by review:

1. **JSON cannot precede strings.** `Map` keys are `i64` (`map_get` compares words, ADR-401), so
   a JSON object's string keys cannot address a `Map` without content-keyed lookup or interning;
   and parsed JSON string values need an owned string shape. The JSON parser therefore moved out
   of the warm-up milestone into M2, riding the strings work.
2. **The closure wording contradicted the ABI.** `fn` values occupy one word (ADR-737); "an
   optional environment word" would silently change every `fn` value's layout. M4 now presents
   the two real options and recommends the non-breaking one.

Also corrected: M3's "debug builds" framing (Cairn has no debug/release mode for target programs -
the guard must be an explicit opt-in flag like `--debug-info`), and M5's implication that ELF
networking needs the V0008 lift (the `net_*` helpers already speak raw syscalls; V0008 is a
libc-convenience lift, not a net prerequisite).

## Milestone 1 - Literal ergonomics, zero axiom change (warm-up)

- **Gap today**: no hex/binary/octal literals (`0x0202` is `E2001`; the Winsock probe needed
  decimal 514) and no digit separators in long decimal literals.
- **Change**: lexer forms `0x`/`0o`/`0b` and `_` separators, folded to the existing literal path;
  SPEC §2 lexical grammar and §13 syntax summary gain the forms. Nothing else moves: the folding
  produces the same value domain, so no sema, codegen or golden change.
- **Gate**: literal round-trip and range tests (`E3022`/`E3023` preserved) in both compilers;
  the 591 goldens byte-identical; `check`/`docs` gates green.
- **Risk**: lowest in the plan; the self-hosting lexer must accept the same forms at the same
  positions, and the `0` prefix (`0` followed by `x`/`o`/`b`) must not re-enter the decimal path.

## Milestone 2 - Strings as values, then JSON on top (axiom extension)

- **Gap today**: SPEC §4 "no strings-as-values": literals are NUL-terminated `i64` handles, byte
  slices carry data, and every real program builds output through raw buffers. There is no JSON
  parser (only escape/unescape builtins) and `Map` keys are `i64` words, so content-keyed objects
  are impossible.
- **Change**: ADR first. Additive, not a breaking reversal: a two-slot owned `str` type (heap
  pointer via `heap_alloc`, length) with `str_new`, `str_from`, `str_push_str`, `str_concat`,
  `str_slice`, `str_eq`, `str_len`; a string LITERAL strengthens to `str` only where a binding,
  field or payload demands it (bare literals stay handles, so existing programs are untouched -
  the ADR-727 one-minor-version window is not even needed). A `str` field occupies two slots like
  `[]T` (ADR-734's shape). Then, on top: a byte-slice-keyed `Map` flavor (`map_set_key(m, key:
  []u8, value)` with content comparison, hash-assisted) and the JSON builtins -
  `json_parse(s: []u8) -> Outcome`-shaped into `Map`/array/scalar/`str` values and `json_write`
  back - plus a `std::json` module (get-path, typed extractors). SPEC §4/§6/§10 rewrites land
  with failing-first tests.
- **Gate**: string-building and JSON round-trip programs in both compilers (parse then write
  reproduces the canonical form; malformed input answers `Err`, never traps); `runjson` goldens
  byte-identical for programs not using `str`; arena-budget gate unchanged (`str` and JSON ride
  the heap); speed-budget re-run (the content-keyed map's hashing must not tax `map_get`).
- **Risk**: the largest surface in the plan - lexer, parser, sema, both codegens, the C-facing
  layout (`str` fields/payloads two slots), and the map's lookup path. The self-hosting compiler
  migrates last, after the Rust backend's fixed point is green. The verifier contract for image
  layout may need a version bump if `str` changes default image shapes.

## Milestone 3 - Memory safety rails, no model change

- **Gap today**: `heap_alloc`/`heap_free` (ADR-729) is C-grade: double free, foreign free and
  use-after-free are documented UB; the verifier says nothing about them.
- **Change**: (a) an opt-in `--check-heap` flag (the ADR-747 `--debug-info` precedent): a guarded
  heap with 16-byte header magic, trailing canary, and a freed-block quarantine with generation
  counters; a violation traps through the named-trap reporter with a distinct kind (`double free`,
  `heap block corrupted`, `heap use after free`); images built without the flag stay
  byte-identical. (b) A bounded sema check, always on as a lint: a `heap_free` whose block
  provably cannot trace to a `heap_alloc` in the same function is flagged (Cairn's flat,
  function-wide scope makes the dataflow small); an `E` code behind a flag once stable. (c) SPEC
  documents the ownership contract as a formal checked-vs-unchecked table.
- **Gate**: violation programs trap with the new kinds under `--check-heap` and run silently
  without it (goldens byte-identical); the lint's diagnostics tests; elision and budget gates
  unchanged.
- **Risk**: the guarded layout must stay out of the build cache keys and the verifier; the
  quarantine's memory ceiling needs a documented bound.

## Milestone 4 - Closures (ADR-gated, ABI decision required)

- **Gap today**: SPEC §6.6 - function values are bare code addresses (one word), at most four
  scalar parameters, no captures, none in struct fields or enum payloads; no callback or
  event-handler style is expressible.
- **Change**: ADR first, choosing between:
  - **(a) recommended, non-breaking**: closures are a distinct two-slot value type (code pointer
    + environment pointer into `heap_alloc`), reusing the ADR-746 thread-thunk machinery (the
    compiler already emits a register-saving thunk over a heap control block); plain `fn` values
    stay one-word. A closure calling convention passes the env word in a reserved register or as
    a hidden first argument - the ADR picks one and pins it. Captures are by copy at creation.
  - **(b) breaking**: `fn` values become two slots everywhere (code, env=0 for plain functions),
    with the ADR-727 one-minor-version deprecation window.
  Either way: closures appear in struct fields and enum payloads (lifting the ADR-737 refusal for
  closures only), closures are never externs and never cross the C-facing layout, and `E` codes
  cover capturing a non-copyable local and calling a closure through a plain-`fn` binding.
- **Gate**: a closure-based `map`/`filter` over slices in both compilers; a stateful callback
  (counter) captured and called after the creator returned; the ABI's interaction with
  `thread_spawn`'s `fn(i64) -> i64` entry shape documented and tested; suite + budget gates.
- **Risk**: two value shapes for "callable" is a sema and diagnostics burden (the ADR must say
  exactly which contexts accept which); the self-hosting compiler adopts closures only after the
  fixed point compiles without them.

## Milestone 5 - Threads and networking actually working

- **Gap today**: ADR-751's recorded fault - once WSAStartup has initialized Winsock, a
  `ws2_32 socket()` call on a spawned child thread faults deterministically (5/5, both
  pipelines, audit-clean against the Win64 ABI). Files and processes work on both targets, but
  `net_*` helpers are ELF-only and ELF images refuse all imports (V0008).
- **Change**: (a) unblock diagnosis first: install the debugging tooling ADR-751 says the host
  lacks (cdb via the Windows SDK / local WER minidumps), then bisect - the recorded evidence
  points at Winsock's initialized state versus a no-CRT child thread, so the first hypotheses are
  initializing Winsock or `LoadLibrary("ws2_32.dll")` on the child before its first socket call,
  or pinning per-thread DLL attachment; (b) whatever the fix, a cross-target `std::net` builtins
  pair: Windows path over IAT externs (ADR-613), ELF path over the existing raw-syscall `net_*`
  helpers (ADR-751) - one API, no libc needed on ELF; (c) separately and optionally, lift V0008:
  emit `.dynamic` + PLT/GOT for declared ELF externs so ELF programs may call libc - ADR-gated,
  verifier contract updated, not a net prerequisite.
- **Gate**: the ADR-751 echo gate (143 on both targets) running its Windows arm through spawned
  threads; a threaded echo server in both compilers; the ELF net path unchanged by (c).
- **Risk**: the fault may live in ntdll loader-lock territory outside Cairn's emission - the
  diagnosis milestone is allowed to end in a documented OS limitation; (c) touches the verifier
  and every ELF golden and may be rejected on the zero-toolchain axiom (an ADR decision).

## Milestone 6 - Ecosystem and reach

- **Gap today**: packages resolve local paths only (ADR-749); no registry, no version pinning
  beyond the local duplicate/cycle checks; no HTTP/TLS; no debugger symbols (the `.cairn-debug`
  side-car and shadow-stack backtrace instead of DWARF/PDB); x86-64 Windows/Linux only -
  ARM64/macOS deferred by ADR-751.
- **Change**: (a) registry: `cairn.toml` gains git-URL and version-pinned dependencies, a
  resolver with `E` codes for conflicts, and a `publish` that validates the manifest (the
  follow-up ADR-749 records); (b) `http_get`/`http_post` over M5's net surface (TLS explicitly
  deferred and recorded); (c) DWARF line tables emitted from the side-car map behind
  `--debug-info` so system debuggers land on source lines - this also repays M5's diagnosis
  debt; (d) ARM64/macOS stays deferred and recorded until M1-M5 close.
- **Gate**: a two-package workspace with a pinned git dependency builds in both compilers; an
  HTTP fetch against a local server runs on both targets; gdb/lldb steps a `--debug-info` image
  to a source line.
- **Risk**: the resolver's version semantics need an ADR before code; DWARF emission is the
  largest pure-tooling item in the plan.

## Ordering and non-goals

- M1 first (warm-up), then M3 (independent), then M2 (strings - now carrying JSON), then M4,
  then M5 once tooling lands, M6 last. M2 before M4 if forced to choose: blocked string building
  blocks every program, blocked closures block callback APIs.
- Out of scope, recorded: exceptions/unwinding (traps + `Outcome` stay the error story), GC (the
  guarded manual heap is the model), WASM, formal verification beyond the existing verifier
  contracts, thread-local storage, detach/cancellation/thread pools.
