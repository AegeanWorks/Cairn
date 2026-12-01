# Cairn

<!-- aegean:media:start -->
<p align="center"><img src="assets/social-preview.svg" alt="Cairn social preview" width="100%"></p>
<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/license-AL--1.1-2f9e44" alt="License"></a> <a href="https://github.com/AegeanWorks/AIKit"><img src="https://img.shields.io/badge/AIKit-integrated-6f42c1" alt="AIKit Integrated"></a></p>
<!-- aegean:media:end -->


An agent-first systems language with its own x86-64 backend. Cairn compiles straight to a
Windows PE executable: no C compiler, no assembler, no linker, no libc, no runtime library.

The design target is not "a language that looks friendly in a demo". It is a language an agent
can read, repair and predict without holding a language reference in context: one numeric type,
one statement form per idea, a flat scope, no implicit conversions, no undefined behaviour in
the integer semantics it does define, and diagnostics that carry stable codes and a fix.

## Core values, each with the command that proves it

Six values decide every trade-off in this repository. Each one is a record in `rust/src/values.rs`
with the command that demonstrates it and the test that fails when it stops being true, published
by `rust/target/release/cairn-rs.exe capabilities` and asserted by the Rust test suite.

| Value | What it means here | Prove it with |
|---|---|---|
| **No Dependency** | The Rust compiler uses only the standard library; a produced `.exe` needs 64-bit Windows and nothing else. | `cargo test --quiet --manifest-path rust/Cargo.toml` |
| **AI Compatible** | One JSON object describes the whole surface, and every failure is one object with a stable code. | `rust/target/release/cairn-rs.exe capabilities` |
| **Easily Understandable** | One type, one binding form per intent, one flat scope, no implicit conversion. | `rust/target/release/cairn-rs.exe capabilities` |
| **Almost Machine Language Like** | Source maps to emitted x86-64 bytes with no interpreter, GC or hidden runtime, readable label by label. | `rust/target/release/cairn-rs.exe listing examples/hello.crn` |
| **Verifiable** | An artifact is proved well formed from its bytes alone, and two builds are byte-identical. | `rust/target/release/cairn-rs.exe verify examples/hello.crn` |
| **Easily Problem Understood via Error Codes** | Every diagnostic code is registered, documented and published; a corrupt image names the invariant it broke. | `rust/target/release/cairn-rs.exe check broken.crn --json` |

## Specification

The language law is `SPEC.md` (§-numbered, with the §16 validity checklist an LLM can walk),
the compressed agent card is `LLM_SYSTEM.md`, and `examples/alloy_probe/` records the Alloy
backend probe (fit and misfit with equal weight). If this README and the machine sources
disagree, `rust/target/release/cairn-rs.exe capabilities` wins.

## ⚡ 30-Second Cold-Start Quick Reference

- **Runtime Prerequisites**: Rust 1.70 or newer (the pinned `stable-x86_64-pc-windows-gnu` channel in `rust-toolchain.toml`) to build the
  compiler; no C toolchain, assembler, linker or third-party crate is needed, standard library
  only. The produced `.exe` needs 64-bit Windows and nothing else.
- **Canonical Regression Shield Gate**:
  ```bash
  cargo build --release --quiet --manifest-path rust/Cargo.toml
  cargo test --quiet --manifest-path rust/Cargo.toml
  cargo test --quiet --manifest-path rust/Cargo.toml --test golden_parity
  ```
  (run from `projects/cairn`)
- **Compile and run something now** (under 10 seconds):
  ```bash
  rust/target/release/cairn-rs.exe run examples/hello.crn
  rust/target/release/cairn-rs.exe run examples/fib.crn
  rust/target/release/cairn-rs.exe build examples/hello.crn -o hello.exe
  rust/target/release/cairn-rs.exe verify hello.exe
  rust/target/release/cairn-rs.exe listing examples/hello.crn
  rust/target/release/cairn-rs.exe capabilities
  python benchmarks/run_benchmarks.py
  ```

### 🛠️ AIKit Commands (run from the AIKit folder)
| Role | Command |
|---|---|
| Status, task and gates | `python aikit.py status cairn` |
| Phase 4: every gate | `python aikit.py check cairn` |
| Repair memory and map, then check | `python aikit.py fix cairn` |
| Resume an interrupted task | `python aikit.py resume cairn` |

## The language in one screen

```cairn
fn fib(n: i64) -> i64 {
    if n < 2 { return n; }
    return fib(n - 1) + fib(n - 2);
}

fn main() -> i64 {
    var total: i64 = 0;
    for i in 0..10 {
        total = total + fib(i);
    }
    print(total);
    return 0;
}
```

- **One type**: `i64`. Every value is a signed 64-bit integer; comparisons yield `0` or `1`.
- **One binding form per intent**: `let` is immutable, `var` is assignable. No shadowing.
- **One function form**: `fn name(a: i64, b: i64) -> i64 { ... }`, up to eight parameters:
  four in registers, the rest through the caller's outgoing stack area. `main` is the entry point,
  and its return value is the exit code.
- **Statements**: `let`, `var`, assignment, `if`/`else`, `while`, `for i in a..b` (or `a..=b`;
  the loop variable is scoped to the loop and `continue` still steps it), `return`, `break`,
  `continue`.
