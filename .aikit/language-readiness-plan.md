# Cairn language-readiness plan (verified revision)

Written 2026-12-27 after stdlib wave 46 (ADR-724), then verified against the working tree
at `projects/cairn` HEAD `921adc7` (2 commits ahead of origin) with read-only source checks
and CLI probes on the debug compiler (`rust/target/debug/cairn-rs.exe`). Corrections from
that pass are marked with `Verified:`.

Each milestone follows the house wave pattern: ADR first (next free is ADR-725, verified:
`decisions.md:17633` is ADR-724), failing-first test, implementation in the Rust seed
compiler (C0) and the Cairn-written compiler core in `lib/core.crn`, suite gates, commits
`docs` / `feat` / `test`. No milestone starts until the previous one's suite is green.

## Gap to milestone map

| Gap from the 2026-12-27 readiness review | Milestone |
|---|---|
| Spec/docs drift, stale diagnostic registry and machine contract | M1 |
| Unchecked fixed-array indexing, bump-only arena, silent traps, no heap policy | M2 |
| No recoverable errors, integer-only fields, 4-word aggregate return cap, FFI layout | M3 |
| No generics/interfaces, function types, closures, callbacks | M4 |
| Visibility/file modules/nested modules missing; no packages; no user stdlib | M5 |
| No threads/atomics, no user syscall/Linux extern, x86-64 only, no debug info/LSP | M6 |

## Milestone 1 - Spec truth, diagnostic registry and machine contract (no language change)

- **Limit today**:
  - `SPEC.md` contradicts itself and the compiler:
    - `SPEC.md:72-74` says no package manifest, module path, `use`, import; `import` exists
      as a preprocessor include (`builder.rs:55`, `builder.rs:139`) and `mod` blocks exist
      (`parser.rs:761-819`).
    - `SPEC.md:82-84` says no structs, enums, `Result`, etc.; `SPEC.md:200` says "No
      `match`, no exceptions"; `SPEC.md:307` says "One target only: Windows x86-64".
    - Yet `SPEC.md:331-349` (§10) documents structs, enums, `const`, `extern` and LD,
      `target.rs:6-10` supports Windows and Linux, `README.md:59` advertises `--target linux`.
  - `LLM_SYSTEM.md:81` says "At most 8 parameters" while `MAX_PARAMETERS = 16`
    (`sema.rs:371`, SPEC.md:104); `LLM_SYSTEM.md:127-132` lists structs, `match` and
    `extern` as nonexistent although lines 53-65 of the same file document them.
  - `capabilities.rs` (the machine source of truth) is itself stale:
    - `capabilities.rs:205` says arena is "4 MiB" while `runtime.rs:14` is `16 << 20`
      (verified through `cairn-rs capabilities --json`).
    - `capabilities.rs:137-146` reports `os: windows`, `format: PE32+ console` and only PE
      sections, while `capabilities.rs:572` advertises `--target linux`; the target section
      has no Linux variant and no architecture/target list.
    - No capability entry publishes `mod` blocks or file `import`; the only `modules` entry
      (`capabilities.rs:203`) describes the `lib/core.crn` fragment sharing one namespace.
    - `diagnostic_codes` is generated from `codes::REGISTRY` (`capabilities.rs:584`).
  - Diagnostic registry drift (new verification finding):
    - `codes.rs:23-66` has 41 entries ending at E3023, but the compiler emits at least 17
      more codes (E3024, E3025, E3026, E3027, E3028, E3029, E3031, E3033, E3034, E3036,
      E3037, E3038, E3039, E3040, E3041, E3042, E3043; probes produced E3027, E3031, E3036,
      E3037, E3038). They are absent from `codes.rs`, the README code table, and
      `capabilities.diagnostic_codes`.
    - `README.md:291-293` claims a test asserts every code literal is registered, every
      registered code is documented in README, and every code is published. No such test
      exists: `rust/tests/suite/front_end.rs:55-65` only asserts `REGISTRY.len() == 41` and
      non-empty fields; `codes_in_source` (`codes.rs:90`) is tested only on a toy string.
    - `V0008` is registered as "Image size does not match the section layout"
      (`codes.rs:63`, `verify.rs:254`) but `builder.rs:178-182` also maps every ELF/PE link
      error to `V0008`; a Linux `extern` build prints
      `ERROR[V0008,label "iat.GetTickCount" has no address on the linux target (imports are not available)...]`.
  - No stability/deprecation policy: reserved codes (`E1002`, `E3002`) and versioning exist
    only as prose notes (`README.md:255`, `SPEC.md:3`).
  - `rust/tests/suite/docs.rs` only checks SPEC names every type and drops two retired
    phrases; README and LLM_SYSTEM are otherwise unprotected.
