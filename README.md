# Cairn

<!-- aegean:media:start -->
<p align="center"><img src="assets/social-preview.svg" alt="Cairn social preview" width="100%"></p>
<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-2f9e44" alt="License"></a> <a href="https://github.com/AegeanWorks/AIKit"><img src="https://img.shields.io/badge/AIKit-integrated-6f42c1" alt="AIKit Integrated"></a></p>
<!-- aegean:media:end -->


An agent-first systems language with its own x86-64 backend. Cairn compiles straight to a
Windows PE executable: no C compiler, no assembler, no linker, no libc, no runtime library.

The design target is not "a language that looks friendly in a demo". It is a language an agent
can read, repair and predict without a reference in context: six scalar types
(`i64`, `f64`, `usize`, `u8`, `u32` and `u64`) with exactly one explicit bridge, one statement form per idea, a flat scope,
no implicit conversions, no undefined behaviour in the numeric semantics it does define, and
diagnostics that carry stable codes and a fix.

## Core values, each with the command that proves it

Six values decide every trade-off here; each is a record in `rust/src/values.rs` with its proving
command and test, published by `capabilities` and asserted by the suite.

| Value | What it means here | Prove it with |
|---|---|---|
| **No Dependency** | The Rust compiler uses only the standard library; a produced `.exe` needs 64-bit Windows and nothing else. | `cargo test --quiet --manifest-path rust/Cargo.toml` |
| **AI Compatible** | One JSON object describes the whole surface, and every failure is one object with a stable code. | `rust/target/release/cairn-rs.exe capabilities` |
| **Easily Understandable** | Six scalar types with one explicit bridge, one binding form per intent, one flat scope, no implicit conversion. | `rust/target/release/cairn-rs.exe capabilities` |
| **Almost Machine Language Like** | Source maps to emitted x86-64 bytes with no interpreter, GC or hidden runtime, readable label by label. | `rust/target/release/cairn-rs.exe listing examples/hello.crn` |
| **Verifiable** | An artifact is proved well formed from its bytes alone, and two builds are byte-identical. | `rust/target/release/cairn-rs.exe verify examples/hello.crn` |
| **Easily Problem Understood via Error Codes** | Every diagnostic code is registered, documented and published; a corrupt image names the invariant it broke. | `rust/target/release/cairn-rs.exe check broken.crn --json` |

## Specification

The language law is `SPEC.md` (with the §16 validity checklist), the agent card is
`LLM_SYSTEM.md`, and `examples/alloy_probe/` records the Alloy backend probe. If this README and
the machine sources disagree, `capabilities` wins.

## ⚡ 30-Second Cold-Start Quick Reference

- **Runtime Prerequisites**: Rust 1.70 or newer (pinned in `rust-toolchain.toml`) to build the
  compiler; no C toolchain, assembler, linker or crate is needed. The produced `.exe` needs
  64-bit Windows only.
- **Canonical Regression Shield Gate**:
  ```bash
  cargo build --release --quiet --manifest-path rust/Cargo.toml
  cargo test --quiet --manifest-path rust/Cargo.toml
  cargo test --quiet --manifest-path rust/Cargo.toml --test golden_parity
  ```
  (run from `projects/cairn`)
- **Budget Gates**: `scripts/arena_budget.py` fails when the walk's memory passes its budget,
  `scripts/speed_budget.py` when walk time or whole-library compile time does.
- **Compile and run something now** (under 10 seconds):
  ```bash
  rust/target/release/cairn-rs.exe run examples/hello.crn
  rust/target/release/cairn-rs.exe run examples/fib.crn
  rust/target/release/cairn-rs.exe build examples/hello.crn -o hello.exe
  rust/target/release/cairn-rs.exe build examples/hello.crn --target linux -o hello
  # the ELF64 image runs on a Linux x86-64 host and is verified under WSL
  rust/target/release/cairn-rs.exe build examples/hello.crn --cache target/cache
  rust/target/release/cairn-rs.exe build examples/hello.crn examples/fib.crn --jobs 2
  rust/target/release/cairn-rs.exe verify hello.exe
  rust/target/release/cairn-rs.exe listing examples/hello.crn
  rust/target/release/cairn-rs.exe capabilities
  rust/target/release/cairn-rs.exe certify
  rust/target/release/cairn-rs.exe fmt examples/hello.crn
  rust/target/release/cairn-rs.exe test my_tests.crn
  python benchmarks/run_benchmarks.py
  ```

### 🛠️ AIKit Commands (run from the AIKit folder)
| Role | Command |
|---|---|
| Status, task and gates | `aikit status cairn` |
| Phase 4: every gate | `aikit check cairn --strict` |
| Repair memory and map, then check | `aikit fix cairn` |
| Resume an interrupted task | `aikit resume cairn` |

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

- **Six scalar types**: `i64` (signed 64-bit integer), `f64` (IEEE-754 double), `usize`
  (64-bit non-negative index), `u8`/`u32`/`u64` (unsigned 8/32/64-bit storage); comparisons
  yield `0` or `1`. In 0.2.0 `usize` is backed by `i64`, so its range is
  `0..9223372036854775807` and a negative literal is `E3022`; `i64 as usize` and
  `usize as i64` are the identity. `u8` and `u32` are storage widths: arithmetic widens
  to `i64`, a cast truncates, an out-of-range literal is `E3023`, `[N]u8`/`[N]u32` use 1/4
  bytes per element; the frame span rounds up to an 8-byte slot. `u64` uses the
  i64/bit-pattern operators; `ucmp_lt/le/gt/ge`, `udiv`, `umod` and `ushr` are the unsigned ops. Integer
  literals take decimal, hex (`0xff`), octal (`0o777`) or binary (`0b1010`) form, with `_`
  separators between digits (`1_000_000`, `0b1010_1010`); a base prefix needs its first digit or
  the lexer reports `E1006`. Float literals take `1.5`, `2.0e-2` or `1e3` form, with `_`
  separators between digits (`1_000.5`); float arithmetic and comparisons follow C precedence.
  The only bridge is an explicit cast: `x as f64` rounds to nearest, `f as i64` truncates
  toward zero (NaN/out-of-range gives `i64.min`); mixing without a cast is E3019.
  Floats pass in the positional xmm registers (`f(a: i64, x: f64)` takes `x` in `xmm1`).
  Arrays come in all six element types: a `[N]i64` literal like `[1, 2, 3]`, an
  `[N]f64` literal like `[1.5, 2.0]`, an `[N]usize` literal like `[1, 2]`, and
  `[N]u8`/`[N]u32` literals like `[255, 0]` or `[4000000000]`; elements are packed
  at 1 or 4 bytes and the span rounds up to an 8-byte slot; `a[i]` reads and (in `var` arrays) writes one
  element, and casts bridge between them.