- **Operators**, C precedence: `|| && | ^ & == != < <= > >= << >> + - * / %`, unary `- ! ~`.
- **Builtins**: `print(x)` writes the decimal form and a newline, and returns `x`;
  `print_char(c)` writes the low byte of `c` (no newline), `print_hex(x)` writes `x` in
  lowercase hex with no leading zeros (no newline); both return their argument.
  `popcount(x)` returns the number of set bits in `x`'s unsigned 64-bit reading.
  `clz(x)` returns the number of leading zeros in that reading (64 for zero).
  `ctz(x)` returns the number of trailing zeros in that reading (64 for zero).
  `bswap(x)` returns `x` with its eight bytes reversed.
  `rotl(x, n)` returns `x` rotated left by `n` (the count masks to 63).
  `abs(x)` returns the magnitude of `x`; `abs(i64.min)` wraps back to `i64.min`.
  `sign(x)` returns -1 for a negative `x`, 0 for zero and 1 for a positive `x`.
  `min(a, b)` returns the signed smaller of `a` and `b`.
  `max(a, b)` returns the signed larger of `a` and `b`.
  `clamp(x, lo, hi)` bounds `x` to `[lo, hi]`; when `lo > hi` the outer bound wins, so the result is `hi`.
  `pow(b, e)` raises `b` to `e` by squaring with wrapping multiplies; a negative `e` is 0 and `0^0` is 1.
  `gcd(a, b)` returns the non-negative greatest common divisor of the magnitudes of `a` and `b`.
  `str_eq(a, b)` returns 1 when the two NUL-terminated texts are identical and 0 otherwise.
  `lcm(a, b)` returns the non-negative least common multiple of the magnitudes of `a` and `b`.
  `isqrt(x)` returns the floor of the square root of `x`; a negative `x` answers 0.
  `rotr(x, n)` returns `x` rotated right by `n` (the count masks to 63).
  `str_cmp(a, b)` orders two NUL-terminated texts lexicographically: -1, 0 or 1.
  `saturating_add(a, b)`, `saturating_sub(a, b)` and `saturating_mul(a, b)` clamp at
  `i64.min` or `i64.max` instead of wrapping; `saturating_abs(x)` answers `i64.max`
  for `i64.min` where plain `abs` wraps.
  mulhi(a, b) returns the signed high 64 bits of the 128-bit product a * b
  (the same value as ((i128)a * (i128)b) >> 64), emitted as one IMUL.
  Input: `argc()` is the token count with the program path included (the C convention);
  `arg_byte(i, j)` is byte `j` (zero-indexed) of argument `i`'s content with quotes
  stripped, or -1 past the token; `read_char()` is the next stdin byte, or -1 at end
  of stream. All three return their answer as an `i64`.
  Strings: `"text"` is a NUL-terminated literal in `.rodata`; `print_str(s)` writes it
  raw (no newline) and returns `s`; `str_len(s)` is its byte count; `str_byte(s, j)` is
  byte `j`, or -1 for a negative or at-or-past-terminator index.
  Control: `exit(code)` ends the process with `code` at once (statement only, never a value).
- **Comments**: `//` to the end of the line.

Defined semantics a C programmer would have to look up:

| Question | Cairn's answer |
|---|---|
| Integer overflow | Wraps two's complement; no undefined behaviour |
| Division by zero | Trap: message on stderr, exit code 3 |
| Division rounding | Truncates toward zero; `%` keeps the dividend's sign |
| Right shift | Arithmetic (`>>` keeps the sign); shift counts mask to 63 |
| Comparison result | `0` or `1`, usable as a condition or an integer |
| Evaluation order | Left to right; `&&` and `||` short-circuit |
| Uninitialised values | Impossible: every `let`/`var` needs an initialiser, and every frame slot is zeroed on entry |
| A binding declared in a branch that never ran | Reads as `0`, deterministically, because of the zeroed frame |
| Reading an undeclared name | Rejected before code generation |

## Diagnostics for agents

Every failure is one object with a stable code, a span and a fix; `check` always prints that object:

```bash
rust/target/release/cairn-rs.exe check broken.crn --json
```

```json
{
  "ok": false,
  "path": "broken.crn",
  "error": "compile-error",
  "diagnostics": [
    {
      "code": "E3007",
      "severity": "error",
      "path": "broken.crn",
      "line": 1,
      "column": 26,
      "end_line": 1,
      "end_column": 33,
      "message": "'missing' is not declared",
      "fix": "Declare it with 'let name: i64 = value;' before this line."
    }
  ]
}
```

| Code | Meaning |
|---|---|
| E1001 | Unexpected character |
| E1004 | Unterminated string literal or unknown escape sequence |
| E1003 | Integer literal does not fit in `i64` |
| E2001 | Grammar expected a specific token |
| E2002 | Unknown type |
| E2003 | Assignment target is not a name |
| E2004 | Expression statement with no effect |
| E2005 | For range missing `..` or `..=` |
| E3001 | Duplicate function |
| E3003 | Unknown function |
| E3004 | Wrong argument count |
| E3005 | Assignment to an immutable binding |
| E3006 | Duplicate binding or parameter |
| E3007 | Undeclared name |
| E3008 | `break`/`continue` outside a loop |
| E3009 | Function can finish without returning |
| E3010 | More than eight parameters |
| E3011 | Missing or ill-formed `main` |
| E3012 | Builtin redefined or used as a value |
| E3013 | `exit(...)` used inside an expression instead of as a statement |
| E3014 | Array declaration, size range, or initializer literal length mismatch |
| E3015 | Indexed a scalar instead of an array |
| E3016 | A whole array used as a value instead of an indexed element |
| E3017 | Static index literal outside `0 .. N-1`; dynamic bounds are undefined |

`E1002` and `E3002` are reserved for future stages and must not be reused.

A built executable is checked by the same contract. `verify` reads the bytes and never runs them:

| Code | Meaning |
|---|---|
| V0001 | DOS or PE signature is missing |
| V0002 | COFF header does not describe an amd64 image |
| V0003 | Optional header is not PE32+ console |
| V0004 | Section table is not `.text`, `.rdata`, `.data` |
| V0005 | Section alignment or raw pointer is wrong |
| V0006 | Entry point is outside `.text` |
| V0007 | Import directory is missing or outside `.rdata` |
| V0008 | Image size does not match the section layout |
| V0009 | A section has the wrong permissions |
| V0010 | The file is shorter than its section table claims |

Exit codes: `0` success, `1` the source did not compile or the program could not start, `2`
bad command line or unreadable input. `cairn-rs run` forwards the program's own exit code.

## Machine-checkable surface

The core values are commands and tests, not prose an agent has to trust:

```bash
rust/target/release/cairn-rs.exe capabilities   # every accepted form, limit, exit code and diagnostic
rust/target/release/cairn-rs.exe verify build.exe      # structural proof of a built PE, nothing executed
rust/target/release/cairn-rs.exe verify source.crn     # the same checks on a source compiled in memory
rust/target/release/cairn-rs.exe listing source.crn    # exact .text bytes grouped by label
cargo test --quiet --manifest-path rust/Cargo.toml   # std-only Rust test suite
```

- `capabilities.rs` builds its object from the same constants the parser, sema, optimiser and
  image use, so it cannot drift from the compiler without a test failing.
- `codes.rs` is the diagnostic registry. A test asserts three directions: every code literal in
  the crate is registered, every registered code is documented in this README, and every
  registered code is published by `capabilities`.
- `verify.rs` is pure over bytes and reports `V####` codes; it writes nothing and executes
  nothing. Corruption tests in `rust/tests/suite/backend.rs` show a broken signature and a broken section each named by code.
- `listing.rs` prints the bytes the PE writer will place in `.text`, grouped by the label that
  owns them, so a build can be inspected without a debugger.
- `rust/Cargo.toml` declares no dependencies, and `rust/tests/suite/values.rs` fails if one is added.

## How the compiler works

```text
source.crn
   │  lexer.rs        tokens, one integer type, ASCII only
   │  parser.rs       recursive descent, C operator precedence
   │  sema.rs         names, slots, mutability, arity, return paths
   │  optimize.rs     constant folding, neutral operands, dead branches
   │  generator.rs    x86-64, first six slots in callee-saved registers
   │  runtime.rs      print and divide-by-zero trap as machine code
   │  pe.rs           section layout, fixups, PE32+ headers, imports
   ▼
program.exe
```

The backend is a byte emitter, not a wrapper: `machine.rs` writes the encodings, `pe.rs` writes
the image. Imports are limited to `GetStdHandle`, `WriteFile` and `ExitProcess`, resolved through
an import table the writer builds. Builds are deterministic: the timestamp fields are zero, so
compiling the same source twice produces identical bytes (tested).

## The optimiser

`optimize.rs` runs after semantic analysis and before code generation. It is conservative by
design: a rewrite happens only when the result is byte-for-byte what the machine would compute.

| Rewrite | Condition |
|---|---|
| Fold `left op right` | Both sides are literals, and folding preserves i64 wrapping |
| Fold unary `- ~ !` | The operand is a literal |
| Fold division or remainder | Never for a zero divisor, and never for `i64.min / -1` (the trap stays) |
| `x + 0`, `x - 0`, `x \| 0`, `x ^ 0`, `x << 0`, `x >> 0`, `0 + x`, `0 \| x`, `0 ^ x` | Always: the operand is evaluated once either way |
| `x * 1`, `1 * x` | Always |
| `x * 0`, `x & 0` | Only when neither side calls a function, so no effect is dropped |
| `if <constant> { A } else { B }` | Replaced by the branch it always takes |
| `while 0 { ... }` | Removed: the body never runs |
| Statements after `return`/`break`/`continue` | Removed: they are unreachable |

`--no-optimize` skips the pass on `build` and `run`; the benchmark harness accepts the
same flag, so both code paths are compared against the same C twins with
`python benchmarks/run_benchmarks.py --no-optimize`. `check --json` reports
how many rewrites the pipeline's own folding performed in the `folded` field.

Measured effect on the constant-heavy benchmark, same source, nine runs each:

| Build | Best wall clock | Instructions per iteration |
|---|---|---|
| `--no-optimize` | 65.1 ms | one move and one operation per source operator |
| default | 18.0 ms | one in-place update per source statement |

On code with nothing to fold the pass is neutral, and the `xorshift` case shows that: its loop
body is a serial chain of shifts and xors over a live value, so there is no constant to remove.

## The backend: slot homes, in-place updates, direct branches

`generator.rs` gives a function's first six slots — parameters first, then locals in declaration
order — a home in a callee-saved register (`rbx`, `r12`-`r15`, `rdi`) instead of a frame slot.
Every function saves the homes it uses on entry and restores them in a single epilogue that every
`return` jumps to, so a call cannot clobber the caller's locals. A function with more than six
slots keeps the stack path for the rest.

Three rewrites then remove the copies those homes would otherwise need:

| Pattern | Emitted |
|---|---|
| `x = x + e` (also `-`, `*`, `&`, `\|`, `^`) | evaluate `e`, then one arithmetic instruction into `x`'s register |
| `x = x + <literal>`, `x = x - <literal>` (32-bit immediate) | one group-1 immediate instruction |
| a comparison used as an `if`/`while` condition | `cmp` plus a conditional jump; no `setcc`, `movzx` and second `test` |
| a comparison against a 32-bit literal | `cmp r64, imm32` instead of materialising the literal in `rcx` |

