# Cairn proper-language plan

Written 2027-01-02 after the gap analysis against SPEC 0.2.0 and the ADR register (ADR-727..753).
The verified distance to a general-purpose language, ranked: memory safety, strings/data formats,
closures, the threads/net platform gaps, ecosystem and reach. Each milestone follows the house wave
pattern: ADR first, failing-first test, implementation in both compilers (Rust backend and the
self-hosting `lib/core.crn`), ladder + suite gates, commits `docs` / `feat` / `test`. No milestone
starts until the previous one's suite is green. ADR numbers below are placeholders; take the next
free number at landing time (ADR-752 is in flight on the bounds-elision branch).

## Milestone 1 - Ergonomic foundations, zero axiom change

- **Gap today**: no hex/binary literals (`0x0202` is `E2001`; the Winsock probe needed decimal
  514); no digit separators in long literals; no JSON parser or serializer (only
  `bytes_json_escape`/`bytes_json_unescape`); no datetime beyond `time_ms`/`fs_mtime`.
- **Change**: (a) lexer forms `0x`/`0o`/`0b` and `_` separators, folded to the existing literal
  path; SPEC §2 lexical grammar and §13 syntax summary gain the forms; (b) `json_parse` /
  `json_write` builtins over byte slices, building arena `Map`/array/scalar values and back, both
  pure additions to `capabilities.builtins`; (c) a stdlib `std::json` module over them (get-path,
  typed extractors).
- **Gate**: round-trip tests (parse then write reproduces the canonical form; malformed inputs
  answer `Err` codes, never trap) in both compilers; `check`/`docs` gates green; only
  `capjson/capabilities.txt` golden moves.
- **Risk**: lowest in the plan - additive builtins and a lexer extension touch no stable meaning;
  the self-hosting lexer must accept the same forms at the same positions.

## Milestone 2 - Strings as values (axiom reversal)

- **Gap today**: SPEC §4 "no strings-as-values": literals are NUL-terminated `i64` handles,
  byte slices carry data, and every real program builds output through raw buffers.
- **Change**: ADR first, reversing the §4 clause deliberately: an owned `str` value (two slots:
  heap pointer via `heap_alloc`, length) with `str_new`, `str_from`, `str_push_str`,
  `str_concat`, `str_slice`, `str_eq`, `str_len`; string literals gain an owned form at the
  binding site; `print_str` accepts it. `?`/`Outcome` stay `i64`-coded; an error-carrying pattern
  (an `enum` with a `str` payload) is documented against it. SPEC §4/§6/§10 rewrites land with
  failing-first tests per ADR-727's stability rule.
- **Gate**: string-building programs (CSV out, JSON out through M1's writer) in both compilers;
  `runjson` goldens byte-identical for programs not using `str`; the arena-budget gate unchanged
  (`str` rides the heap, not the arena).
- **Risk**: the axiom reversal touches the lexer, parser, sema, both codegens and the C-facing
  layout rules (a `str` field is two slots like `[]T`); largest golden churn in the plan for
  image-shape families; the self-hosting compiler's own string handling migrates last, once the
  Rust backend is green.

## Milestone 3 - Memory safety rails, no model change

- **Gap today**: `heap_alloc`/`heap_free` (ADR-729) is C-grade: double free, foreign free and
  use-after-free are documented UB; the verifier says nothing about them.
- **Change**: (a) debug builds get a guarded heap: 16-byte header magic, trailing canary, a
  freed-block quarantine with generation counters; a violation traps through the named-trap
  reporter with a distinct kind (`double free`, `heap block corrupted`); release builds stay
  byte-identical (the ADR-747 opt-in precedent); (b) a bounded sema check flags a `heap_free`
  whose block provably cannot trace to a `heap_alloc` in the same function (lint first, then an
  `E` code behind a flag); (c) SPEC documents the ownership contract as a formal checked-vs-
  unchecked table.
- **Gate**: violation programs trap with the new kinds in debug and run silently in release
  (byte-identical goldens); the elision and budget gates unchanged.
- **Risk**: the debug-only layout must not leak into cache keys or the verifier; guard overhead
  is bounded to debug builds by construction.

## Milestone 4 - Closures (ADR-gated)

- **Gap today**: SPEC §6.6 - function values are bare code addresses, at most four scalar
  parameters, no captures, none in struct fields or enum payloads; no callback or event-handler
  style is expressible.
- **Change**: ADR first: a closure is a two-word value (code pointer + environment pointer into
  `heap_alloc`); captures are by copy at creation; `fn` gains an optional environment word in
  struct fields and enum payloads; call syntax unchanged (`f(args)`), with the callee's prologue
  loading the env word into a reserved register. The four-scalar-parameter limit stays; closures
  are never externs and never cross the C-facing layout.
- **Gate**: a closure-based `map`/`filter` over slices in both compilers; a stateful callback
  (counter) captured and called after the creator returned; `E` codes for capturing a local that
  is not copyable; suite + budget gates.
- **Risk**: the call ABI gains a second calling convention (direct vs closure); the self-hosting
  compiler adopts closures only after the fixed point compiles without them, so the bootstrap
  order is: Rust backend, then `core.crn` rewritten to use them.

## Milestone 5 - Threads and networking actually working

- **Gap today**: ADR-751's recorded fault - once WSAStartup has initialized Winsock, a
  `ws2_32 socket()` call on a spawned child thread faults deterministically (5/5, both
  pipelines, audit-clean against the Win64 ABI); files work everywhere but `net_*` helpers are
  ELF-only and the ELF link refuses imports (V0008).
- **Change**: (a) unblock diagnosis first: install the debugging tooling ADR-751 says the host
  lacks (cdb via the Windows SDK / local WER minidumps), then bisect the fault - the recorded
  evidence points at Winsock's initialized state versus a no-CRT child thread, so the first
  hypothesis is initializing Winsock (or `LoadLibrary("ws2_32.dll")`) on the child before its
  first socket call; (b) whatever the fix, wrap it as `std::net` builtins: Windows path over
  IAT externs, ELF path over the `syscall` builtin (ADR-607), one API in both targets; (c) lift
  V0008 separately: emit `.dynamic` + PLT/GOT for declared ELF externs so the Linux target can
  call libc; ADR-gated, verifier contract updated.
- **Gate**: the ADR-751 echo gate (143 on both targets) running its Windows arm through spawned
  threads; a threaded echo server in both compilers; the ELF gate linking libc through PLT.
- **Risk**: the fault may live in ntdll loader-lock territory outside Cairn's emission - the
  diagnosis milestone is allowed to end in a documented OS limitation; the ELF loader work
  touches the verifier and every ELF golden.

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

- M1 first (warm-up, zero axiom change), then M3 (independent), then M2 and M4 (the two axiom
  reversals, either order), M5 once tooling lands, M6 last. M2 before M4 if forced to choose:
  blocked string building blocks every program, blocked closures block callback APIs.
- Out of scope, recorded: exceptions/unwinding (traps + `Outcome` stay the error story),
  GC (the guarded manual heap is the model), WASM, formal verification beyond the existing
  verifier contracts, thread-local storage, detach/cancellation/thread pools.