- **One binding form per intent**: `let` is immutable, `var` is assignable. No shadowing.
- **One function form**: `fn name(a: i64, b: i64) -> i64 { ... }`, up to sixteen parameters:
  four in registers, the rest on the caller's outgoing stack. An `[N]i64`, `[N]f64`, `[N]usize`, `[N]u8`, `[N]u32` or `[N]u64`
  parameter passes the caller array by reference: the callee's `a[i]` reads and writes the caller's
  elements, and the argument must be an array of `N` elements of the same type. `main` is
  the entry point, and its return value is the exit code.
- **Statements**: `let`, `var`, assignment, `if`/`else`, `while`, `for i in a..b` (or `a..=b`;
  the loop variable is loop-scoped and `continue` steps it), `match`, `return`, `break`,
  `continue`.
- **Outcome**: `Outcome` is predeclared (`Ok(i64)` and `Err(i64)`); construct it in a binding or
  with `return Ok(v);` / `return Err(c);` from an `Outcome` function, match it exhaustively, and
  propagate with `let x: i64 = call(...)?;` (an `Err` returns early). The three names are reserved.
- **Modules**: `mod name { ... }` registers members as `name::member`; `pub` makes a member visible
  outside, non-`pub` members are private to the module and its nested modules (E3051). Nested
  `mod` blocks give `a::b::member`; unqualified names resolve to the module first;
  duplicate or colliding module names are E3052. `mod name;` reads `name.crn` or
  `name/mod.crn` beside the source; `use path [as alias];` binds a member or module alias
  in this module and its nested modules (E3007/E3051/E3006).
- **Packages**: a `cairn.toml` beside the source declares `[package]` name/version and
  `[dependencies]` `name = { path = "relative/dir" }` (optional `version` pin). Each local
  dependency's `name.crn` (beside its own `cairn.toml`) becomes a top-level `mod name` block;
  transitive dependencies resolve deterministically; manifest or dependency errors are E2007.
- **Stdlib**: `lib/std` is a path-dependency package (`std`) of ordinary modules over the
  builtins: `std::scalar` (`max_of/min_of/clamp_of<T>`), `std::num` (`is_even`, `is_odd`,
  `div_floor`, `div_ceil`, `mod_floor`, `median3`, `percent_of`), `std::outcome` (`is_ok`,
  `unwrap_or`, `code_or`), `std::bytes` (`is_blank`, `trim_span_len`), `std::sync` (`lock_acquire`/`lock_release`
  spin lock) and `std::json` (`parse`/`stringify`/`get`/`has`/`len`/`val_at`/`as_*`/`from_*` —
  one tagged i64 word per JSON value, parse errors carry a byte offset, duplicate keys keep
  the last value, ADR-756). `lib/core.crn` is the self-hosted compiler core, separate from the stdlib.