| a dead-counter `while v < C` loop (ADR-023) | hoisted zero-trip guard, then one `sub` and one conditional jump at the loop's bottom — gcc's countdown latch shape |
| a frame slot's `x = x op e` with `op` in `+ - & \| ^` and `e` a small literal or register (ADR-042) | one memory-operand instruction into the slot; no load/store pair |

These are backend rewrites, not language changes. `--no-optimize` still skips only the folding
pass; the differential end-to-end test runs both build modes against the same expected output.
`rust/tests/suite/differential.rs` goes further: it generates seeded random programs, computes what
SPEC §7 says they print with an evaluator inside the test, and reduces any mismatch to a small
failing program; `cargo test --manifest-path rust/Cargo.toml --test differential -- --ignored`
runs a 1,000-program sweep (ADR-223).

## Performance, measured and honestly bounded

Cairn emits direct machine code with no interpreter loop, no bounds checks and no GC. On the
integer subset it implements, the generated code is one instruction per operation; the first six
slots stay in registers, and only the rest are loaded and stored. `benchmarks/run_benchmarks.py`
reproduces every number below and adds baseline columns whenever a compiler for them is already
on `PATH`: a C baseline for `gcc`, `clang` or `cl`, a C++ baseline for `g++`, `clang++` or `cl`
(compiling the same .c benchmark sources as C++), and a Rust baseline when `rustc` is; when
none is found the relevant line reports `baseline: unavailable` rather than inventing a
comparison.

Measured on the development machine (Windows x86-64) with the Rust release build of the
compiler, against MinGW GCC 16.2.0 (WinLibs UCRT), MinGW G++ 16.2.0 (`-O2`) and rustc
1.100.0 (pc-windows-gnu). The numbers come from the newest clean record in
`.aikit/benchmark_history.jsonl`, captured at commit `18331c7` with the harness and every
program pinned to one CPU (quiet-window probe 14.0 ms, seven rounds per case, best time
kept). Independent runs drift by about 10 percent, so a gap smaller than that band reads as
a tie, not a standing. Later commits changed instruction selection for several of these
cases (ADR-218 to ADR-232; the per-case cycle A/Bs are recorded with each entry in
`.aikit/decisions.md`): every affected case stayed inside the stated band, every image kept
the same size, and the series took 3.8 to 19 percent of the cycles out of rotl, bswap, clz,
ctz, mandelbrot and the duplicated-pair cases while leaving array_sum neutral. A 10 ms
case spends most of its time in process spawn, shared by all four languages, and
that cost moves by over 10 percent between windows, so the short rows carry more noise
than the band implies:

| Case | Work | Cairn | C | C++ | Rust | Cairn image |
|---|---|---|---|---|---|---|
| `xorshift` | 200,000,000 serial xorshift steps | 291.8 ms | 301.5 ms | 282.5 ms | 287.9 ms | 136,704 bytes |
| `fib30` | 2,692,537 recursive calls | 11.0 ms | 11.7 ms | 11.4 ms | 13.3 ms | 146,944 bytes |
| `folded_math` | 20,000,000 bit-mixed constant additions | 20.4 ms | 20.6 ms | 21.4 ms | 21.7 ms | 136,704 bytes |
| `collatz` | 1,000,000 probes of the `3k+1` map, 131,434,272 steps | 103.7 ms | 166.5 ms | 152.3 ms | 142.9 ms | 136,704 bytes |
| `ackermann` | `A(3,9)`, about 25 million calls | 12.0 ms | 17.0 ms | 17.3 ms | 50.3 ms | 137,216 bytes |
| `nqueens` | N=12 bitmask backtracking, 14,200 solutions | 19.9 ms | 23.3 ms | 24.4 ms | 20.4 ms | 137,728 bytes |
| `binary_gcd` | 1,000,000 Stein-GCD pairs | 129.3 ms | 165.4 ms | 165.4 ms | 145.1 ms | 137,216 bytes |
| `call_chain` | 20,000,000 three-argument hot-path calls | 33.9 ms | 36.2 ms | 35.2 ms | 72.3 ms | 136,704 bytes |
| `tak` | Takeuchi `tak(18,12,6)`, 63,609 three-argument calls | 9.4 ms | 9.9 ms | 9.8 ms | 11.4 ms | 136,704 bytes |
| `primes` | trial division over 2..300000 | 18.9 ms | 25.7 ms | 24.4 ms | 22.2 ms | 137,216 bytes |
| `mandelbrot` | four 960x540 frames, 2^21 fixed point | 13.0 ms | 12.4 ms | 12.3 ms | 14.2 ms | 137,216 bytes |
| `splitmix` | 100,000,000 splitmix64 mixes, 64-bit wrap | 81.5 ms | 91.9 ms | 90.5 ms | 105.0 ms | 136,704 bytes |
| `hex_io` | 400,000 hex-format-then-print values | 27.3 ms | 3178.4 ms | 657.3 ms | 513.3 ms | 136,704 bytes |
| `many_params` | 10,000,000 six-argument mix calls under an `argc`-derived bound | 14.0 ms | 13.5 ms | 18.4 ms | 15.0 ms | 136,704 bytes |
| `argv_walk` | 12.8M data-dependent `arg_byte` reads steering the walk | 21.3 ms | 21.5 ms | 22.4 ms | 24.3 ms | 136,704 bytes |
| `char_stream` | 4 MiB piped through `read_char()`, summed | 10.6 ms | 75.2 ms | 74.2 ms | 16.3 ms | 136,704 bytes |
| `str_scan` | 200 passes x 66-byte NUL-terminated scan, 12.8M reads | 15.0 ms | 15.2 ms | 16.6 ms | 36.8 ms | 136,704 bytes |
| `array_sum` | 65536 elements: fill, 100 read-modify-write passes, one summation pass | 11.2 ms | 10.9 ms | 11.4 ms | 11.8 ms | 137,216 bytes |
| `sieve` | Eratosthenes sieve over 0..65536, 6,542 primes, nested `a[j]` stores | 9.7 ms | 9.9 ms | 10.4 ms | 11.8 ms | 136,704 bytes |
| `popcount` | 10,000,000 derived values, set-bit count summed | 13.6 ms | 154.8 ms | 26.5 ms | 19.9 ms | 136,704 bytes |
| `clz` | 10,000,000 derived values, leading-zero count summed | 14.4 ms | 36.7 ms | 16.2 ms | 16.3 ms | 136,704 bytes |
| `ctz` | 10,000,000 derived values, trailing-zero count summed | 14.3 ms | 19.9 ms | 15.8 ms | 15.5 ms | 136,704 bytes |
| `bswap` | 10,000,000 byte-swapped values, summed | 15.6 ms | 41.0 ms | 16.5 ms | 16.0 ms | 136,704 bytes |
| `rotl` | 10,000,000 rotate-left rounds with a masked accumulator | 17.3 ms | 18.0 ms | 16.7 ms | 16.4 ms | 136,704 bytes |
| mulhi | 50,000,000 multiply-high mixes with a loop-carried state | 64-75 ms | 68-79 ms | 65-95 ms | 67-77 ms | 137,216 bytes |
| abs | 50,000,000 magnitude-and-xorshift mixes with a loop-carried state | 84.9-94.2 ms | 84.9-93.7 ms | 85.0-88.3 ms | 86.0-91.7 ms | 136,704 bytes |
| sign | 50,000,000 three-way sign mixes with a loop-carried state | 109 ms | 126 ms | 112 ms | 102 ms | 137,216 bytes |
| min | 50,000,000 signed-minimum mixes with a loop-carried state | 103 ms | 100 ms | 102 ms | 100 ms | 136,704 bytes |
| max | 50,000,000 signed-maximum mixes with a loop-carried state | 89 ms | 96 ms | 90 ms | 109 ms | 136,704 bytes |
| clamp | 50,000,000 clamp-to-range mixes with a loop-carried state | 86 ms | 86 ms | 86 ms | 224 ms | 136,704 bytes |
| pow | 50,000,000 small powers with a loop-carried state | 333 ms | 795 ms | 784 ms | 898 ms | 136,704 bytes |
| gcd | 5,000,000 Euclidean GCD pairs with a loop-carried state | 296 ms | 294 ms | 302 ms | 272 ms | 136,704 bytes |
| lcm | 5,000,000 LCM pairs with a loop-carried state | 291 ms | 287 ms | 288 ms | 256 ms | 136,704 bytes |
| isqrt | 5,000,000 integer square roots | 17.6 ms | 18.3 ms | 19.4 ms | 24.4 ms | 136,704 bytes |
| rotr | 10,000,000 right-rotate rounds with a masked accumulator | 11.7 ms | 13.4 ms | 13.5 ms | 11.9 ms | 137,216 bytes |

