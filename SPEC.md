# Cairn Language Specification

Version: cairn/0.2 (compiler 0.2.0) — 2026-12-08
Status: language law for agents and the compiler. Read with `LLM_SYSTEM.md`.

Attribution: the document shape (numbered law, compressed system card,
validity checklist, canonical package) follows the practice of Alloy
(`https://github.com/pryzmatpl/Alloy` SPEC §§12, 14, 16). No Alloy
sentence is copied here. Alloy section numbers are cited only where a
deliberate divergence is recorded. Alloy has no license file at the
checked revision, so this file is original text under Cairn's own license.

Precedence: if this file and the machine sources disagree, the sources win
in this order: emitted bytes, `rust/target/release/cairn-rs.exe capabilities`,
`rust/src/codes.rs` plus `README.md`, then this file. Stage 4 of the adopting
task re-verifies every claim below against those sources.

## 1. Design axioms

1. Six scalar types: `i64`, `f64`, `usize`, `u8`, `u32` and `u64`. `i64` is a signed
   64-bit integer, `f64` an IEEE-754 double, `usize` the 64-bit non-negative index type,
   `u8` an 8-bit unsigned byte, `u32` a 32-bit unsigned value and `u64` a 64-bit unsigned
   value; comparisons yield `0` or `1`.
   Arrays are homogeneous collections of one declared element type, `[N]i64`, `[N]f64`,
   `[N]usize`, `[N]u8`, `[N]u32` or `[N]u64` (§5.2, §6.4). The only bridge between the
   scalar types is an explicit cast, `expr as T` (§6.1). In 0.2.0 `usize` is backed by
   `i64`, so its range is `0..9223372036854775807`; the unsigned widths are storage types
   whose arithmetic widens to `i64`, whose casts truncate, and whose literals are
   range-checked (`E3022`/`E3023`). `u64` holds the full `0..18446744073709551615` range;
   because its operators use the i64/bit-pattern path in 0.2.0, unsigned comparison,
   division, remainder and logical shift are the explicit `ucmp_*`, `udiv`, `umod` and
   `ushr` builtins.
2. One binding form per intent: `let` is immutable, `var` is assignable. No shadowing.
3. One scope: flat and function-wide. A name declared in any block is visible after it.
4. One function form: `fn name(a: T, ...) -> R`, where a type is a scalar (`i64`,
   `f64`, `usize`, `u8`, `u32` or `u64`), an array `[N]T`, a slice `[]T`, a struct or
   an enum. At most sixteen parameters; aggregate returns of up to four slots ride the
   return registers, wider ones write through a hidden destination pointer (ADR-732).
5. One effect family: the builtins published by `capabilities.builtins` (§10). They
   cover printers, input, strings and bytes, slices, files, processes, clocks, hashing,
   encoding, floats and the arena; printers write to stdout. Each returns its argument
   (or the value it answered) unless it is `exit`, which returns to no one.
6. No hidden behaviour: integer overflow wraps, integer division by zero traps, `f64`
   follows IEEE-754, and every frame slot reads as `0` on entry.
7. No toolchain: the compiler is Rust standard library only and emits a Windows PE32+
   console executable (the default) or a Linux ELF64 executable (`--target linux`); the
   artifact needs nothing else.

## 2. Lexical grammar

```
comment      ::= "//" ~[\n]*
ident        ::= [A-Za-z_][A-Za-z0-9_]*        (ASCII only)
int          ::= "0" ("x" hexdigits | "o" octdigits | "b" bindigits) | digits
digits       ::= [0-9] ([0-9] | "_" [0-9])*      (an int must fit in i64)
hexdigits    ::= hexdig (hexdig | "_" hexdig)*
octdigits    ::= [0-7] ([0-7] | "_" [0-7])*
bindigits    ::= [01] ([01] | "_" [01])*
hexdig       ::= [0-9A-Fa-f]
float        ::= digits "." digits [exponent] | digits exponent
                                                  (decimal base only, finite)
exponent     ::= ("e" | "E") ["+" | "-"] digits
str          ::= "\"" { char | escape } "\""       (NUL-terminated at the boundary)
keyword      ::= fn | let | var | if | else | while | for | in | as | return | break | continue | true | false
               | struct | enum | match | const | extern | mod | pub | use
symbol       ::= "..=" | ".." | "=>" | "->" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "<<" | ">>"
               | "(" | ")" | "{" | "}" | "," | ":" | ";" | "=" | "+" | "-" | "*" | "/" | "%"
               | "<" | ">" | "!" | "&" | "|" | "^" | "~" | "." | "?"
```

Whitespace separates tokens. Anything else is `E1001`. An integer above
`9223372036854775808` is `E1003`. A malformed float, or one outside the finite `f64`
range, is `E1005`. A base prefix (`0x`, `0o`, `0b`, lowercase only) must be followed by
at least one digit of its base, or it is `E1006` (`0x`, `0x_`, `0b2`, `0o8`); a `_`
must sit between two digits of its literal's base, and a stray one ends the literal
(`1__0` is the integer `1` followed by a parse error). The spelling never changes
a value: `0x10`, `0o20` and `0b10000` are the same integer, and separators fold away
(`1_000.5` is the float `1000.5`). A prefixed integer never continues into a float
(`0x10.5` splits into the integer `16` and a parse error). A float needs digits on
both sides of the dot (`1.5`, not `.5` or
`1.`); `1e3` is a float, while `2e` is the integer `2` followed by the name `e`. `9223372036854775808` itself lexes so that
unary minus can spell `i64.min` (bare `-9223372036854775808` or parenthesised
`-(9223372036854775808)`), and is `E1003` anywhere else. `true` is `1`,
`false` is `0`.

## 3. Compilation units

A program is one `.crn` text file holding top-level `fn`, `struct`, `enum`,
`const`, `extern` and `mod` items. A top-level line of the form
`import "relative/path.crn";` includes that file once before parsing: includes are
diamond-deduplicated and cycle-checked (`E2001`), and the included text shares the
program namespace. An inline `mod name { ... }` block registers its functions,
constants, structs, enums, externs and nested `mod` blocks under `name::member`,
usable as `name::member` (ADR-739).

A member marked `pub` is the module's public surface: `pub fn`, `pub const`,
`pub struct`, `pub enum`, `pub extern`, `pub mod`. A member without `pub` is private
to its defining module and the modules nested in it; using it from anywhere else is
`E3051`. A private nested module hides its public members too. Top-level declarations
are always visible program-wide, and `pub` there is accepted as a no-op. A `mod`
block inside a `mod` block registers under `outer::inner::` (`a::b::member`). Inside a
module an unqualified member name (call, type, constructor, variant, `match` arm,
constant, constant table or a relative `inner::member` path) resolves to the enclosing
module first, then to outer modules, then to top-level names. A module path declared
twice, or colliding with another declaration of the same name, is `E3052`.

A line `mod name;` (optionally `pub mod name;`, any indentation) names a file module
(ADR-740): before parsing, the directive is replaced by an inline `mod name { ... }`
block holding the text of `name.crn`, or `name/mod.crn` when the flat file does not
exist, resolved beside the file that holds the directive. A file module may sit inside an
inline `mod` body (a nested file module) and its own file may declare further `mod name;`
directives relative to itself. A missing file or a cycle of module files is `E2001`.
Spans inside a module file report the including path, like `import`.

A line `use path::to::member [as alias];` at top level or inside a `mod` body (ADR-740)
binds `alias` (or the last path segment) to that member or module path in the current
module and the modules nested in it; the bound name is usable in the declarations that
follow the `use` in the file. A module target makes `alias` a module prefix (`use geo as
g;` allows `g::Point` and `g::sum(p)`); a member target of any kind (function, constant,
constant table, struct, enum, variant) is usable unqualified. The target must be declared
(`E3007`) and visible from the using module (`E3051`); a bound name declared twice by
`use`s of the same module, or colliding with a declaration of that module, is `E3006`.
A local binding shadows a member alias in value position; a qualified path prefix cannot
be shadowed. `use` does not propagate to parents or siblings, and `pub use` re-exports
are not supported (`E2001`).

A package is a directory carrying `cairn.toml` beside its sources (ADR-741). The manifest
is a strict TOML subset: `[package]` with `name = "pkg"` and `version = "0.1.0"`, and an
optional `[dependencies]` table whose entries read `name = { path = "relative/dir" }` or
`name = { path = "relative/dir", version = "0.1.0" }` (`#` starts a comment; no other
section or key is accepted). A manifest beside the main source names the program's own
package and its local path dependencies. Each dependency directory carries its own
`cairn.toml`, whose `[package]` name must equal the dependency key (and match the
optional version pin), and its root source `<name>.crn` beside that manifest. Dependencies
resolve deterministically and dependency-first: a dependency's own dependencies come
before it, declaration order breaks ties, and each directory is resolved once by canonical
path; duplicate dependency names with different paths and dependency cycles are `E2007`.
Before parsing, each dependency root source is expanded (its `import` and `mod name;`
directives resolve relative to that file) and wrapped as a top-level `mod <name> { ... }`
block placed before the main source: its `pub` members are usable as `<name>::member` or
through `use <name>::member;`, its non-`pub` members stay private (`E3051`), and a
dependency name colliding with a local `mod` is `E3052`. A dependency is an ordinary
module in the program's scope chain (top-level declarations of the including package are
visible inside it) and does not inherit the including package's `use` aliases. A
malformed manifest, a missing dependency directory, manifest or root source, a name or
version mismatch, an ambiguous duplicate path or a cycle is `E2007`. Local path
dependencies only: there is no registry and no network fetching. There is no conditional
compilation.

## 4. Types