- **Operators**, C precedence: `|| && | ^ & == != < <= > >= << >> + - * / %`, unary `- ! ~`.
- **Builtins**: `print(x)` writes the decimal form plus a newline and returns `x`;
  `print_char(c)` writes the low byte of `c`, `print_hex(x)` writes `x` in lowercase hex
  with no leading zeros (both no newline); both return their argument.
  `print_float(f)` writes `f` as six decimal places and a newline
  (`2.500000`); the sixth decimal rounds half away from zero. `sqrt(f)`, `floor(f)`,
  `ceil(f)`, `fabs(f)`, `ftrunc(f)`, `fround(f)`, `fmin(a, b)` and `fmax(a, b)` are SSE
  ops; `is_nan(f)` and `is_inf(f)` classify specials (1/0); `f64_bits` /
  `f64_from_bits` reinterpret raw bits. `str` is a scalar type (ADR-755): a string
  literal is a `str` value and `str_concat`, `str_from_bytes`, `str_from_i64`,
  `str_from_f64` and `str_slice` build arena strings; `str` and the other scalars
  never mix (E3054/E3055). `arena_mark()`/`arena_reset(m)` snapshot and
  reclaim the arena; `heap_alloc(n)` returns a zeroed checked `[]u8` from the OS heap
  (empty on refusal) and `heap_free(h)` frees it; `--check-heap` guards every block (double free, a smashed canary
  or a foreign block, and use after free each trap with a named kind; the always-on `E3053` lint warns when a
  `heap_free` block provably does not trace to a `heap_alloc` in the same function); `buf_len`/`buf_clear` and `map_len`/`map_del` inspect or reset
  `Buf` and `Map` entries; `mem_set`/`mem_copy`/`mem_cmp` are checked byte-slice memory ops; `parse_i64`/`is_i64` parse and validate signed decimal `[]u8`
  slices; `parse_hex`/`is_hex` and `parse_f64`/`is_f64` parse and validate hexadecimal and decimal float `[]u8` slices; `eprint_str(s)` writes a byte slice to stderr; `stdin_read_all()`/`stdin_read_line()` read stdin into the arena; `fs_write`/`fs_append`/`fs_read`/`fs_size`/`fs_mtime`/`fs_exists`/`fs_is_dir`/`fs_is_file`/`fs_copy`/`fs_remove`/`fs_mkdir`/`fs_rmdir`/`fs_rename`/`fs_cwd`/`fs_chdir`/`fs_temp_dir`
  do file and directory I/O; `proc_run(cmd)`/`proc_pid()` run subprocesses and query PID; `env_get`/`env_set`/`env_unset` manage environment variables;
  `rand_u64()`/`rand_range(lo, hi)` return OS randomness; `hash_fnv64(s)`/`hash_crc32(s)`/`hash_crc32c(s)` hash byte slices; `hash_sha256(s)`/`hash_sha256_hex(s)` return the 32-byte SHA-256 digest or 64 lowercase hex characters; `hash_sha1(s)`/`hash_sha1_hex(s)` return the 20-byte SHA-1 digest or 40 lowercase hex characters; `hash_sha512(s)`/`hash_sha512_hex(s)` and `hash_sha384(s)`/`hash_sha384_hex(s)` return the 64-byte/48-byte digests or their 128/96 lowercase hex characters; `hash_sha224(s)`/`hash_sha224_hex(s)` return the 28-byte SHA-224 digest or 56 lowercase hex characters; `hash_sha512_256(s)`/`hash_sha512_256_hex(s)` return the 32-byte SHA-512/256 digest or 64 lowercase hex characters; `hash_hmac_sha256(key, msg)`/`hash_hmac_sha256_hex(key, msg)`, `hash_hmac_sha1(key, msg)`/`hash_hmac_sha1_hex(key, msg)`, `hash_hmac_sha512(key, msg)`/`hash_hmac_sha512_hex(key, msg)`, and `hash_hmac_sha384(key, msg)`/`hash_hmac_sha384_hex(key, msg)` compute keyed HMAC digests; `hash_adler32(s)`/`hash_djb2(s)`/`hash_sdbm(s)` provide classic checksums; `hex_encode`/`hex_decode`/`base64_encode`/`base64_decode`/`base64url_encode`/`base64url_encode_unpadded`/`base64url_decode`/`url_encode`/`url_decode`/`bytes_form_encode`/`bytes_form_decode` encode and decode hex, RFC 4648 Base64 (standard and URL-safe), RFC 3986 percent-encoding, and application/x-www-form-urlencoded values; `path_join`/`path_ext`/`path_basename`/`path_dirname`/`path_stem`/`path_without_ext`/`path_is_absolute`/`path_normalize` assemble, inspect, classify, and normalize paths; `arg_slice(i)` returns CLI arguments as byte slices; `map_key_at`/`map_val_at` iterate `Map` entries; `buf_push_str`/`buf_push_i64`/`buf_push_hex`/`buf_push_f64`/`buf_push_f64_le`/`buf_push_f64_be`/`buf_push_f32_le`/`buf_push_f32_be`/`buf_push_repeat`/`buf_push_u16_le`/`buf_push_u16_be`/`buf_push_u32_le`/`buf_push_i64_le`/`buf_push_u32_be`/`buf_push_i64_be`/`buf_set_u16_le`/`buf_set_u32_le`/`buf_set_u16_be`/`buf_set_u32_be`/`buf_set_u64_le`/`buf_set_u64_be`/`buf_set_f32_le`/`buf_set_f32_be`/`buf_set_f64_le`/`buf_set_f64_be`/`buf_pop`/`buf_truncate`/`print_bytes`/`slice_eq`/`bytes_cmp`/`bytes_eq_ignore_case`/`bytes_is_ascii`/`bytes_is_digits`/`bytes_is_alpha`/`bytes_is_alnum`/`bytes_is_printable_ascii`/`bytes_rotate_left`/`bytes_rotate_right`/`bytes_pad_left`/`bytes_pad_right`/`bytes_center`/`bytes_strip_prefix`/`bytes_strip_suffix`/`bytes_before`/`bytes_after`/`bytes_before_last`/`bytes_after_last`/`bytes_utf8_valid`/`bytes_utf8_len`/`bytes_utf8_codepoint_at`/`bytes_utf8_next`/`bytes_utf8_byte_len`/`bytes_utf8_encode`/`bytes_utf16le_valid`/`bytes_utf16le_len`/`bytes_utf16le_encode`/`bytes_utf16le_decode`/`bytes_utf16be_valid`/`bytes_utf16be_len`/`bytes_utf16be_encode`/`bytes_utf16be_decode`/`bytes_has_bom`/`bytes_strip_bom`/`bytes_utf8_with_bom`/`bytes_utf16le_encode_bom`/`bytes_utf16be_encode_bom`/`bytes_utf16_decode_auto`/`bytes_utf32le_valid`/`bytes_utf32le_len`/`bytes_utf32le_encode`/`bytes_utf32le_decode`/`bytes_utf32be_valid`/`bytes_utf32be_len`/`bytes_utf32be_encode`/`bytes_utf32be_decode`/`bytes_utf32le_encode_bom`/`bytes_utf32be_encode_bom`/`bytes_utf32_decode_auto`/`bytes_read_u16_le`/`bytes_read_u16_be`/`bytes_read_u32_le`/`bytes_read_i64_le`/`bytes_read_f64_le`/`bytes_read_f64_be`/`bytes_read_f32_le`/`bytes_read_f32_be`/`bytes_read_u32_be`/`bytes_read_i64_be`/`bytes_write_u32_le`/`bytes_write_i64_le`/`bytes_write_u16_le`/`bytes_write_u16_be`/`bytes_write_u32_be`/`bytes_write_i64_be`/`bytes_write_f64_le`/`bytes_write_f64_be`/`bytes_write_f32_le`/`bytes_write_f32_be`/`bytes_find`/`bytes_rfind`/`bytes_contains`/`bytes_count`/`bytes_replace`/`bytes_rfind_nocase`/`bytes_contains_nocase`/`bytes_count_nocase`/`bytes_replace_nocase`/`bytes_repeat`/`bytes_reverse`/`bytes_trim`/`bytes_trim_left`/`bytes_trim_right`/`bytes_trim_chars`/`bytes_trim_left_chars`/`bytes_trim_right_chars`/`bytes_escape_regex`/`bytes_unescape_regex`/`bytes_chomp`/`bytes_split_whitespace`/`bytes_word_count`/`bytes_starts_with`/`bytes_starts_with_nocase`/`bytes_ends_with`/`bytes_ends_with_nocase`/`bytes_find_nocase`/`bytes_strip_prefix_nocase`/`bytes_count_byte`/`bytes_to_lower`/`bytes_to_upper`/`bytes_swap_case`/`bytes_capitalize`/`bytes_title_case`/`bytes_json_escape`/`bytes_json_unescape`/`bytes_html_escape`/`bytes_html_unescape`/`bytes_c_escape`/`bytes_c_unescape`/`bytes_form_encode`/`bytes_form_decode`/`bytes_csv_escape`/`bytes_csv_unescape`/`bytes_between`/`bytes_repeat_byte`/`bytes_glob_match`/`bytes_xor_bytes`/`bytes_utf8_truncate`/`bytes_shell_quote`/`bytes_shell_unquote`/`bytes_rot13`/`bytes_decapitalize`/`bytes_squeeze_whitespace`/`bytes_last_line`/`bytes_starts_with_any`/`bytes_ends_with_any`/`bytes_contains_any`/`bytes_count_any`/`bytes_reverse_words`/`bytes_levenshtein`/`bytes_longest_run`/`bytes_utf8_substr`/`bytes_utf8_find`/`bytes_utf8_byte_index`/`bytes_squeeze`/`bytes_remove_byte`/`bytes_lstrip_byte`/`bytes_rstrip_byte`/`bytes_trim_byte`/`bytes_split_char`/`bytes_split_char_count`/`bytes_common_prefix`/`bytes_common_suffix`/`bytes_contains_byte`/`bytes_chr`/`bytes_rchr`/`bytes_sub`/`bytes_concat`/`bytes_hexdump`/`bytes_line_count`/`bytes_line`/`bytes_index_of_from` operate on byte slices and buffers; `time_ms()`/`epoch_ms()`/`sleep_ms(ms)` provide monotonic/UTC clocks and sleep.
  `popcount(x)`, `clz(x)` and `ctz(x)` count set, leading-zero and trailing-zero bits of `x`'s
  unsigned 64-bit reading (64 for zero); `bswap(x)` reverses its eight bytes; `rotl(x, n)`
  and `rotr(x, n)` rotate left and right (the count masks to 63).
  `abs(x)` returns the magnitude of `x`; `abs(i64.min)` wraps back to `i64.min`.
  `sign(x)` answers -1, 0 or 1 by the sign of `x`.
  `min(a, b)` returns the signed smaller of `a` and `b`.
  `max(a, b)` returns the signed larger of `a` and `b`.
  `clamp(x, lo, hi)` bounds `x` to `[lo, hi]`; when `lo > hi`, `hi` wins.
  `str_eq(a, b)` answers 1 for identical NUL-terminated texts, else 0.
  `str_cmp(a, b)` orders two NUL-terminated texts lexicographically: -1, 0 or 1.
  `gcd`/`lcm` are the non-negative gcd/lcm of the magnitudes.
  `pow(b, e)` is `b^e`; a negative `e` answers 0.
  `isqrt(x)` is the floor square root (negative answers 0).
  `str_chr(text, byte)`/`str_rchr(text, byte)` answer a byte's first/last index or -1 (a
  zero `byte` answers the length); `str_str(text, sub)` is a substring's index (empty `sub`
  gives 0); `str_starts_with`/`str_ends_with` answer 1 on a match.
  `saturating_add`/`sub`/`mul`/`div` clamp
  at the i64 bounds (a zero divisor answers 0, `i64.min` / -1 answers `i64.max`);
  `saturating_abs(i64.min)` answers `i64.max`.
  `abs_diff(a, b)` is `|a - b|` unsigned.
  mulhi(a, b) is the signed high 64 bits of `a*b`.
  `ucmp_lt/le/gt/ge(a, b)` order unsigned 64-bit values; `udiv`/`umod` are unsigned
  division and remainder; `ushr(a, n)` is a logical right shift.
  Input: `argc()` is the token count including the program path; `arg_byte(i, j)` is argument `i`'s byte `j` (quotes stripped, -1 past the token); `read_char()` is the next stdin byte or -1 at
  EOF.
  Strings: `"text"` is a NUL-terminated literal in `.rodata`; `print_str(s)` writes it
  raw and returns `s`; `str_len(s)` is its byte count; `str_byte(s, j)` is
  byte `j`, or -1 out of bounds.
  Control: `exit(code)` ends the process (statement only, never a value).