- **Change**:
  - One ADR records the documentation contract, the 0.3.0 stabilisation scope (stable vs
    experimental features), and the deprecation/reserved-code rule.
  - Repair the diagnostic registry first: register every emitted code (E3024-E3043),
    regenerate the README code table and `capabilities.diagnostic_codes`, add a test that
    scans compiler source literals with `codes_in_source` and fails on any unregistered
    code, and give link/artifact failures their own code instead of reusing `V0008`.
  - Regenerate `SPEC.md` and `LLM_SYSTEM.md` from `capabilities`; fix the 4 MiB line, the
    target section (publish `windows` and `linux` targets and sections), and add `mod` /
    `import` capabilities.
  - Replace the weak doc tests with drift checks: forbidden stale phrases ("no `match`",
    "no structs", "eight parameters", "4 MiB", "One target only") plus completeness checks
    that every builtin, keyword and limit appears in SPEC/README (generated tables where
    practical).
- **Gate**: the new registry test and doc-sync test fail on today's tree and pass after
  the rewrite; `cargo test --quiet --manifest-path rust/Cargo.toml`;
  `cairn-rs capabilities --json` matches SPEC/README; no compiled-image golden hash moves.
- **Risk**: low; README is currently NOT protected by tests the way its prose claims, so
  the rewrite can silently leave drift unless the new checks are negative-tested.

## Milestone 2 - Memory model and safety

- **Limit today**:
  - Allocation is one 16 MiB `.bss` bump arena with no free (`runtime.rs:14`;
    `capabilities.rs:205` still says 4 MiB); `arena_alloc` traps exit 3 when exhausted;
    `arena_mark`/`arena_reset` are the only reclamation.
  - Dynamic `[N]T` indexing is unchecked. `E3017` covers only literal indices (`codes.rs:49`);
    SPEC.md:223-227 and `capabilities.rs:538` say dynamic indices are not checked. Probe:
    `var a: [3]i64 = [10, 20, 30]; var i: i64 = 5; print(a[i]);` checked `ok: true` and
    ran with exit 0 printing `0` (read a zeroed foreign frame slot).
  - Slices are checked: probe `let s: []u8 = b"ab"; var i: i64 = 5; print(s[i] as i64);`
    ran with exit 3 and empty stderr. `emit_arena_trap()` (`generator.rs:10123`) is reused
    for slice bounds (`generator.rs:4992`), `read_i64_le` (`generator.rs:10007`) and arena
    exhaustion: all silent exit 3. Only divide-by-zero has a message
    (`runtime.rs:10`: "cairn: runtime error: divide by zero").
  - Traps are reserved for invariants (division by zero, slice out-of-range, arena
    exhaustion; ADR-388); there is no E/V code for runtime traps.
  - `extern *u8` pointers are unchecked; no user heap allocation or free exists.
- **Change**:
  - **2a - bound fixed arrays**: check dynamic `[N]T` reads and writes, and indexed
    `[N]T` parameters, in the Rust generator and the library emitter; trap exit 3 and define
    the trap contract (message vs silent, update SPEC §6.4/§7 and `capabilities.arrays` /
    `semantics`; E3017 remains static-only).
    - **Landed (2026-12-28, ADR-728)**: dynamic indices into every fixed array, constant
      table and `[N]T` parameter are checked unsigned against `N` in the Rust generator
      (all load, store, compare and packed/vector paths); the trap is exit 3, silent, the
      same trap slices use (a message/backtrace waits for M6b debug info). Folded literal
      indices introduced by the optimizer are checked       statically at codegen. The remaining gap in the self-hosted emitter
      (`lib/core.crn`) is benign for now: it has no array-index shape among its matched
      C1 functions, and its byte-equality tests all still pass.
      **Perf**: clean-window G-004 compare shows `sort` +32.8%, `quicksort` +25.0% and
      `farray` +20.9% beyond noise (`array_sum` +5.8% and `sieve` +2.9% within noise);
      check elision by loop-range proof is the follow-up optimization (M2a-opt) and is not
      part of this wave.
    - **M2a-opt landed (2026-12-28, ADR-733)**: a counted loop (`while i < N`, `N` a
      positive literal, `i` non-negative at entry and only raised by non-negative literals
      in non-looping body code) proves the plain index `a[i]` in bounds when `N <=` the
      element count and skips the runtime check in the Rust generator (reference arrays and
      constants included); the facts are tracked sequentially, invalidated across branches
      and loop iterations, and isolated across generator inlining. `farray`, `array_sum` and
      `sieve` are back within the benchmark noise band; `sort` (+33%) and `quicksort`
      (+25%) remain beyond noise because their partition indices are data-dependent. Golden
      hashes for `arraywrite` (back to its pre-bounds-check bytes), `array_sum` and `sieve`
      were refreshed.
  - **2b - allocation model**: ADR deciding the heap over the arena: `alloc(n)`/`free(p)`
    builtins (or a heap-backed `Buf`), Windows `HeapAlloc`/`VirtualAlloc` and Linux `mmap`
    integrated into the existing per-target branches (`generator.rs` has ~20
    `if self.target == Target::Linux` branches; `runtime.rs:846-880` also branches by
    target; there is no single runtime abstraction module despite that phrasing in the
    first draft), null-failure convention, and what "no undefined behaviour" covers for
    foreign pointers. The arena stays for compiler scratch.
    - **Landed (2026-12-28, ADR-729)**: `heap_alloc(n) -> []u8` and `heap_free(s) -> i64`
      builtins. Windows uses `GetProcessHeap` + `HeapAlloc(HEAP_ZERO_MEMORY)` + `HeapFree`
      imported from kernel32 only when a heap builtin is called; Linux uses anonymous
      `mmap`/`munmap` syscalls. A 16-byte size header precedes the returned 16-byte-aligned
      pointer. Failure convention: `heap_alloc` returns an empty slice (`data = 0, len = 0`)
      for `n <= 0`, length overflow or OS refusal and never traps; `heap_free` on an empty
      slice is a no-op and returns 0. Ownership rule (the one unchecked corner): free each
      block once with a slice whose data word is the pointer `heap_alloc` returned; freeing
      a sub-slice, foreign address or freed block, or reading after free, is undefined
      behaviour. No heap-backed `Buf` yet (Buf/Map stay arena-backed).
  - **2c - allocator surface**: `lib/core.crn` allocator helpers and a documented free rule;
    no GC and no ownership types unless the ADR chooses them.
    - **Partly landed (ADR-729)**: the free rule is documented in capabilities/SPEC/README/
      LLM_SYSTEM; no helpers were added to `lib/core.crn` (it is the self-hosted compiler
      core, not a user library) and no GC or ownership types are planned.