The size column is the linked executable's image size. Every program carries the runtime
(argv arena, 64 KiB stdin state, printers, divide trap) and an 8 MiB stack reserve (ADR-068)
that costs nothing on disk, so most images share the same 136,704-byte base; the rest differ
from each other only in their `.text` and `.rdata` sizes.

`mulhi` is the 128-bit multiply-high case: one IMUL plus a move. In three pinned best-of-9 runs it led all three baselines.

`abs` is the magnitude case: one NEG plus one CMOVS. Wall-clock windows put it at parity with C (Cairn 84.9-94.2 ms against C 84.9-93.7) and within about four percent of C++ and Rust; the load-independent interleaved process-cycle runs put Cairn at about 198M median cycles against about 200M for C and C++ and 203-204M for Rust.

`sign` is the three-way sign case, lowered branchlessly. Two pinned 41-round cycle windows put Cairn at 258-260M median cycles against 268-271M for C and C++ (4.0-4.4 percent fewer) and 251-254M for Rust (3.0-3.3 percent more); wall clock was 108.9 ms against C 126.5, C++ 112.1 and Rust 102.2.

`min` is the signed-minimum case: one compare and one CMOVG. Two pinned 41-round cycle windows put Cairn at 196-200M median cycles against 202-208M for C and C++ (3.0-3.4 percent fewer) and 209-216M for Rust (6.1-6.4 percent fewer); wall-clock bests sat inside the band of all three twins.

`max` is the mirror case, one compare and one CMOVL. Two pinned 41-round cycle windows put Cairn at 196M median cycles against 202M for C and C++ (3.0-3.1 percent fewer) and 209M for Rust (6.0-6.1 percent fewer); wall clock favored Cairn against all three twins.

`clamp` is `min(max(x, lo), hi)` emitted directly in ten instructions. Two pinned 41-round cycle windows put Cairn at 200.0M median cycles against 202.4M for C and 202.5M for C++ (1.2 percent fewer, a tie against the band); wall-clock bests were 85.6 ms against C 85.7 and C++ 85.8. The Rust twin's `i64::max/min` lowered to two unpredictable branches (224.5 ms, 546M cycles); that number measures the std lowering, not a branch-free clamp.

`pow` is exponentiation by squaring, with a wrapping multiply, the exponent bit picked by CMOV. Two pinned 41-round cycle windows put Cairn at 0.93-0.97B median cycles against 1.78-1.81B for C, 1.80-1.82B for C++ and 1.81-1.83B for Rust (about 48-49 percent fewer); wall-clock bests were 332.9 ms against C 794.6, C++ 784.2 and Rust 898.0.