- **Comments & imports**: `//` to the end of the line; top-level `import "relative/path.crn";`
  includes sibling or library `.crn` files with diamond dedup and cycle detection.

Defined semantics a C programmer would look up:

| Question | Cairn's answer |
|---|---|
| Integer overflow | Wraps two's complement; no undefined behaviour |
| Division by zero | Trap: stderr names file:line and kind, exit code 3 |
| Runtime trap message | `cairn: runtime error at <file>:<line>: <kind>` on stderr after flushing stdout; exit 3 |
| Trap backtrace (ADR-747) | `--debug-info` on `build`/`run` records a shadow call stack; a trap prints `  at <fn> (<file>:<line>)` per live call, innermost first; skips folding/inlining |
| Atomics (ADR-745) | `atomic_load/store/add/swap/cas(s, offset, ...)` on an aligned 8-byte word of a `[]u8` slice; previous value; traps exit 3 |
| Threads (ADR-746) | `thread_spawn(entry, arg)` starts `fn(i64) -> i64` entry(arg) (Windows `CreateThread`, Linux `clone`), answers a handle; `thread_join` waits, frees, returns its result (-1 invalid) |
| Extern callbacks (ADR-757) | A `fn`-typed extern parameter takes a function reference (signature mismatch E3049); the value is a generated trampoline that saves the Win64 non-volatile registers, calls the Cairn body and restores them, so `qsort` or a C DLL calls back into Cairn from any Win64 frame |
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
| E1005 | Float literal malformed or out of range |
| E1006 | Integer literal base prefix without a digit of its base |
| E2001 | Grammar expected a specific token |
| E2002 | Unknown type |
| E2003 | Assignment target is not a name |
| E2004 | Expression statement with no effect |
| E2005 | For range missing `..` or `..=` |
| E2006 | Expression nests too deeply |
| E2007 | Package manifest or dependency error |
| E3001 | Duplicate function |
| E3003 | Unknown function |
| E3004 | Wrong argument count |
| E3005 | Assignment to an immutable binding |
| E3006 | Duplicate binding or parameter |
| E3007 | Undeclared name |
| E3008 | `break`/`continue` outside a loop |
| E3009 | Function can finish without returning |
| E3010 | More than sixteen parameters |
| E3011 | Missing or ill-formed `main` |
| E3012 | Builtin redefined or used as a value |
| E3013 | `exit(...)` used inside an expression instead of as a statement |
| E3014 | Array declaration, size range, or initializer literal length mismatch |
| E3015 | Indexed a scalar instead of an array |
| E3016 | A whole array used as a value instead of an indexed element |
| E3017 | Static index literal outside `0 .. N-1`; dynamic out-of-range indices trap with exit 3 |
| E3018 | A call argument does not match an array parameter's element count or kind |
| E3019 | `i64` and `f64` mixed without a cast, or an operator with no `f64` form |
| E3020 | A float value where `i64` is required (or the reverse) |
| E3022 | A negative value initializes or is stored into an unsigned type |
| E3023 | An integer literal does not fit the declared unsigned width |
| E3024 | A struct field cannot initialize a binding |
| E3025 | Struct name collides with a type, function or builtin |
| E3026 | Duplicate struct field |
| E3027 | Struct field type is not a scalar, f64, slice or aggregate |
| E3028 | Struct initializer or constructor does not match a struct |
| E3029 | Field access or assignment needs a struct binding and field |
| E3031 | Enum name, variant name or payload type conflict |
| E3033 | Enum match or initializer error |
| E3034 | Variant belongs to another enum |
| E3036 | Aggregate literal must be bound before use |
| E3037 | Aggregate return exceeds four words |
| E3038 | Aggregate return value is not a binding or call |
| E3039 | Constant declaration or assignment error |
| E3040 | Constant table used as a scalar or written |
| E3041 | Aggregate assigned from a mismatched value |
| E3042 | Extern declaration, name or call error |
| E3043 | Aggregate argument passed to a pointer parameter |
| E3044 | Propagation operator outside a binding initializer |
| E3045 | Propagation needs a function returning Outcome |
| E3046 | Propagation operand is not an Outcome value |
| E3047 | Binding initialized with propagation is not i64 |
| E3048 | Struct pointer argument needs a matching struct binding |
| E3049 | Function value signature or type mismatch |
| E3050 | Generic parameter inference or misuse |
| E3051 | Declaration is private to its module |
| E3052 | Module is declared twice or collides with another declaration |
| E3053 | `heap_free` block provably does not trace to a `heap_alloc` in this function (warning) |
| E3054 | `str` value used where another type is required |
| E3055 | scalar value used where `str` is required |
| E4001 | Linker could not build the image for the target |