The scalar types are `i64` (signed 64-bit integer), `f64` (IEEE-754 double), `usize`
(the 64-bit non-negative index type), `u8` (8-bit unsigned byte), `u32` (32-bit
unsigned value), `u64` (64-bit unsigned value) and `str` (ADR-755). Any other scalar
type name is `E2002`. A `str` value is an `i64` handle to an immutable,
NUL-terminated byte string: a string literal (`.rdata` bytes, always valid) or an
arena string built by `str_concat`, `str_from_bytes`, `str_from_i64`, `str_from_f64`
or `str_slice` (valid until the enclosing `arena_reset`; strings are never freed and
are not heap objects). `str` names a scalar wherever scalars are accepted: locals,
parameters, returns, struct fields, enum payloads, arrays `[N]str` and slices
`[]str`. `str` and the other scalars never mix implicitly: a `str` where another
type is required is `E3054`, a scalar where `str` is required is `E3055`; there is
and the only crossing is the explicit `expr as str` / `str as i64` identity reinterpret (ADR-756's handle bridge: the word is unchanged, and a word that is not a real handle makes later string reads undefined). String comparison goes through `str_eq`/`str_cmp` (the operators
take no `str`), constants stay integer-only, and byte data keeps `b"..."` `[]u8`
slices. Besides the scalars the type surface is: arrays `[N]T` (homogeneous,
`T` one of the seven scalar types, §5.2), checked slices `[]T`, structs
`struct Name { field: T, ... }` and enums `enum Name { Variant, Variant(T, ...) }`
(§10). The one predeclared type is the enum `Outcome { Ok(i64), Err(i64) }` (§6.5):
`Outcome`, `Ok` and `Err` are reserved names (`E3031` or `E3025` if declared). No
classes, interfaces, pointers (besides the `extern` pointer forms), closures, or
`Result`. A function type `fn(T, ...) -> R` (§6.6) names a scalar
function value: zero to four scalar parameters and a scalar return. A generic function
`fn name<T, ...>(...) -> T` (§6.7) is a monomorphised template over scalar type
parameters. `i64` and `f64` never mix implicitly: an `i64` where `f64` is
expected, or the reverse, is `E3020`; an operator with no form for the operand type is
`E3019`. The unsigned widths are integer types accepted where an integer is expected in
0.2.0; arithmetic widens them to `i64`, an explicit cast truncates, and a literal out of
range is `E3022` (negative) or `E3023` (too large). `expr as T` is the only explicit
conversion (§6.1).

## 5. Declarations

### 5.1 Functions

```
fn name(a: i64, b: f64) -> f64 { block }   // or usize in any position
fn name<T>(a: T, b: T) -> T { block }      // a generic template (§6.7)
```

- The keyword is always `fn`. A parameter or return type names a scalar (`i64`, `f64`,
  `usize`, `u8`, `u32` or `u64`), an array `[N]T`, a slice `[]T`, a struct or an enum,
  a function value type `fn(T, ...) -> R` (§6.6), or, inside a generic function, one of
  its type parameters `T` (§6.7).
- Every function declares a return type (`-> T`), and every path through its body ends in
  `return expr;` of that declared type, else `E3009`, `E3020`, `E3022` or `E3023`. An
  aggregate return of up to four slots moves one word per slot in the return registers;
  a wider aggregate return (more than four slots) passes a hidden destination pointer as
  argument word 0 and writes its slots through it (ADR-732, which retires `E3037`). The
  returned value must be a binding, a call returning that type, or (for an enum) a
  variant constructor (`E3038`).
- At most sixteen parameters (`E3010`); the first four ride their positional register
  (`rcx`, `rdx`, `r8`, `r9` for integers; `xmm0`..`xmm3` for floats at the same position)
  and the rest in the caller's 8-byte outgoing stack slots. Parameters are mutable slots.
  An `[N]i64`, `[N]f64`, `[N]usize`, `[N]u8`, `[N]u32` or `[N]u64` parameter passes the
  caller's array by reference.
- Redefining any §10 builtin is `E3012`. Duplicating a function is `E3001`.
- `fn main() -> i64` with no parameters is the entry point (`E3011` when missing or ill-formed). Its return value is the process exit code.

### 5.2 Bindings

```
let x: i64 = expr;
var y: f64 = expr;
let n: usize = expr;
let byte: u8 = expr;
let word: u32 = expr;
let hash: u64 = expr;
var a: [N]i64 = [v; N];
var b: [N]f64 = [e0, e1, ...];
var c: [N]usize = [e0, e1, ...];
var d: [N]u8 = [e0, e1, ...];
```

- Every binding names its scalar type (`i64`, `f64`, `usize`, `u8`, `u32` or `u64`), has
  an initializer of that type (`E3020` otherwise), and gets one frame slot. A `usize`,
  `u8`, `u32` or `u64` initializer is range-checked: negative is `E3022`, too large is
  `E3023` (or `E1003` beyond the 64-bit literal), and a non-literal value must already
  have the declared width. In 0.2.0
  `usize` is backed by `i64`.
- `let` cannot be assigned after init (`E3005`). `var` can.
- An array binding declares `[N]i64`, `[N]f64`, `[N]usize`, `[N]u8`, `[N]u32` or `[N]u64`
  with a literal initializer: `[v; N]`
  fills N elements with one literal, `[e0, e1, ...]` lists them in evaluation order
  every element once. N is 1..65536 (`E3014`); a fill or aggregate must match N exactly
  (`E3014`), and every element must match the declared element type (`E3020`). An empty
  `[v; 0]` or literal is refused the same way. The elements are packed: element `i` sits
  at the span's lowest address plus `i * size_of(T)`, where `size_of` is 1 for `u8`, 4 for
  `u32` and 8 for `i64`, `f64`, `usize` and `u64`. The span occupies
  `ceil(N * size_of(T) / 8)` frame slots, so `[16]u8` takes two slots, `[4]u32` two slots
  and `[N]i64` N slots.
- A whole-array use as a value is `E3016`. An `[N]T` parameter passes a reference and
  must receive an array of exactly N elements of the same type (`E3018`); return types
  stay scalar (`E2002` refuses an array there).
- A name already declared in the function cannot be redeclared (`E3006`), including parameters. There is no shadowing.
- Reading an undeclared name is `E3007`. A builtin's bare name is never a value (`E3012`): every
  use is a call.

## 6. Expressions and statements

### 6.1 Operators (loosest to tightest)

```
||  &&  |  ^  &  == !=  < <= > >=  << >>  + -  * / %
unary - ! ~
cast  expr as T
```

Comparison yields `0` or `1` and is usable as an integer or a condition. `&&`
and `||` require `i64` operands and short-circuit to `0` or `1`. Evaluation is
left to right; a `print` inside an argument list runs in argument order.

`expr as T` binds tighter than every binary operator and may chain; `T` is `i64`,
`f64`, `usize`, `u8`, `u32` or `u64` (any other name is `E2002`). It is the only explicit
conversion: `i64 as f64`, `usize as f64`, `u8 as f64` and `u32 as f64` round to the
nearest representable double; `f64 as i64` truncates toward zero (NaN or an out-of-range
magnitude answers `i64.min`); `f64 as u8` and `f64 as u32` truncate and then mask;
`i64 as usize` and `usize as i64` are the identity in 0.2.0; `as u8` keeps the low
eight bits, `as u32` keeps the low 32 bits and `as u64` preserves all 64 bits. The integer operators
`% & | ^ ~ << >>` have no `f64` form (`E3019`); `f64` arithmetic is `+ - * /`
with IEEE-754 results, and `f64 / 0.0` is infinity or NaN, never a trap.

### 6.2 Calls

```
name(arg, ...)
print(x)
```

- A call names a declared `fn` or one of the builtins (`§10`).
- Arity must match exactly (`E3004`); unknown callees are `E3003`.
- Every argument must match its parameter's type exactly (`E3019`/`E3020`). A float
  argument rides the `xmm` register of its parameter position.
- Statement position accepts only an assignment (to a name or a struct field `p.x`), a call, or a `match`; any other bare expression is `E2004`. Assigning to a non-name is `E2003`; a field assignment outside a struct binding is `E3029`.

### 6.3 Control

```
if expr { } else if expr { } else { }
while expr { }
for ident in expr ".." expr { }
for ident in expr "..=" expr { }
match expr { Variant(x) => { } ... }
break;  continue;
return expr;
{ block }
```

`match value { Variant(a, b) => { ... } ... }` is a statement that matches an enum
binding exhaustively: one arm per variant of that enum, an optional parenthesised
binding list for the variant's payload slots (immutable aliases, all or none), and a
block body. A missing, duplicate or foreign variant is `E3033`; a wildcard arm does
not exist. There are no exceptions. `break`/`continue` outside `while` or `for` is
`E3008`. An `if` condition that is a comparison branches directly; `!cond`
flips the branch. Every condition and every `for` bound is `i64`; a float there
is `E3020`, and the counted loop variable is always `i64`.

A `for` declares one scoped, mutable loop variable: the start bound is
evaluated once in the enclosing scope, the end bound is re-evaluated before
every test like C, `..` excludes and `..=` includes it, `continue` still
steps the counter, and a name the loop variable shares with an existing
binding resumes that binding after the loop (`E3006` still refuses shadowing
inside the body). The loop lowers to `var` + `while` before optimisation;
code generation never sees a `for`.

### 6.4 Arrays

```
a[i]           read element i
a[i] = expr;   store into element i
```

- `a` is an array binding; indexing a scalar is `E3015`. Indices nest: `a[a[0]]` is legal;
  array literals may not nest inside one another, and an element is not assignable
  through anything but a plain `a[i] =` statement.
- A literal index outside `0 .. N-1` is `E3017` at analysis time. A dynamic index is
  checked at run time against `N` with one unsigned comparison: a negative value or a
  value at least `N` traps with exit code 3 (stderr names the file and line, §7) before
  anything is read or written. In range, the index is scaled and
  added to the element span's lowest displacement, so element `i` sits at the same frame
  slot a static analysis would name. The check covers every fixed array, constant table
  and `[N]T` parameter, and the vectorised and packed loop rewrites either prove the
  index in bounds or fall back to the checked form. The step is 1 byte for `[N]u8`,
  4 for `[N]u32` and 8 otherwise; an `f64` element moves through `xmm0`.