`gcd` takes the magnitudes with the in-place SAR-mask XOR-SUB chain (ADR-319) and then runs an unsigned Euclidean remainder loop. Two pinned 41-round cycle windows put Cairn at 748-750M median cycles against 777-779M for C and 775-776M for C++ (3.4-3.8 percent fewer), while Rust was 10-12 percent faster at 668-672M; wall-clock bests were 295.7 ms against C 293.7, C++ 302.0 and Rust 272.4.

`lcm` reuses the same magnitude and Euclidean steps, then divides one magnitude by the GCD and multiplies by the other. Two pinned 31-round cycle windows put Cairn at 733-744M median cycles against 764-783M for C (4.0-5.1 percent fewer) and 765-785M for C++ (4.1-5.3 percent fewer), while Rust was 8.8-10.1 percent faster at 666-684M; wall-clock bests were 291.1 ms against C 287.1, C++ 287.6 and Rust 255.7.

`isqrt` converts to double, takes SSE2 `sqrtsd`, truncates, and corrects by at most one in each direction branchlessly; a `PXOR xmm0, xmm0` before the conversion breaks the loop-carried SSE dependency (ADR-318). The first draft measured 76.4M median cycles against 36.6M for C (about 2.1x); after the PXOR fix, a fresh pinned window measured the best of 9 at 15.8 ms against C 16.7 (0.94 ratio), parity with C and ahead of C++ and Rust.

`rotr` mirrors `rotl` with one ROR, sharing the same rcx-first fast path and the same 63-bit count mask. A pinned 31-round cycle window put Cairn at 17.2M median cycles against 26.3M for C and C++ (34.8 percent fewer) and 21.6M for Rust (20.5 percent fewer); wall-clock bests were 11.7 ms against C 13.4, C++ 13.5 and Rust 11.9.

`popcount`, `clz`, `ctz` and `bswap` are the single-instruction bit cases (ADR-101 to
ADR-111, ADR-213): each lowers to one x86-64 instruction, with popcount emitted inline
rather than called. In this run each beats C by 25 to 91 percent and each is inside the
band of C++ and Rust except `popcount`, which beats them by 49 and 32 percent. `rotl`
lowers to one ROL (ADR-114), its hot loop shrank from 18 to 13 instructions (ADR-115,
ADR-116) and to 10 after single-read substitution (ADR-204), counted-loop duplication
(ADR-209) took it 6.6 percent lower, ADR-224 made the masked accumulator update in its
own register (4.2 to 5.1 percent fewer cycles), ADR-225 masks once per pair (neutral on
rotl because the variable rotate is the bottleneck but 5.8 percent fewer cycles on
bswap), ADR-226 and ADR-227 copy the short body eight times so the loop pays one test
per eight iterations, and ADR-232 shares the group's `i >> 3`: 7.75 instructions per
iteration instead of 9.5, about 19 percent fewer cycles than before ADR-232 and about 27
percent less than the loop that produced the table row. In this record's run rotl was 4
percent behind C and 6 percent behind Rust, both inside the band; after ADR-232 an
interleaved same-window run put it 19 percent ahead of Rust and 28 percent ahead of
C and C++. `binary_gcd` shifts two bits per test after
ADR-207 and here beats C, C++ and Rust by 22, 22 and 11 percent. `mandelbrot`'s inner loop
runs 19 instructions per iteration after the cqo division change (ADR-212), the same count
GCC emits.

This is the first record with no loss outside the 10 percent band against any baseline:
12 wins, 12 ties and no losses against C; 10 wins, 14 ties and no losses against C++; 15
wins, 9 ties and no losses against Rust. The harness's own strict lines (Cairn at least as
fast on every case) still name `mandelbrot`, `many_params` and `array_sum` against C,
`xorshift`, `mandelbrot` and `rotl` against C++, and `xorshift` and `rotl` against Rust,
but every one of those gaps is inside the band. `xorshift` sits at the ISA latency floor
(ADR-023) and `mandelbrot` at its recurrence (ADR-106); both need a different algorithm,
not another lowering tweak, and every remaining gap is argued from disassembly and paired
A/B runs rather than a single measurement. Every interleaved paired run so far returned `ALL WON`:
no case was slower than any baseline outside its identical-binary control band, and the
number of `faster` verdicts moves with the band width that each window produces.
`benchmarks/cycles.py` removes the window from the question entirely: it interleaves
each Cairn binary, a byte-identical copy of it and the C twin in one session and takes
each child's process cycle time (`QueryProcessCycleTime`), so host load cancels in the
ratios instead of distorting them. Its sweep of all 24 cases (21 interleaved rounds per
case, `--pin 9`) put 21 cases faster than C at the median and 3 ties inside the control
band (`xorshift` 0.999, `mandelbrot` 0.987, `argv_walk` 0.959), none slower. The largest
margins are `hex_io` at about 140x, `popcount` and `char_stream` at about 20x, and the
closest wins are `call_chain` at 0.938 and `fib30` at 0.898.
The twin-parity check (`cargo test --manifest-path rust/Cargo.toml --test twin_parity`)
rebuilds every benchmark with the Rust compiler and compares its stdout digest with
`parity/twin_expected.sha256`, which holds each C twin's total frozen once after all four
twins printed identical text, so a standing cannot be earned against a twin that computes
something else. `argv_walk` is excluded by design: its checksum folds its own build path, as
its source says.