`E1002` and `E3002` are reserved and must not be reused.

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

Exit codes: `0` success, `1` compile error or program failed to start, `2`
bad command line or unreadable input. `cairn-rs run` forwards the program's own exit code.

## Machine-checkable surface

Core values are commands and tests, not prose an agent trusts:

```bash
rust/target/release/cairn-rs.exe capabilities   # every accepted form, limit, exit code and diagnostic
rust/target/release/cairn-rs.exe verify build.exe      # structural proof of a built PE, nothing executed
rust/target/release/cairn-rs.exe verify source.crn     # the same checks on a source compiled in memory
rust/target/release/cairn-rs.exe listing source.crn    # exact .text bytes grouped by label
rust/target/release/cairn-rs.exe listing source.crn --no-optimize  # the unoptimised lowering
cargo test --quiet --manifest-path rust/Cargo.toml   # std-only Rust test suite
aikit check cairn --strict   # every project gate on a clean tree
```

- `capabilities.rs` builds its object from compiler constants, so tests catch drift.
- `codes.rs` is the registry: tests assert every emitted code is registered and
  documented here and by `capabilities`.
- `verify.rs` is pure over bytes and reports `V####` codes; `backend.rs` tests show broken
  signatures and sections by code.
- `listing.rs` prints the `.text` bytes grouped by owning label.
- `rust/Cargo.toml` has no dependencies; `values.rs` enforces it.

## How the compiler works

```text
source.crn
   │  lexer.rs        tokens, one integer type, ASCII only
   │  parser.rs       recursive descent, C operator precedence
   │  sema.rs         names, slots, mutability, arity, return paths
   │  optimize.rs     constant folding, neutral operands, dead branches
   │  generator.rs    x86-64, first six slots in callee-saved registers
   │  runtime.rs      printers and the trap reporter as machine code
   │  pe.rs           section layout, fixups, PE32+ headers, imports
   ▼
program.exe
```

The backend is a byte emitter: `machine.rs` writes the encodings, `pe.rs` the image; imports
are `GetStdHandle`, `WriteFile` and `ExitProcess` through a writer-built table. Timestamps are
zero: identical sources give identical bytes (tested).

## The optimiser

`optimize.rs` runs after sema and before codegen. It is conservative: a rewrite happens only
when the result is byte-for-byte what the machine computes.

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

`--no-optimize` skips the pass on `build`, `run` and the benchmark harness
(`python benchmarks/run_benchmarks.py --no-optimize`). `check --json` reports the
folding rewrite count in `folded`. `--debug-info` records a shadow call stack and
prints frames on a trap; it skips folding and inlining and `build` writes a
`<output>.cairn-debug` line map. `package new NAME [--dir DIR] [--force]` scaffolds a
package; `package list [PATH]` prints name, version and the dependency closure (ADR-749).
`cairn-rs lsp` serves the language server protocol over stdin/stdout: full-text
document sync, the check pipeline's diagnostics per open or changed document and a
full-document formatting edit; `shutdown` then `exit` ends the session with exit 0
(ADR-750).

Measured effect on the constant-heavy benchmark, same source, nine runs each:

| Build | Best wall clock | Instructions per iteration |
|---|---|---|
| `--no-optimize` | 65.1 ms | one move and one operation per source operator |
| default | 18.0 ms | one in-place update per source statement |

On code with nothing to fold the pass is neutral: `xorshift`'s loop body is a serial chain of
shifts and xors over a live value, so there is no constant to remove.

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

These are backend rewrites, not language changes: `--no-optimize` skips only the folding pass,
and the differential test runs both build modes against the same expected output.
`rust/tests/suite/float_ops.rs` pins the f64 surface in both build modes: literals, arithmetic,
comparisons, casts, xmm arguments, float returns, `print_float`, and every refused mixing shape.
`differential.rs` generates seeded random programs, computes what SPEC §7 says they print, and
reduces a mismatch to a small failing program; `--test differential -- --ignored` runs a
1,000-program sweep (ADR-223).

## Performance, measured and honestly bounded

Cairn emits direct machine code with no interpreter loop or GC; only dynamic fixed-array and slice indices are bounds-checked (a counted loop's proven `a[i]` is elided, ADR-733; a guard-bounded decrement loop's `a[j]`/`a[j + K]` too, ADR-752). The
generated code is one instruction per operation; the first six slots stay in registers.
`benchmarks/run_benchmarks.py` reproduces every number below, adding baseline columns when a C,
C++ or Rust compiler is on `PATH`.

Measured on Windows x86-64 with the Rust release compiler against MinGW GCC/G++ 16.2.0 (`-O2`)
and rustc 1.100.0 (pc-windows-gnu): the newest clean `.aikit/benchmark_history.jsonl` record
(`86b54cd`, pre-ADR-362), pinned to one CPU, nine rounds, best kept, null device.
Runs drift ~10 percent: a smaller gap is a tie; a 10 ms case is mostly spawn:

| Case | Work | Cairn | C | C++ | Rust | Cairn image |
|---|---|---|---|---|---|---|
| `xorshift` | 200,000,000 serial xorshift steps | 268.32 ms | 269.38 ms | 268.86 ms | 272.18 ms | 136,704 bytes |
| `fib30` | 2,692,537 recursive calls | 9.89 ms | 9.85 ms | 9.86 ms | 11.97 ms | 146,944 bytes |
| `folded_math` | 20,000,000 bit-mixed constant additions | 17.53 ms | 17.92 ms | 18.09 ms | 19.37 ms | 136,704 bytes |
| `collatz` | 1,000,000 probes of the `3k+1` map, 131,434,272 steps | 90.0 ms | 142.1 ms | 142.45 ms | 131.33 ms | 136,704 bytes |
| `ackermann` | `A(3,9)`, about 25 million calls | 10.21 ms | 12.42 ms | 15.32 ms | 45.21 ms | 137,216 bytes |
| `nqueens` | N=12 bitmask backtracking, 14,200 solutions | 17.44 ms | 21.35 ms | 21.33 ms | 17.84 ms | 137,728 bytes |
| `binary_gcd` | 1,000,000 Stein-GCD pairs | 120.29 ms | 154.15 ms | 154.09 ms | 130.94 ms | 137,728 bytes |
| `call_chain` | 20,000,000 three-argument hot-path calls | 30.43 ms | 31.52 ms | 32.16 ms | 67.19 ms | 136,704 bytes |
| `tak` | Takeuchi `tak(18,12,6)`, 63,609 three-argument calls | 8.6 ms | 8.7 ms | 8.91 ms | 10.31 ms | 136,704 bytes |
| `primes` | trial division over 2..300000 | 17.42 ms | 23.37 ms | 23.1 ms | 19.43 ms | 137,216 bytes |
| `mandelbrot` | four 960x540 frames, 2^21 fixed point | 11.35 ms | 10.78 ms | 11.14 ms | 12.63 ms | 137,216 bytes |
| `mandelbrot_f` | four 960x540 frames in IEEE-754 f64 (historical; 86b54cd) | 137.25 ms | 38.83 ms | 38.06 ms | 39.47 ms | 137,728 bytes |
| `splitmix` | 100,000,000 splitmix64 mixes, 64-bit wrap | 75.25 ms | 85.67 ms | 85.57 ms | 97.13 ms | 136,704 bytes |
| `hex_io` | 400,000 hex-format-then-print values | 12.56 ms | 981.07 ms | 314.97 ms | 304.65 ms | 136,704 bytes |
| `many_params` | 10,000,000 six-argument mix calls under an `argc`-derived bound | 11.8 ms | 12.11 ms | 14.37 ms | 13.57 ms | 136,704 bytes |
| `argv_walk` | 12.8M data-dependent `arg_byte` reads steering the walk | 19.58 ms | 19.46 ms | 19.44 ms | 22.65 ms | 136,704 bytes |
| `char_stream` | 4 MiB piped through `read_char()`, summed | 10.27 ms | 70.67 ms | 70.76 ms | 14.47 ms | 136,704 bytes |
| `str_scan` | 200 passes x 66-byte NUL-terminated scan, 12.8M reads | 12.26 ms | 12.53 ms | 12.65 ms | 30.32 ms | 136,704 bytes |
| `array_sum` | 65536 elements: fill, 100 read-modify-write passes, one summation pass | 9.07 ms | 9.54 ms | 9.61 ms | 10.88 ms | 137,216 bytes |
| `sieve` | Eratosthenes sieve over 0..65536, 6,542 primes, nested `a[j]` stores | 8.49 ms | 8.96 ms | 9.16 ms | 10.25 ms | 136,704 bytes |
| `popcount` | 10,000,000 derived values, set-bit count summed | 12.69 ms | 149.59 ms | 23.31 ms | 17.7 ms | 136,704 bytes |
| `clz` | 10,000,000 derived values, leading-zero count summed | 11.41 ms | 28.03 ms | 13.27 ms | 13.83 ms | 137,216 bytes |
| `ctz` | 10,000,000 derived values, trailing-zero count summed | 11.14 ms | 17.14 ms | 13.38 ms | 13.15 ms | 137,216 bytes |
| `bswap` | 10,000,000 byte-swapped values, summed | 12.19 ms | 38.64 ms | 14.02 ms | 13.91 ms | 137,216 bytes |
| `rotl` | 10,000,000 rotate-left rounds with a masked accumulator | 12.41 ms | 15.27 ms | 15.25 ms | 13.97 ms | 137,216 bytes |
| mulhi | 50,000,000 multiply-high mixes with a loop-carried state | 62.74 ms | 64.2 ms | 64.25 ms | 64.51 ms | 137,216 bytes |
| abs | 50,000,000 magnitude-and-xorshift mixes with a loop-carried state | 75.97 ms | 76.14 ms | 76.21 ms | 77.78 ms | 136,704 bytes |
| sign | 50,000,000 three-way sign mixes with a loop-carried state | 98.66 ms | 101.62 ms | 101.37 ms | 94.28 ms | 136,704 bytes |
| min | 50,000,000 signed-minimum mixes with a loop-carried state | 77.73 ms | 78.2 ms | 78.13 ms | 80.72 ms | 136,704 bytes |
| max | 50,000,000 signed-maximum mixes with a loop-carried state | 77.62 ms | 78.17 ms | 78.25 ms | 81.18 ms | 136,704 bytes |
| clamp | 50,000,000 clamp-to-range mixes with a loop-carried state | 79.13 ms | 78.23 ms | 78.55 ms | 200.88 ms | 136,704 bytes |
| pow | 50,000,000 small powers with a loop-carried state | 267.06 ms | 530.73 ms | 533.05 ms | 528.29 ms | 136,704 bytes |
| gcd | 5,000,000 Euclidean GCD pairs with a loop-carried state | 272.09 ms | 281.31 ms | 279.85 ms | 245.17 ms | 136,704 bytes |
| lcm | 5,000,000 LCM pairs with a loop-carried state | 275.65 ms | 285.61 ms | 287.04 ms | 249.29 ms | 136,704 bytes |
| isqrt | 5,000,000 integer square roots | 17.33 ms | 19.31 ms | 19.15 ms | 25.65 ms | 136,704 bytes |
| rotr | 10,000,000 right-rotate rounds with a masked accumulator | 15.12 ms | 15.56 ms | 15.57 ms | 14.18 ms | 136,704 bytes |

The size column is the historical 86b54cd image size; current images are mostly 4,096-4,608
bytes (fib30 14,336). Every program carries the runtime and the 8 MiB stack reserve (ADR-068).

`mulhi` is one IMUL plus a move; it led all three baselines in best-of-9 runs.

`abs` is one NEG plus one CMOVS: ~198M median cycles vs 200M C/C++ (wall parity), 203-204M Rust.

`sign` is branchless. Pinned 41-round: 258-260M median cycles vs 268-271M C/C++ (4.0-4.4% fewer) and 251-254M Rust (3.0-3.3% more).

