//! The machine-readable description of the compiler surface.
//!
//! A small JSON value tree is built functionally and rendered at the edge. The rendering matches
//! Python's `json.dumps(..., indent=2)` so the canonical manifest is byte-identical.

use crate::codes::REGISTRY;
use crate::diagnostics::json_string;
use crate::image::IMPORTS;
use crate::optimize::{INT64_MAX, INT64_MIN};
use crate::parser::{PRECEDENCE, TYPE_NAMES, UNARY_OPERATORS};
use crate::runtime;
use crate::sema::{BUILTINS, MAX_PARAMETERS};
use crate::values::VALUES;
use crate::version::{LANGUAGE_VERSION, VERSION};

#[derive(Debug, Clone)]
enum Json {
    String(String),
    Number(String),
    Object(Vec<(String, Json)>),
    Array(Vec<Json>),
}

impl Json {
    fn string(value: &str) -> Self {
        Self::String(value.to_string())
    }

    fn number(value: impl std::fmt::Display) -> Self {
        Self::Number(value.to_string())
    }

    /// Render with Python's `json.dumps(indent=2)` layout and ASCII escaping.
    fn render(&self, level: usize, out: &mut String) {
        match self {
            Self::String(value) => out.push_str(&json_string(value)),
            Self::Number(value) => out.push_str(value),
            Self::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    out.push_str(&" ".repeat((level + 1) * 2));
                    item.render(level + 1, out);
                    if index + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str(&" ".repeat(level * 2));
                out.push(']');
            }
            Self::Object(fields) => {
                if fields.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                for (index, (key, value)) in fields.iter().enumerate() {
                    out.push_str(&" ".repeat((level + 1) * 2));
                    out.push_str(&json_string(key));
                    out.push_str(": ");
                    value.render(level + 1, out);
                    if index + 1 < fields.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                out.push_str(&" ".repeat(level * 2));
                out.push('}');
            }
        }
    }

    fn to_json(&self) -> String {
        let mut out = String::new();
        self.render(0, &mut out);
        out
    }
}

fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