Run-to-run spread is about 10 percent: use `python benchmarks/run_benchmarks.py --save --compare`
to append one JSONL record (including the ADR-069 quiet-window probe) and diff against the newest
saved record; a Cairn regression beyond the band exits nonzero. A run where any language's best
for a case jumps by more than half against a quiet record is refused instead of saved, because
the unchanged twins prove a disturbed window (ADR-208); a run is also refused when its own
quiet-window probe is loaded or drifts past 1.25 times the newest quiet record's probe (ADR-215).
`--pin CORE` pins the harness and every child it spawns to one CPU, so a busy machine still
yields usable best times. Cases are scored on
whole-process time; `--floors` prints a compute-adjusted diagnostic.

Three user-recorded project rules: after every change to `cairn/` code, run the full benchmark
suite and compare; every new language feature ships its own tests in the same change; every new
feature ships a C/C++/Rust benchmark twin in the same change.

What is *not* claimed: that Cairn beats optimising compilers in general. It claims a zero-cost
execution model on its subset, sub-second compiles (a generated 4,000-statement function
optimizes and links in about 30 ms of CPU after the ADR-230 to ADR-302 compile work,
and the largest benchmark sources build in about 10 ms), deterministic output, and a Rust
compiler with no dependency outside the standard library. That campaign (ADR-247 to ADR-302,
each entry detailed in `.aikit/decisions.md`) skips optimizer rebuilds when the shape they
serve is provably absent, borrows and streams instead of cloning through the lexer, parser
and emitter, packs AST nodes into their smallest recorded shape (Stmt: 272 to 176 bytes),
and builds the one-shot CLI process with thin LTO and panic=abort. Measured together against
the pre-series compiler, it takes about 81 to 88 percent off the compile
cycles of generated programs, with every golden output byte-identical.

### Goal: faster than C, C++ and Rust, measured per case

The owner's target is to beat the C, Rust and C++ twin on every committed case. Verdicts are
measured by `run_benchmarks.py` in one run per baseline:

```bash
python benchmarks/run_benchmarks.py           # table plus a "Goal: faster than ..." line
python benchmarks/run_benchmarks.py --json    # goal.faster_than_c / _cpp / _rust
python benchmarks/run_benchmarks.py --strict  # 0 won, 1 slower/errored, 2 no baseline
```

A verdict is `faster`, `tie`, `slower`, `unavailable` or `error`; `--strict` exits `2` only when no
baseline can be measured. `benchmarks/paired.py` is the authoritative wall-clock verdict and
`benchmarks/cycles.py` the authoritative load-independent one; both are described above.

## What's Inside