- A counted loop proves `a[i]` in bounds without a runtime check (ADR-733): `while i < N`
  with `N` a positive literal, `i` non-negative on loop entry, every assignment to `i` in
  the body a `i = i + k` raise by a non-negative literal `k`, and no nested loop assigning
  `i`. Inside the body `i` lies in `0 .. N-1`, so when `N` is at most the array's element
  count the check for the plain index `a[i]` is not emitted, and a
  literal shift of a proven counter (`a[i + 1]`) inherits the shifted fact the same way (ADR-752).
- A guarded decrement loop proves its own indices (ADR-752): `while j >= L && ...` with
  `L` a non-negative literal as the first conjunct, `j` carrying an entry fact (a seed
  like `j = i - k` from a proven `i`), and every assignment to `j` in the body a
  `j = j - k` lower by a non-negative literal `k` with no nested loop assigning `j`. The
  guard's short-circuit branch runs before every later conjunct and before the body, so
  `j` lies in `L .. entry-upper` there and in `L-k .. entry-upper` after the loop; the
  plain and literal-shifted indices `a[j]` and `a[j + K]` in the later conjuncts, the
  body and the post-loop store are elided. Any shape outside both proofs - a missing or
  non-first guard, a raise or double write of the counter, a variable step, a branch
  that resets it, or a bound past the array - keeps the check.
- A static element store writes its frame slot directly. A dynamic one writes through
  the scaled address; when the value is a literal or a name already in a register, that
  write is one memory-operand instruction, and otherwise the element address is parked
  in a frame scratch slot so the value's own calls and register use cannot clobber it.
  Evaluation order is index, then value.

### 6.5 Outcome and propagation

`Outcome`, `Ok` and `Err` are predeclared (§4). An `Outcome` is a two-slot enum value
(tag `0` Ok, tag `1` Err) whose payload is one `i64`. `Ok(v)` and `Err(c)` construct it
in a binding (`let r: Outcome = Ok(v);`) or directly in a `return` of a function whose
return type is that enum (`return Ok(v);`, `return Err(c);`); a variant of another enum
is `E3034`, a variant returned where its enum is not the return type is `E3038`, and a
wrong payload count or type is `E3033` or `E3020`.

`expr?` propagates. It is valid only as the whole initializer of an `i64` binding in a
function returning `Outcome` (`let x: i64 = call(...)?;`). The operand must be a call
returning `Outcome` or a binding of `Outcome` (`E3046`). When the tag is Ok the binding
takes the payload; otherwise the enclosing function returns that same `Err` outcome at
once, preserving its code. A misplaced `?` is `E3044`, a function that does not return
`Outcome` is `E3045`, and a binding of another type is `E3047`. `?` is postfix and binds
tighter than every operator, `as` included.

### 6.6 Function values

A function value type is written `fn(T, ...) -> R` in a local, parameter or return type
position (ADR-737): zero to four parameters, each one of the six scalar types, and a
scalar return. It occupies one word and holds the address of a function's code.

A named user function of that shape used in value position is a function value:
`let f: fn(i64) -> i64 = double;` stores its address, and `f` may be passed to a
function (`apply(double, 5)` for `fn apply(f: fn(i64) -> i64, x: i64) -> i64`) or
returned (`fn pick(k: i64) -> fn(i64) -> i64 { if k == 0 { return double; } return triple; }`).
Calling through a `fn`-typed binding or parameter uses the ordinary call syntax `f(args)`;
argument count is `E3004` and an `i64`/`f64` argument mismatch is `E3020`. Assigning,
passing, returning or calling with a different signature is `E3049`, as is using any
function that cannot be a value (a slice, aggregate, array or pointer parameter or return,
more than four parameters, an `extern`, or a builtin). A `fn` parameter's positional
argument register and an `f64` argument's `xmm` register follow the direct-call convention;
the callee returns its result in `rax` or `xmm0`. There are no closures, no captures, no
function values in struct fields or enum payloads, and no operations on a function value
other than storing, copying, comparing (as a word address) and calling it.

### 6.7 Generic functions

A function declaration may take a non-empty type parameter list after its name:
`fn max_of<T>(a: T, b: T) -> T { if a > b { return a; } return b; }` (ADR-738). Each
type parameter is a plain identifier that may be used as a bare scalar type name in
parameter types, the return type and local binding types (`let m: T = a;`). A type
parameter cannot be a slice or array element type (`[]T` is `E2002`), a function-value
parameter or a field or payload type; a type parameter that repeats a scalar type name,
a declared type name or another type parameter of the same function is `E2002`.