`min`/`max` are one compare plus one CMOV each (CMOVG/CMOVL). Pinned 41-round: 196-200M median cycles vs 202-208M C/C++ (3.0-3.4% fewer) and 209-216M Rust (6.0-6.4% fewer), wall clock in band.

`clamp` is `min(max(x, lo), hi)` emitted directly: a literal or register-home bound loads straight into the compare register, so the twin's call site is two `mov`-home/`cmp`/`cmov` triples, the shape gcc emits for inlined `min64(max64(x, lo), hi)` (ADR-335). A 7-round interleaved cycle run puts Cairn at 0.960x the C median (0.941x at the minimum); the Rust twin's `i64::max/min` still lowers to two unpredictable branches, which measures the std lowering, not a branch-free clamp.

`pow` is exponentiation by squaring, wrapping multiply, exponent bit picked by CMOV. Pinned 41-round: 0.93-0.97B median cycles vs 1.78-1.81B C, 1.80-1.82B C++, 1.81-1.83B Rust (~48-49% fewer); wall clock 332.9 ms vs 784-898.

`gcd` takes the magnitudes with the SAR-mask XOR-SUB chain (ADR-319) and runs an unsigned Euclidean remainder loop. When an argument is provably non-negative (a literal, a value masked by one, or a sum of such) the abs chain drops, and operands proven under 2^32 divide in 32 bits; full-range operands narrow dynamically, probing `(x | y) >> 32` with a dead register each iteration, a remainder staying below its divisor (ADR-370). Interleaved windows put the gcd twin at 282.1 ms against 282.6 for Rust - parity, from a measured 10-12 percent deficit - and the lcm twin, which reuses the same steps and probes its single-shot quotient too, at 289.7 against 291.5, from 8.8-10.1.

`isqrt` converts to double, takes SSE2 `sqrtsd`, truncates and corrects at most one branchlessly; `PXOR xmm0, xmm0` clears the low half before `cvtsi2sd`.

`rotr` mirrors `rotl` with one ROR (same rcx-first path, same 63-bit mask). Pinned 31-round: 17.2M cycles vs 26.3M C/C++ (34.8% fewer), 21.6M Rust (20.5% fewer).

`popcount`, `clz`, `ctz` and `bswap` are the single-instruction bit cases (ADR-101 to
ADR-111, ADR-213): each lowers to one x86-64 instruction, with popcount emitted inline
rather than called. In this run each beats C by 25 to 91 percent and each is inside the
band of C++ and Rust except `popcount`, which beats them by 49 and 32 percent. `rotl`
lowers to one ROL (ADR-114); successive loop, masking and unrolling passes (ADR-115,
ADR-116, ADR-204, ADR-209, ADR-224 through ADR-232) brought it to 7.75 instructions per
iteration instead of 9.5, about 27 percent fewer cycles than the table-row loop. In this
record's run rotl was 4 percent behind C and 6 percent behind Rust (inside the band);
after ADR-232 an interleaved run put it 19 percent ahead of Rust and 28 percent ahead of
C and C++. `binary_gcd` shifts two bits per test after ADR-207 and beats C, C++ and Rust
by 22, 22 and 11 percent. `mandelbrot`'s inner loop runs 19 instructions per iteration
after the cqo division change (ADR-212), the same count GCC emits.

The 86b54cd record has no loss outside the 10 percent band: C 12 wins, 12 ties; C++ 10 wins,
14 ties; Rust 15 wins, 9 ties. `xorshift` sits at the ISA latency floor (ADR-023) and
`mandelbrot` at its recurrence (ADR-106); both need a different algorithm, not a
lowering tweak. The paired runs (ADR-343, re-run after ADR-347 through ADR-351) returned
`ALL WON` against C and C++, 21 wins each. Later codegen superseded the old Rust
verdicts: the full paired run reads `str_chr` at 0.227x Rust (Cairn faster), while its
disturbed window flags `farray` 3.497x against the cycle sweep's 0.998x, so the cycle
harness is the C authority. `benchmarks/cycles.py` removes the window: it interleaves
each Cairn binary, a byte-identical copy and the C twin in one session and takes each
child's cycle time (`QueryProcessCycleTime`), so host load cancels in the ratios. A
current 47-case sweep put 35 cases faster than C at the median and 12 ties inside the
control band, with no case slower: `str_scan` read 1.093x over 21 rounds and 0.990x when
re-measured over 31 (`abs_diff` 1.037x; ADR-614, ADR-623). `mandelbrot_f` reads 1.026x C
at the cycle median (a tie, ADR-362). The twin-parity check (`--test twin_parity`) compares
every benchmark's stdout digest with `parity/twin_expected.sha256`; `argv_walk` is excluded,
its checksum folding its build path.

Run-to-run spread is about 10 percent: `run_benchmarks.py --save --compare` appends one
JSONL record and diffs against the newest; a regression beyond the band exits nonzero, and a
disturbed window is refused (ADR-208, ADR-215). `--pin CORE` pins parent and children to one
CPU; `--floors` prints a compute-adjusted diagnostic.

Rules: after every `cairn/` code change run the benchmark suite and compare; every language
feature ships tests and a C/C++/Rust twin in the same change.

What is *not* claimed: that Cairn beats optimising compilers in general. It claims a zero-cost
execution model on its subset, sub-second compiles (a generated 4,000-statement function
compiles in ~30 ms of CPU; the largest benchmark source ~10 ms), deterministic output, and a
Rust compiler with no dependency outside the standard library. The compile campaign (ADR-247
to ADR-302) skips optimizer rebuilds when their shape is provably absent, borrows and streams
instead of cloning, packs AST nodes tighter (Stmt 272->176 B), and builds the
one-shot CLI with thin LTO and panic=abort - about 81 to 88 percent off compile cycles, every
golden output byte-identical.

### Goal: faster than C, C++ and Rust, measured per case

The owner's target: beat the C, Rust and C++ twin on every committed case. Verdicts are
measured by `run_benchmarks.py`, one run per baseline:

```bash
python benchmarks/run_benchmarks.py           # table plus a "Goal: faster than ..." line
python benchmarks/run_benchmarks.py --json    # goal.faster_than_c / _cpp / _rust
python benchmarks/run_benchmarks.py --strict  # 0 won, 1 slower/errored, 2 no baseline
```

A verdict is `faster`, `tie`, `slower`, `unavailable` or `error`. `paired.py` (wall clock) and
`cycles.py` (load independent) are the authoritative verdicts, described above.

## What's Inside