```text
cairn/
├── .aikit/
│   ├── cache/
│   │   ├── hygiene.json
│   │   └── knowledge_ast.json
│   ├── benchmark_history.jsonl
│   ├── codebase_map.md
│   ├── decisions.md
│   ├── guidelines.md
│   ├── media.json
│   ├── project.json
│   ├── reforge.json
│   ├── reforge.json.bak
│   ├── task_ledger.json
│   ├── task_ledger.json.bak
│   ├── task_ledger_archive.jsonl
│   └── task_ledger_archive.jsonl.bak
├── LICENSES/
│   └── LicenseRef-AL-1.1.txt
├── assets/
│   ├── logo.svg
│   └── social-preview.svg
├── benchmarks/
│   ├── __init__.py
│   ├── abs.c
│   ├── abs.cpp
│   ├── abs.crn
│   ├── abs.rs
│   ├── ackermann.c
│   ├── ackermann.cpp
│   ├── ackermann.crn
│   ├── ackermann.rs
│   ├── argv_walk.c
│   ├── argv_walk.cpp
│   ├── argv_walk.crn
│   ├── argv_walk.rs
│   ├── array_sum.c
│   ├── array_sum.cpp
│   ├── array_sum.crn
│   ├── array_sum.rs
│   ├── binary_gcd.c
│   ├── binary_gcd.cpp
│   ├── binary_gcd.crn
│   ├── binary_gcd.rs
│   ├── bswap.c
│   ├── bswap.cpp
│   ├── bswap.crn
│   ├── bswap.rs
│   ├── call_chain.c
│   ├── call_chain.cpp
│   ├── call_chain.crn
│   ├── call_chain.rs
│   ├── char_stream.c
│   ├── char_stream.cpp
│   ├── char_stream.crn
│   ├── char_stream.rs
│   ├── clz.c
│   ├── clz.cpp
│   ├── clz.crn
│   ├── clz.rs
│   ├── collatz.c
│   ├── collatz.cpp
│   ├── collatz.crn
│   ├── collatz.rs
│   ├── ctz.c
│   ├── ctz.cpp
│   ├── ctz.crn
│   ├── ctz.rs
│   ├── fib30.c
│   ├── fib30.cpp
│   ├── fib30.crn
│   ├── fib30.rs
│   ├── folded_math.c
│   ├── folded_math.cpp
│   ├── folded_math.crn
│   ├── folded_math.rs
│   ├── gcd.c
│   ├── gcd.cpp
│   ├── gcd.crn
│   ├── gcd.rs
│   ├── hex_io.c
│   ├── hex_io.cpp
│   ├── hex_io.crn
│   ├── hex_io.rs
│   ├── isqrt.c
│   ├── isqrt.cpp
│   ├── isqrt.crn
│   ├── isqrt.rs
│   ├── lcm.c
│   ├── lcm.cpp
│   ├── lcm.crn
│   ├── lcm.rs
│   ├── mandelbrot.c
│   ├── mandelbrot.cpp
│   ├── mandelbrot.crn
│   ├── mandelbrot.rs
│   ├── many_params.c
│   ├── many_params.cpp
│   ├── many_params.crn
│   ├── many_params.rs
│   ├── nqueens.c
│   ├── nqueens.cpp
│   ├── nqueens.crn
│   ├── nqueens.rs
│   ├── cycles.py
│   ├── paired.py
│   ├── popcount.c
│   ├── popcount.cpp
│   ├── popcount.crn
│   ├── popcount.rs
│   ├── pow.c
│   ├── pow.cpp
│   ├── pow.crn
│   ├── pow.rs
│   ├── primes.c
│   ├── primes.cpp
│   ├── primes.crn
│   ├── primes.rs
│   ├── rotl.c
│   ├── rotl.cpp
│   ├── rotl.crn
│   ├── rotl.rs
│   ├── rotr.c
│   ├── rotr.cpp
│   ├── rotr.crn
│   ├── rotr.rs
│   ├── clamp.c
│   ├── clamp.cpp
│   ├── clamp.crn
│   ├── clamp.rs
│   ├── max.c
│   ├── max.cpp
│   ├── max.crn
│   ├── max.rs
│   ├── min.c
│   ├── min.cpp
│   ├── min.crn
│   ├── min.rs
│   ├── mulhi.c
│   ├── mulhi.cpp
│   ├── mulhi.crn
│   ├── mulhi.rs
│   ├── run_benchmarks.py
│   ├── sieve.c
│   ├── sieve.cpp
│   ├── sieve.crn
│   ├── sieve.rs
│   ├── sign.c
│   ├── sign.cpp
│   ├── sign.crn
│   ├── sign.rs
│   ├── splitmix.c
│   ├── splitmix.cpp
│   ├── splitmix.crn
│   ├── splitmix.rs
│   ├── str_scan.c
│   ├── str_scan.cpp
│   ├── str_scan.crn
│   ├── str_scan.rs
│   ├── str_cmp.c
│   ├── str_cmp.cpp
│   ├── str_cmp.crn
│   ├── str_cmp.rs
│   ├── tak.c
│   ├── tak.cpp
│   ├── tak.crn
│   ├── tak.rs
│   ├── xorshift.c
│   ├── xorshift.cpp
│   ├── xorshift.crn
│   └── xorshift.rs
├── examples/
│   ├── alloy_probe/
│   │   ├── src/
│   │   │   └── main.al
│   │   ├── README.md
│   │   ├── alloy.toml
│   │   └── lowered.crn
│   ├── arithmetic.crn
│   ├── fib.crn
│   └── hello.crn
├── parity/
│   ├── specs/
│   │   ├── codegen/
│   │   │   ├── array.crn
│   │   │   ├── arrayfill.crn
│   │   │   ├── arraywrite.crn
│   │   │   ├── bigliteral.crn
│   │   │   ├── binary.crn
│   │   │   ├── callvar.crn
│   │   │   ├── delta.crn
│   │   │   ├── frame.crn
│   │   │   ├── if.crn
│   │   │   ├── mutual.crn
│   │   │   ├── simple_print.crn
│   │   │   ├── simple_return.crn
│   │   │   ├── simple_str.crn
│   │   │   ├── slot.crn
│   │   │   ├── usercall.crn
│   │   │   ├── vecrmw.crn
│   │   │   └── while.crn
│   │   ├── fold_calls.txt
│   │   ├── magic.txt
│   │   └── pe_basic.txt
│   ├── golden.sha256
│   └── twin_expected.sha256
├── rust/
│   ├── src/
│   │   ├── builder.rs
│   │   ├── capabilities.rs
│   │   ├── cli.rs
│   │   ├── codegen.rs
│   │   ├── codes.rs
│   │   ├── diagnostics.rs
│   │   ├── dump.rs
│   │   ├── generator.rs
│   │   ├── image.rs
│   │   ├── lexer.rs
│   │   ├── lib.rs
│   │   ├── listing.rs
│   │   ├── machine.rs
│   │   ├── main.rs
│   │   ├── optimize.rs
│   │   ├── parser.rs
│   │   ├── pe.rs
│   │   ├── pipeline.rs
│   │   ├── runtime.rs
│   │   ├── sema.rs
│   │   ├── spec.rs
│   │   ├── syntax.rs
│   │   ├── values.rs
│   │   ├── verify.rs
│   │   └── version.rs
│   ├── tests/
│   │   ├── all.rs
│   │   ├── common/
│   │   │   └── mod.rs
│   │   └── suite/
│   │       ├── mod.rs
│   │       ├── array_store.rs
│   │       ├── backend.rs
│   │       ├── cli_surface.rs
│   │       ├── differential.rs
│   │       ├── front_end.rs
│   │       ├── golden_parity.rs
│   │       ├── hoist_direct.rs
│   │       ├── leaf_pad.rs
│   │       ├── machine.rs
│   │       ├── optimize.rs
│   │       ├── runtime.rs
│   │       ├── sema.rs
│   │       ├── twin_parity.rs
│   │       ├── values.rs
│   │       └── vec_wide.rs
│   ├── Cargo.lock
│   └── Cargo.toml
├── .gitignore
├── COMMERCIAL.md
├── LICENSE
├── LLM_SYSTEM.md
├── README.md
├── REUSE.toml
├── SPEC.md
├── char_stream.old.exe
├── hex_io.old.exe
├── rust-toolchain.toml
└── xorshift.old.exe
```

<!-- aegean:brand-assets:start -->
## 🎨 Brand Assets

> **AI-Generated Brand Artwork.** The banner and logo are **AI-generated brand assets**. They are illustrative and may not literally depict every feature or the full project scope.
<!-- aegean:brand-assets:end -->

## 📜 License

Free for personal use under the Aegean License 1.1 (AL-1.1); see [LICENSE](LICENSE). Any commercial use needs the Aegean Commercial License 1.0 (ACL-1.0); see [COMMERCIAL.md](COMMERCIAL.md).