/// The whole surface as one JSON-serialisable value.
fn capabilities() -> Json {
    let mut tiers: Vec<(u8, Vec<&str>)> = Vec::new();
    for (symbol, level) in PRECEDENCE {
        if let Some(entry) = tiers.iter_mut().find(|(found, _)| found == level) {
            entry.1.push(symbol);
        } else {
            tiers.push((*level, vec![symbol]));
        }
    }
    tiers.sort_by_key(|(level, _)| *level);
    let operators = Json::Array(
        tiers
            .into_iter()
            .map(|(tier, mut symbols)| {
                symbols.sort_unstable();
                object(vec![
                    ("tier", Json::number(tier)),
                    ("operators", Json::Array(symbols.into_iter().map(Json::string).collect())),
                ])
            })
            .collect(),
    );
    let mut builtins: Vec<(&str, usize)> = BUILTINS.iter().map(|(name, arity)| (*name, *arity)).collect();
    builtins.sort_by_key(|(name, _)| *name);
    let builtin_json = Json::Object(
        builtins
            .into_iter()
            .map(|(name, arity)| {
                (name.to_string(), object(vec![
                    ("parameters", Json::number(arity)),
                    ("returns", Json::string("its argument")),
                ]))
            })
            .collect(),
    );
    let imports = Json::Object(
        IMPORTS.iter().map(|name| (name.to_string(), Json::string("kernel32.dll"))).collect(),
    );
    object(vec![
        ("name", Json::string("cairn")),
        ("version", Json::string(VERSION)),
        ("language_version", Json::string(LANGUAGE_VERSION)),
        ("stability", object(vec![
            ("status", Json::string("stable")),
            ("policy", Json::string("ADR-727")),
            ("reuse_rule", Json::string("a published code, keyword, type, limit or builtin name never changes meaning or is reused without an ADR")),
            ("deprecation", Json::string("one minor version: a deprecated name keeps working until the next minor release")),
            ("reserved_codes", Json::Array(vec![
                Json::string("E1002"),
                Json::string("E3002"),
            ])),
        ])),
        ("core_values", Json::Array(VALUES.iter().map(|value| object(vec![
            ("key", Json::string(value.key)),
            ("name", Json::string(value.name)),
            ("claim", Json::string(value.claim)),
            ("evidence", Json::string(value.evidence)),
        ])).collect())),
        ("target", object(vec![
            ("default", Json::string("windows")),
            ("os", Json::string("windows")),
            ("architecture", Json::string("x86-64")),
            ("format", Json::string("PE32+ console")),
            ("sections", object(vec![
                (".text", Json::string("executable code")),
                (".rdata", Json::string("import names and string constants")),
                (".data", Json::string("the import address table")),
            ])),
            ("imports", imports.clone()),
        ])),
        ("targets", Json::Array(vec![
            object(vec![
                ("name", Json::string("windows")),
                ("os", Json::string("windows")),
                ("architecture", Json::string("x86-64")),
                ("format", Json::string("PE32+ console")),
                ("sections", object(vec![
                    (".text", Json::string("executable code")),
                    (".rdata", Json::string("import names and string constants")),
                    (".data", Json::string("the import address table")),
                ])),
                ("imports", imports),
            ]),
            object(vec![
                ("name", Json::string("linux")),
                ("os", Json::string("linux")),
                ("architecture", Json::string("x86-64")),
                ("format", Json::string("ELF64 executable")),
                ("program_headers", Json::Array(vec![
                    Json::string("PT_LOAD: headers, .text and read-only data"),
                    Json::string("PT_LOAD: writable data"),
                ])),
                ("imports", Json::string("none: user extern imports are not available on the linux target")),
            ]),
        ])),
        ("types", Json::Array(TYPE_NAMES.iter().map(|name| Json::string(name)).collect())),
        ("casts", object(vec![
            ("syntax", Json::string("expr as T")),
            ("targets", Json::Array(TYPE_NAMES.iter().map(|name| Json::string(name)).collect())),
            ("i64_to_f64", Json::string("rounds to the nearest f64")),
            ("f64_to_i64", Json::string("truncates toward zero; NaN or out-of-range gives i64.min")),
        ])),
        ("literals", object(vec![
            ("integer", Json::string("decimal, hex (0x), octal (0o) or binary (0b), with '_' between digits, signed 64-bit")),
            ("usize", Json::string("non-negative integer literal in any spelling, 0..9223372036854775807 in 0.2.0")),
            ("u8", Json::string("non-negative integer literal in any spelling, 0..255")),
            ("u32", Json::string("non-negative integer literal in any spelling, 0..4294967295")),
            ("u64", Json::string("non-negative integer literal in any spelling, 0..18446744073709551615")),
            ("float", Json::string("decimal digits with '_' separators, a fraction or exponent, finite IEEE-754 double")),
            ("boolean", Json::string("true is 1, false is 0")),
            ("string", Json::string("double-quoted, NUL-terminated, an i64 handle")),
        ])),
        ("statements", Json::Array([
            "let", "var", "assignment", "if/else", "while", "for", "return",
            "break", "continue", "block",
        ].into_iter().map(Json::string).collect())),
        ("operators_by_precedence", operators),
        ("unary_operators", Json::Array(UNARY_OPERATORS.iter().map(|op| Json::string(op)).collect())),
        ("builtins", builtin_json),
        ("comments", Json::string("// to the end of the line")),
        ("limits", object(vec![
            ("parameters_per_function", Json::number(MAX_PARAMETERS)),
            ("integer_min", Json::number(INT64_MIN)),
            ("integer_max", Json::number(INT64_MAX)),
            ("usize_max", Json::number(INT64_MAX)),
            ("u8_max", Json::number(255)),
            ("u32_max", Json::number(4_294_967_295i64)),
            ("u64_max", Json::number(u64::MAX)),
            ("float_range", Json::string("finite f64, about -1.8e308 .. 1.8e308")),
            ("elements_per_array", Json::number(65536)),
            ("identifiers", Json::string("ASCII letters, digits and underscore; no shadowing")),
        ])),
        ("externs", object(vec![
            ("syntax", Json::string("extern fn Name(a: i64, ...) -> i64;  or  extern \"ws2_32.dll\" fn Name(a: i64, ...) -> i64;  or  extern fn Name(...);")),
            ("library", Json::string("kernel32.dll by default; a \"name.dll\" qualifier imports from that DLL instead; declared imports join that DLL's IAT group")),
            ("arguments", Json::string("scalars and pointers, at most sixteen; first four in rcx/rdx/r8/r9, the rest on the stack above 32 bytes of shadow space")),
            ("call", Json::string("32 bytes of shadow space, rsp 16-byte aligned at the call")),
            ("result", Json::string("scalar, or none; a void result cannot initialize a binding")),
            ("pointer_arguments", Json::string("*u8 takes a []u8 (its data word), a literal (NUL-terminated copy) or an integer address; length is a separate parameter")),
            ("struct_pointers", Json::string("*Name (Name a declared struct) takes a binding of that struct; the pointer addresses a call-site copy of its slots in the C-facing layout (see layout.ffi) for the duration of the call; any other argument is E3048")),
        ])),
        ("modules", object(vec![
            ("inline", Json::string("mod name { pub fn ...; pub const ...; pub struct ...; pub enum ...; pub extern ...; pub mod inner { ... } } registers members as name::member; a member without 'pub' is private to the module")),
            ("nested", Json::string("a mod block inside a mod block registers under outer::inner:: (a::b::member); a nested module is private unless marked 'pub mod'")),
            ("qualified_calls", Json::string("name::function(...), name::Type(...), name::Variant and nested a::b::member refer to module members like top-level names")),
            ("visibility", Json::string("pub makes a module member (function, constant, struct, enum, extern, nested module) visible outside its module; a non-pub member is private to the defining module and the modules nested in it (E3051); top-level declarations are always visible and 'pub' there is a no-op")),
            ("scoped_members", Json::string("inside a module an unqualified member name (call, type, constructor, variant, match arm, const, const table or relative a::b path) resolves to the enclosing module first, then outer modules and top-level names")),
            ("duplicates", Json::string("a module path declared twice, or colliding with another declaration of the same name, is E3052")),
            ("file_modules", Json::string("a line 'mod name;' (or 'pub mod name;') at top level or inside a module body expands the file 'name.crn' (or 'name/mod.crn') beside the source into an inline 'mod name { ... }' block before parsing (ADR-740); a missing file or a cycle is E2001; spans inside the file report the including path, like imports")),
            ("imports", Json::string("top-level import \"relative/path.crn\"; includes that file once (diamond-deduplicated, cycle-checked) before parsing")),
            ("use", Json::string("'use path::to::member [as alias];' at top level or inside a mod body binds the alias (or the last path segment) to that member or module in the current module and its nested modules (ADR-740); the target must be declared (E3007) and visible from the using module (E3051); a bound name declared twice or colliding with a member of the same module is E3006; local bindings shadow aliases; a module alias qualifies paths (g::Point, g::f()) and member aliases work in calls, constants, constant tables, types, constructors, variants and match arms; the use applies only to declarations after it in the file; 'pub use' re-exports are rejected (E2001)")),
        ])),
        ("packages", object(vec![
            ("manifest", Json::string("cairn.toml beside the main source: [package] name = \"pkg\" and version = \"0.1.0\", optional [dependencies] with one line per dependency 'name = { path = \"relative/dir\" }' or with ', version = \"x.y.z\"' (ADR-741); only [package] and [dependencies] sections are accepted, comments start with '#'")),
            ("dependencies", Json::string("local path dependencies only: each dependency directory carries its own cairn.toml (same name and, when pinned, the requested version) and its root source '<name>.crn' beside it; registry and network fetching do not exist")),
            ("resolution", Json::string("deterministic dependency-first order: a dependency's own dependencies are resolved before it, declaration order breaks ties, visited directories are canonicalized; duplicate dependency names with different paths and cycles are E2007")),
            ("exposure", Json::string("each dependency root source is expanded (imports and 'mod name;' file modules relative to that source) and wrapped as a top-level 'mod name { ... }' block before the main source: pub members are usable as name::member or through 'use name::member;', non-pub members stay private (E3051), and a dependency module name colliding with a local module is E3052")),
            ("errors", Json::string("a malformed manifest, missing dependency directory/manifest/root source, name or version mismatch, duplicate path or cycle is E2007")),
        ])),
        ("stdlib", object(vec![
            ("package", Json::string("lib/std is a local path-dependency package named 'std' (version 0.1.0, no dependencies) of ordinary Cairn modules written over the builtin surface (ADR-742); depend on it with 'std = { path = \"path/to/cairn/lib/std\" }' in cairn.toml")),
            ("modules", object(vec![
                ("scalar", Json::string("generic helpers max_of<T>, min_of<T>, clamp_of<T> over any scalar type (monomorphised per concrete call)")),
                ("num", Json::string("i64 helpers is_even, is_odd, div_floor, div_ceil, mod_floor (division by zero answers 0; i64.min / -1 still traps), median3, percent_of (truncated toward zero)")),
                ("outcome", Json::string("helpers over the predeclared Outcome: is_ok, unwrap_or, code_or")),
                ("bytes", Json::string("byte-slice helpers is_blank and trim_span_len over ASCII blank bytes (space, tab, LF, CR)")),
                ("sync", Json::string("spin-lock helpers lock_acquire and lock_release over the atomic builtins: the first eight-byte word of a []u8 block is 0 when free and 1 when held (ADR-746)")),
                ("json", Json::string("a JSON toolkit over one tagged i64 word per value: parse reports errors as a tag read through error_offset, len/get/has/key_at/val_at walk objects and arrays, as_int/as_bool/as_float/as_str unwrap, from_* build values, and stringify renders canonical text (ADR-756)")),
            ])),
            ("compiler_core", Json::string("separate from the stdlib: lib/core.crn is the Cairn-written compiler core prepended only by the self-hosting smoke diagnostic and is not part of package 'std'")),
        ])),
        ("core", object(vec![
            ("file", Json::string("lib/core.crn")),
            ("convention", Json::string("prepend the fragment to a program; it has no main")),
            ("strings", Json::string("buf_put_char, buf_put_str, buf_put_i64 (decimal, negatives)")),
            ("symbols", Json::string("name_hash (djb2), sym_lookup, sym_intern over Map")),
            ("hex", Json::string("buf_put_hex: lowercase hex of the unsigned bit pattern")),
            ("compare", Json::string("str_compare(left, right) -> -1, 0 or 1 over slices")),
            ("tokenizer", Json::string("Token enum with comment skipping and multi-character operators; token_at(text, pos) -> Token")),
            ("expressions", Json::string("tokenize, then a flat node arena (kind, value, first_child, next_sibling) for numbers, names, calls, binary operators, return, let and blocks")),
            ("type_check", Json::string("hash-keyed type stack and check_expr over the node arena; undeclared names and mismatched returns are diagnostics")),
            ("parser", Json::string("Decl enum and collect_decls: (offset, length) records into the source")),
            ("namespace", Json::string("the fragment shares the program namespace (ADR-402)")),
        ])),
        ("arena", object(vec![
            ("storage", Json::String(format!("one static .bss region ({} MiB) plus a byte cursor; no syscall", runtime::ARENA_SIZE >> 20))),
            ("arena_alloc", Json::string("arena_alloc(n) -> []u8; traps with exit 3 when exhausted")),
            ("arena_mark", Json::string("arena_mark() -> i64; current bump arena cursor offset")),
            ("arena_reset", Json::string("arena_reset(mark) -> i64; restores the arena cursor (traps exit 3 if out of range)")),
            ("slice_from", Json::string("slice_from(address, len) -> []u8")),
            ("buf", Json::string("Buf is a built-in struct { data, len, cap }; buf_new(cap) -> Buf")),
            ("buf_push", Json::string("buf_push(b, byte) -> Buf; grows (8, then doubling) when len == cap")),
            ("buf_view", Json::string("buf_view(b) -> []u8 over the written bytes")),
            ("buf_len", Json::string("buf_len(b) -> i64; current byte count")),
            ("buf_clear", Json::string("buf_clear(b) -> Buf; resets length to 0 while keeping capacity")),
            ("buf_pop", Json::string("buf_pop(b) -> Buf; removes last byte if non-empty")),
            ("buf_truncate", Json::string("buf_truncate(b, new_len) -> Buf; clamps Buf length to new_len (0 if <= 0)")),
            ("map", Json::string("Map is a built-in {keys, values, len, cap}: parallel arrays in the arena")),
            ("map_new", Json::string("map_new(cap) -> Map; fixed capacity in this wave")),
            ("map_set", Json::string("map_set(m, key, value) -> Map; overwrites a found key, traps when full")),
            ("map_get", Json::string("map_get(m, key) -> i64; zero on a miss")),
            ("map_has", Json::string("map_has(m, key) -> 1/0, so a stored zero is distinguishable")),
            ("map_len", Json::string("map_len(m) -> i64; current entry count")),
            ("map_del", Json::string("map_del(m, key) -> Map; swap-removes key if present")),
            ("mem_set", Json::string("mem_set(dst, byte, count) -> i64; checked byte fill over []u8")),
            ("mem_copy", Json::string("mem_copy(dst, src, count) -> i64; checked byte copy over []u8")),
            ("mem_cmp", Json::string("mem_cmp(a, b, count) -> -1/0/1; checked unsigned byte compare over []u8")),
            ("parse_i64", Json::string("parse_i64(s) -> i64; parses signed decimal []u8 (0 if invalid)")),
            ("is_i64", Json::string("is_i64(s) -> 1/0; validates signed decimal []u8")),
            ("eprint_str", Json::string("eprint_str(s) -> i64; writes []u8 directly to stderr")),
            ("str_concat", Json::string("str_concat(s, t) -> str; arena copy of s then t then the NUL (ADR-755)")),
            ("str_from_bytes", Json::string("str_from_bytes(b) -> str; arena copy of a []u8 slice plus the NUL; an embedded NUL truncates the logical length (ADR-755)")),
            ("str_from_i64", Json::string("str_from_i64(n) -> str; signed decimal rendering of n in the arena (ADR-755)")),
            ("str_from_f64", Json::string("str_from_f64(x, decimals) -> str; x with 0..15 decimals, rounded half away from zero; out-of-range decimals traps (ADR-755)")),
            ("str_slice", Json::string("str_slice(s, start, end) -> str; arena copy of s[start..end]; end clamps to the length, start > end gives the empty string, a negative index traps (ADR-755)")),
            ("time_ms", Json::string("time_ms() -> i64; monotonic milliseconds")),
            ("sleep_ms", Json::string("sleep_ms(ms) -> i64; sleeps for ms milliseconds")),
            ("fs_write", Json::string("fs_write(path, data) -> i64; writes []u8 to file, -1 on error")),
            ("fs_read", Json::string("fs_read(path) -> []u8; reads whole file into arena, empty slice on error")),
            ("fs_exists", Json::string("fs_exists(path) -> 1/0; whether path exists")),
            ("fs_remove", Json::string("fs_remove(path) -> 1/0; deletes file")),
            ("fs_mkdir", Json::string("fs_mkdir(path) -> 1/0; creates directory")),
            ("fs_rmdir", Json::string("fs_rmdir(path) -> 1/0; removes empty directory")),
            ("fs_rename", Json::string("fs_rename(from, to) -> 1/0; renames/moves file")),
            ("fs_cwd", Json::string("fs_cwd() -> []u8; current working directory in arena")),
            ("fs_chdir", Json::string("fs_chdir(path) -> 1/0; changes current working directory")),
            ("env_get", Json::string("env_get(name) -> []u8; environment variable value, empty slice if unset")),
            ("env_set", Json::string("env_set(name, value) -> 1/0; sets environment variable (Windows PE)")),
            ("rand_u64", Json::string("rand_u64() -> i64; 64 bits of OS cryptographic randomness")),
            ("rand_range", Json::string("rand_range(lo, hi) -> i64; OS random integer in [lo, hi), or lo if hi <= lo")),
            ("slice_eq", Json::string("slice_eq(a, b) -> 1/0; byte-slice equality")),
            ("buf_push_str", Json::string("buf_push_str(b, s) -> Buf; bulk-appends []u8 slice to Buf")),
            ("buf_push_i64", Json::string("buf_push_i64(b, n) -> Buf; formats signed i64 decimal into Buf")),
            ("buf_push_hex", Json::string("buf_push_hex(b, n) -> Buf; formats unsigned 64-bit hex into Buf")),
            ("buf_push_f64", Json::string("buf_push_f64(b, x, prec) -> Buf; formats f64 with prec decimal digits into Buf")),
            ("buf_push_f64_le", Json::string("buf_push_f64_le(b, x) -> Buf; appends 8-byte little-endian IEEE-754 f64 to Buf")),
            ("buf_push_f64_be", Json::string("buf_push_f64_be(b, x) -> Buf; appends 8-byte big-endian IEEE-754 f64 to Buf")),
            ("buf_push_f32_le", Json::string("buf_push_f32_le(b, x) -> Buf; converts f64 to IEEE-754 f32 and appends 4 little-endian bytes to Buf")),
            ("buf_push_f32_be", Json::string("buf_push_f32_be(b, x) -> Buf; converts f64 to IEEE-754 f32 and appends 4 big-endian bytes to Buf")),
            ("buf_push_repeat", Json::string("buf_push_repeat(b, byte, count) -> Buf; appends count copies of byte to Buf")),
            ("buf_push_u16_le", Json::string("buf_push_u16_le(b, v) -> Buf; appends 2-byte little-endian u16 to Buf")),
            ("buf_push_u16_be", Json::string("buf_push_u16_be(b, v) -> Buf; appends 2-byte big-endian u16 to Buf")),
            ("buf_push_u32_le", Json::string("buf_push_u32_le(b, v) -> Buf; appends 4-byte little-endian u32 to Buf")),
            ("buf_push_i64_le", Json::string("buf_push_i64_le(b, v) -> Buf; appends 8-byte little-endian i64 to Buf")),
            ("buf_push_u32_be", Json::string("buf_push_u32_be(b, v) -> Buf; appends 4-byte big-endian u32 to Buf")),
            ("buf_push_i64_be", Json::string("buf_push_i64_be(b, v) -> Buf; appends 8-byte big-endian i64 to Buf")),
            ("buf_set_u16_le", Json::string("buf_set_u16_le(b, offset, v) -> Buf; checked in-place 2-byte little-endian u16 write")),
            ("buf_set_u32_le", Json::string("buf_set_u32_le(b, offset, v) -> Buf; checked in-place 4-byte little-endian u32 write")),
            ("buf_set_u16_be", Json::string("buf_set_u16_be(b, offset, v) -> Buf; checked in-place 2-byte big-endian u16 write")),
            ("buf_set_u32_be", Json::string("buf_set_u32_be(b, offset, v) -> Buf; checked in-place 4-byte big-endian u32 write")),
            ("buf_set_u64_le", Json::string("buf_set_u64_le(b, offset, v) -> Buf; checked in-place 8-byte little-endian u64 write")),
            ("buf_set_u64_be", Json::string("buf_set_u64_be(b, offset, v) -> Buf; checked in-place 8-byte big-endian u64 write")),
            ("buf_set_f32_le", Json::string("buf_set_f32_le(b, offset, x) -> Buf; checked in-place 4-byte little-endian IEEE-754 f32 write (from f64)")),
            ("buf_set_f32_be", Json::string("buf_set_f32_be(b, offset, x) -> Buf; checked in-place 4-byte big-endian IEEE-754 f32 write (from f64)")),
            ("buf_set_f64_le", Json::string("buf_set_f64_le(b, offset, x) -> Buf; checked in-place 8-byte little-endian IEEE-754 double write")),
            ("buf_set_f64_be", Json::string("buf_set_f64_be(b, offset, x) -> Buf; checked in-place 8-byte big-endian IEEE-754 double write")),
            ("bytes_find", Json::string("bytes_find(hay, needle) -> i64; first byte index or -1")),
            ("bytes_rfind", Json::string("bytes_rfind(hay, needle) -> i64; last byte index or -1")),
            ("bytes_rfind_nocase", Json::string("bytes_rfind_nocase(hay, needle) -> i64; last ASCII case-insensitive byte index or -1")),
            ("bytes_contains", Json::string("bytes_contains(hay, needle) -> 1/0; whether hay contains needle")),
            ("bytes_contains_nocase", Json::string("bytes_contains_nocase(hay, needle) -> 1/0; ASCII case-insensitive containment check")),
            ("bytes_trim", Json::string("bytes_trim(s) -> []u8; strips leading/trailing ASCII whitespace without allocation")),
            ("bytes_trim_left", Json::string("bytes_trim_left(s) -> []u8; strips leading ASCII whitespace without allocation")),
            ("bytes_trim_right", Json::string("bytes_trim_right(s) -> []u8; strips trailing ASCII whitespace without allocation")),
            ("bytes_trim_chars", Json::string("bytes_trim_chars(s, chars) -> []u8; strips any byte in chars from both ends without allocation")),
            ("bytes_trim_left_chars", Json::string("bytes_trim_left_chars(s, chars) -> []u8; strips any byte in chars from the start without allocation")),
            ("bytes_trim_right_chars", Json::string("bytes_trim_right_chars(s, chars) -> []u8; strips any byte in chars from the end without allocation")),
            ("bytes_escape_regex", Json::string("bytes_escape_regex(s) -> []u8; precedes POSIX regex metacharacters (. ^ $ * + ? ( ) [ ] { } | \\\\) with a backslash")),
            ("bytes_unescape_regex", Json::string("bytes_unescape_regex(s) -> []u8; removes backslashes before following bytes (trailing backslash kept)")),
            ("bytes_chomp", Json::string("bytes_chomp(s) -> []u8; strips one trailing newline and its preceding CR without allocation")),
            ("bytes_split_whitespace", Json::string("bytes_split_whitespace(s, index) -> []u8; 0-based whitespace-separated token without allocation (empty if out of range)")),
            ("bytes_hexdump", Json::string("bytes_hexdump(s) -> []u8; lowercase hex pairs separated by spaces, newline after each 16th byte")),
            ("bytes_line_count", Json::string("bytes_line_count(s) -> i64; line count: newlines plus one when non-empty and not newline-terminated")),
            ("bytes_line", Json::string("bytes_line(s, index) -> []u8; 0-based line slice without allocation (trailing CR stripped; empty if out of range)")),
            ("bytes_starts_with", Json::string("bytes_starts_with(s, prefix) -> 1/0; binary-safe prefix check")),
            ("bytes_starts_with_nocase", Json::string("bytes_starts_with_nocase(s, prefix) -> 1/0; ASCII case-insensitive prefix check")),
            ("bytes_ends_with", Json::string("bytes_ends_with(s, suffix) -> 1/0; binary-safe suffix check")),
            ("bytes_ends_with_nocase", Json::string("bytes_ends_with_nocase(s, suffix) -> 1/0; ASCII case-insensitive suffix check")),
            ("bytes_count_byte", Json::string("bytes_count_byte(s, byte) -> i64; count occurrences of byte (low 8 bits) in []u8")),
            ("bytes_word_count", Json::string("bytes_word_count(s) -> i64; count whitespace-separated tokens (space, tab, LF, CR)")),
            ("bytes_to_lower", Json::string("bytes_to_lower(s) -> []u8; ASCII lowercase copy in arena")),
            ("bytes_to_upper", Json::string("bytes_to_upper(s) -> []u8; ASCII uppercase copy in arena")),
            ("bytes_swap_case", Json::string("bytes_swap_case(s) -> []u8; ASCII case-swapped copy in arena (leaves other bytes unchanged)")),
            ("bytes_capitalize", Json::string("bytes_capitalize(s) -> []u8; arena copy with first ASCII lowercase letter uppercased and later ASCII uppercase letters lowercased")),
            ("bytes_title_case", Json::string("bytes_title_case(s) -> []u8; arena copy capitalizing the first ASCII letter of each word and lowercasing the rest")),
            ("bytes_json_escape", Json::string("bytes_json_escape(s) -> []u8; JSON string escaping without quotes in arena (\\\" \\\\ \\b \\f \\n \\r \\t \\u00XX)")),
            ("bytes_json_unescape", Json::string("bytes_json_unescape(s) -> []u8; strict JSON string unescaping including \\uXXXX and surrogate pairs (empty if invalid)")),
            ("bytes_html_escape", Json::string("bytes_html_escape(s) -> []u8; escapes &, <, >, \\\", ' as HTML entities in arena")),
            ("bytes_html_unescape", Json::string("bytes_html_unescape(s) -> []u8; decodes &amp; &lt; &gt; &quot; &#39; (unknown entities copied verbatim)")),
            ("bytes_c_escape", Json::string("bytes_c_escape(s) -> []u8; C escape sequences for \\\\, \\\", \\n, \\r, \\t and other control bytes as \\xHH")),
            ("bytes_c_unescape", Json::string("bytes_c_unescape(s) -> []u8; decodes \\\\ \\\" \\' \\n \\r \\t \\0 \\xHH escapes (empty if malformed)")),
            ("bytes_form_encode", Json::string("bytes_form_encode(s) -> []u8; application/x-www-form-urlencoded encoding (space as +, unreserved raw, else %XX)")),
            ("bytes_form_decode", Json::string("bytes_form_decode(s) -> []u8; form decoding (+ as space and %XX; empty on invalid %XX)")),
            ("bytes_csv_escape", Json::string("bytes_csv_escape(s, sep) -> []u8; RFC 4180 field quoting when s has quote, sep, CR or LF; unchanged otherwise")),
            ("bytes_csv_unescape", Json::string("bytes_csv_unescape(s) -> []u8; strips enclosing double quotes and unescapes doubled quotes (unchanged if not quoted)")),
            ("bytes_between", Json::string("bytes_between(s, open, close) -> []u8; zero-allocation slice between first open and next close (empty if missing)")),
            ("bytes_repeat_byte", Json::string("bytes_repeat_byte(byte, count) -> []u8; arena slice of count copies of byte (low 8 bits); empty if count <= 0")),
            ("bytes_glob_match", Json::string("bytes_glob_match(s, pattern) -> 1/0; wildcard match where '*' matches any run and '?' any single byte")),
            ("bytes_xor_bytes", Json::string("bytes_xor_bytes(a, b) -> []u8; arena slice of a[i]^b[i] over min(a.len, b.len) bytes")),
            ("bytes_utf8_truncate", Json::string("bytes_utf8_truncate(s, max_bytes) -> []u8; prefix of at most max_bytes without splitting a UTF-8 sequence (zero allocation)")),
            ("bytes_shell_quote", Json::string("bytes_shell_quote(s) -> []u8; POSIX single-quote shell quoting (safe bytes unchanged, '' for empty)")),
            ("bytes_shell_unquote", Json::string("bytes_shell_unquote(s) -> []u8; strips single quotes and decodes '\\'' sequences (unchanged if not quoted)")),
            ("bytes_rot13", Json::string("bytes_rot13(s) -> []u8; arena copy with ASCII letters rotated by 13 positions (other bytes unchanged)")),
            ("bytes_decapitalize", Json::string("bytes_decapitalize(s) -> []u8; arena copy with the first ASCII uppercase letter lowercased (rest unchanged)")),
            ("bytes_squeeze_whitespace", Json::string("bytes_squeeze_whitespace(s) -> []u8; trims ASCII whitespace and collapses internal runs to one space in arena")),
            ("bytes_last_line", Json::string("bytes_last_line(s) -> []u8; zero-allocation slice after the last LF (one trailing CR stripped; empty if s ends with LF)")),
            ("bytes_reverse_words", Json::string("bytes_reverse_words(s) -> []u8; arena copy with whitespace-separated tokens reversed and joined by single spaces")),
            ("bytes_utf8_substr", Json::string("bytes_utf8_substr(s, start_cp, count_cp) -> []u8; zero-allocation slice of up to count_cp Unicode scalars from start_cp (empty if out of range)")),
            ("bytes_squeeze", Json::string("bytes_squeeze(s, byte) -> []u8; arena copy collapsing consecutive runs of byte (low 8 bits) to one")),
            ("bytes_remove_byte", Json::string("bytes_remove_byte(s, byte) -> []u8; arena copy with all occurrences of byte (low 8 bits) removed")),
            ("bytes_lstrip_byte", Json::string("bytes_lstrip_byte(s, byte) -> []u8; strips leading occurrences of byte (low 8 bits) without allocation")),
            ("bytes_rstrip_byte", Json::string("bytes_rstrip_byte(s, byte) -> []u8; strips trailing occurrences of byte (low 8 bits) without allocation")),
            ("bytes_trim_byte", Json::string("bytes_trim_byte(s, byte) -> []u8; strips the byte (low 8 bits) from both ends without allocation")),
            ("bytes_chr", Json::string("bytes_chr(s, byte) -> i64; first byte index in []u8 or -1")),
            ("bytes_index_of_from", Json::string("bytes_index_of_from(s, needle, from) -> i64; first byte index at/after from (negative clamps to 0), -1 if absent")),
            ("bytes_rchr", Json::string("bytes_rchr(s, byte) -> i64; last byte index in []u8 or -1")),
            ("bytes_sub", Json::string("bytes_sub(s, start, len) -> []u8; bounds-checked sub-slice")),
            ("bytes_concat", Json::string("bytes_concat(a, b) -> []u8; concatenates two byte slices in arena")),
            ("hash_fnv64", Json::string("hash_fnv64(s) -> i64; 64-bit FNV-1a hash of []u8")),
            ("hash_crc32", Json::string("hash_crc32(s) -> i64; IEEE 802.3 CRC-32 of []u8")),
            ("hash_crc32c", Json::string("hash_crc32c(s) -> i64; Castagnoli CRC-32C (0x82F63B78) of []u8")),
            ("hash_sha256", Json::string("hash_sha256(s) -> []u8; 32-byte SHA-256 digest in arena")),
            ("hash_sha256_hex", Json::string("hash_sha256_hex(s) -> []u8; 64 lowercase hex chars of SHA-256 digest in arena")),
            ("hash_sha1", Json::string("hash_sha1(s) -> []u8; 20-byte SHA-1 digest in arena")),
            ("hash_sha1_hex", Json::string("hash_sha1_hex(s) -> []u8; 40 lowercase hex chars of SHA-1 digest in arena")),
            ("hash_sha512", Json::string("hash_sha512(s) -> []u8; 64-byte SHA-512 digest in arena")),
            ("hash_sha512_hex", Json::string("hash_sha512_hex(s) -> []u8; 128 lowercase hex chars of SHA-512 digest in arena")),
            ("hash_sha384", Json::string("hash_sha384(s) -> []u8; 48-byte SHA-384 digest in arena")),
            ("hash_sha384_hex", Json::string("hash_sha384_hex(s) -> []u8; 96 lowercase hex chars of SHA-384 digest in arena")),
            ("hash_sha224", Json::string("hash_sha224(s) -> []u8; 28-byte SHA-224 digest in arena")),
            ("hash_sha224_hex", Json::string("hash_sha224_hex(s) -> []u8; 56 lowercase hex chars of SHA-224 digest in arena")),
            ("hash_sha512_256", Json::string("hash_sha512_256(s) -> []u8; 32-byte SHA-512/256 digest in arena")),
            ("hash_sha512_256_hex", Json::string("hash_sha512_256_hex(s) -> []u8; 64 lowercase hex chars of SHA-512/256 digest in arena")),
            ("hash_hmac_sha256", Json::string("hash_hmac_sha256(key, msg) -> []u8; 32-byte HMAC-SHA256 in arena")),
            ("hash_hmac_sha256_hex", Json::string("hash_hmac_sha256_hex(key, msg) -> []u8; 64 lowercase hex chars of HMAC-SHA256 in arena")),
            ("hash_hmac_sha1", Json::string("hash_hmac_sha1(key, msg) -> []u8; 20-byte HMAC-SHA1 in arena")),
            ("hash_hmac_sha1_hex", Json::string("hash_hmac_sha1_hex(key, msg) -> []u8; 40 lowercase hex chars of HMAC-SHA1 in arena")),
            ("hash_hmac_sha512", Json::string("hash_hmac_sha512(key, msg) -> []u8; 64-byte HMAC-SHA512 in arena")),
            ("hash_hmac_sha512_hex", Json::string("hash_hmac_sha512_hex(key, msg) -> []u8; 128 lowercase hex chars of HMAC-SHA512 in arena")),
            ("hash_hmac_sha384", Json::string("hash_hmac_sha384(key, msg) -> []u8; 48-byte HMAC-SHA384 in arena")),
            ("hash_hmac_sha384_hex", Json::string("hash_hmac_sha384_hex(key, msg) -> []u8; 96 lowercase hex chars of HMAC-SHA384 in arena")),
            ("hash_adler32", Json::string("hash_adler32(s) -> i64; Adler-32 checksum (mod 65521) of []u8")),
            ("hash_djb2", Json::string("hash_djb2(s) -> i64; 32-bit DJB2 hash (seed 5381, h*33+c) of []u8")),
            ("hash_sdbm", Json::string("hash_sdbm(s) -> i64; 32-bit SDBM hash (h*65599+c) of []u8")),
            ("map_key_at", Json::string("map_key_at(m, index) -> i64; bounds-checked key at index")),
            ("map_val_at", Json::string("map_val_at(m, index) -> i64; bounds-checked value at index")),
            ("print_bytes", Json::string("print_bytes(s) -> i64; writes []u8 directly to stdout buffer")),
            ("epoch_ms", Json::string("epoch_ms() -> i64; UTC Unix epoch milliseconds")),
            ("fs_append", Json::string("fs_append(path, data) -> i64; appends []u8 to file, -1 on error")),
            ("fs_size", Json::string("fs_size(path) -> i64; file byte size or -1 on error")),
            ("fs_mtime", Json::string("fs_mtime(path) -> i64; file last-modified Unix epoch seconds or -1 on error")),
            ("fs_is_dir", Json::string("fs_is_dir(path) -> 1/0; whether path is an existing directory")),
            ("fs_is_file", Json::string("fs_is_file(path) -> 1/0; whether path is an existing regular file")),
            ("fs_copy", Json::string("fs_copy(src, dst) -> 1/0; copies file src to dst overwriting if present")),
            ("fs_temp_dir", Json::string("fs_temp_dir() -> []u8; OS temporary directory path in arena")),
            ("env_unset", Json::string("env_unset(name) -> 1/0; removes environment variable (Windows PE)")),
            ("proc_run", Json::string("proc_run(cmd) -> i64; runs subprocess and returns exit code, -1 on spawn error")),
            ("proc_pid", Json::string("proc_pid() -> i64; current OS process ID")),
            ("stdin_read_all", Json::string("stdin_read_all() -> []u8; reads remaining stdin bytes into arena")),
            ("stdin_read_line", Json::string("stdin_read_line() -> []u8; reads one line from stdin stripping \\r\\n or \\n")),
            ("parse_hex", Json::string("parse_hex(s) -> i64; parses unsigned hex []u8 with optional 0x/0X prefix (0 if invalid)")),
            ("is_hex", Json::string("is_hex(s) -> 1/0; validates hex []u8 with optional 0x/0X prefix")),
            ("parse_f64", Json::string("parse_f64(s) -> f64; parses decimal float []u8 (0.0 if invalid)")),
            ("is_f64", Json::string("is_f64(s) -> 1/0; validates decimal float []u8")),
            ("bytes_count", Json::string("bytes_count(hay, needle) -> i64; counts non-overlapping occurrences")),
            ("bytes_count_nocase", Json::string("bytes_count_nocase(hay, needle) -> i64; counts non-overlapping ASCII case-insensitive occurrences")),
            ("bytes_find_nocase", Json::string("bytes_find_nocase(hay, needle) -> i64; first ASCII case-insensitive byte index or -1")),
            ("bytes_replace", Json::string("bytes_replace(s, from, to) -> []u8; replaces all non-overlapping occurrences in arena")),
            ("bytes_replace_nocase", Json::string("bytes_replace_nocase(s, from, to) -> []u8; replaces all non-overlapping ASCII case-insensitive occurrences in arena")),
            ("bytes_repeat", Json::string("bytes_repeat(s, count) -> []u8; repeats []u8 count times in arena")),
            ("bytes_reverse", Json::string("bytes_reverse(s) -> []u8; reverses []u8 copy in arena")),
            ("bytes_cmp", Json::string("bytes_cmp(a, b) -> -1/0/1; lexicographic unsigned byte-slice comparison")),
            ("bytes_eq_ignore_case", Json::string("bytes_eq_ignore_case(a, b) -> 1/0; ASCII case-insensitive byte-slice equality")),
            ("bytes_is_ascii", Json::string("bytes_is_ascii(s) -> 1/0; whether every byte in []u8 is < 128")),
            ("bytes_is_digits", Json::string("bytes_is_digits(s) -> 1/0; non-empty and every byte is an ASCII digit 0-9")),
            ("bytes_is_alpha", Json::string("bytes_is_alpha(s) -> 1/0; non-empty and every byte is an ASCII letter A-Z or a-z")),
            ("bytes_is_alnum", Json::string("bytes_is_alnum(s) -> 1/0; non-empty and every byte is an ASCII letter or digit")),
            ("bytes_is_printable_ascii", Json::string("bytes_is_printable_ascii(s) -> 1/0; non-empty and every byte is in 32..=126")),
            ("bytes_rotate_left", Json::string("bytes_rotate_left(s, n) -> []u8; byte rotation left by n positions in arena (negative rotates right; passthrough if empty or zero)")),
            ("bytes_rotate_right", Json::string("bytes_rotate_right(s, n) -> []u8; byte rotation right by n positions in arena (negative rotates left; passthrough if empty or zero)")),
            ("bytes_pad_left", Json::string("bytes_pad_left(s, width, fill) -> []u8; left-pads []u8 to width in arena")),
            ("bytes_pad_right", Json::string("bytes_pad_right(s, width, fill) -> []u8; right-pads []u8 to width in arena")),
            ("bytes_center", Json::string("bytes_center(s, width, fill) -> []u8; centers []u8 in width bytes padded with fill (extra pad on right)")),
            ("bytes_split_char", Json::string("bytes_split_char(s, byte, index) -> []u8; 0-based delimiter-separated token without allocation (empty tokens kept; empty if out of range)")),
            ("bytes_split_char_count", Json::string("bytes_split_char_count(s, byte) -> i64; token count matching bytes_split_char (0 for empty, else delimiters + 1)")),
            ("bytes_common_prefix", Json::string("bytes_common_prefix(a, b) -> i64; byte length of the longest common prefix")),
            ("bytes_common_suffix", Json::string("bytes_common_suffix(a, b) -> i64; byte length of the longest common suffix")),
            ("bytes_contains_byte", Json::string("bytes_contains_byte(s, byte) -> 1/0; whether the byte (low 8 bits) occurs in []u8")),
            ("bytes_contains_any", Json::string("bytes_contains_any(s, chars) -> 1/0; whether any byte of s occurs in chars (0 when either slice is empty)")),
            ("bytes_count_any", Json::string("bytes_count_any(s, chars) -> i64; number of bytes in s that occur in chars (0 when either slice is empty)")),
            ("bytes_starts_with_any", Json::string("bytes_starts_with_any(s, chars) -> 1/0; whether the first byte of s occurs in chars (0 when either slice is empty)")),
            ("bytes_ends_with_any", Json::string("bytes_ends_with_any(s, chars) -> 1/0; whether the last byte of s occurs in chars (0 when either slice is empty)")),
            ("bytes_levenshtein", Json::string("bytes_levenshtein(a, b) -> i64; Levenshtein edit distance using two arena-backed DP rows")),
            ("bytes_longest_run", Json::string("bytes_longest_run(s, byte) -> i64; longest consecutive run of byte (low 8 bits) in s (0 if absent or empty)")),
            ("bytes_utf8_find", Json::string("bytes_utf8_find(s, cp) -> i64; byte offset of first Unicode scalar equal to cp, or -1 when absent/negative")),
            ("bytes_utf8_byte_index", Json::string("bytes_utf8_byte_index(s, cp_index) -> i64; byte offset of the cp_index-th scalar boundary, len at end, -1 if out of range")),
            ("arg_slice", Json::string("arg_slice(index) -> []u8; command-line argument as zero-copy byte slice")),
            ("hex_encode", Json::string("hex_encode(s) -> []u8; lowercase hex encoding in arena")),
            ("hex_decode", Json::string("hex_decode(s) -> []u8; hex decoding in arena (empty slice on invalid input)")),
            ("base64_encode", Json::string("base64_encode(s) -> []u8; RFC 4648 Base64 encoding in arena")),
            ("base64_decode", Json::string("base64_decode(s) -> []u8; RFC 4648 Base64 decoding in arena (empty slice on invalid input)")),
            ("base64url_encode", Json::string("base64url_encode(s) -> []u8; RFC 4648 section 5 URL-safe Base64 with padding in arena")),
            ("base64url_encode_unpadded", Json::string("base64url_encode_unpadded(s) -> []u8; URL-safe Base64 without '=' padding (JWT style) in arena")),
            ("base64url_decode", Json::string("base64url_decode(s) -> []u8; URL-safe Base64 decoding accepting padded or unpadded input (empty slice on invalid input)")),
            ("path_is_absolute", Json::string("path_is_absolute(s) -> 1/0; true for leading '/' or '\\\\', or drive prefix like 'C:/' / 'C:\\\\'")),
            ("path_normalize", Json::string("path_normalize(path) -> []u8; lexically normalizes separators, '.' and '..' segments, keeping '/' or 'X:/' root (in arena)")),
            ("path_join", Json::string("path_join(a, b) -> []u8; joins two path segments with '/' in arena (NUL-terminated)")),
            ("path_ext", Json::string("path_ext(path) -> []u8; file extension after last '.' in final component without allocation")),
            ("path_without_ext", Json::string("path_without_ext(path) -> []u8; path with final-component extension removed without allocation")),
            ("path_basename", Json::string("path_basename(path) -> []u8; final path component without allocation")),
            ("path_dirname", Json::string("path_dirname(path) -> []u8; parent directory prefix without allocation")),
            ("path_stem", Json::string("path_stem(path) -> []u8; basename without extension (preserves dotfiles)")),
            ("bytes_strip_prefix", Json::string("bytes_strip_prefix(s, prefix) -> []u8; strips prefix if present without allocation")),
            ("bytes_strip_prefix_nocase", Json::string("bytes_strip_prefix_nocase(s, prefix) -> []u8; strips ASCII case-insensitive prefix if present without allocation")),
            ("bytes_strip_suffix", Json::string("bytes_strip_suffix(s, suffix) -> []u8; strips suffix if present without allocation")),
            ("bytes_before", Json::string("bytes_before(s, sep) -> []u8; slice before first sep (or s if absent) without allocation")),
            ("bytes_after", Json::string("bytes_after(s, sep) -> []u8; slice after first sep (or empty if absent) without allocation")),
            ("bytes_before_last", Json::string("bytes_before_last(s, sep) -> []u8; slice before last sep (or s if absent) without allocation")),
            ("bytes_after_last", Json::string("bytes_after_last(s, sep) -> []u8; slice after last sep (or empty if absent) without allocation")),
            ("bytes_utf8_valid", Json::string("bytes_utf8_valid(s) -> 1/0; strict RFC 3629 UTF-8 validity check (rejects overlongs, surrogates, > U+10FFFF)")),
            ("bytes_utf8_len", Json::string("bytes_utf8_len(s) -> i64; count of Unicode scalar values in UTF-8, or -1 if invalid")),
            ("bytes_utf8_codepoint_at", Json::string("bytes_utf8_codepoint_at(s, offset) -> i64; codepoint at byte offset, or -1 if out of range or malformed")),
            ("bytes_utf8_next", Json::string("bytes_utf8_next(s, offset) -> i64; byte offset of next codepoint start (len at/after end, 0 for negative, +1 on malformed byte)")),
            ("bytes_utf8_byte_len", Json::string("bytes_utf8_byte_len(cp) -> i64; UTF-8 byte length 1..4 of Unicode scalar, or 0 if invalid")),
            ("bytes_utf8_encode", Json::string("bytes_utf8_encode(cp) -> []u8; encodes Unicode scalar into 1..4 arena bytes (empty if invalid)")),
            ("bytes_utf16le_valid", Json::string("bytes_utf16le_valid(s) -> 1/0; strict UTF-16LE validity (even length, paired surrogates)")),
            ("bytes_utf16le_len", Json::string("bytes_utf16le_len(s) -> i64; UTF-16LE code-unit count, or -1 if invalid")),
            ("bytes_utf16le_encode", Json::string("bytes_utf16le_encode(s) -> []u8; strict UTF-8 to UTF-16LE bytes (empty if invalid)")),
            ("bytes_utf16le_decode", Json::string("bytes_utf16le_decode(s) -> []u8; strict UTF-16LE to UTF-8 bytes (empty if invalid)")),
            ("bytes_utf16be_valid", Json::string("bytes_utf16be_valid(s) -> 1/0; strict UTF-16BE validity (even length, paired surrogates)")),
            ("bytes_utf16be_len", Json::string("bytes_utf16be_len(s) -> i64; UTF-16BE code-unit count, or -1 if invalid")),
            ("bytes_utf16be_encode", Json::string("bytes_utf16be_encode(s) -> []u8; strict UTF-8 to UTF-16BE bytes (empty if invalid)")),
            ("bytes_utf16be_decode", Json::string("bytes_utf16be_decode(s) -> []u8; strict UTF-16BE to UTF-8 bytes (empty if invalid)")),
            ("bytes_has_bom", Json::string("bytes_has_bom(s) -> i64; BOM kind: 0 none, 1 UTF-8 (EF BB BF), 2 UTF-16LE (FF FE), 3 UTF-16BE (FE FF), 4 UTF-32LE (FF FE 00 00), 5 UTF-32BE (00 00 FE FF)")),
            ("bytes_strip_bom", Json::string("bytes_strip_bom(s) -> []u8; zero-allocation strip of UTF-8, UTF-16, or UTF-32 BOM prefix (s unchanged if none)")),
            ("bytes_utf8_with_bom", Json::string("bytes_utf8_with_bom(s) -> []u8; arena copy of s prefixed with UTF-8 BOM EF BB BF")),
            ("bytes_utf16le_encode_bom", Json::string("bytes_utf16le_encode_bom(s) -> []u8; strict UTF-8 to UTF-16LE bytes with leading FF FE BOM (empty if invalid)")),
            ("bytes_utf16be_encode_bom", Json::string("bytes_utf16be_encode_bom(s) -> []u8; strict UTF-8 to UTF-16BE bytes with leading FE FF BOM (empty if invalid)")),
            ("bytes_utf16_decode_auto", Json::string("bytes_utf16_decode_auto(s) -> []u8; decode UTF-16 to UTF-8 detecting FF FE/FE FF BOM, default LE without BOM (empty if invalid)")),
            ("bytes_utf32le_valid", Json::string("bytes_utf32le_valid(s) -> 1/0; strict UTF-32LE validity (multiple-of-4 length, no surrogates, <= U+10FFFF)")),
            ("bytes_utf32le_len", Json::string("bytes_utf32le_len(s) -> i64; UTF-32LE code-point count, or -1 if invalid")),
            ("bytes_utf32le_encode", Json::string("bytes_utf32le_encode(s) -> []u8; strict UTF-8 to UTF-32LE bytes (empty if invalid)")),
            ("bytes_utf32le_decode", Json::string("bytes_utf32le_decode(s) -> []u8; strict UTF-32LE to UTF-8 bytes (empty if invalid)")),
            ("bytes_utf32be_valid", Json::string("bytes_utf32be_valid(s) -> 1/0; strict UTF-32BE validity (multiple-of-4 length, no surrogates, <= U+10FFFF)")),
            ("bytes_utf32be_len", Json::string("bytes_utf32be_len(s) -> i64; UTF-32BE code-point count, or -1 if invalid")),
            ("bytes_utf32be_encode", Json::string("bytes_utf32be_encode(s) -> []u8; strict UTF-8 to UTF-32BE bytes (empty if invalid)")),
            ("bytes_utf32be_decode", Json::string("bytes_utf32be_decode(s) -> []u8; strict UTF-32BE to UTF-8 bytes (empty if invalid)")),
            ("bytes_utf32le_encode_bom", Json::string("bytes_utf32le_encode_bom(s) -> []u8; strict UTF-8 to UTF-32LE bytes with leading FF FE 00 00 BOM (empty if invalid)")),
            ("bytes_utf32be_encode_bom", Json::string("bytes_utf32be_encode_bom(s) -> []u8; strict UTF-8 to UTF-32BE bytes with leading 00 00 FE FF BOM (empty if invalid)")),
            ("bytes_utf32_decode_auto", Json::string("bytes_utf32_decode_auto(s) -> []u8; decode UTF-32 to UTF-8 detecting UTF-32LE/BE BOM, default LE without BOM (empty if invalid)")),
            ("bytes_read_u16_le", Json::string("bytes_read_u16_le(s, offset) -> i64; bounds-checked 2-byte unsigned little-endian read")),
            ("bytes_read_u16_be", Json::string("bytes_read_u16_be(s, offset) -> i64; bounds-checked 2-byte unsigned big-endian read")),
            ("bytes_read_u32_le", Json::string("bytes_read_u32_le(s, offset) -> i64; bounds-checked 4-byte unsigned little-endian read")),
            ("bytes_read_i64_le", Json::string("bytes_read_i64_le(s, offset) -> i64; bounds-checked 8-byte little-endian read")),
            ("bytes_read_f64_le", Json::string("bytes_read_f64_le(s, offset) -> f64; bounds-checked 8-byte little-endian IEEE-754 double read")),
            ("bytes_read_f64_be", Json::string("bytes_read_f64_be(s, offset) -> f64; bounds-checked 8-byte big-endian IEEE-754 double read")),
            ("bytes_read_f32_le", Json::string("bytes_read_f32_le(s, offset) -> f64; bounds-checked 4-byte little-endian IEEE-754 float read widened to f64")),
            ("bytes_read_f32_be", Json::string("bytes_read_f32_be(s, offset) -> f64; bounds-checked 4-byte big-endian IEEE-754 float read widened to f64")),
            ("bytes_read_u32_be", Json::string("bytes_read_u32_be(s, offset) -> i64; bounds-checked 4-byte unsigned big-endian read")),
            ("bytes_read_i64_be", Json::string("bytes_read_i64_be(s, offset) -> i64; bounds-checked 8-byte big-endian read")),
            ("bytes_write_u32_le", Json::string("bytes_write_u32_le(s, offset, v) -> i64; bounds-checked in-place 4-byte little-endian u32 write, returns bytes written")),
            ("bytes_write_i64_le", Json::string("bytes_write_i64_le(s, offset, v) -> i64; bounds-checked in-place 8-byte little-endian i64 write, returns bytes written")),
            ("bytes_write_u16_le", Json::string("bytes_write_u16_le(s, offset, v) -> i64; bounds-checked in-place 2-byte little-endian u16 write, returns bytes written")),
            ("bytes_write_u16_be", Json::string("bytes_write_u16_be(s, offset, v) -> i64; bounds-checked in-place 2-byte big-endian u16 write, returns bytes written")),
            ("bytes_write_u32_be", Json::string("bytes_write_u32_be(s, offset, v) -> i64; bounds-checked in-place 4-byte big-endian u32 write, returns bytes written")),
            ("bytes_write_i64_be", Json::string("bytes_write_i64_be(s, offset, v) -> i64; bounds-checked in-place 8-byte big-endian i64 write, returns bytes written")),
            ("bytes_write_f64_le", Json::string("bytes_write_f64_le(s, offset, x) -> i64; bounds-checked in-place 8-byte little-endian IEEE-754 double write, returns 8")),
            ("bytes_write_f64_be", Json::string("bytes_write_f64_be(s, offset, x) -> i64; bounds-checked in-place 8-byte big-endian IEEE-754 double write, returns 8")),
            ("bytes_write_f32_le", Json::string("bytes_write_f32_le(s, offset, x) -> i64; bounds-checked in-place 4-byte little-endian IEEE-754 float write, returns 4")),
            ("bytes_write_f32_be", Json::string("bytes_write_f32_be(s, offset, x) -> i64; bounds-checked in-place 4-byte big-endian IEEE-754 float write, returns 4")),
            ("url_encode", Json::string("url_encode(s) -> []u8; RFC 3986 percent-encoding in arena")),
            ("url_decode", Json::string("url_decode(s) -> []u8; RFC 3986 percent-decoding in arena (empty on invalid %XX)")),
            ("release", Json::string("arena-wide at a scope boundary; a view is invalid afterwards")),
        ])),        ("layout", object(vec![
            ("slot", Json::string("8 bytes; the frame unit")),
            ("struct", Json::string("one slot per scalar or f64 field, two per []T slice field, the inner aggregate's slots per nested struct or enum field, declaration order, no padding")),
            ("enum", Json::string("one tag slot plus the widest payload (two slots per []T slice payload, the inner slots per nested aggregate payload); every variant has the same run length")),
            ("aggregate_words", Json::string("arguments move one word per slot; returns of up to four slots use rax/rdx/r8/r9, wider returns write through a hidden destination pointer passed as argument word 0 (ADR-732); a struct or enum field or payload nests its inner aggregate's slots inline (ADR-736)")),
            ("ffi", Json::string("C-facing layout: a struct's bytes are one little-endian 8-byte field per field in declaration order (integers as 64-bit values, u8/u32 zero-extended, f64 as its IEEE-754 bits, a nested aggregate and a slice field contribute their own slots inline), identical to a C struct of int64_t/double fields; an extern parameter '*Name' (a declared struct) passes a pointer to a call-site copy in that layout for the call (ADR-732)")),
        ])),        ("constants", object(vec![
            ("declaration", Json::string("const NAME: T = expr;")),
            ("types", Json::string("i64, usize, u8, u32 or u64")),
            ("folding", Json::string("integer literals, earlier constants, - ~ ! and wrapping arithmetic")),
            ("storage", Json::string("none: the folded literal is substituted before code generation")),
            ("tables", Json::string("const T: [n]T = [...]; lives in .rodata, addressed by name")),
            ("table_uses", Json::string("as an [n]T argument, as T[i], or as T[..]")),
        ])),        ("slices", object(vec![
            ("syntax", Json::string("[]u8")),
            ("representation", Json::string("{data:*u8, len:usize}")),
            ("bounds", Json::string("every index is checked; out of range exits 3")),
            ("length", Json::string("slice_len(s)")),
            ("data", Json::string("slice_data(s) -> usize: the data word, for sub-slices via slice_from")),
            ("literal", Json::string("b\"...\"")),
            ("from_array", Json::string("a[..]")),
            ("parameters", Json::string("[]T parameter: data then count, two argument words")),
            ("return", Json::string("[]T return: data in rax, count in rdx")),
            ("element_stride", Json::string("1 for []u8, 4 for []u32, 8 otherwise")),
        ])),
        ("heap", object(vec![
            ("storage", Json::string("OS heap: GetProcessHeap + HeapAlloc(HEAP_ZERO_MEMORY)/HeapFree imported from kernel32 on Windows only when a heap builtin is used; anonymous mmap/munmap syscalls on Linux")),
            ("heap_alloc", Json::string("heap_alloc(n) -> []u8; zeroed block of n bytes, 16-byte aligned, with a 16-byte size header; returns an empty slice when n <= 0, the length overflows, or the OS refuses memory; never traps")),
            ("heap_free", Json::string("heap_free(s) -> i64; releases a block returned by heap_alloc and answers 0; an empty slice is a no-op")),
            ("failure", Json::string("null-failure convention: check slice_len(h) == 0 after heap_alloc; never a trap")),
            ("ownership", Json::string("free each block once with a slice whose data word is the pointer heap_alloc returned; freeing a sub-slice, a foreign address or an already-freed block, or reading after free, is undefined behaviour")),
            ("check_heap", Json::string("build with --check-heap and a heap violation traps through the named-trap report instead of staying undefined: double free (freeing a quarantined block), heap block corrupted (a smashed trailing canary or a foreign block), heap use after free (a quarantined region is protected against every access); regions are page-granular under the flag (Windows VirtualAlloc), and the quarantine evicts oldest-first at 128 entries; images without the flag are byte-identical")),
            ("origin_lint", Json::string("always on: heap_free whose block provably cannot trace to a heap_alloc in the same function warns E3053; bindings through other calls or parameters are unknowable and never flagged")),
            ("arena", Json::string("the static arena stays for compiler scratch and short-lived buffers; heap blocks are independent of arena_reset")),
        ])),
        ("atomics", object(vec![
            ("operations", Json::string("atomic_load(s, offset), atomic_store(s, offset, value), atomic_add(s, offset, delta), atomic_swap(s, offset, value) and atomic_cas(s, offset, expected, desired) work on an eight-byte little-endian word inside a checked []u8 slice at a byte offset (ADR-745)")),
            ("alignment", Json::string("the byte offset must be a multiple of eight and leave at least eight bytes in the slice; otherwise the call traps with the kind unaligned atomic access or slice out of range and exits 3")),
            ("memory_order", Json::string("sequentially consistent on x86-64: aligned loads are MOV, stores and swaps are XCHG, fetch-add is LOCK XADD and compare-and-swap is LOCK CMPXCHG")),
            ("returns", Json::string("atomic_load answers the stored value, atomic_store answers 0, and atomic_add, atomic_swap and atomic_cas answer the previous value, so atomic_cas swapped exactly when it answers expected")),
            ("sharing", Json::string("a heap_alloc block is process-global: another execution context receives its data address from slice_data and rebuilds a []u8 view with slice_from(ptr, len); atomics are the only coordinating operations, and a plain read or write racing with a write is a data race")),
        ])),
        ("threads", object(vec![
            ("entry", Json::string("thread_spawn(entry, arg) -> i64 starts a new execution context running entry(arg), where entry is a function value of type fn(i64)->i64; answers a nonzero handle, or 0 when the OS refuses (ADR-746)")),
            ("join", Json::string("thread_join(handle) -> i64 waits for the thread to finish, releases its resources and answers the entry's result (Windows: the low 32 bits of the return value; Linux: the full i64); a zero or invalid handle answers -1, and joining the same handle twice is undefined behaviour")),
            ("windows", Json::string("CreateThread(NULL, 0, thunk, block, 0, NULL) from kernel32; a compiler-generated thunk saves the Win64 non-volatile registers (rbx, rbp, rsi, rdi, r12-r15, xmm6-xmm15), calls the entry and returns its result; the 32-byte control block is HeapAlloc/HeapFree")),
            ("linux", Json::string("raw clone(CLONE_VM|CLONE_FS|CLONE_FILES|CLONE_SIGHAND|CLONE_THREAD|CLONE_SYSVSEM|CLONE_CHILD_CLEARTID) over a 1 MiB mmap region (64-byte control block plus stack); thread_join waits on the clear-tid futex word, reads the exit code and munmaps the region; the child exits with syscall 60 so only that thread ends")),
            ("shared_memory", Json::string("a heap_alloc block is process-global: pass slice_data(block) and rebuild the []u8 view with slice_from(ptr, len) inside the entry; coordinate through the atomic builtins or the stdlib sync lock; stack locals and the static arena are not synchronized across threads")),
            ("limits", Json::string("entries are fn(i64)->i64 function values only (E3049 otherwise); no closures, thread-local storage, detach, cancellation or thread pools")),
        ])),
        ("debug_backtraces", object(vec![
            ("flag", Json::string("--debug-info on build and run records a shadow call stack: each function entry stores a NUL-terminated frame string in a reserved writable array (up to 1024 frames, 8 bytes each) and the epilogue drops it (ADR-747)")),
            ("output", Json::string("a trap prints the usual 'cairn: runtime error at <file>:<line>: <kind>' line and then one '  at <function> (<file>:<line>)' line per live call, innermost first; the function line is its declaration line; a clean run prints nothing extra")),
            ("build", Json::string("debug builds skip the folding pipeline and all inlining, so the backtrace follows the source call structure; the cache key includes the debug flag; default images are byte-identical with or without the feature")),
            ("engineering", Json::string("the shadow stack lives in the writable segment (cairn.runtime.backtrace_depth and cairn.runtime.backtrace_stack) and is process-global, so debug backtraces across threads are best effort")),
            ("limits", Json::string("only named trap sites print frames (the legacy div_zero message and buffer-growth traps do not); frames past 1024 are dropped; no debug section is embedded in the image and the verifier contract V0004 is unchanged; a callee with a local fixed array is never inlined (ADR-747 fixed a frame-layout crash this allowed)")),
            ("side_car", Json::string("build --debug-info -o OUT writes OUT.cairn-debug (ADR-748): JSON with format cairn-debug-map/1, source, target and functions [{name, file, line, label, offset, size}] ordered by code offset, where size runs to the next function label or the end of .text; a plain build writes no side-car, run --debug-info writes none (frames go to stderr), and the build cache is skipped for debug builds so the map always matches its output")),
        ])),
        ("enums", object(vec![
            ("declaration", Json::string("enum Name { Variant, Variant(T, ...) }")),
            ("representation", Json::string("one tag slot plus the widest payload, same run for every variant")),
            ("construction", Json::string("Variant(value, ...); variant names share one namespace")),
            ("match", Json::string("match value { Variant(a, b) => { ... } ... }; exhaustive, one arm per variant")),
            ("payload", Json::string("integer scalars, f64, a []T slice or a declared struct or enum in this wave; an f64 payload slot holds its bit pattern")),
            ("slice_payloads", Json::string("a []T payload occupies two slots (data word, length) like a slice binding after the tag: construct it from a byte literal, slice binding, call returning a slice or slice field; a match arm binding is a slice value (ADR-735)")),
            ("aggregate_payloads", Json::string("a payload naming a declared struct or enum (not Buf or Map) nests that aggregate's slots after the tag: construct it from a binding of the inner type, the match arm binding is a binding of that aggregate type, and a recursive payload is refused (ADR-736)")),
            ("parameter", Json::string("one argument word per value slot, tag first; a binding of the same enum")),
            ("return", Json::string("up to four slots in rax/rdx/r8/r9; a wider enum returns through the hidden destination pointer passed as argument word 0 (sret, ADR-732); return a binding, a call or a variant constructor of that enum")),
        ])),
        ("outcome", object(vec![
            ("predeclared", Json::string("Outcome, Ok and Err are predeclared in every program; the three names are reserved (ADR-730)")),
            ("declaration", Json::string("enum Outcome { Ok(i64), Err(i64) }; two slots: tag (0 Ok, 1 Err) then the payload")),
            ("construction", Json::string("let r: Outcome = Ok(v); let e: Outcome = Err(c); or return Ok(v); return Err(c); in a function returning Outcome")),
            ("propagation", Json::string("let x: i64 = call(...)?; unwraps the Ok payload or returns the Err outcome from the enclosing Outcome-returning function; errors E3044-E3047")),
            ("matching", Json::string("match value { Ok(v) => { ... } Err(c) => { ... } }")),
            ("helpers", Json::string("lib/core.crn keeps outcome_ok, outcome_err, outcome_value and outcome_is_ok over the predeclared enum")),
        ])),
        ("function_values", object(vec![
            ("type", Json::string("fn(T, ...) -> R in a local, parameter or return type position: 0 to 4 scalar parameters and a scalar return, stored canonically as fn(a,b)->r (ADR-737)")),
            ("value", Json::string("a named user function of that shape in value position is a function value: the address of its code label; let f: fn(i64) -> i64 = double; stores it in one word")),
            ("call", Json::string("f(args) through a fn-typed binding or parameter: at most four scalar arguments in rcx/rdx/r8/r9 (f64 in xmm0..xmm3), the pointer in r10, result in rax or xmm0; argument count and f64/i64 types are checked (E3004, E3020)")),
            ("signatures", Json::string("assigning, passing, returning or calling with a different signature is E3049; a function with a slice, aggregate, array, pointer or more than four parameters cannot be a value (E3049)")),
            ("scope", Json::string("no closures, no captures; a fn value passed to an fn-typed extern parameter marshals as a callback trampoline the foreign caller can invoke from any Win64 frame (ADR-757); no function values in struct fields or enum payloads, no comparison or arithmetic on function values")),
        ])),
        ("generics", object(vec![
            ("declaration", Json::string("fn name<T, ...>(a: T, ...) -> T: a generic function template over scalar type parameters, monomorphised per call (ADR-738); a type parameter is a bare scalar type name in parameter, return and local binding positions, never a slice or array element, function type or field type")),
            ("instantiation", Json::string("at each call the concrete type of every type parameter is inferred from the arguments (a binding's exact scalar type, f64 for floats, i64 for other integer expressions); one concrete function is emitted per distinct signature, named name$i64 or name$i64$f64 in the image, shared by all calls with that signature")),
            ("inference", Json::string("every type parameter must be the whole type of at least one parameter; conflicting inferred types or an uninferable type parameter is E3050, wrong arity E3004, a concrete parameter mismatch E3020; a generic name cannot be used as a function value (E3050)")),
            ("scope", Json::string("generic functions only (not structs or enums); no explicit type arguments at call sites; a declared generic that is never called is valid and emits nothing")),
        ])),
        ("structs", object(vec![
            ("declaration", Json::string("struct Name { field: T, ... }")),
            ("layout", Json::string("declaration order, one 8-byte slot per scalar or f64 field, two slots (data, length) per []T slice field, the inner aggregate's slots per declared struct or enum field, no padding")),
            ("construction", Json::string("Name(value, ...) in field order")),
            ("access", Json::string("p.x reads, p.x = value writes")),
            ("fields", Json::string("i64, usize, u8, f64, u32, u64, a []T slice, or a declared struct or enum in this wave")),
            ("slice_fields", Json::string("a []T field occupies two slots (data word, length) like a slice binding: construct it from a byte literal, slice binding, call returning a slice or slice field; read it through slice builtins and []T parameters or into a slice binding; assign and copy it as two words (ADR-734)")),
            ("aggregate_fields", Json::string("a field naming a declared struct or enum (not Buf or Map) nests that aggregate's slots inline: construct it from a binding of the inner type, read it into a binding (let i: Inner = o.inner;) or chain field access (o.inner.x), assign and copy it as a run; recursive aggregates are refused (ADR-736)")),
            ("parameter", Json::string("one argument word per value slot, in order; a binding of the same struct")),
            ("return", Json::string("up to four slots in rax/rdx/r8/r9; a wider struct returns through the hidden destination pointer passed as argument word 0 (sret, ADR-732); return a binding, a call or an enum variant constructor")),
        ])),        ("arrays", object(vec![
            ("declaration", Json::string("[N]i64, [N]f64, [N]usize, [N]u8, [N]u32 or [N]u64")),
            ("element_type", Json::string("i64, f64, usize, u8, u32 or u64")),
            ("element_size", Json::string("1 byte for u8, 4 for u32, 8 for i64/f64/usize/u64")),
            ("layout", Json::string("compact: element i sits at the span base plus i * element_size")),
            ("initializers", Json::Array([
                Json::string("[v; N]"), Json::string("[e0, e1, ...]"),
            ].to_vec())),
            ("element_count", Json::string("1 .. 65536 (E3014)")),
            ("index", Json::string("a[i]; literal indices bounds-checked at analysis time (E3017), dynamic indices checked at run time; out of range exits 3")),
            ("bounds_elision", Json::string("a counted loop (while i < N, N positive literal; i non-negative at entry and only raised by non-negative literals, no nested loop assigning i) proves a[i] in bounds when N <= element count and skips the runtime check (ADR-733); a guarded decrement loop (while j >= L && ..., L a non-negative literal as the first conjunct; j seeded from a proven slot minus a literal and only lowered by non-negative literal steps) proves its later conjuncts, body and post-loop accesses through j and j + K the same way (ADR-752)")),
        ])),
        ("semantics", object(vec![
            ("overflow", Json::string("wraps")),
            ("division", Json::string("truncates toward zero")),
            ("division_by_zero", Json::string("integer division traps: stderr message naming the source file and line, exit code 3")),
            ("array_bounds", Json::string("a dynamic fixed-array index out of range traps with exit code 3, like a slice index; the message names the source file and line")),
            ("runtime_traps", Json::string("a trap flushes buffered stdout, writes 'cairn: runtime error at <file>:<line>: <kind>' to stderr and exits 3 (ADR-743); kinds: index out of range, slice index out of range, slice out of range, unaligned atomic access, divide by zero, arena exhausted, map is full, syscall is not available on the windows target, runtime error; <file> is the source base name; the runtime's buffer-growth trap (buf_push/buf_ensure out of arena) still exits 3 silently; with --debug-info a trap also prints one '  at <function> (<file>:<line>)' line per live call, innermost first (ADR-747)")),
            ("float_division_by_zero", Json::string("IEEE-754 infinity or NaN; no trap")),
            ("float_comparison", Json::string("ordered; NaN makes ==, <, <=, > and >= false, and != true")),
            ("int_float_mix", Json::string("E3019 without an explicit cast")),
            ("usize", Json::string("64-bit non-negative index backed by i64 in 0.2.0; values above i64.max are out of range")),
            ("u8_u32", Json::string("unsigned storage widths; arithmetic widens to i64, a cast truncates, and literals are range-checked (E3022/E3023)")),
            ("u64", Json::string("64-bit unsigned storage; operators use the i64 path in 0.2.0, and ucmp_*/udiv/umod/ushr are the unsigned operations")),
            ("right_shift", Json::string("arithmetic, shift count masked to 63 in folding and hardware")),
            ("comparison_result", Json::string("0 or 1")),
            ("evaluation", Json::string("left to right")),
            ("short_circuit", Json::Array([Json::string("&&"), Json::string("||")].to_vec())),
        ])),
        ("commands", object(vec![
            ("build", Json::string("compile a .crn file to the target executable (--target windows or linux)")),
            ("check", Json::string("parse and analyse without writing an executable")),
            ("run", Json::string("build to a temporary file, run it, and forward its exit code; with --json the envelope carries stdout, stderr and, when the program trapped (exit code 3 and the stderr line matches the trap format), a structured trap object {\"file\": base name, \"line\": number, \"kind\": text} parsed from that line (ADR-744); a run without a trap keeps the plain envelope")),
            ("verify", Json::string("check a built .exe, or a .crn compiled in memory, against the artifact invariants")),
            ("listing", Json::string("print the emitted machine code by label, without writing a file")),
            ("test", Json::string("compile the file with a generated main that runs every test_ function and exits 1 if one fails")),
            ("fmt", Json::string("print one source in the canonical layout, or rewrite it with --write")),
            ("certify", Json::string("print the build certificate: source, compiler, target, flags, output and test digests")),
            ("package", Json::string("list or scaffold packages (ADR-749): 'package new NAME [--dir DIR] [--force]' writes cairn.toml, NAME.crn and main.crn; 'package list [PATH]' prints name, version and the dependency-first closure")),
            ("lsp", Json::string("serve the language server protocol over stdin/stdout (ADR-750): tracks open documents through didOpen/didChange/didClose, publishes the check-pipeline diagnostics and answers textDocument/formatting with a full-document edit; shutdown then exit ends the session with exit code 0, an exit without shutdown answers 1")),
            ("capabilities", Json::string("print this object")),
        ])),
        ("flags", object(vec![
            ("--json", Json::string("machine-readable output")),
            ("--no-optimize", Json::string("skip constant folding")),
            ("--debug-info", Json::string("build/run: record a shadow call stack and print frames on a trap (ADR-747)")),
            ("--timeout", Json::string("run: seconds before the program is stopped")),
            ("--cache", Json::string("build: reuse an image from this directory when the key matches")),
            ("--jobs", Json::string("build: build this many sources at once")),
            ("--target", Json::string("build: windows (default) or linux")),
            ("--write", Json::string("fmt: rewrite the file in place")),
            ("--check", Json::string("fmt: exit 1 when the file is not canonical")),
            ("--root", Json::string("certify: project root to digest, default the working directory")),
            ("--output", Json::string("certify: executable to digest, default the release seed")),
            ("--tests", Json::string("certify: captured cargo test log to total and digest")),
            ("--dir", Json::string("package new: parent directory, default the working directory")),
            ("--force", Json::string("package new: rewrite the scaffold files in an existing package directory (other files are kept)")),
        ])),
        ("exit_codes", object(vec![
            ("0", Json::string("success")),
            ("1", Json::string("the source did not compile, or the program could not start")),
            ("2", Json::string("bad command line, or the input file could not be read")),
        ])),
        ("diagnostic_codes", Json::Array(REGISTRY.iter().map(|entry| object(vec![
            ("code", Json::string(entry.code)),
            ("stage", Json::string(entry.stage)),
            ("summary", Json::string(entry.summary)),
        ])).collect())),
        ("guarantees", Json::Array([
            "no undefined behaviour in the checked surface: integer overflow wraps, integer division by zero traps, array and slice indices trap with exit code 3 when out of range; f64 arithmetic follows IEEE-754; heap_free must receive a live pointer from heap_alloc, otherwise behaviour is undefined; an atomic operation requires an aligned in-range offset (a trap) and unsynchronised concurrent plain access to shared bytes is a data race",
            "deterministic output: the same source produces byte-identical executables",
            "no external toolchain: no assembler, linker, C compiler or runtime library",
            "no third-party dependency: the compiler imports only the Rust standard library",
            "defined reads: every frame slot is zeroed on entry",
            "one repair pass: semantic analysis reports every finding, not just the first",
            "threads: thread_spawn takes a fn(i64)->i64 function value and thread_join waits and releases the thread; a heap_alloc block is process-global and survives across threads, stack locals and the static arena are not synchronized across threads, and joining a handle twice or using a freed handle is undefined behaviour",
        ].into_iter().map(Json::string).collect())),
    ])
}

/// The canonical JSON manifest.
pub fn capabilities_json() -> String {
    capabilities().to_json() + "\n"
}

#[allow(dead_code)]
fn _runtime_labels_are_kept_in_scope() -> &'static str {
    runtime::PRINT_LABEL
}