- **Gate**: dynamic out-of-bounds `[N]T` read and write trap exit 3 in both compilers; a
  heap allocation larger than the 16 MiB arena round-trips; the
  `python scripts/c3_smoke.py <case>` diagnostic keeps its VM reference match (`c3_smoke`
  is a diagnostic, not a gate - it exits 0 unless toolchain/WSL is missing; there is no
  automated C1-C3 fixed-point gate: `bootstrap/manifest.json` has `stages: []` and
  `scripts/seed-manifest.ps1` writes only the C0 seed); `cargo test`; G-004 benchmark
  compare (`python benchmarks/run_benchmarks.py --save --compare`) shows no regression
  beyond the 10 percent noise band or the ADR justifies it.
- **Risk**: 2a adds a check to every dynamic index in `lib/core.crn` and the benchmark
  corpus, so codegen/perf must be measured before the commit lands (G-005); re-basing
  `scripts/arena_budget.py` / `speed_budget.py` needs its own ADR. 2b is a new OS-call
  surface on both targets and the first shared-heap question.

## Milestone 3 - Error handling and richer data

- **Limit today**:
  - ADR-388 defers recoverable errors ("one concrete outcome enum with a code payload, not
    a generic `Result`"); errors are sentinel `-1`/`0` returns.
  - Struct fields are integer widths only: probe `struct P { x: f64, y: i64 }` fails with
    E3027 "field 'x' has type 'f64'" (`capabilities.rs:526`); slice fields fail E2002
    "a slice type needs a local, parameter or return position".
  - Enum payloads are integer scalars only: probe `enum V { F(f64), I(i64) }` fails E3031
    "variant 'F' has payload type 'f64'" (`capabilities.rs:518`).
  - Aggregate returns are capped at four words: probe a 5-field struct return fails E3037
    (`sema.rs:1035`, `capabilities.rs:492`).
  - FFI byte-level layout is explicitly deferred (`capabilities.rs:493`).
  - SPEC §9 is titled "No dependency injection, no prelude" (`SPEC.md:320`); the first
    draft's "add to the prelude" conflicts with this axiom and must be an explicit ADR
    decision.
- **Change**:
  - **3a - outcome types**: ADR revising ADR-388 adds one concrete outcome enum with a code
    payload (for example `Outcome`/`Ok`/`Err`), explicitly superseding or amending SPEC §9
    (predeclared vs library-defined availability); no generic `Result`, no exceptions or
    unwinding; `Option` only if the ADR accepts it; add one propagation form (`?` postfix or
    a `match` helper).
    - **Landed (2026-12-28, ADR-730)**: `Outcome` is predeclared as
      `enum Outcome { Ok(i64), Err(i64) }` (reserved names; tag 0 Ok, tag 1 Err);
      `return Ok(v);` / `return Err(c);` work in any function whose enum is returned;
      `let x: i64 = call(...)?;` propagates from a call or binding in an
      `Outcome`-returning function (E3044-E3047). `Option` and a generic `Result` remain
      non-goals. `lib/core.crn` now uses the predeclared enum (its own front-end seeds
      Ok/Err signatures). Also fixed the `foreign_inline_possible` /
      `try_emit_foreign_inline` drift that skipped an argument load for aggregate-returning
      callees. Shared-struct/enum aggregate return already existed for user enums; no GC.
      Remaining: 3b (general aggregate fields) and 3c (sret return cap, extern layout).
  - **3b - general aggregates**: allow `f64`, slices, nested structs and enums as struct
    fields and enum payload data; define their slot layout and update
    `rust/tests/suite/layout.rs`, `capabilities.layout` and SPEC §7. Verified: `layout.rs`
    exists.
    - **Partly landed (2026-12-28, ADR-731)**: `f64` struct fields and enum payloads are
      accepted (one 8-byte slot holding the float bit pattern; reads/writes ride xmm via
      `struct_float_fields`/`enum_float_payloads` masks, literal construction and direct
      variant returns handle float arguments, E3020 still guards the operand type).
      Slices and nested aggregates as fields/payloads remain; they need the sret/return-cap
      decision in 3c first.
    - **Slice struct fields landed (2026-12-29, ADR-734)**: a struct field may be `[]T`,
      occupying two slots (data word, length) like a slice binding; construct from a byte
      literal, slice binding, slice-returning call or slice field; read through slice
      builtins (`slice_len`, `mem_set`, ...), `[]T` parameters and slice bindings; assign
      and copy as two words; wide slice-field structs return via sret. E3020/E3024 guard
      operand shapes. Remaining in 3b: slice enum payloads and nested aggregate fields
      (E3027); direct indexing of a slice field (`p.s[i]`) does not parse yet.
    - **Slice enum payloads landed (2026-12-29, ADR-735)**: an enum payload may be
      `[]T`, occupying two slots (data word, length) after the tag; construct it from a
      byte literal, slice binding, slice-returning call or slice field (E3020 otherwise);
      its match arm binding is a slice value; direct variant returns and wide sret
      returns carry the two words. Remaining in 3b: nested aggregate fields/payloads.
    - **Nested aggregate fields and payloads landed (2026-12-29, ADR-736)**: a struct
      field or enum payload may name a user-declared struct or enum; its slots nest
      inline, construction/assignment copy the run from a binding of the inner type,
      `let i: Inner = o.inner;` and chained `o.inner.x` reads resolve, match arm bindings
      of aggregate payloads are inner bindings, forward declarations resolve via a
      two-phase collection + recursive layout pass, and recursive aggregates are refused
      (E3027/E3031). Buf/Map stay non-field builtins. M3 (3a, 3b, 3c) is complete;
      remaining minor gaps: chained field assignment (`o.inner.x = v`) does not parse,
      `o.inner` cannot be passed directly as a call argument, and the C-facing layout of
      nested/slice fields is specified but not C-twin tested.
  - **3c - returns and FFI layout**: decide the four-word return cap with a hidden sret
    pointer in both ABIs (or keep the cap and document the workaround); add a C-facing byte
    layout rule for structs passed to `extern` and a C-twin test. Verified coupling: a
    slice field costs 2 slots and nested aggregates sum their slots, so 3c (sret or an
    explicit slot budget) is a prerequisite for most of 3b, not an independent follow-up.
    - **Landed (2026-12-28, ADR-732)**: wide aggregate returns (more than four slots) use a
      hidden destination pointer passed as argument word 0 (`rcx`); user argument words
      shift one position; `E3037` is retired. The C-facing struct byte layout is published
      (`capabilities.layout.ffi`, SPEC §10) and `extern fn f(s: *Struct)` passes a pointer
      to a call-site copy in that layout, proven by a gcc-built C-twin DLL test. Also fixed
      parenthesized aggregate call initializers. Remaining in 3b: slice and
      nested-aggregate fields (now unblocked).
- **Gate**: error propagation example compiles and runs in both compilers; nested
  struct/enum with `f64` and slice fields round-trips; 6+ slot struct return works (or the
  documented cap test stays); extern struct layout matches a C twin on Windows; suite green.
- **Risk**: layout is baked into `layout.rs`, `capabilities.layout`, SPEC §7 and golden
  hashes; slot-run changes for the self-hosted compiler are the largest single risk in
  this plan. Ship 3a alone even if 3b/3c slip.

## Milestone 4 - Abstraction: function values and one generic mechanism

- **Limit today**: no generics, traits/interfaces, function types, closures or dynamic
  dispatch (`SPEC.md:82-84` still says so, and no type in `capabilities.types` /
  `TYPE_NAMES` supports it); functions are only called directly; `extern` arguments are
  scalars only (`capabilities.rs:185-191`), with no callback path; `fn` is a declaration
  keyword, so a function-type syntax must be defined.
- **Change**:
  - **4a - function values**: an internal function-pointer type `fn(T, ...) -> T`, taking
    the address of a named function, calling through it, and passing it as an argument, in
    both compilers. Extern callbacks on Windows are a separate sub-wave requiring a
    trampoline/prologue that saves and restores xmm6-xmm15 and respects the Microsoft
    shadow space: SPEC.md:316-318 states the private ABI has no 32-byte shadow store
    because no foreign code is called, and `generator.rs` has no xmm6/xmm15 save path.
    - **Landed in the Rust seed (2026-12-30, ADR-737)**: `fn(T, ...) -> R` (0-4 scalar
      parameters, scalar return) in local/parameter/return type positions; a named
      function in value position is its address (`FnRef`), a fn-typed binding is called
      with `f(args)` (`IndirectCall` via `call r10`), passed, returned and compared;
      mismatches are E3049, arity E3004, float mismatches E3020. Insertion sort with a
      comparator passes. Not yet: extern callbacks / Win64 trampoline, closures,
      fn-typed fields/payloads, and the self-hosted `lib/core.crn` compiler core (C3
      shape-recognition parity remains a tracked gap).
  - **4b - one abstraction mechanism**: ADR picks monomorphised generic functions or
    interface dispatch (not both in one wave), adds syntax, semantic checks, error codes
    and codegen. Verified caveat: `lib/core.crn` is a shape-recognising Cairn-written
    codegen, so whichever mechanism lands in the Rust seed must also be implemented there
    or explicitly tracked as a self-hosted parity gap; monomorphisation multiplies emitted
    code in both.
    - **Landed in the Rust seed (2026-12-30, ADR-738)**: monomorphised generic functions
      `fn name<T, ...>(a: T, ...) -> T` over the six scalar types; concrete types are
      inferred from call arguments, each distinct signature is elaborated once into an
      ordinary function named `name$i64` (shared by all calls, recursive instantiations
      resolve to the same copy), and E3050 covers uninferable/conflicting type parameters
      and generic names used as values. Generic structs/enums, explicit type arguments,
      slice/array/fn-typed type parameters and the self-hosted compiler core remain gaps.
  - **4c - generic helpers**: generic containers/sort in a user library once 4b lands;
    closures stay deferred until a capture memory model exists.
- **Gate**: internal function-pointer callback (sort with comparator) in both compilers; a
  generic `max_of<T>` or interface-dispatch test; Windows extern callback round-trip under
  the trampoline; golden parity and suite green.
- **Risk**: monomorphisation multiplies codegen and golden hashes; the self-hosted
  compiler is the guardrail; keep 4a useful without 4b so it ships independently.

## Milestone 5 - Modules, packages, visibility and user library

- **Limit today** (corrected after verification):
  - `import "relative/path.crn"` is a flat include with diamond dedup and cycle check
    (`builder.rs:55`, `builder.rs:139`).
  - `mod` blocks are NOT "structs/enums only": `parse_mod` accepts functions, constants,
    structs, enums and externs, prefixes them with `module::`, and qualified calls like
    `math::add(1, 2)` work (`parser.rs:757-819`; existing tests in
    `rust/tests/suite/bootstrap.rs:4150`, `:4162`, `:4420`; probe `mod math { fn add... }
    fn main() { print(math::add(1, 2)); }` printed `3` and exited 0). Modules can have
    functions today.
  - What is actually missing: visibility (`pub fn` inside `mod` is rejected E2001 "expected
    a declaration inside 'mod', found 'pub'", probe), file-based `mod name;` modules,
    nested `mod`, `use` imports/aliases, and any `capabilities` publication of `mod`.
  - There is NO user standard library package. `lib/core.crn` is the Cairn-written
    self-hosted compiler core (tokenizer, parser, type checker, code generator, linker
    helpers: `lib/core.crn:1-2`, `capabilities.rs:192-203` "core" section, functions
    `tokenize`, `type_check`, `compile_program`, `emit_linux_entry`); `scripts/c3_smoke.py`
    prepends it to a driver and compiles it with the Rust seed. Calling it a stdlib in the
    first draft was wrong; the user-facing surface today is the builtin list.
  - No package manifest, dependency resolution, versioning or registry.
- **Change**:
  - **5a - visibility and module forms**: add `pub`/private visibility, file-based
    modules (`mod name;` resolved relative to the source), nested modules and `use`
    aliases, keeping current inline qualified `mod` blocks compatible; publish `mod` in
    `capabilities`; add error codes for private access and duplicate module paths.
    - **Partly landed (2026-12-31, ADR-739)**: `pub` visibility on module members
      (private by default inside a `mod`, top-level `pub` is a no-op; E3051 on access from
      outside the defining module or its nested modules), nested inline modules
      (`a::b::member`, `pub mod`), scoped unqualified member resolution inside a module
      (calls, types, constructors, variants, match arms, consts, tables), duplicate and
      colliding module paths (E3052), and the `capabilities.modules` publication. Six
      existing module tests mark their public API `pub`. Still open in 5a: file-based
      modules (`mod name;`) and `use` aliases.
    - **5a complete (2026-12-31, ADR-740)**: `mod name;` / `pub mod name;` lines expand
      `name.crn` or `name/mod.crn` beside the source into an inline module before parsing
      (nested file modules allowed; missing file or cycle E2001); `use path::to::member [as
      alias];` binds a member or module alias in the current module and its nested modules
      for the rest of the file (E3007 unknown, E3051 private, E3006 duplicate/collision, local
      bindings shadow member aliases, `pub use` rejected). Remaining M5 work: 5b (packages:
      `cairn.toml`, local path dependencies) and 5c (user stdlib package).
  - **5b - packages**: a manifest (`cairn.toml` with name, version, dependencies), local
    path dependencies and deterministic resolution; registry/network fetching out of scope.
    - **Landed (2026-12-31, ADR-741)**: `cairn.toml` beside the main source with strict
      `[package]` name/version and `[dependencies]` `name = { path, version? }` entries;
      local path dependencies only, resolved deterministically dependency-first with
      canonical-directory deduplication, cycle and duplicate-path checks (E2007); each
      dependency root `<name>.crn` is expanded (imports/file modules relative to itself)
      and wrapped as a top-level `mod <name>` block before the main source, so `pub`
      members are callable as `name::member` or via `use`, private members stay private
      (E3051), and name collisions with local modules are E3052. Still open in M5: 5c
      user stdlib package.
  - **5c - libraries**: define a real user stdlib package (new files over the builtin
    surface) and separately decide whether the compiler core in `lib/core.crn` becomes
    modular/importable. Do not move the compiler core into a user package without that
    split. Bootstrap C1-C3 tooling does not exist yet (`bootstrap/manifest.json` has
    `stages: []`); add it only if a fixed-point gate is actually wanted.
    - **Landed (2026-12-31, ADR-742)**: `lib/std` is a path-dependency package `std`
      (version 0.1.0) of ordinary Cairn modules over the builtins: `scalar`
      (`max_of/min_of/clamp_of<T>`), `num` (`is_even`, `is_odd`, `div_floor`, `div_ceil`,
      `mod_floor`, `median3`, `percent_of`), `outcome` (`is_ok`, `unwrap_or`, `code_or`),
      `bytes` (`is_blank`, `trim_span_len`). Consume with `std = { path = ".../lib/std" }`
      in `cairn.toml`. `lib/core.crn` stays the separate self-hosted compiler core and is
      not part of the package; the C1-C3 fixed-point gate is not built (tooling absent)
      and is marked not run.
- **Gate**: private access test and `pub` success test; file module + nested module
  program; a package with a local path dependency builds in both compilers; stdlib import
  works; bootstrap fixed point only when the tooling exists (otherwise mark not run).
- **Risk**: module visibility touches naming in both compilers; making the compiler core
  importable changes `c3_smoke.py`'s prepend setup; the golden parity corpus may not use
  `lib/core.crn` at all, so "every golden hash changes" from the first draft was
  unverified - measure before promising.

## Milestone 6 - Concurrency, platform reach and developer tools

- **Limit today** (corrected after verification):
  - No thread, atomic, lock or channel builtins (`LLM_SYSTEM.md:127-132`).
  - Targets are Windows x86-64 and Linux x86-64 only (`target.rs:6-10`).
  - Linux has no user `extern` path: probe `extern fn GetTickCount() -> i64;` passes
    `check` (`ok: true`) but `build --target linux` fails
    `ERROR[V0008,label "iat.GetTickCount" has no address on the linux target (imports are
    not available),Fix the artifact layout.,0]`. `elf.rs:5,111-117` confirms imports are
    unavailable; `builder.rs:178-182` maps the failure to V0008 (see M1).
  - The Linux runtime ALREADY emits raw syscalls for builtins: `generator.rs:10548-10554`
    (`SYS_access` 21), `:10575-10580` (`SYS_unlink` 87), `runtime.rs:357-490` (write, read,
    exit), and ~20 `Target::Linux` branches; there is no user-facing `syscall` intrinsic.
  - Traps: only divide-by-zero prints a message; slice/buffer/arena traps exit 3 silently;
    no source location or backtrace.
  - `verify` requires the PE section table to be `.text/.rdata/.data` (V0004,
    `codes.rs:59`; `capabilities.rs:141-145`), so adding debug sections needs a verifier
    contract change.
  - No LSP/editor integration or package CLI; no macOS/ARM64 target exists.
- **Change** (independent waves, order inside the milestone):
  - **6a - Linux parity and threads**: add a user `syscall` intrinsic in the ELF backend
    plus matching `lib/core.crn` natives, exposed as a documented builtin (raw syscalls
    already exist internally); gate with a syscall write/read round-trip under WSL. Dynamic
    ELF/libc `extern` imports are a separate, larger feature (dynamic linker/relocations),
    not implied by the syscall intrinsic. Then stdlib threads: `CreateThread` on Windows
    (kernel32 already importable) and a designed Linux thread helper (stack/TLS setup around
    `clone`), plus atomics and a mutex; an ADR must settle heap sharing from M2b first.
    - **Atomics landed (2027-01-01, ADR-745)**: `atomic_load`, `atomic_store`, `atomic_add`,
      `atomic_swap` and `atomic_cas` operate on an aligned 8-byte word of a checked `[]u8`
      slice (traps: `slice out of range`, `unaligned atomic access`, exit 3), sequentially
      consistent on x86-64, with the previous value as the result of add/swap/cas and 0
      from store. Still open: threads, a mutex and the stdlib sync module.
    - **Threads and the spin lock landed (2027-01-01, ADR-746)**: `thread_spawn(entry, arg)`
      and `thread_join(handle)` over `fn(i64) -> i64` function values (Windows
      CreateThread with a non-volatile-saving thunk; Linux raw clone with a 1 MiB mmap
      stack and clear-tid futex word), plus `std::sync` `lock_acquire`/`lock_release`;
      the M6 gate (a thread test with a shared atomic counter) passes on Windows and
      under WSL. 6a is complete; still open: 6b backtraces/debug sections and 6c.
  - **6b - debug information**: source line mapping in images, trap/backtrace printing
    `file:line`, and a structured crash report from `cairn-rs run`; update the verifier
    section contract (V0004) for any debug section or side-car table.
    - **Partly landed (2026-12-31, ADR-743)**: every named trap flushes stdout, writes
      `cairn: runtime error at <file>:<line>: <kind>` to stderr (kinds: index out of
      range, slice index out of range, slice out of range, divide by zero, arena
      exhausted, map is full, syscall is not available on the windows target, runtime
      error) and exits 3 on both targets; the file is the source base name and the line
      the trapping statement's line; the runtime's buffer-growth trap stays silent.
      Still open: backtraces, a structured crash report from `cairn-rs run`, debug
      sections/side-car tables (V0004 unchanged). Note: 6a's syscall intrinsic was
      already landed by ADR-607; remaining 6a work is threads/atomics/mutex.
    - **Structured run report landed (2027-01-01, ADR-744)**: `cairn-rs run --json`
      (and the parity `runjson` command) adds a `trap` object `{file, line, kind}`
      parsed by `runtime::parse_trap` from the ADR-743 stderr line when the program
      exited 3 without timing out; the prefix is shared with the generator via
      `runtime::TRAP_MESSAGE_PREFIX`; non-trapping and self-exiting runs keep the
      byte-identical envelope (42 `runjson` goldens did not move). Still open:
      backtraces and debug sections/side-car tables (V0004 unchanged).
    - **Backtraces landed (2027-01-01, ADR-747)**: `build --debug-info` / `run --debug-info`
      record a shadow call stack (1024 frames) through `emit_backtrace_push`/`pop` in every
      function; a trap prints `  at <fn> (<file>:<line>)` lines after the primary line on
      both targets and `run --json` keeps its `trap` object with the frames inside `stderr`.
      Debug builds skip folding and inlining; default images are byte-identical (only the
      capjson golden moved). A pre-existing inline crash for callees with a local fixed
      array was fixed on the way (`block_declares_array`). Still open: debug sections or a
      side-car line table (V0004 unchanged).
    - **Debug line map landed (2027-01-01, ADR-748)**: `build --debug-info -o OUT` writes
      a side-car `OUT.cairn-debug` JSON (`cairn-debug-map/1`: `source`, `target`, and
      `functions` entries `{name, file, line, label, offset, size}` ordered by code offset);
      the map is never embedded in the image (V0004 unchanged; debug images verify clean).
      Plain builds write none, `run --debug-info` writes none, and the cache is skipped for
      debug builds so the map matches its output. 6b is complete; 6c (ARM64/macOS deferred,
      LSP, package CLI) is the only remaining M6 work.
  - **6c - reach and tooling**: ARM64/macOS is a new backend, not a smoke test; keep it
    explicitly deferred. LSP/editor integration and a package CLI are separate
    deliverables after M5.
    - **Package CLI landed (2027-01-01, ADR-749)**: `cairn-rs package new NAME [--dir DIR]
      [--force]` scaffolds `cairn.toml`, `NAME.crn` and `main.crn` in a buildable layout
      (runs to 42 immediately; an existing directory refuses unless `--force`), and
      `cairn-rs package list [PATH]` prints name, version and the dependency closure in
      resolution order; every failure is E2007 on stderr with a fix line and exit 2.
      Still open: LSP/editor integration; ARM64/macOS stays deferred.
    - **Language server landed (2027-01-01, ADR-750)**: `cairn-rs lsp` serves JSON-RPC 2.0
      over stdin/stdout with Content-Length framing; `initialize` answers textDocumentSync
      full and documentFormattingProvider; didOpen/didChange (full-text)/didClose track the
      buffers and republish the check-pipeline diagnostics (E codes with the fix, 0-based
      LSP ranges); textDocument/formatting answers one full-document edit; shutdown then
      exit ends with exit 0 (exit without shutdown answers 1); unknown requests answer
      -32601. M6 is complete: 6a, 6b and 6c landed; ARM64/macOS stays explicitly deferred.
- **Gate**: thread test with a shared atomic counter passes; syscall write/read round-trip
  under WSL (not "Linux extern round-trip"); a deliberate trap names `file:line`; suite +
  smoke diagnostic + budgets green.
- **Risk**: concurrency changes the M2 memory model (shared heap and thread safety); raw
  `clone` threads need stack/TLS design; debug info conflicts with the current strict
  `.text/.rdata/.data` verifier contract.

## Sequencing notes

- M1 first: registry repair and spec truth are prerequisites for every later ADR's error
  codes and SPEC edit; they are cheap and unblock a real doc-sync gate.
- M2a before M3b/M4 because aggregates, generics and callbacks add indexing paths that
  must inherit checked bounds; M2b before M6a because threads need a heap/arena sharing
  rule.
- M3a is independent of 3b/3c; 3c (sret/return-cap decision) must land with or before 3b
  because slice/nested fields exceed the 4-word cap immediately.
- M4a internal function pointers before extern callback trampolines; M4b in the Rust seed
  before claiming self-hosted parity.
- M5a visibility/file modules before M5b packages; M5c user stdlib is separate from
  modularising the compiler core (`lib/core.crn`); C1-C3 fixed-point tooling must be built
  before it can be a gate.
- Every milestone: ADR first, failing-first test, Rust seed + self-hosted compiler core,
  `cargo test`, `python scripts/c3_smoke.py <case>` (diagnostic; requires WSL),
  `aikit check cairn --strict`, `python benchmarks/run_benchmarks.py --save --compare`
  when codegen/layout changes (G-004/G-005), commits `docs`/`feat`/`test`, then
  `aikit deliver`/`aikit push`. There is no automated C1-C3 fixed-point gate today.

## Explicitly deferred (not in this plan)

- GC, exceptions/unwinding, `Result` with arbitrary generic payloads beyond the M3a ADR.
- Both generics and trait objects in the same release; closures before a capture memory
  model exists.
- Dynamic ELF/libc linking, a package registry/service, formal verification of the
  backend, and macOS/ARM64 work (a new backend, not a smoke target).

## Verification (2026-12-27)

Read-only checks at `projects/cairn` HEAD `921adc7` (working tree only has this untracked
plan file; `git rev-list --count origin/main..HEAD` = 2):

- **Line claims verified**: `SPEC.md:72-74`, `:82-84`, `:200`, `:307`, `:331-349`,
  `:320`; `LLM_SYSTEM.md:53-65`, `:81`, `:127-132`; `capabilities.rs:137-146`, `:192-203`,
  `:205`, `:492-493`, `:518`, `:526`, `:538`, `:572`, `:584`; `runtime.rs:10,14`;
  `sema.rs:371,1035`; `target.rs:6-10`; `builder.rs:55,139,178-182`; `parser.rs:508,757-819`;
  `codes.rs:23-66,90`; `README.md:59,119,241,291-293`; `bootstrap.rs:4150,4162,4420`;
  `rust/tests/suite/layout.rs` exists; `front_end.rs:55-65`; `docs.rs`.
- **CLI probes** (`rust/target/debug/cairn-rs.exe`, build 27.12.2026):
  - `capabilities --json`: `parameters_per_function: 16`, `os: windows`, arena `"4 MiB"`
    (stale).
  - `mod math { fn add... }` + `math::add(1, 2)`: `check ok: true`, `run` prints `3`.
  - `pub fn` in `mod`: E2001 "expected a declaration inside 'mod', found 'pub'".
  - `[3]i64` dynamic index `i = 5`: `check ok: true`, `run` exit 0 prints `0` (unchecked).
  - `[]u8` slice index `i = 5`: `run` exit 3, empty stderr; divide-by-zero: stderr
    "cairn: runtime error: divide by zero", exit 3.
  - 5-field struct return: E3037; `f64` struct field: E3027; slice struct field: E2002;
    `f64` enum payload: E3031.
  - `extern fn GetTickCount` `check --target`-less: ok; `build --target linux`: fails
    `V0008 ... imports are not available`.
- **Tooling facts**: `scripts/c3_smoke.py` docstring says it is a diagnostic, not a gate,
  exits 0 unless toolchain/WSL is missing (lines 14-15, 314, 347), prepends `lib/core.crn`
  and runs the ELF under WSL; `bootstrap/manifest.json` has `stages: []`;
  `scripts/seed-manifest.ps1` writes the C0 seed manifest only; no C1-C3 builder exists
  in `scripts/`.
- **Corrections applied to this revision**:
  1. M1 expanded with the stale diagnostic registry (17 unregistered emitted codes), the
     false README test claim, the stale `capabilities.target` section, and the spec's
     internal contradictions (`match`, 8-parameter README claims).
  2. M2: trap wording corrected (only divide-by-zero prints a message; slice/arena traps
     are silent exit 3); added probe evidence; removed "E-code/V-code surface" for runtime
     traps; replaced the nonexistent C2==C3 `c3_smoke` gate with the real diagnostic gate.
  3. M3: 3a "prelude" conflict with SPEC §9 recorded; 3b/3c coupling (sret) corrected.
  4. M4: extern callback Win64 callee-save/shadow-space trampoline risk added; `fn` type
     syntax and self-hosted codegen caveat added.
  5. M5: corrected the `mod` claim (functions/consts/externs already supported; only
     visibility, file modules, nested modules, `use` are missing) and the `lib/core.crn`
     identity (self-hosted compiler core, not a stdlib); C1-C3 gate marked as missing
     tooling.
  6. M6: Linux syscall vs extern distinction corrected (internal syscalls already exist;
     gate is a syscall round-trip, not "Linux extern"); debug-info vs V0004 section
     contract added; ARM64/macOS kept deferred.