```text
cairn/
├── .aikit/
│   ├── benchmark_history.jsonl
│   ├── codebase_map.md
│   ├── decisions.md
│   ├── guidelines.md
│   ├── language-readiness-plan.md
│   ├── limits-plan.md
│   ├── media.json
│   ├── project.json
│   ├── proper-language-plan.md
│   ├── reforge.json
│   ├── task_ledger.json
│   └── task_ledger_archive.jsonl
├── .github/
│   ├── dependabot.yml
│   └── workflows/
│       └── rust-quality.yml
├── LICENSES/
│   └── Apache-2.0.txt
├── assets/
│   ├── logo.svg
│   └── social-preview.svg
├── benchmarks/
│   ├── __init__.py
│   ├── abs.c
│   ├── abs.cpp
│   ├── abs.crn
│   ├── abs.rs
│   ├── abs_diff.c
│   ├── abs_diff.cpp
│   ├── abs_diff.crn
│   ├── abs_diff.rs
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
│   ├── farray.c
│   ├── farray.cpp
│   ├── farray.crn
│   ├── farray.rs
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
│   ├── mandelbrot_f.c
│   ├── mandelbrot_f.cpp
│   ├── mandelbrot_f.crn
│   ├── mandelbrot_f.rs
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
│   ├── quicksort.c
│   ├── quicksort.cpp
│   ├── quicksort.crn
│   ├── quicksort.rs
│   ├── sieve.c
│   ├── sieve.cpp
│   ├── sieve.crn
│   ├── sieve.rs
│   ├── sort.c
│   ├── sort.cpp
│   ├── sort.crn
│   ├── sort.rs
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
│   ├── str_chr.c
│   ├── str_chr.cpp
│   ├── str_chr.crn
│   ├── str_chr.rs
│   ├── str_str.c
│   ├── str_str.cpp
│   ├── str_str.crn
│   ├── str_str.rs
│   ├── str_len.c
│   ├── str_len.cpp
│   ├── str_len.crn
│   ├── str_len.rs
│   ├── cminmax.c
│   ├── cminmax.cpp
│   ├── cminmax.crn
│   ├── cminmax.rs
│   ├── cmath.c
│   ├── cmath.cpp
│   ├── cmath.crn
│   ├── cmath.rs
│   ├── cbits.c
│   ├── cbits.cpp
│   ├── cbits.crn
│   ├── cbits.rs
│   ├── tak.c
│   ├── tak.cpp
│   ├── tak.crn
│   ├── tak.rs
│   ├── xorshift.c
│   ├── xorshift.cpp
│   ├── xorshift.crn
│   └── xorshift.rs
├── bootstrap/
│   ├── manifest.json
│   ├── manifest.schema.json
│   └── README.md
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
│   │   ├── cache.rs
│   │   ├── capabilities.rs
│   │   ├── certify.rs
│   │   ├── cli.rs
│   │   ├── codegen.rs
│   │   ├── codes.rs
│   │   ├── debug_map.rs
│   │   ├── diagnostics.rs
│   │   ├── dump.rs
│   │   ├── elf.rs
│   │   ├── format.rs
│   │   ├── generator.rs
│   │   ├── image.rs
│   │   ├── lexer.rs
│   │   ├── lib.rs
│   │   ├── listing.rs
│   │   ├── lsp.rs
│   │   ├── machine.rs
│   │   ├── main.rs
│   │   ├── manifest.rs
│   │   ├── optimize.rs
│   │   ├── package.rs
│   │   ├── parser.rs
│   │   ├── parallel.rs
│   │   ├── pe.rs
│   │   ├── pipeline.rs
│   │   ├── runtime.rs
│   │   ├── sema.rs
│   │   ├── spec.rs
│   │   ├── syntax.rs
│   │   ├── target.rs
│   │   ├── testrunner.rs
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
│   │       ├── atomics.rs
│   │       ├── backend.rs
│   │       ├── backtrace.rs
│   │       ├── builtin_ranges.rs
│   │       ├── bootstrap.rs
│   │       ├── cache.rs
│   │       ├── certificate.rs
│   │       ├── cli_surface.rs
│   │       ├── differential.rs
│   │       ├── elf.rs
│   │       ├── docs.rs
│   │       ├── float_ops.rs
│   │       ├── format.rs
│   │       ├── front_end.rs
│   │       ├── functions.rs
│   │       ├── generics.rs
│   │       ├── golden_parity.rs
│   │       ├── heap_check.rs
│   │       ├── json.rs
│   │       ├── hoist_direct.rs
│   │       ├── leaf_pad.rs
│   │       ├── literals.rs
│   │       ├── strings.rs
│   │       ├── lsp.rs
│   │       ├── machine.rs
│   │       ├── modules.rs
│   │       ├── optimize.rs
│   │       ├── packages.rs
│   │       ├── parallel.rs
│   │       ├── runtime.rs
│   │       ├── sema.rs
│   │       ├── aggregates.rs
│   │       ├── arena.rs
│   │       ├── compiler_shape.rs
│   │       ├── consts.rs
│   │       ├── externs.rs
│   │       ├── core.rs
│   │       ├── layout.rs
│   │       ├── slices.rs
│   │       ├── stdlib.rs
│   │       ├── test_runner.rs
│   │       ├── threads.rs
│   │       ├── traps.rs
│   │       ├── twin_parity.rs
│   │       ├── values.rs
│   │       ├── vec_wide.rs
│   │       └── widths.rs
│   ├── Cargo.lock
│   └── Cargo.toml
├── lib/
│   ├── std/
│   │   ├── bytes.crn
│   │   ├── cairn.toml
│   │   ├── num.crn
│   │   ├── json.crn
│   │   ├── outcome.crn
│   │   ├── scalar.crn
│   │   ├── std.crn
│   │   └── sync.crn
│   └── core.crn
├── scripts/
│   ├── arena_budget.py
│   ├── c3_smoke.py
│   ├── parse_stmt_differential.py
│   ├── seed-manifest.ps1
│   └── speed_budget.py
├── .gitignore
├── deny.toml
├── LICENSE
├── LLM_SYSTEM.md
├── README.md
├── REUSE.toml
├── SPEC.md
└── rust-toolchain.toml
```

<!-- aegean:brand-assets:start -->
## 🎨 Brand Assets

> **AI-Generated Brand Artwork.** The banner and logo are **AI-generated brand assets**. They are illustrative and may not literally depict every feature or the full project scope.
<!-- aegean:brand-assets:end -->

## 📜 License

Licensed under the Apache License, Version 2.0; see [LICENSE](LICENSE).