A call to a generic function instantiates it for the concrete scalar types inferred from
the arguments: a parameter written `a: T` fixes `T` to the argument's concrete type (the
exact scalar type of a binding, `f64` for a float expression, `i64` for any other integer
expression, including literals and arithmetic). Every type parameter must be the whole
type of at least one parameter and inferable from some call, else `E3050` ("cannot infer
type parameter"); two arguments giving different types for the same `T` are `E3050`
("conflicting types"). The call's argument count is `E3004`; a concrete (non-type-parameter)
parameter keeps its ordinary type checks (`E3020`). Each distinct concrete signature is
elaborated once into an ordinary function named `name$i64` (several parameters join with
`$`: `name$i64$f64`) with every type parameter substituted; the instantiation is checked,
optimised and emitted like a hand-written function, a recursive call inside the template
resolves to the same instantiation, and every call with that signature shares it. A
generic function name is not a value: using it where a function value is expected is
`E3050`. A generic declaration that is never called is valid and emits nothing. There are
no generic structs or enums and no explicit type arguments at call sites.

## 7. Defined semantics

| Question | Answer (no undefined behaviour here) |
|---|---|
| Integer overflow | Wraps two's complement |
| Integer division by zero | Trap: `cairn: runtime error at <file>:<line>: divide by zero` on stderr, exit code 3 |
| Array or slice index out of range | Trap: `cairn: runtime error at <file>:<line>: index out of range` (or `slice index out of range` for a checked slice), exit code 3 |
| Runtime trap report (ADR-743) | Every trap flushes buffered stdout first, writes `cairn: runtime error at <file>:<line>: <kind>` to stderr and exits 3; `<file>` is the source base name and `<line>` the line of the trapping statement or expression; kinds are `index out of range`, `slice index out of range`, `slice out of range`, `unaligned atomic access`, `divide by zero`, `arena exhausted`, `map is full`, `syscall is not available on the windows target` and `runtime error`. The runtime buffer-growth trap inside `buf_push`/`buf_ensure` when the arena is exhausted still exits 3 silently. |
| Trap backtrace (ADR-747) | `--debug-info` on `build`/`run` records a shadow call stack; after the trap line a trace prints `  at <function> (<file>:<line>)` per live call, innermost first (declaration line); debug builds skip folding and inlining; clean runs print nothing extra |
| Debug line map (ADR-748) | `build --debug-info -o OUT` writes `OUT.cairn-debug`: JSON `cairn-debug-map/1` with `source`, `target` and `functions` entries `{name, file, line, label, offset, size}` ordered by offset; a side-car, never in the image (V0004 unchanged) |
| Atomic word operations (ADR-745) | `atomic_load/store/add/swap/cas(s, offset, ...)` on an aligned 8-byte word of a `[]u8` slice: checked bounds and alignment (traps exit 3 with `slice out of range` or `unaligned atomic access`); `atomic_load` answers the value, `atomic_store` 0, the others the previous value; sequentially consistent on x86-64 |
| Threads (ADR-746) | `thread_spawn(entry, arg)` runs a `fn(i64) -> i64` entry as an OS thread (Windows `CreateThread`, Linux `clone` over a 1 MiB `mmap` stack) and answers a handle (0 on refusal); `thread_join(handle)` waits, releases and answers the entry's result (-1 for a zero or invalid handle); a shared `heap_alloc` block needs atomics or `std::sync` |
| Integer division rounding | Truncates toward zero; `%` keeps the dividend's sign || Float literal | A finite `f64`; `1.5`, `2.0e-2` or `1e3`; malformed or out of range is `E1005` |
| Float arithmetic | IEEE-754 double for `+ - * /`; `%`, bitwise and shifts have no `f64` form (`E3019`) |
| Float division by zero | IEEE-754 infinity or NaN; only integer division traps |
| Float comparison | Ordered: NaN makes `== < <= > >=` false and `!=` true; the result is `0` or `1` |
| Cast `i64` to `f64` | Rounds to the nearest representable double (CVTSI2SD) |
| Cast `f64` to `i64` | Truncates toward zero (CVTTSD2SI); NaN or an out-of-range magnitude answers `i64.min` |
| `print_float(f)` | Writes `f` as six decimal places plus a newline (`2.500000`); the sixth decimal rounds half away from zero (`0.0000005` -> `0.000001`), and magnitudes at or above about 9.2e12 are outside the printer's range |
| `sqrt(f)` / `floor(f)` / `ceil(f)` | IEEE-754 square root (SQRTSD) and round-to--infinity/+infinity (ROUNDSD); each takes and answers `f64` (`E3020` on an `i64` argument) |
| `f64_bits(f)` / `f64_from_bits(i)` | The raw IEEE-754 bit pattern of `f` as `i64` (MOVQ), and the inverse reinterpretation; the only bridge between the types besides `as` casts (`E3020` on a wrong-typed argument) |
| Float array element | 8 bytes, like an `i64` element; element `i` sits at the span's lowest displacement plus `8i` |
| Int/float mix | Rejected (`E3019`) unless the cast is explicit; assigning across the types is `E3020` |
| `usize` | A 64-bit non-negative index backed by `i64` in 0.2.0; values are `0..9223372036854775807`, and a negative literal is `E3022` |
| `usize` cast | `i64 as usize` and `usize as i64` are the identity in 0.2.0; `f64 as usize` truncates and answers `i64.min` for NaN or out-of-range |
| `u8`/`u32` | Unsigned storage widths; arithmetic widens to `i64`, a cast keeps the low 8 or 32 bits, and a literal out of range is `E3023` |
| `u8`/`u32` cast | `i64 as u8` keeps the low byte, `i64 as u32` the low 32 bits; `f64 as u8`/`u32` truncates then masks |
| `u64` | 64-bit unsigned storage; its operators use the i64/bit-pattern path in 0.2.0, and `ucmp_*`/`udiv`/`umod`/`ushr` are the unsigned operations |
| `u64` cast | `as u64` preserves all 64 bits; `f64 as u64` truncates and is limited by the signed conversion in 0.2.0 |
| `print_char(c)` | Writes the low byte of `c` (`c & 0xFF`), no newline; returns `c` |
| `print_hex(x)` | Writes `x` as lowercase hex of its unsigned 64-bit value, no leading zeros, `0` for zero, no newline; returns `x` |
| `print_str(s)` | Writes the bytes of the string literal `s` with no newline; returns `s` |
| `argc()` | The command-line token count, the program path included |
| `arg_byte(i, j)` | Byte `j` (zero-indexed) of command-line token `i`, quotes stripped by tokenization; `-1` for a negative `j`, past the token's end, past `63` tokens, or before the first fill |
| `read_char()` | The next stdin byte, or `-1` at end of stream (a true end keeps answering `-1`) |
| `exit(code)` | Stops the machine at once with process exit code `code`; usable only as its own statement, exactly like a `return` (`E3013` anywhere else); nothing after it runs |
| `str_len(s)` | The byte count of the NUL-terminated text `s`, terminator excluded |
| `str_concat(s, t)` | A new arena `str`: `s`'s bytes, then `t`'s, then the NUL (ADR-755) |
| `str_from_bytes(b)` | A new arena `str` from a `[]u8` slice plus the NUL; an embedded NUL truncates the logical length |
| `str_from_i64(n)` | A new arena `str`: `n` in decimal with a minus sign |
| `str_from_f64(x, decimals)` | A new arena `str`: `x` with `0..15` decimals, rounded half away from zero; outside that range the call traps |
| `str_slice(s, start, end)` | A new arena `str`: `s[start..end]`; `end` clamps to the length, `start > end` gives the empty string, a negative index traps |
| `str_byte(s, j)` | The byte at `j` into the NUL-terminated literal `s`, or `-1` for a negative `j` or when the byte at `j` is the NUL terminator; reading past the terminator is undefined |
| Output buffering | Every printer appends to one shared 64 KiB stdout buffer, drained at once when it fills, when `exit(code)` runs and when `main` returns; inter-source byte order is preserved either way |
| `flush()` | Writes out everything the shared buffer holds through one `WriteFile` and answers how many bytes went out; `0` on an empty buffer |
| `popcount(x)` | The number of set bits in `x`'s unsigned 64-bit reading, emitted as one POPCNT instruction; requires an x86-64 CPU with ABM/POPCNT (all such CPUs since 2008) |
| `clz(x)` | The number of leading zeros in `x`'s unsigned 64-bit reading (64 for zero), emitted as one LZCNT instruction; requires the same ABM extension as POPCNT |
| `ctz(x)` | The number of trailing zeros in `x`'s unsigned 64-bit reading (64 for zero), emitted as one TZCNT instruction; requires an x86-64 CPU with BMI1 (all such CPUs since 2013) |
| `bswap(x)` | The value of `x` with its eight bytes reversed, emitted as one BSWAP instruction (baseline x86-64) |
| `rotl(x, n)` | `x` rotated left by `n`, whose count masks to six bits like a shift, emitted as one ROL instruction (baseline x86-64) |
| abs(x) | The magnitude of `x`: `-x` when `x` is negative, emitted as NEG plus one CMOVS (baseline x86-64); `abs(i64.min)` stays `i64.min` because the machine negate wraps |
| sign(x) | `-1` when `x` is negative, `0` when `x` is zero and `1` when `x` is positive, emitted branchlessly with SAR/TEST/SETG/OR (baseline x86-64) |
| min(a, b) | The signed smaller of `a` and `b`, emitted as CMP plus one CMOVG (baseline x86-64) |
| max(a, b) | The signed larger of `a` and `b`, emitted as CMP plus one CMOVL (baseline x86-64) |
| clamp(x, lo, hi) | `x` bounded to `[lo, hi]`, equal to `min(max(x, lo), hi)`; when `lo > hi` the result is `hi`, emitted as two CMP/CMOV pairs (baseline x86-64) |
| pow(b, e) | `b` raised to `e` by repeated squaring, with the bit test selecting the multiplier by CMOV; multiplies wrap, a negative `e` answers 0 and `0^0` is 1 (baseline x86-64) |
| gcd(a, b) | The non-negative greatest common divisor of the magnitudes, computed by an unsigned Euclidean remainder loop; `gcd(i64.min, 0)` is `i64.min` because magnitude wraps |
| str_eq(a, b) | 1 when the two NUL-terminated texts are byte-identical and 0 otherwise, compared until the first difference or the shared terminator (baseline x86-64) |
| lcm(a, b) | The non-negative least common multiple of the magnitudes, `|a| / gcd(|a|,|b|) * |b|` with wrapping multiply; `lcm(0, 0)` is 0 |
| isqrt(x) | The floor of the square root for `x >= 0`, emitted as SSE2 CVTSI2SD/SQRTSD/CVTTSD2SI plus a one-step correction; a negative `x` answers 0 |
| rotr(x, n) | `x` rotated right by `n`, whose count masks to six bits like a shift, emitted as one ROR instruction (baseline x86-64) |
| str_cmp(a, b) | Lexicographic byte order of two NUL-terminated texts: -1, 0 or 1, decided by the first unequal byte or by the shared terminator (baseline x86-64) |
| str_chr(text, byte) | The 0-based index of the first byte equal to `byte & 255` in the NUL-terminated text, -1 when absent; a zero `byte` finds the terminator, so it answers the text's length (baseline x86-64) |
- `str_str(text: i64, sub: i64) -> i64` - the 0-based index of the first occurrence of the NUL-terminated `sub`, 0 for an empty `sub`, -1 when absent.
| saturating_add(a, b) | `a + b` clamped to `i64.max` or `i64.min` on overflow, selected by one CMOVO |
| saturating_sub(a, b) | `a - b` clamped to `i64.max` or `i64.min` on overflow |
| saturating_mul(a, b) | `a * b` clamped to `i64.max` or `i64.min` when the 128-bit product does not fit |
| saturating_abs(x) | `abs(x)` with `i64.max` for `i64.min`, where the plain magnitude would wrap |
| abs_diff(a, b) | `|a - b|` as a 64-bit unsigned magnitude: the wrapping `a - b` IS the answer when `a >= b`, and `b - a` takes over otherwise, picked by one signed CMP and CMOVL; `abs_diff(i64.min, i64.max)` is the u64 pattern `-1` (baseline x86-64) |
| saturating_div(a, b) | Like `/` but never traps or overflows: a zero divisor answers 0 and `i64.min / -1` answers `i64.max`; a `-1` divisor is one NEG whose OF selects MAX by CMOVO, every other divisor is a plain IDIV (baseline x86-64) |
| mulhi(a, b) | The signed high 64 bits of the 128-bit product a * b, emitted as one one-operand IMUL (baseline x86-64); equivalent to ((i128)a * (i128)b) >> 64 |
| Right shift | Arithmetic (`>>` keeps the sign); shift counts mask to 63 in folding and hardware |
| Uninitialised reads | Impossible: initializers are mandatory and every frame slot is zeroed on entry |
| Branch never taken | A binding declared inside it reads as `0` |
| Undeclared read | Rejected before code generation (`E3007`) |
| Array element address | Element `i` sits at the element span's lowest displacement plus `i * size_of(T)` (1 for u8, 4 for u32, 8 for the rest); literal indices are bounds-checked at analysis time (`E3017`), dynamic indices are bounds-checked at run time (unsigned below `N`, else exit 3) unless a counted loop proves `i < N <= count` (ADR-733) |
| Array element store order | `index`, then `value`; a literal or register value writes in one indexed memory instruction, any other value's address is parked in the frame across its evaluation |

Folding (`optimize.rs`) preserves these answers exactly: it never folds a zero
divisor or `i64.min / -1`, never drops a `print`, and `while 0` removal plus
dead-branch selection keep the zeroed-frame rule observable in both build modes.

## 8. Targets

Two targets, both x86-64:

- **Windows** (default): PE32+ console, sections `.text` (code), `.rdata` (import names
  and string constants) and `.data` (import address table). The runtime imports are
  exactly `GetStdHandle`, `WriteFile`, `ReadFile`, `GetCommandLineA` and `ExitProcess`
  from `kernel32.dll`; user `extern` declarations add their own (§10).
- **Linux** (`--target linux`): ELF64 executable with two page-aligned `PT_LOAD`
  segments (headers, `.text` and read-only data; writable data). It has no imports, no
  dynamic loader and no section table; runtime I/O and the divide trap use raw syscalls,
  and a user `extern` import cannot link (`E4001`).

A link failure on either target is `E4001`; the ten `V####` codes belong to `verify` of
a built Windows PE. Header timestamps are zero, so identical sources give identical bytes.
Calls use the Windows x64 register block by parameter position: an integer parameter
at position 0..3 rides `rcx`, `rdx`, `r8`, `r9` (an `i64` or `usize` is one integer word); a float parameter at the same position
rides `xmm0`..`xmm3`. Parameter `j` at position 4 or above rides at `[rbp+16+8(j-4)]`
in the callee, in the caller's padded outgoing area, as one 8-byte slot whether it is
an `i64` or an `f64`. A float return is in `xmm0`. There is no Microsoft 32-byte shadow
store: no foreign code is called, so the private contract only has to satisfy itself;
a debugger sees rbp-chained frames either way.

## 9. No dependency injection, one predeclared type

There is no container, no interface, no `use`, no standard library beyond
§10. The single exception to "no prelude" is `Outcome` with its variants `Ok(i64)` and
`Err(i64)` (ADR-730), the one type predeclared in every program; every other type a
program uses it declares or imports. A program that needs a service takes an
`i64`/`f64`, returns one, or prints one. (Divergence from Alloy SPEC §§9–10, recorded
deliberately.)

## 10. Standard surface

The canonical, complete builtin list (every name and its arity) is the `builtins`
object of `cairn-rs capabilities --json`; `README.md` gives every name and its meaning.
The entries below are the original core and the forms the manifest cannot express.

A user standard library package lives in `lib/std` (ADR-742): `cairn.toml` names it
`std` (version `0.1.0`, no dependencies) and its root `std.crn` declares six public
modules of ordinary Cairn functions written over the builtin surface: `std::scalar`
(generic `max_of<T>`, `min_of<T>`, `clamp_of<T>`), `std::num` (`is_even`, `is_odd`,
`div_floor`, `div_ceil`, `mod_floor`, `median3`, `percent_of`; division by zero answers
`0`), `std::outcome` (`is_ok`, `unwrap_or`, `code_or`), `std::bytes` (`is_blank`,
`trim_span_len`), `std::sync` (`lock_acquire`, `lock_release`, a spin lock over the
atomic builtins, ADR-746) and `std::json` (ADR-756): every JSON value is one tagged
i64 word, `parse` answers the root word or a parse error whose byte offset
`error_offset` reads, `kind` and `is_null` report the tag, `as_int`, `as_bool`,
`as_float` and `as_str` unwrap scalars, `len`, `get`, `has`, `key_at` and `val_at`
walk objects and arrays (duplicate keys keep the last value at the first position),
`from_null`, `from_bool`, `from_int`, `from_float` and `from_str` build values, and
`stringify` renders canonical text; integers with a 61-bit magnitude stay exact while
wider magnitudes, fractions and exponents box as f64 (beyond exponent 400 they
saturate toward infinity or zero), nesting deeper than 64 containers reports a parse
error, and input text is whitespace-insensitive. A program uses it with a local path
dependency `std = { path = "path/to/cairn/lib/std" }` in `cairn.toml`; the compiler core
`lib/core.crn` used by the self-hosting smoke diagnostic is separate and is not part of
package `std`.

- Types: `i64`, `f64`, `usize`, `u8`, `u32` and `u64`. Literals: integer in decimal,
  hex (`0xff`), octal (`0o777`) or binary (`0b1010`), with `_` separators between
  digits, fitting the target width (including a non-negative `usize`, `u8`, `u32` or
  `u64`); float (decimal base, `_` separators allowed, `1.5`, `2.0e-2`, `1e3`, finite only);
  `true`/`false`; read-only string literals (`"bytes"`, double-quoted, NUL-terminated,
  strengthened to an `i64` handle). Casts: `expr as i64|f64|usize|u8|u32|u64`. A `*u8` extern parameter takes a `[]u8` (its data word), a literal (a NUL-terminated copy) or an integer address; the length is a separate parameter and a slice is not automatically terminated (ADR-404).
- Outcome (ADR-730): `Outcome` is predeclared as `enum Outcome { Ok(i64), Err(i64) }`.
  Construct it in a binding or with `return Ok(v);` / `return Err(c);` from an `Outcome`
  function, `match` it exhaustively, and propagate with `let x: i64 = call(...)?;` (§6.5).
  `lib/core.crn` keeps `outcome_ok`, `outcome_err`, `outcome_value` and `outcome_is_ok`
  over the predeclared enum.
- Function values (ADR-737): a `fn(T, ...) -> R` type names a function value (up to four
  scalar parameters, scalar return); a named function of that shape is a value (`let f:
  fn(i64) -> i64 = double;`), passes as an argument, returns from a function, and is called
  with `f(args)` (§6.6). A mismatched or non-representable signature is `E3049`.
- Generic functions (ADR-738): `fn max_of<T>(a: T, b: T) -> T { ... }` is declared once
  and instantiated per concrete scalar type inferred at each call
  (`max_of(3, 7)` → `max_of$i64`, `max_of(1.5, 0.5)` → `max_of$f64`) (§6.7); an
  uninferable, conflicting or misused type parameter is `E3050`.

An `extern fn` takes at most sixteen parameters: scalars (`f64` rides the xmm register of its argument slot, the Win64 class rule), `*u8` pointers (a slice's data word, a literal or an address), `*Struct` pointers (a declared struct binding; the pointer addresses a call-site copy in the C-facing layout below) and `fn`-typed callback parameters (ADR-757). The first four ride `rcx`, `rdx`, `r8` and `r9` - a float-class argument instead rides its slot's `xmm0`-`xmm3`; the rest are placed above a thirty-two-byte shadow space (ADR-405, ADR-732). An `f64` return answers in `xmm0`.

`slice_data(s) -> usize` answers a slice's data word, so `slice_from(slice_data(text) + at, len)` names a sub-slice without copying (ADR-407).

A byte literal's data is also NUL-terminated in `.rodata` (its slice length stays the byte count), so a `[]u8` over `b"..."` is safe to pass to a C API (ADR-406).

`extern fn Name(a: i64, ...) -> i64;` (or without a return type) imports a kernel32 function; `extern "ws2_32.dll" fn Name(a: i64, ...) -> i64;` imports from that DLL instead - the qualifier is a bare `.dll` name and anything else is `E3042` (ADR-613). The image gains its IAT slot in the named DLL's import group (one descriptor, ILT and IAT run per DLL, in first-appearance order) and calls marshal scalar arguments into `rcx`, `rdx`, `r8` and `r9` with thirty-two bytes of shadow space (ADR-403).

A `fn`-typed extern parameter is a callback (ADR-757): the argument must be a function reference with a matching signature (`E3049` otherwise), and the value marshals as the address of a generated trampoline (`fn.<name>.trap`) that saves every Win64 non-volatile register the Cairn body would otherwise clobber (rbx, rsi, rdi, r12-r15, xmm6-15, with rbp pushed and popped), calls the real body and restores them - so a foreign caller, msvcrt's `qsort` or a C twin DLL, can invoke Cairn code from any Win64 frame. The extern call itself aligns rsp at run time (the pre-alignment rsp is parked, rsp rounded down and the anchor pushed ahead of the outgoing area), because the private convention keeps rsp consistent with depth rather than absolutely 16-byte aligned.

`buf_reserve(b, n) -> Buf` grows a buffer to at least n zero bytes, so an arena can be sized after the input is known. `buf_set(b, index, byte) -> Buf` is a checked random write inside a buffer, which lets a program build a flat node arena (32-byte nodes of kind, value, first child, next sibling) instead of a recursive tree (ADR-408).

Arena: one static `.bss` region with a byte cursor. `buf_push` grows a full buffer (eight, then doubling) by copying its bytes into a fresh run. `Map` is a built-in `{keys, values, len, cap}` over parallel arena arrays with `map_new(cap)`, `map_set(m, key, value) -> Map` (traps when full), `map_get(m, key) -> i64` (zero on a miss) and `map_has(m, key) -> 1/0` (ADR-401). `arena_alloc(n) -> []u8` bumps it and traps with exit 3 when exhausted; `slice_from(address, len) -> []u8` builds a slice over an address; `Buf` is a built-in `{data, len, cap}` handle with `buf_new(cap)`, `buf_push(b, byte) -> Buf` (traps when full) and `buf_view(b) -> []u8`. Release is arena-wide at a scope boundary (ADR-399).

Heap (ADR-729): `heap_alloc(n) -> []u8` returns a zeroed, 16-byte-aligned block of n bytes from the OS heap (Windows `GetProcessHeap` + `HeapAlloc` with `HEAP_ZERO_MEMORY`; Linux anonymous `mmap`), with a 16-byte size header before the returned pointer. A non-positive n, a length overflow or an OS refusal answers an empty slice (`data = 0, len = 0`) instead of trapping: test `slice_len(h) == 0`. `heap_free(s) -> i64` releases a block returned by `heap_alloc` (Linux `munmap`, Windows `HeapFree`) and answers 0; an empty slice is a no-op. Slices over heap memory obey all the usual slice rules (checked indexing, bounds-checked `mem_set`/`mem_copy`/`mem_cmp`). The ownership rule is the one unchecked part: free each block exactly once with a slice whose data word is the pointer `heap_alloc` returned; freeing a sub-slice, a foreign address or a freed block, or reading after free, is undefined behaviour. The static arena stays for compiler scratch and short-lived buffers, and `arena_reset` never touches heap blocks.

The heap ownership contract, checked and unchecked (ADR-754). An `--check-heap` build keeps every block on its own page-granular region (Windows switches to `VirtualAlloc`), stamps an 8-byte magic and the length before the payload and an 8-byte canary after it, and on free moves the whole region to a bounded quarantine (128 regions, oldest generation evicted and really freed first) protected against every access:

| Violation | Without the flag | With `--check-heap` |
|---|---|---|
| Free a block twice | undefined | traps: `double free` |
| Free a foreign address or a block whose canary was smashed | undefined | traps: `heap block corrupted` |
| Read or write a freed block | undefined | traps: `heap use after free` |
| Free an empty slice | no-op | no-op |

Every violation exits 3 through the named-trap report; the location reads `heap:0` because a fault carries no source line. Images built without the flag are byte-identical to the unguarded codegen, and the guard changes no build cache key: guarded builds skip the cache (the `--debug-info` precedent). The always-on compile-time lint warns `E3053` when a `heap_free`'s block provably cannot trace to a `heap_alloc` in the same function; bindings through other calls or parameters are unknowable and never flagged. `thread_spawn` under `--check-heap` is recorded as untested: the quarantine is not thread-safe yet.

Atomics (ADR-745): `atomic_load(s, offset) -> i64`, `atomic_store(s, offset, value) -> i64`, `atomic_add(s, offset, delta) -> i64`, `atomic_swap(s, offset, value) -> i64` and `atomic_cas(s, offset, expected, desired) -> i64` operate on an eight-byte little-endian word inside a checked `[]u8` slice at a byte offset: the offset must be a multiple of eight and `offset + 8 <= slice_len(s)`. `atomic_load` answers the stored value, `atomic_store` answers 0, and `atomic_add`, `atomic_swap` and `atomic_cas` answer the previous value (so `atomic_cas` swapped exactly when it answers `expected`). On x86-64 the operations are sequentially consistent (aligned MOV load, XCHG store and swap, LOCK XADD fetch-add, LOCK CMPXCHG compare-and-swap). An offset whose word does not fit in the slice traps with the kind `slice out of range`; an in-range offset that is not a multiple of eight traps with the kind `unaligned atomic access`; both exit 3 through the trap report below. A `heap_alloc` block is process-global: another execution context receives its data address from `slice_data` and rebuilds a `[]u8` view with `slice_from(ptr, len)`; the atomic operations coordinate concurrent access, and a plain read or write racing with a write to the same bytes is a data race outside the checked surface.

Threads (ADR-746): `thread_spawn(entry, arg) -> i64` starts a new execution context that runs `entry(arg)`, where `entry` is a function value of the type `fn(i64) -> i64` (`E3049` for any other shape); it answers a nonzero handle, or `0` when the OS refuses. `thread_join(handle) -> i64` waits for the thread to finish, releases its resources and answers the entry's result (on Windows the low 32 bits of the return value, on Linux the full i64); a zero or invalid handle answers `-1`. On Windows the thread is a kernel32 `CreateThread(NULL, 0, thunk, block, 0, NULL)` whose compiler-generated thunk saves the Win64 non-volatile registers (`rbx`, `rbp`, `rsi`, `rdi`, `r12`-`r15`, `xmm6`-`xmm15`) around the entry call, and the 32-byte control block comes from `HeapAlloc`/`HeapFree`. On Linux it is a raw `clone` with `CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_CHILD_CLEARTID` over a 1 MiB anonymous `mmap` region holding a 64-byte control block and the child stack; `thread_join` waits on the clear-tid futex word, reads the exit code and `munmap`s the region, and the child ends with syscall 60 so only that thread stops. A `heap_alloc` block is process-global: pass `slice_data(block)` to the entry and rebuild a `[]u8` view with `slice_from(ptr, len)`; coordinate access through the atomic builtins or the stdlib `std::sync` lock, because stack locals and the static arena are not synchronized across threads. Joining the same handle twice or using a freed handle is undefined behaviour; there are no closures, thread-local storage, detach, cancellation or thread pools.

Layout: the frame slot is eight bytes. A struct is one slot per scalar or `f64` field, two slots (data word, then length) per `[]T` slice field and as many slots as the inner aggregate per struct- or enum-typed field (ADR-736), in declaration order with no padding, so its size is the sum of its field slots; an enum is one tag slot plus its widest payload (two slots per `[]T` slice payload, ADR-735; the inner slots per nested aggregate payload, ADR-736), the same run length for every variant. An `f64` field or payload occupies one slot holding its IEEE-754 bit pattern (ADR-731); aggregate arguments move that word untyped. Aggregate arguments move one word per slot; aggregate returns of up to four slots ride `rax`, `rdx`, `r8` and `r9` and wider ones write through the hidden destination pointer (ADR-732).

C-facing layout (ADR-732, completing ADR-398): a declared struct's bytes are `n` little-endian 8-byte fields in declaration order, field `i` at byte offset `8*i` - an integer field as its 64-bit value (`u8`/`u32` zero-extended), an `f64` field as its IEEE-754 bit pattern, and a nested aggregate or slice field as its own consecutive slots inline - the same image as a C `struct` whose fields are `int64_t` (`double` for an `f64` field). An `extern fn` parameter written `*Name` (a declared struct) takes a binding of that struct and passes a pointer to a call-site copy in this layout; the pointer is valid for the duration of the call.

`const NAME: [n]T = [a, b, ...];` is a constant table emitted in `.rodata` under `cairn.const.NAME`; it is usable as an `[n]T` argument, as `NAME[i]`, or as `NAME[..]`, and never as a scalar (ADR-397).

`const NAME: T = expr;` declares an integer constant that is folded at compile time and substituted at every use; it carries no storage (ADR-396).

A `struct Name { field: T, ... }` declares a record whose integer and `f64` fields occupy one slot each, whose `[]T` slice fields occupy two consecutive slots (data word, length) and whose struct- or enum-typed fields occupy the inner aggregate's slots inline, in declaration order; `Name(a, b)` constructs it, `p.x` reads a field and `p.x = v` writes one (ADR-392). An `f64` field is read into `xmm` and written from it; the construction and assignment operand must be `f64`, else `E3020` (ADR-731). A `[]T` slice field is a slice value (ADR-734): construct it from a byte literal, a slice binding, a call returning a slice or another slice field; read it through slice builtins (`slice_len`, `mem_set`, ...) and `[]T` parameters, or into a slice binding (`let s: []T = p.x;`); assign and copy it as two words with the same sources, else `E3020`. A struct- or enum-typed field (ADR-736) takes a binding of the inner type to construct or assign (else `E3020`); read it into a binding of that type (`let i: Inner = o.inner;`), chain field access through it (`o.inner.x`), and copy it with the whole struct; `Buf` and `Map` are not field types, and a recursive aggregate is refused (`E3027`).

Aggregate parameters travel one argument word per value slot, in slot order (the tag first for an enum), so a struct or enum binding can be passed without a pointer (ADR-394). An aggregate return of up to four slots writes one word per value slot into `rax`, `rdx`, `r8` and `r9` (ADR-395); a wider aggregate return uses the hidden destination pointer (ADR-732): the caller passes a writable `slots * 8`-byte destination as argument word 0 (`rcx`), every user argument word shifts one position (`rdx`, `r8`, `r9`, then the stack), and the callee writes slot `i` to `[pointer + 8*i]`. The returned value must be a binding, a call that returns it, or (for an enum) a variant constructor.

An `enum Name { Variant, Variant(T, ...) }` is a tagged value: one tag slot plus the payload slots of the widest variant. Each payload `T` is an integer scalar, `f64` (ADR-731), a `[]T` slice (ADR-735) or a declared struct or enum (ADR-736); a slice payload occupies two slots (data word, length) after the tag, is constructed from a byte literal, a slice binding, a call returning a slice or a slice field (else `E3020`), and its match arm binding is a slice value; an aggregate payload occupies the inner aggregate's slots, is constructed from a binding of the inner type (else `E3020`), and its match arm binding is a binding of that aggregate type, while a recursive payload is refused (`E3031`). `Variant(a, b)` constructs it and `match value { Variant(x, y) => { ... } ... }` must name every variant exactly once; arm bindings are immutable aliases of the payload (ADR-393) and an `f64` payload binding is read as a float.

A checked slice is `[]T`; `a[..]` makes one over an array, `b"..."` makes one over bytes, and `slice_len(s)` is its element count. A slice is two words (address, count): it takes two argument words, and a slice return puts the address in `rax` and the count in `rdx`. Element stride is 1 for `[]u8`, 4 for `[]u32`, 8 otherwise; every index is bounds-checked and traps with exit 3.
- Statements: `let`, `var`, assignment, `if`/`else`, `while`, `for` (counted range), `return`, `break`, `continue`, block.
- Builtins (every name, arity and behaviour the manifest publishes):
  - `print(x: i64) -> i64` — decimal plus newline.
  - `print_char(c: i64) -> i64` — single byte, no newline.
  - `print_hex(x: i64) -> i64` — lowercase hex, no newline.
  - `print_float(f: f64) -> f64` — six decimal places plus a newline; the sixth decimal rounds half away from zero.
  - `sqrt(f: f64) -> f64` — the IEEE-754 square root.
  - `floor(f: f64) -> f64` — `f` rounded toward -infinity.
  - `ceil(f: f64) -> f64` — `f` rounded toward +infinity.
  - `f64_bits(f: f64) -> i64` — the raw 64-bit pattern of `f`.
  - `f64_from_bits(i: i64) -> f64` — the double whose raw pattern is `i`.
  - `print_str(s: str) -> i64` — the text's raw bytes, no newline.
  - `argc() -> i64` — command-line token count, program path included.
  - `arg_byte(i: i64, j: i64) -> i64` — byte `j` of token `i`, `-1` past any bound.
  - `read_char() -> i64` — next stdin byte, `-1` at end of stream.
  - `exit(code: i64)` — stops the process with process exit code `code`; statement-only (`E3013`).
  - `str_len(s: str) -> i64` — NUL-terminated byte count.
  - `str_byte(s: str, j: i64) -> i64` — byte `j`, `-1` at or past the terminator.
  - `str_concat(s: str, t: str) -> str` — arena copy of `s`, then `t`, then the NUL (ADR-755).
  - `str_from_bytes(b: []u8) -> str` — arena copy of `b` plus the NUL (ADR-755).
  - `str_from_i64(n: i64) -> str` — decimal rendering with a minus sign (ADR-755).
  - `str_from_f64(x: f64, decimals: i64) -> str` — `0..15` decimals, half away from zero (ADR-755).
  - `str_slice(s: str, start: i64, end: i64) -> str` — clamped range copy (ADR-755).
  - `flush() -> i64` - drains the shared stdout buffer with one `WriteFile`; answers the byte count.
  - `slice_len(s: []u8) -> i64` - the byte length of a checked slice.
- `popcount(x: i64) -> i64` - set-bit count of the unsigned 64-bit reading of `x`.
- `clz(x: i64) -> i64` - leading-zero count of the unsigned 64-bit reading of `x` (64 for zero).
- `ctz(x: i64) -> i64` - trailing-zero count of the unsigned 64-bit reading of `x` (64 for zero).
- `bswap(x: i64) -> i64` - the value with its eight bytes reversed.
- `rotl(x: i64, n: i64) -> i64` - `x` rotated left by `n` (the count masks to 63).
- abs(x: i64) -> i64 - the magnitude of `x`; `abs(i64.min)` wraps to `i64.min`.
- sign(x: i64) -> i64 - `-1`, `0` or `1` for a negative, zero or positive `x`.
- min(a: i64, b: i64) -> i64 - the signed smaller of `a` and `b`.
- max(a: i64, b: i64) -> i64 - the signed larger of `a` and `b`.
- clamp(x: i64, lo: i64, hi: i64) -> i64 - `x` bounded to `[lo, hi]`; `hi` wins when `lo > hi`.
- pow(b: i64, e: i64) -> i64 - `b` raised to `e` by squaring; negative `e` is 0 and `0^0` is 1.
- gcd(a: i64, b: i64) -> i64 - the non-negative GCD of the magnitudes; `gcd(i64.min, 0)` is `i64.min`.
- str_eq(a: i64, b: i64) -> i64 - 1 when the NUL-terminated texts are identical, 0 otherwise.
- lcm(a: i64, b: i64) -> i64 - the non-negative LCM of the magnitudes; `lcm(0, 0)` is 0.
- isqrt(x: i64) -> i64 - floor of the square root; a negative `x` answers 0.
- rotr(x: i64, n: i64) -> i64 - `x` rotated right by `n` (the count masks to 63).
- str_cmp(a: i64, b: i64) -> i64 - -1, 0 or 1 for the lexicographic order of two NUL-terminated texts.
- str_chr(text: i64, byte: i64) -> i64 - the first occurrence's index of `byte & 255`, or -1; a zero byte answers the length.
- str_rchr(text: i64, byte: i64) -> i64 - the last occurrence's index of `byte & 255`, or -1; a zero byte answers the length.
- str_starts_with(text: i64, pre: i64) -> i64 - 1 when the text starts with the prefix, 0 otherwise.
- str_ends_with(text: i64, suf: i64) -> i64 - 1 when the text ends with the suffix, 0 otherwise.
- `str_str(text: i64, sub: i64) -> i64` - the 0-based index of the first occurrence of the NUL-terminated `sub`, 0 for an empty `sub`, -1 when absent.
- saturating_add(a: i64, b: i64) -> i64 - `a + b` clamped at the i64 bounds.
- saturating_sub(a: i64, b: i64) -> i64 - `a - b` clamped at the i64 bounds.
- saturating_mul(a: i64, b: i64) -> i64 - `a * b` clamped at the i64 bounds.
- saturating_abs(x: i64) -> i64 - `abs(x)`, answering `i64.max` for `i64.min`.
- abs_diff(a: i64, b: i64) -> i64 - `|a - b|` as the 64-bit unsigned magnitude; `abs_diff(i64.min, i64.max)` is the u64 pattern `-1`.
- saturating_div(a: i64, b: i64) -> i64 - truncating division that never traps: `b = 0` answers 0, `i64.min / -1` answers `i64.max`.
- mulhi(a: i64, b: i64) -> i64 - the signed high 64 bits of the 128-bit product a * b.
- ucmp_lt(a: u64, b: u64) -> i64 - 1 when `a < b` as unsigned 64-bit values, else 0.
- ucmp_le(a: u64, b: u64) -> i64 - 1 when `a <= b` unsigned, else 0.
- ucmp_gt(a: u64, b: u64) -> i64 - 1 when `a > b` unsigned, else 0.
- ucmp_ge(a: u64, b: u64) -> i64 - 1 when `a >= b` unsigned, else 0.
- udiv(a: u64, b: u64) -> u64 - unsigned division; a zero divisor traps like integer division.
- umod(a: u64, b: u64) -> u64 - unsigned remainder; a zero divisor traps.
- ushr(a: u64, n: i64) -> u64 - logical right shift; the count masks to 63.
- Comments: `//` to end of line.
- Limits: 16 parameters (the first four in positional registers, the rest in the caller's
  8-byte outgoing stack slots); `i64` range `-9223372036854775808..9223372036854775807`;
  `usize` range `0..9223372036854775807` in 0.2.0; `u8` range `0..255`; `u32` range
  `0..4294967295`; `u64` range `0..18446744073709551615`; finite `f64`; ASCII
  identifiers, no shadowing.
- (Divergence from Alloy SPEC §§4, 6, 10: no pointers, classes, interfaces, generics,
  closures or `Result`; `print(i64)` and `print_float(f64)` replace `Writer`/`write_str`;
  the builtins `capabilities.builtins` publishes are the whole standard library.)

## 11. Programs and entry

A program is well formed when it declares `fn main() -> i64` with zero
parameters and every function can only exit via `return`. `main` returning `0`
means success; any other return is that exit code. (Cf. Alloy SPEC §11, whose
`function main(): i32` is the same idea with a different keyword and width.)

## 12. Build interface

```
rust/target/release/cairn-rs.exe build <file>.crn [-o out] [--target windows|linux] [--json] [--no-optimize] [--debug-info]
rust/target/release/cairn-rs.exe check <file>.crn [--json]
rust/target/release/cairn-rs.exe run <file>.crn [--timeout S] [--no-optimize] [--json] [--debug-info]
rust/target/release/cairn-rs.exe verify <target.exe|file.crn> [--json]
rust/target/release/cairn-rs.exe listing <file>.crn [--json]
rust/target/release/cairn-rs.exe dump <file>.crn
rust/target/release/cairn-rs.exe test <file>.crn
rust/target/release/cairn-rs.exe fmt <file>.crn [--write] [--check]
rust/target/release/cairn-rs.exe certify [--root DIR] [--output EXE] [--tests LOG]
rust/target/release/cairn-rs.exe capabilities [--json]
rust/target/release/cairn-rs.exe package new NAME [--dir DIR] [--force]
rust/target/release/cairn-rs.exe package list [PATH]
rust/target/release/cairn-rs.exe lsp
```

- `build` writes a PE (or an ELF with `--target linux`); `check` compiles in memory and writes nothing; `run` builds to a temp file, runs it, and forwards its exit code - `run --json` prints an envelope with `ok`, `path`, `returncode`, `timed_out`, `stdout`, `stderr` and `diagnostics`, and, when the program exited 3 with a trap line on stderr (§7), adds `"trap": {"file", "line", "kind"}` parsed from that line (ADR-744); `verify` decides the ten `V0001`–`V0010` PE artifact rules from bytes alone (or the ELF rules for an ELF); `listing` prints `.text` bytes grouped by label; `dump` prints the canonical AST dump; `test` compiles `test_` functions into a generated main; `fmt` prints or rewrites canonical layout; `certify` prints the build certificate; `capabilities` prints the machine surface plus codes, limits and guarantees as JSON.
- `package new NAME [--dir DIR] [--force]` scaffolds a buildable package in `DIR/NAME` (default `./NAME`): `cairn.toml` with `[package]` `name = "NAME"` and `version = "0.1.0"`, `NAME.crn` with `pub fn greeting() -> i64 { return 42; }` and `main.crn` importing it and printing the call. An existing package directory refuses without `--force`, which rewrites only the three scaffold files and keeps other files. `package list [PATH]` (default the working directory) prints `name:`, `version:` and the dependency closure in resolution order as `  <name> <version>` lines (`dependencies: (none)` when empty); a missing manifest or any `E2007` failure exits 2 with the code, message and fix (ADR-749).
- `lsp` serves the language server protocol over stdin/stdout with `Content-Length` framing (ADR-750): `initialize` answers `textDocumentSync` full (1) and `documentFormattingProvider`; `textDocument/didOpen`, `didChange` (full-text changes only) and `didClose` track the open documents; every open or change republishes the diagnostics of the same expand/parse/analyse pipeline `check` uses (`E` codes with the fix appended to the message, 1-based source spans converted to 0-based LSP ranges, `severity` 1 for an error and 2 for a warning, `source: "cairn"`); `textDocument/formatting` answers one full-document edit replacing the whole buffer when `fmt`'s canonical layout differs, and `[]` when it is already canonical; unknown requests with an id answer `-32601` and notifications get no answer; `shutdown` then `exit` ends the session with exit code `0`, an `exit` without `shutdown` answers `1`.
- Exit codes: `0` ok, `1` source did not compile or program failed to start, `2` usage or unreadable input. (Cf. Alloy SPEC §12, whose `alloy build/check/run` is emit-and-typecheck without a backend; Cairn's verbs execute a real backend.)
- `--debug-info` on `build` and `run` records a shadow call stack (ADR-747): every function entry stores a frame string in a reserved writable array (`cairn.runtime.backtrace_depth`, `cairn.runtime.backtrace_stack`, up to 1024 frames) and the epilogue drops it. A trap then writes the usual line followed by one `  at <function> (<file>:<line>)` line per live call, innermost first, where the line is the function's declaration line; a clean run prints nothing extra. Debug builds skip the folding pipeline and all inlining so the stack follows the source call structure; the cache key includes the debug flag. Default images are byte-identical, the shadow stack is process-global (thread backtraces are best effort), frames past 1024 are dropped, and only named trap sites print frames. No debug section or side-car table is written, so the verifier contract (V0004) is unchanged. A callee that declares a local fixed array is never inlined (ADR-747 fixed a frame-layout crash this allowed). On `build --debug-info -o OUT` the compiler also writes a side-car line map `OUT.cairn-debug` (ADR-748): JSON with `format` `cairn-debug-map/1`, `source`, `target` and `functions` entries `{name, file, line, label, offset, size}` ordered by code offset (`size` runs to the next function label or the end of `.text`). The map is never embedded in the image, so V0004 is unchanged; a plain build writes no side-car, `run --debug-info` writes none, and the build cache is skipped for debug builds so the map always matches its output.

## 13. Concrete syntax summary

```
program      ::= { import-item | item }
import-item  ::= "import" string ";"
item         ::= function-item | struct-item | enum-item | const-item | extern-item | mod-item | use-item
use-item     ::= "use" path [ "as" ident ] ";"
path         ::= ident { "::" ident }
function-item::= "fn" ident [ type-params ] "(" [ params ] ")" "->" type block
type-params  ::= "<" ident { "," ident } ">"
params       ::= param { "," param }
param        ::= ident ":" type
struct-item  ::= "struct" ident "{" [ field { "," field } ] "}"
field        ::= ident ":" type
enum-item    ::= "enum" ident "{" [ variant { "," variant } ] "}"
variant      ::= ident [ "(" [ type { "," type } ] ")" ]
const-item   ::= "const" ident ":" const-type "=" expr ";"
extern-item  ::= "extern" [ string ] "fn" ident "(" [ params ] ")" [ "->" type ] ";"
mod-item     ::= "mod" ident "{" { [ "pub" ] ( function-item | struct-item | enum-item | const-item | extern-item | mod-item | use-item ) } "}"
               | "mod" ident ";"
type         ::= scalar-type | "[" int "]" scalar-type | "[]" scalar-type
               | "fn" "(" [ scalar-type { "," scalar-type } ] ")" "->" scalar-type | ident
const-type   ::= scalar-type | "[" int "]" scalar-type
scalar-type  ::= "i64" | "f64" | "usize" | "u8" | "u32" | "u64"
block        ::= "{" { stmt } "}"
stmt         ::= let-stmt | if-stmt | while-stmt | for-stmt | match-stmt | return-stmt | break-stmt | continue-stmt | block | expr-stmt
let-stmt     ::= ("let" | "var") ident ":" binding-type "=" expr ";"
binding-type ::= type
if-stmt      ::= "if" expr block [ "else" (if-stmt | block) ]
while-stmt   ::= "while" expr block
for-stmt     ::= "for" ident "in" expr ( ".." | "..=" ) expr block
match-stmt   ::= "match" expr "{" { ident [ "(" [ ident { "," ident } ] ")" ] "=>" block } "}"
return-stmt  ::= "return" expr ";"
break-stmt   ::= "break" ";"
continue-stmt ::= "continue" ";"
expr-stmt    ::= expr ";"
expr         ::= binary-expr
cast-expr    ::= unary-expr { "as" scalar-type }
binary-expr  ::= cast-expr { binop cast-expr }
unary-expr   ::= ("-" | "!" | "~") unary-expr | postfix
postfix      ::= primary { "[" expr "]" | "." ident | "?" }
primary      ::= int | float | "true" | "false" | string | byte-string | ident
               | call | "(" expr ")" | array-literal
call         ::= ident "(" [ expr { "," expr } ] ")"
```

A float literal needs digits on both sides of its dot; `0..10` stays an integer
range because the dot is followed by another dot. An `expr-stmt` is valid only when `expr` is an assignment to a name
(`E2003` otherwise), a struct-field assignment or a call, optionally parenthesised (`E2004` otherwise).
A `match` is a statement, never an expression. A postfix `?` is a propagation and is
legal only as the whole initializer of an `i64` binding in an `Outcome` function (§6.5).
Operator precedence and associativity follow the tiers in §6.1; `-x`, `!x`
and `~x` bind tightest and nest right-associatively.

## 14. Style rules for generated code

An LLM writing Cairn MUST:

1. Use `fn`, never `function`/`func`/`def`.
2. Declare every binding with an explicit type (`i64`, `f64`, `usize`, `u8`, `u32`, `u64`, `[N]T`, `[]T`, a struct or an enum) and an initializer of that type; end every function path with `return expr;`.
3. Call with exact arity; use `print(x)` only as a call, never as a value.
4. Keep one flat scope: never redeclare a name in the same function.
5. Put `main` as `fn main() -> i64` with no parameters.
6. Name files `*.crn`; import other files with top-level `import "relative/path.crn";`.
7. Never invent string variables, packages, wildcard `use`, re-exports (`pub use`),
   closures, classes, traits, lifetimes, `unsafe`, or exceptions. Inline `mod` blocks with
   `pub` visibility, file modules (`mod name;`), `use path [as alias];`, the predeclared
   `Outcome`/`Ok`/`Err`, function values `fn(T, ...) -> R` (§6.6), monomorphised generic
   functions `fn name<T>(...)` (§6.7) and the builtins `capabilities` publishes are the
   whole surface; a builtin beyond it does not exist. Use `return Ok(v);`/`return
   Err(c);` and `let x: i64 = call(...)?;` only in functions returning `Outcome`; a `fn`
   type takes scalar parameters only and returns a scalar; a type parameter is a bare
   scalar type name; a non-`pub` module member is used only inside its module; a `use`
   applies only after it in its module and needs a visible target.
8. Declare local path dependencies only in `cairn.toml` beside the main source (`[package]`
   name and version, `[dependencies]` `name = { path = "..." }`); a dependency directory
   has its own `cairn.toml` and a root source `<name>.crn`. Never reference a package
   registry or network fetch, and keep manifests strict (no unknown sections or keys).

Illegal (do not emit):

```
function main(): i32 {}
fn main() {}
let x = 1;
x: i64 = 1;
for (i = 0;;) {}
match x { _ => {} }
use std.io.Writer;
extern "C" write(...);
#if target.os == "windows"
```

## 15. Reference hello (canonical)

```cairn
// The smallest complete Cairn program: one expression, one call, one exit code.
fn main() -> i64 {
    print(40 + 2);
    return 0;
}
```

This is `examples/hello.crn` verbatim. It prints `42` and exits `0`.
(Cf. Alloy SPEC §15: Alloy's hello prints a string through `Writer`/DI;
Cairn's hello prints an integer through the single builtin. The difference
is the backend probe's starting exhibit.)

## 16. Acceptance checklist

A source file is valid Cairn 0.2 if every box ticks:

- [ ] Every routine uses `fn` and declares a return type: a scalar (`i64`, `f64`, `usize`, `u8`, `u32`, `u64`), a slice `[]T`, a struct or an enum
- [ ] Every binding is `let name: T = expr;`, `var name: T = expr;`, an array form
      `var name: [N]T = [v; N];` / `var name: [N]T = [e0, e1, ...];`, or a struct, enum or slice
      initializer, with `T` a declared type, never redeclared
- [ ] No scalar type name besides `i64`, `f64`, `usize`, `u8`, `u32` and `u64` appears (`[N]T` array annotations excepted)
- [ ] `Outcome`, `Ok` and `Err` are used as predeclared (never declared); `?` sits only as the whole initializer of an `i64` binding in a function returning `Outcome` (§6.5)
- [ ] A function value has type `fn(T, ...) -> R` (scalar parameters and return, at most four), and every binding, argument, return and call through it matches that signature (§6.6)
- [ ] A generic function declares its type parameters `fn name<T, ...>` as bare scalar type names, each the whole type of at least one parameter, and every call's concrete types are inferable and consistent (§6.7)
- [ ] A non-`pub` module member is used only inside its defining module or a module nested in it, nested `mod` blocks name `outer::inner::member`, and no module path is declared twice or collides (`E3051`, `E3052`; §3)
- [ ] Every `mod name;` has a `name.crn` or `name/mod.crn` file beside its source (no cycles), and every `use path [as alias];` names a declared visible target after the `use` and binds a fresh name in its module (`E2001`, `E3007`, `E3051`, `E3006`; §3)
- [ ] Every `cairn.toml` names `[package]` name and version, every dependency key matches its directory's package name (and version pin when given), has a `<name>.crn` root source, and forms no cycle (`E2007`; §3)
- [ ] Every `i64`/`f64` crossing is an explicit `as` cast; no implicit mix (`E3019`/`E3020`)
- [ ] Every `usize`/`u8`/`u32`/`u64` value is non-negative and within its range (`E3022`/`E3023`/`E1003`)
- [ ] Float literals are finite and use digits on both sides of the dot
- [ ] Every array index is a literal in `0 .. N-1`, or reads or overwrites no slot outside the array
- [ ] Every call has exact arity per §10 (`exit` sits only as its own statement)
- [ ] `fn main() -> i64` exists, takes no parameters, and every function ends in `return`
- [ ] No statement besides assignment or call sits bare; `break`/`continue` are inside a loop (a `while` or a `for`)
- [ ] `rust/target/release/cairn-rs.exe check file.crn --json` reports `ok: true`
- [ ] `rust/target/release/cairn-rs.exe verify file.crn` reports verified (same ten `V####` rules as a built `.exe`)
- [ ] `rust/target/release/cairn-rs.exe run file.crn` prints the expected integers and forwards the expected exit code

Non-goals for 0.2.0 (explicit): `u64` operator typing (the `u*` builtins carry the
unsigned comparison, division, remainder and logical shift), classes, interfaces,
pointers, generic structs or enums, explicit type arguments at call sites, closures, extern
callbacks, a generic `Result` or `Option`, exceptions, threads, GC,
conditional compilation, a package registry or network dependency fetching, `pub use`
re-exports, wildcard `use`, dynamic libraries, Linux `extern` imports, and any standard
library beyond the builtins `capabilities` publishes. `f64`, `usize`, `u8`, `u32`,
`u64`, compact array element sizes, structs, enums, `match`, `const` tables, slices,
`extern`, `import`, inline `mod` blocks with `pub` visibility and nested modules, file
modules (`mod name;`), `use` aliases, local path packages (`cairn.toml`), function values
and monomorphised generic functions are part of 0.2.0.

## 17. Stability and deprecation

The contract is published by `capabilities.stability` and recorded in ADR-727:

- Every published code, keyword, type, limit, builtin name, target and manifest key is
  part of the stable surface while `stability.status` is `stable`. Changing its meaning
  or reusing it requires an ADR and a test that fails first; the documented precedence
  (emitted bytes, `capabilities`, `codes.rs` plus README, then this file) decides
  conflicts.
- A deprecated surface keeps working for one minor version: the ADR names the
  replacement, the old form stays accepted until the next minor release, and both
  forms are covered by tests.
- `E1002` and `E3002` are reserved and never emitted; a retired code is never reused for
  a new meaning.
- New features enter as experimental only by naming them so in an ADR and in
  `capabilities`; 0.2.0 declares no experimental surface.
