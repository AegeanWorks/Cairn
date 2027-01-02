//! Semantic analysis: names, arity, mutability and return-path checks.
//!
//! Every check that can be made before machine code is made here, so the backend never has to
//! report a user error. All findings are collected and reported together: an agent repairing a
//! file sees every problem in one pass instead of one per build.

use std::collections::HashSet;

use crate::image::FastMap;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use crate::diagnostics::{Diagnostic, DiagnosticError, Span};
use crate::lexer::INT64_MAX;
use crate::syntax::{Block, ConstDecl, Expr, Function, Program, Stmt, UseDecl};

/// The whole standard library and each builtin's arity, in registry order.
pub const BUILTINS: &[(&str, usize)] = &[
    ("print", 1),
    ("print_char", 1),
    ("print_hex", 1),
    ("argc", 0),
    ("arg_byte", 2),
    ("arg_slice", 1),
    ("read_char", 0),
    ("exit", 1),
    ("print_str", 1),
    ("str_len", 1),
    ("str_byte", 2),
    ("flush", 0),
    ("popcount", 1),
    ("clz", 1),
    ("ctz", 1),
    ("bswap", 1),
    ("rotl", 2),
    ("mulhi", 2),
    ("abs", 1),
    ("sign", 1),
    ("min", 2),
    ("max", 2),
    ("clamp", 3),
    ("pow", 2),
    ("gcd", 2),
    ("lcm", 2),
    ("isqrt", 1),
    ("rotr", 2),
    ("str_eq", 2),
    ("str_cmp", 2),
    ("saturating_add", 2),
    ("saturating_sub", 2),
    ("saturating_mul", 2),
    ("saturating_abs", 1),
    ("abs_diff", 2),
    ("saturating_div", 2),
    ("str_chr", 2),
    ("str_str", 2),
    ("str_rchr", 2),
    ("str_starts_with", 2),
    ("str_ends_with", 2),
    ("print_float", 1),
    ("sqrt", 1),
    ("floor", 1),
    ("ceil", 1),
    ("fabs", 1),
    ("ftrunc", 1),
    ("fround", 1),
    ("fmin", 2),
    ("fmax", 2),
    ("is_nan", 1),
    ("is_inf", 1),
    ("f64_bits", 1),
    ("f64_from_bits", 1),
    ("ucmp_lt", 2),
    ("ucmp_le", 2),
    ("ucmp_gt", 2),
    ("ucmp_ge", 2),
    ("udiv", 2),
    ("umod", 2),
    ("ushr", 2),
    ("slice_len", 1),
    ("slice_data", 1),
    ("arena_alloc", 1),
    ("arena_mark", 0),
    ("arena_reset", 1),
    ("slice_from", 2),
    ("buf_new", 1),
    ("buf_at", 2),
    ("buf_push", 2),
    ("buf_view", 1),
    ("buf_set", 3),
    ("buf_len", 1),
    ("buf_clear", 1),
    ("buf_pop", 1),
    ("buf_truncate", 2),
    ("map_new", 1),
    ("map_set", 3),
    ("map_get", 2),
    ("map_has", 2),
    ("map_len", 1),
    ("map_del", 2),
    ("mem_set", 3),
    ("mem_copy", 3),
    ("mem_cmp", 3),
    ("parse_i64", 1),
    ("is_i64", 1),
    ("eprint_str", 1),
    ("time_ms", 0),
    ("sleep_ms", 1),
    ("fs_write", 2),
    ("fs_read", 1),
    ("fs_exists", 1),
    ("fs_remove", 1),
    ("fs_mkdir", 1),
    ("fs_rmdir", 1),
    ("fs_rename", 2),
    ("fs_cwd", 0),
    ("fs_chdir", 1),
    ("env_get", 1),
    ("env_set", 2),
    ("rand_u64", 0),
    ("rand_range", 2),
    ("slice_eq", 2),
    ("buf_push_str", 2),
    ("buf_push_i64", 2),
    ("buf_push_hex", 2),
    ("buf_push_f64", 3),
    ("buf_push_f64_le", 2),
    ("buf_push_f64_be", 2),
    ("buf_push_f32_le", 2),
    ("buf_push_f32_be", 2),
    ("buf_push_repeat", 3),
    ("buf_push_u32_le", 2),
    ("buf_push_i64_le", 2),
    ("buf_push_u16_le", 2),
    ("buf_push_u16_be", 2),
    ("buf_push_u32_be", 2),
    ("buf_push_i64_be", 2),
    ("buf_set_u16_le", 3),
    ("buf_set_u32_le", 3),
    ("buf_set_u16_be", 3),
    ("buf_set_u32_be", 3),
    ("buf_set_u64_le", 3),
    ("buf_set_u64_be", 3),
    ("buf_set_f32_le", 3),
    ("buf_set_f32_be", 3),
    ("buf_set_f64_le", 3),
    ("buf_set_f64_be", 3),
    ("bytes_find", 2),
    ("bytes_rfind", 2),
    ("bytes_rfind_nocase", 2),
    ("bytes_contains", 2),
    ("bytes_contains_nocase", 2),
    ("bytes_count_nocase", 2),
    ("bytes_swap_case", 1),
    ("bytes_capitalize", 1),
    ("bytes_title_case", 1),
    ("bytes_json_escape", 1),
    ("bytes_json_unescape", 1),
    ("bytes_html_escape", 1),
    ("bytes_html_unescape", 1),
    ("bytes_c_escape", 1),
    ("bytes_c_unescape", 1),
    ("bytes_form_encode", 1),
    ("bytes_form_decode", 1),
    ("bytes_csv_escape", 2),
    ("bytes_csv_unescape", 1),
    ("bytes_between", 3),
    ("bytes_repeat_byte", 2),
    ("bytes_glob_match", 2),
    ("bytes_xor_bytes", 2),
    ("bytes_utf8_truncate", 2),
    ("bytes_shell_quote", 1),
    ("bytes_shell_unquote", 1),
    ("bytes_contains_any", 2),
    ("bytes_rot13", 1),
    ("bytes_decapitalize", 1),
    ("bytes_squeeze_whitespace", 1),
    ("bytes_last_line", 1),
    ("bytes_starts_with_any", 2),
    ("bytes_ends_with_any", 2),
    ("bytes_reverse_words", 1),
    ("bytes_levenshtein", 2),
    ("bytes_longest_run", 2),
    ("bytes_utf8_substr", 3),
    ("bytes_utf8_find", 2),
    ("bytes_utf8_byte_index", 2),
    ("path_without_ext", 1),
    ("bytes_escape_regex", 1),
    ("bytes_unescape_regex", 1),
    ("bytes_trim_left_chars", 2),
    ("bytes_trim_right_chars", 2),
    ("bytes_count_any", 2),
    ("bytes_is_digits", 1),
    ("bytes_is_alpha", 1),
    ("bytes_is_alnum", 1),
    ("bytes_is_printable_ascii", 1),
    ("bytes_rotate_left", 2),
    ("bytes_rotate_right", 2),
    ("bytes_squeeze", 2),
    ("bytes_remove_byte", 2),
    ("bytes_lstrip_byte", 2),
    ("bytes_rstrip_byte", 2),
    ("bytes_trim_byte", 2),
    ("bytes_split_char_count", 2),
    ("bytes_common_prefix", 2),
    ("bytes_common_suffix", 2),
    ("bytes_contains_byte", 2),
    ("bytes_trim", 1),
    ("bytes_trim_left", 1),
    ("bytes_trim_right", 1),
    ("bytes_starts_with", 2),
    ("bytes_ends_with", 2),
    ("bytes_starts_with_nocase", 2),
    ("bytes_ends_with_nocase", 2),
    ("bytes_find_nocase", 2),
    ("bytes_count_byte", 2),
    ("bytes_word_count", 1),
    ("bytes_to_lower", 1),
    ("bytes_to_upper", 1),
    ("bytes_chr", 2),
    ("bytes_rchr", 2),
    ("bytes_sub", 3),
    ("bytes_concat", 2),
    ("hash_fnv64", 1),
    ("hash_sha256", 1),
    ("hash_sha256_hex", 1),
    ("hash_sha1", 1),
    ("hash_sha1_hex", 1),
    ("hash_sha512", 1),
    ("hash_sha512_hex", 1),
    ("hash_sha384", 1),
    ("hash_sha384_hex", 1),
    ("hash_sha224", 1),
    ("hash_sha224_hex", 1),
    ("hash_sha512_256", 1),
    ("hash_sha512_256_hex", 1),
    ("hash_hmac_sha384", 2),
    ("hash_hmac_sha384_hex", 2),
    ("hash_hmac_sha256", 2),
    ("hash_hmac_sha256_hex", 2),
    ("hash_hmac_sha1", 2),
    ("hash_hmac_sha1_hex", 2),
    ("hash_hmac_sha512", 2),
    ("hash_hmac_sha512_hex", 2),
    ("hash_adler32", 1),
    ("hash_djb2", 1),
    ("hash_sdbm", 1),
    ("hash_crc32c", 1),
    ("map_key_at", 2),
    ("map_val_at", 2),
    ("print_bytes", 1),
    ("epoch_ms", 0),
    ("fs_append", 2),
    ("fs_size", 1),
    ("fs_mtime", 1),
    ("fs_is_dir", 1),
    ("fs_is_file", 1),
    ("fs_copy", 2),
    ("fs_temp_dir", 0),
    ("env_unset", 1),
    ("proc_run", 1),
    ("proc_pid", 0),
    ("stdin_read_all", 0),
    ("stdin_read_line", 0),
    ("parse_hex", 1),
    ("is_hex", 1),
    ("parse_f64", 1),
    ("is_f64", 1),
    ("bytes_count", 2),
    ("bytes_replace", 3),
    ("bytes_replace_nocase", 3),
    ("bytes_center", 3),
    ("bytes_split_char", 3),
    ("bytes_repeat", 2),
    ("bytes_reverse", 1),
    ("bytes_cmp", 2),
    ("bytes_eq_ignore_case", 2),
    ("bytes_is_ascii", 1),
    ("bytes_pad_left", 3),
    ("bytes_pad_right", 3),
    ("hash_crc32", 1),
    ("hex_encode", 1),
    ("hex_decode", 1),
    ("base64_encode", 1),
    ("base64_decode", 1),
    ("base64url_encode", 1),
    ("base64url_encode_unpadded", 1),
    ("base64url_decode", 1),
    ("path_is_absolute", 1),
    ("path_join", 2),
    ("path_ext", 1),
    ("path_basename", 1),
    ("path_dirname", 1),
    ("path_stem", 1),
    ("bytes_strip_prefix", 2),
    ("bytes_strip_suffix", 2),
    ("bytes_strip_prefix_nocase", 2),
    ("bytes_before", 2),
    ("bytes_after", 2),
    ("bytes_before_last", 2),
    ("bytes_after_last", 2),
    ("bytes_read_u32_le", 2),
    ("bytes_read_i64_le", 2),
    ("bytes_read_u16_le", 2),
    ("bytes_read_f64_le", 2),
    ("bytes_read_f64_be", 2),
    ("bytes_read_f32_le", 2),
    ("bytes_read_f32_be", 2),
    ("bytes_read_u32_be", 2),
    ("bytes_read_i64_be", 2),
    ("bytes_read_u16_be", 2),
    ("bytes_write_u32_le", 3),
    ("bytes_write_i64_le", 3),
    ("bytes_write_u16_le", 3),
    ("bytes_write_u16_be", 3),
    ("bytes_write_u32_be", 3),
    ("bytes_write_i64_be", 3),
    ("bytes_write_f64_le", 3),
    ("bytes_write_f64_be", 3),
    ("bytes_write_f32_le", 3),
    ("bytes_write_f32_be", 3),
    ("bytes_utf8_valid", 1),
    ("bytes_utf8_len", 1),
    ("bytes_utf8_codepoint_at", 2),
    ("bytes_utf8_next", 2),
    ("bytes_utf8_byte_len", 1),
    ("bytes_utf8_encode", 1),
    ("bytes_utf16le_valid", 1),
    ("bytes_utf16le_len", 1),
    ("bytes_utf16le_encode", 1),
    ("bytes_utf16le_decode", 1),
    ("bytes_utf16be_valid", 1),
    ("bytes_utf16be_len", 1),
    ("bytes_utf16be_encode", 1),
    ("bytes_utf16be_decode", 1),
    ("bytes_has_bom", 1),
    ("bytes_strip_bom", 1),
    ("bytes_utf8_with_bom", 1),
    ("bytes_utf16le_encode_bom", 1),
    ("bytes_utf16be_encode_bom", 1),
    ("bytes_utf16_decode_auto", 1),
    ("bytes_utf32le_valid", 1),
    ("bytes_utf32le_len", 1),
    ("bytes_utf32le_encode", 1),
    ("bytes_utf32le_decode", 1),
    ("bytes_utf32be_valid", 1),
    ("bytes_utf32be_len", 1),
    ("bytes_utf32be_encode", 1),
    ("bytes_utf32be_decode", 1),
    ("bytes_utf32le_encode_bom", 1),
    ("bytes_utf32be_encode_bom", 1),
    ("bytes_utf32_decode_auto", 1),
    ("bytes_hexdump", 1),
    ("bytes_line_count", 1),
    ("bytes_line", 2),
    ("bytes_trim_chars", 2),
    ("bytes_chomp", 1),
    ("bytes_split_whitespace", 2),
    ("bytes_index_of_from", 3),
    ("path_normalize", 1),
    ("url_encode", 1),
    ("url_decode", 1),
    ("syscall", 4),
    ("heap_alloc", 1),
    ("heap_free", 1),
    ("atomic_load", 2),
    ("atomic_store", 3),
    ("atomic_add", 3),
    ("atomic_swap", 3),
    ("atomic_cas", 4),
    ("thread_spawn", 2),
    ("thread_join", 1),
    ("str_concat", 2),
    ("str_from_bytes", 1),
    ("str_from_i64", 1),
    ("str_from_f64", 2),
    ("str_slice", 3),
];

/// `exit(code)` stops the program, so it has no value and may only stand as its own statement.
pub const STOPS_PROGRAM: &[&str] = &["exit"];

/// Four parameters travel in registers; the rest use the caller's outgoing stack area.
pub const MAX_PARAMETERS: usize = 16;

/// Largest array a local may declare.
pub const MAX_ARRAY_ELEMENTS: usize = 65536;

/// The arity of a builtin, if this name is one.
pub fn builtin_arity(name: &str) -> Option<usize> {
    // Same registry as BUILTINS, compiled to a length-discriminated jump.
    // Called for every name and call during semantic analysis.
    match name {
        "print" | "print_char" | "print_hex" | "exit" | "print_str" | "str_len"
        | "popcount" | "clz" | "ctz" | "bswap" | "abs" | "sign" | "isqrt"
        | "saturating_abs" | "print_float" | "sqrt" | "floor" | "ceil" | "fabs"
        | "ftrunc" | "fround" | "is_nan" | "is_inf" | "f64_bits" | "f64_from_bits" | "thread_join" => Some(1),
        "argc" | "read_char" | "flush" | "arena_mark" | "time_ms" | "epoch_ms" | "rand_u64" | "fs_cwd" | "fs_temp_dir" | "proc_pid" | "stdin_read_all" | "stdin_read_line" => Some(0),
        "clamp" => Some(3),
        "arg_byte" | "str_byte" | "rotl" | "mulhi" | "min" | "max" | "pow" | "gcd"
        | "lcm" | "rotr" | "str_eq" | "str_cmp" | "saturating_add" | "saturating_sub"
        | "saturating_mul" | "abs_diff" | "saturating_div" | "str_chr" | "str_str"
        | "str_rchr" | "str_starts_with" | "str_ends_with" | "ucmp_lt" | "ucmp_le"
        | "ucmp_gt" | "ucmp_ge" | "udiv" | "umod" | "ushr" | "fmin" | "fmax" | "atomic_load" => Some(2),
        "slice_len" | "slice_data" | "arena_alloc" | "arena_reset" | "heap_alloc" | "heap_free" | "buf_new"
        | "buf_view" | "buf_len" | "buf_clear" | "buf_pop" | "map_new" | "map_len"
        | "parse_i64" | "is_i64" | "eprint_str" | "print_bytes" | "sleep_ms"
        | "fs_read" | "fs_exists" | "fs_is_dir" | "fs_is_file" | "fs_remove" | "fs_mkdir" | "fs_rmdir"
        | "fs_chdir" | "fs_size" | "fs_mtime" | "proc_run" | "env_get" | "env_unset" | "bytes_trim" | "bytes_trim_left" | "bytes_trim_right"
        | "bytes_to_lower" | "bytes_to_upper" | "bytes_reverse" | "bytes_swap_case" | "bytes_capitalize" | "bytes_title_case" | "bytes_json_escape" | "bytes_json_unescape" | "bytes_html_escape" | "bytes_html_unescape" | "bytes_c_escape" | "bytes_c_unescape" | "bytes_form_encode" | "bytes_form_decode" | "bytes_csv_unescape" | "bytes_shell_quote" | "bytes_shell_unquote" | "bytes_rot13" | "bytes_decapitalize" | "bytes_squeeze_whitespace" | "bytes_last_line" | "bytes_reverse_words" | "bytes_is_ascii" | "bytes_is_digits" | "bytes_is_alpha" | "bytes_is_alnum" | "bytes_is_printable_ascii" | "hash_fnv64" | "hash_crc32" | "hash_sha256" | "hash_sha256_hex" | "hash_sha1" | "hash_sha1_hex" | "hash_sha512" | "hash_sha512_hex" | "hash_sha384" | "hash_sha384_hex" | "hash_sha224" | "hash_sha224_hex" | "hash_sha512_256" | "hash_sha512_256_hex" | "hash_adler32" | "hash_djb2" | "hash_sdbm" | "hash_crc32c" | "arg_slice" | "parse_hex" | "is_hex" | "parse_f64" | "is_f64" | "hex_encode" | "hex_decode" | "base64_encode" | "base64_decode" | "base64url_encode" | "base64url_encode_unpadded" | "base64url_decode" | "path_is_absolute" | "url_encode" | "url_decode" | "path_ext" | "path_basename" | "path_dirname" | "path_stem" | "path_without_ext" | "bytes_escape_regex" | "bytes_unescape_regex" | "bytes_utf8_valid" | "bytes_utf8_len" | "bytes_utf8_byte_len" | "bytes_utf8_encode" | "bytes_utf16le_valid" | "bytes_utf16le_len" | "bytes_utf16le_encode" | "bytes_utf16le_decode" | "bytes_utf16be_valid" | "bytes_utf16be_len" | "bytes_utf16be_encode" | "bytes_utf16be_decode" | "bytes_has_bom" | "bytes_strip_bom" | "bytes_utf8_with_bom" | "bytes_utf16le_encode_bom" | "bytes_utf16be_encode_bom" | "bytes_utf16_decode_auto" | "bytes_utf32le_valid" | "bytes_utf32le_len" | "bytes_utf32le_encode" | "bytes_utf32le_decode" | "bytes_utf32be_valid" | "bytes_utf32be_len" | "bytes_utf32be_encode" | "bytes_utf32be_decode" | "bytes_utf32le_encode_bom" | "bytes_utf32be_encode_bom" | "bytes_utf32_decode_auto" | "bytes_hexdump" | "bytes_line_count" | "bytes_chomp" | "bytes_word_count" | "path_normalize" => Some(1),
        "slice_from" | "buf_push" | "buf_at" | "buf_truncate" | "buf_push_str" | "buf_push_i64"
        | "buf_push_hex" | "buf_push_f64_le" | "buf_push_f64_be" | "buf_push_f32_le" | "buf_push_f32_be" | "buf_push_u16_le" | "buf_push_u16_be" | "buf_push_u32_le" | "buf_push_i64_le" | "buf_push_u32_be" | "buf_push_i64_be" | "map_get" | "map_has" | "map_del" | "map_key_at"
        | "map_val_at" | "fs_write" | "fs_append" | "fs_rename" | "fs_copy" | "env_set"
        | "slice_eq" | "bytes_find" | "bytes_rfind" | "bytes_contains" | "bytes_count" | "bytes_cmp" | "bytes_eq_ignore_case" | "bytes_repeat" | "bytes_starts_with" | "bytes_ends_with" | "bytes_strip_prefix" | "bytes_strip_suffix" | "bytes_before" | "bytes_after" | "bytes_before_last" | "bytes_after_last" | "bytes_read_u16_le" | "bytes_read_f64_le" | "bytes_read_f64_be" | "bytes_read_f32_le" | "bytes_read_f32_be" | "bytes_read_u32_le" | "bytes_read_i64_le" | "bytes_read_u32_be" | "bytes_read_i64_be" | "bytes_read_u16_be"
        | "bytes_chr" | "bytes_rchr" | "bytes_concat" | "rand_range" | "path_join" | "bytes_utf8_codepoint_at" | "bytes_utf8_next" | "bytes_line" | "bytes_trim_chars" | "bytes_split_whitespace" | "bytes_starts_with_nocase" | "bytes_ends_with_nocase" | "bytes_find_nocase" | "bytes_strip_prefix_nocase" | "bytes_count_byte" | "bytes_rfind_nocase" | "bytes_contains_nocase" | "bytes_count_nocase" | "bytes_squeeze" | "bytes_remove_byte" | "bytes_lstrip_byte" | "bytes_rstrip_byte" | "bytes_trim_byte" | "bytes_split_char_count" | "bytes_common_prefix" | "bytes_common_suffix" | "bytes_contains_byte" | "bytes_csv_escape" | "bytes_repeat_byte" | "bytes_glob_match" | "bytes_xor_bytes" | "bytes_utf8_truncate" | "bytes_contains_any" | "bytes_starts_with_any" | "bytes_ends_with_any" | "bytes_levenshtein" | "bytes_longest_run" | "bytes_utf8_find" | "bytes_utf8_byte_index" | "bytes_trim_left_chars" | "bytes_trim_right_chars" | "bytes_count_any" | "bytes_rotate_left" | "bytes_rotate_right"
        | "hash_hmac_sha256" | "hash_hmac_sha256_hex" | "hash_hmac_sha1" | "hash_hmac_sha1_hex" | "hash_hmac_sha512" | "hash_hmac_sha512_hex" | "hash_hmac_sha384" | "hash_hmac_sha384_hex" => Some(2),
        "buf_set" | "buf_set_u16_le" | "buf_set_u32_le" | "buf_set_u16_be" | "buf_set_u32_be" | "buf_set_u64_le" | "buf_set_u64_be" | "buf_set_f32_le" | "buf_set_f32_be" | "buf_set_f64_le" | "buf_set_f64_be" | "buf_push_f64" | "buf_push_repeat" | "mem_set" | "mem_copy" | "mem_cmp" | "bytes_sub" | "bytes_replace" | "bytes_pad_left" | "bytes_pad_right" | "bytes_write_u32_le" | "bytes_write_i64_le" | "bytes_write_u16_le" | "bytes_write_u16_be" | "bytes_write_u32_be" | "bytes_write_i64_be" | "bytes_write_f64_le" | "bytes_write_f64_be" | "bytes_write_f32_le" | "bytes_write_f32_be" | "bytes_index_of_from" | "bytes_replace_nocase" | "bytes_center" | "bytes_split_char" | "bytes_between" | "bytes_utf8_substr" => Some(3),
        "map_set" | "atomic_store" | "atomic_add" | "atomic_swap" => Some(3),
        "thread_spawn" => Some(2),
        "str_concat" | "str_from_f64" => Some(2),
        "str_slice" => Some(3),
        "syscall" | "atomic_cas" => Some(4),
        "str_from_bytes" | "str_from_i64" => Some(1),
        _ => None,
    }
}

fn is_builtin(name: &str) -> bool {
    builtin_arity(name).is_some()
}

fn stops_program(name: &str) -> bool {
    // STOPS_PROGRAM is exactly ["exit"]; keep the published registry unchanged.
    name == "exit"
}

/// One name in a function: its frame slot, whether it can be assigned, and its array size.
#[derive(Debug, Clone, Copy)]
struct Binding {
    slot: i64,
    mutable: bool,
    array_size: Option<usize>,
    /// The binding holds an f64: loads and stores go through xmm0.
    float: bool,
    /// The binding holds a str handle (ADR-755): typed apart from i64.
    str: bool,
    /// The binding holds a usize: values are non-negative, backed by i64 in 0.2.0.
    unsigned: bool,
    /// The binding width: 0 = i64/usize identity, 1 = u8, 2 = u32.
    width: u8,
    /// The binding is a checked slice.
    slice: bool,
    /// Element width of a slice: 1 = u8.
    slice_width: u8,
    /// Index into the declared-struct table, or `NO_STRUCT`.
    struct_id: u16,
    /// Index into the declared-enum table, or `NO_ENUM`.
    enum_id: u16,
    /// Index into the interned function-signature table, or `NO_FN` (ADR-737).
    fn_sig: u16,
}

/// What kind of declared aggregate a field or payload names (ADR-736).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AggregateKind {
    Struct,
    Enum,
}

/// One struct field or enum payload position (ADR-392, ADR-731, ADR-734,
/// ADR-735, ADR-736).
#[derive(Debug, Clone)]
struct FieldInfo {
    /// Field name; empty for an enum payload position.
    name: Cow<'static, str>,
    /// Slot offset inside the struct run or the enum payload run (after the tag).
    offset: i64,
    /// Scalar byte width: 0 = i64/usize identity, 1 = u8, 2 = u32 (width_of_type).
    width: u8,
    /// The field holds an f64.
    float: bool,
    /// The field holds a str handle (ADR-755).
    str: bool,
    /// Slice element stride when the field is `[]T` (two slots: data, length).
    slice: Option<u8>,
    /// The inner aggregate type when the field is a declared struct or enum.
    aggregate: Option<(AggregateKind, u16)>,
    /// Slots occupied: 1, 2 for a slice, or the inner aggregate's slots.
    slots: i64,
}

impl FieldInfo {
    fn scalar(name: Cow<'static, str>, offset: i64, width: u8, float: bool, is_str: bool) -> Self {
        Self { name, offset, width, float, str: is_str, slice: None, aggregate: None, slots: 1 }
    }

    fn slice(name: Cow<'static, str>, offset: i64, stride: u8) -> Self {
        Self { name, offset, width: 0, float: false, str: false, slice: Some(stride), aggregate: None, slots: 2 }
    }

    fn aggregate(name: Cow<'static, str>, offset: i64, kind: AggregateKind, id: u16, slots: i64) -> Self {
        Self { name, offset, width: 0, float: false, str: false, slice: None, aggregate: Some((kind, id)), slots }
    }
}

/// The resolved layout of one `struct`: its total frame slots and, per field,
/// ADR-392 with f64 (ADR-731), slice (ADR-734) and nested aggregate (ADR-736) fields.
#[derive(Debug)]
struct StructLayout {
    slots: i64,
    fields: Vec<FieldInfo>,
    /// True for the builtin `Buf` and `Map` layouts: not field types.
    builtin: bool,
    /// True once the fields have been resolved (placeholders are false).
    resolved: bool,
}

#[derive(Debug)]
struct EnumLayout {
    /// Variant name and its payload positions (ADR-393, ADR-735, ADR-736).
    variants: Vec<(Cow<'static, str>, Vec<FieldInfo>)>,
    /// The widest payload, in slots.
    payload: i64,
    /// The whole value: one tag slot plus the widest payload (ADR-393).
    slots: i64,
    /// True once nested aggregate payloads have been resolved.
    resolved: bool,
}

/// One `const NAME: [n]T = [...]` table: its element count, byte width and
/// whether the elements are f64 (never in this wave).
#[derive(Debug, Clone, Copy)]
struct TableInfo {
    size: usize,
    width: u8,
}

/// The widest aggregate a function returns in rax, rdx, r8 and r9 (ADR-395).
/// A wider aggregate return uses a hidden destination pointer instead (ADR-732).
pub const MAX_RETURN_WORDS: i64 = 4;

/// Whether an aggregate of `slots` words returns through the hidden destination
/// pointer (argument word 0) rather than the four return registers (ADR-732).
pub fn return_uses_sret(slots: i64) -> bool {
    slots > MAX_RETURN_WORDS
}

/// No struct: the value is a scalar, array or slice.
const NO_STRUCT: u16 = u16::MAX;
/// No enum: the binding is not a tagged value.
const NO_ENUM: u16 = u16::MAX;
/// No function signature: the binding is not a function value (ADR-737).
const NO_FN: u16 = u16::MAX;

/// One function's parameter facts, aligned with its parameter list.
#[derive(Clone)]
struct ParamSignature {
    /// `Some(n)` for an `[n]i64` reference parameter, `None` for a scalar.
    arrays: Arc<[Option<usize>]>,
    /// Which parameters are f64.
    floats: Arc<[bool]>,
    /// Which parameters are str handles (ADR-755).
    strs: Arc<[bool]>,
    /// Each parameter's width: 0 = i64/usize identity, 1 = u8, 2 = u32.
    widths: Arc<[u8]>,
    /// Each parameter's declared type name; imported functions omit this.
    types: Option<Arc<[String]>>,
}

/// A generic function template `fn name<T, ...>(...) -> T` (ADR-738): kept as
/// the parsed declaration and instantiated per concrete scalar type at each
/// call. The template itself is never emitted or checked directly.
#[derive(Clone)]
struct GenericTemplate {
    function: Function,
}

/// One pass over a parsed program, mutating slots and collecting diagnostics.
pub struct Analyzer {
    diagnostics: Vec<Diagnostic>,
    /// Warning-severity diagnostics (ADR-754): the heap_free origin lint. They
    /// ride the program on success and are dropped when an error reports.
    warnings: Vec<Diagnostic>,
    arities: FastMap<Cow<'static, str>, usize>,
    params: FastMap<Cow<'static, str>, Rc<ParamSignature>>,
    /// Each function's declared return type.
    returns: FastMap<Cow<'static, str>, String>,
    /// Every declared `struct`, by name, with its field layout (ADR-392).
    structs: FastMap<Cow<'static, str>, Arc<StructLayout>>,
    /// Struct names in declaration order; `Binding::struct_id` indexes this list.
    struct_names: Vec<Cow<'static, str>>,
    /// Every declared `enum`, by name (ADR-393).
    enums: FastMap<Cow<'static, str>, Arc<EnumLayout>>,
    /// Enum names in declaration order; `Binding::enum_id` indexes this list.
    enum_names: Vec<Cow<'static, str>>,
    /// Variant name to its enum id and declaration-order index.
    variant_owners: FastMap<Cow<'static, str>, (usize, usize)>,
    /// Folded top-level constants: name -> value (ADR-396).
    consts: FastMap<Cow<'static, str>, i128>,
    /// Constant tables placed in `.rodata` (ADR-397).
    const_tables: FastMap<Cow<'static, str>, TableInfo>,
    /// First-byte filter for constant table lookups.
    const_table_first: [u64; 4],
    /// Imported functions: name -> whether it returns a value (ADR-403).
    externs: FastMap<Cow<'static, str>, bool>,
    /// Imported functions: which parameters are `*u8` pointers (ADR-404).
    extern_pointers: FastMap<Cow<'static, str>, Vec<bool>>,
    extern_pointer_first: [u64; 4],
    /// Imported functions: which parameters are `*Struct` pointers and the
    /// declared struct each names (ADR-732).
    extern_struct_pointers: FastMap<Cow<'static, str>, Vec<Option<Cow<'static, str>>>>,
    /// Imported functions: which parameters are fn-typed callbacks and the
    /// canonical `fn(...)->r` signature each must match (ADR-757).
    extern_fn_params: FastMap<Cow<'static, str>, Vec<Option<Cow<'static, str>>>>,
    extern_fn_first: [u64; 4],
    /// The return type of the function being checked.
    current_return: String,
    /// Interned canonical function signatures `fn(a,b)->r` for fn-typed
    /// bindings and parameters (ADR-737).
    fn_sigs: Vec<String>,
    /// Generic function templates `fn name<T, ...>` (ADR-738): never checked or
    /// emitted themselves, only their concrete instantiations are.
    generics: FastMap<Cow<'static, str>, GenericTemplate>,
    /// Mangled names of the concrete instantiations already created.
    instantiated: FastMap<String, ()>,
    /// Concrete functions produced by generic instantiation, queued for
    /// checking and appended to `Program::functions` after the current pass.
    pending_instantiations: Vec<Function>,
    /// Names of non-`pub` members declared inside `mod` blocks (ADR-739):
    /// accessible only from functions of the defining module and its nested
    /// modules.
    private: FastMap<Cow<'static, str>, ()>,
    /// Module path of the function being checked ("" at top level, "a::b" for
    /// `a::b::f`; ADR-739): unqualified member names resolve against it first.
    current_module: String,
    /// Validated `use` declarations (ADR-740): `bound` names `path` in
    /// `module` and the modules nested in it.
    uses: Vec<UseDecl>,
    bindings: FastMap<Cow<'static, str>, Binding>,
    binding_cache: [Option<(Cow<'static, str>, Binding)>; 4],
    binding_cache_slot: usize,
    slots: i64,
    loop_depth: usize,
    /// The largest integer literal the current context accepts; u64 subtrees raise it.
    literal_max: i128,
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            warnings: Vec::new(),
            arities: FastMap::default(),
            params: FastMap::default(),
            returns: FastMap::default(),
            structs: FastMap::default(),
            struct_names: Vec::new(),
            enums: FastMap::default(),
            enum_names: Vec::new(),
            variant_owners: FastMap::default(),
            consts: FastMap::default(),
            const_tables: FastMap::default(),
            const_table_first: [0; 4],
            externs: FastMap::default(),
            extern_pointers: FastMap::default(),
            extern_pointer_first: [0; 4],
            extern_struct_pointers: FastMap::default(),
            extern_fn_params: FastMap::default(),
            extern_fn_first: [0; 4],
            current_return: "i64".to_string(),
            fn_sigs: Vec::new(),
            generics: FastMap::default(),
            instantiated: FastMap::default(),
            pending_instantiations: Vec::new(),
            private: FastMap::default(),
            current_module: String::new(),
            uses: Vec::new(),
            bindings: FastMap::default(),
            binding_cache: [None, None, None, None],
            binding_cache_slot: 0,
            slots: 0,
            loop_depth: 0,
            literal_max: i64::MAX as i128,
        }
    }

    /// Check the whole program; return every diagnostic at once if any was found.
    pub fn analyze(mut self, program: &mut Program, path: &str) -> Result<(), DiagnosticError> {
        // `use` aliases in declaration type positions are rewritten to their
        // canonical member paths before layouts are collected (ADR-740).
        apply_type_uses(program);
        self.predeclare_outcome();
        self.collect_structs(program, path);
        self.collect_enums(program, path);
        self.resolve_aggregates(program, path);
        // Modules before members: a duplicate module path (E3052) outranks
        // duplicate function or constant names inside the two blocks.
        self.collect_modules(program, path);
        self.collect_functions(program, path);
        // Generic templates live in `self.generics` from here on (ADR-738):
        // only their concrete instantiations are checked and emitted.
        program.functions.retain(|function| function.type_params.is_empty());
        self.collect_externs(program, path);
        self.collect_consts(program, path);
        self.collect_uses(program, path);
        self.check_entry_point(program, path);
        let mut index = 0usize;
        loop {
            while index < program.functions.len() {
                self.check_function(&mut program.functions[index], path);
                index += 1;
            }
            // Generic instantiations discovered while checking are ordinary
            // functions: append them and check them too until none are left
            // (ADR-738).
            if self.pending_instantiations.is_empty() {
                break;
            }
            let mut queued = std::mem::take(&mut self.pending_instantiations);
            program.functions.append(&mut queued);
        }
        // The heap_free origin lint (ADR-754): one pass over every concrete
        // function, warning-severity, after all other checks.
        for function in &program.functions {
            self.lint_heap_frees(function, path);
        }
        if self.diagnostics.is_empty() {
            program.warnings = std::mem::take(&mut self.warnings);
            Ok(())
        } else {
            Err(DiagnosticError { diagnostics: self.diagnostics })
        }
    }

    /// Register the module ledger (ADR-739): the private-member set, and a
    /// diagnostic for every module path declared twice or colliding with
    /// another top-level declaration of the same name.
    fn collect_modules(&mut self, program: &Program, path: &str) {
        for name in &program.private {
            self.private.insert(name.clone(), ());
        }
        let mut seen: FastMap<&str, ()> = FastMap::default();
        for (span, module) in &program.modules {
            if seen.contains_key(module.as_ref()) {
                self.report(
                    "E3052",
                    &format!("module '{}' is declared twice", module),
                    "Keep one inline 'mod' block per module name.",
                    *span,
                    path,
                );
                continue;
            }
            seen.insert(module.as_ref(), ());
            // Checked against the program's own declaration lists (not the
            // analyzer tables): collect_modules runs before functions, externs
            // and constants are collected so a duplicate module path is
            // reported before duplicate-member errors inside it.
            let collides = module.as_ref() == "Outcome"
                || program.functions.iter().any(|function| function.name == *module)
                || program.structs.iter().any(|declared| declared.name == *module)
                || program.enums.iter().any(|declared| declared.name == *module)
                || program.consts.iter().any(|declared| declared.name == *module)
                || program.externs.iter().any(|declared| declared.name == *module);
            if collides {
                self.report(
                    "E3052",
                    &format!("'{}' is both a module and another declaration", module),
                    "Rename the module or the other declaration.",
                    *span,
                    path,
                );
            }
        }
    }

    /// Whether a declared member name is visible from the module currently
    /// being checked (ADR-739): a private member (or a private nested module)
    /// is visible only inside its defining module and the modules nested in
    /// it. A qualified path is checked at every prefix, so a public member of
    /// a private module is hidden from outside.
    fn member_accessible(&self, path: &str) -> bool {
        self.member_accessible_from(path, &self.current_module)
    }

    /// Visibility of `path` for a declaration in module `from` (ADR-739): a
    /// private member (or private nested module) is visible only from its
    /// parent module and the modules nested in it.
    fn member_accessible_from(&self, path: &str, from: &str) -> bool {
        let mut candidate = path;
        loop {
            if self.private.contains_key(candidate) {
                let parent = match candidate.rfind("::") {
                    Some(index) => &candidate[..index],
                    None => "",
                };
                if parent.is_empty() {
                    return true;
                }
                return from == parent
                    || (from.len() > parent.len()
                        && from.starts_with(parent)
                        && from.as_bytes()[parent.len()] == b':');
            }
            match candidate.rfind("::") {
                Some(index) => candidate = &candidate[..index],
                None => return true,
            }
        }
    }

    /// Register and validate `use` declarations (ADR-740): the path must name a
    /// declared member or module (E3007 otherwise) visible from the module
    /// that holds the use (E3051); a bound name may not be declared twice by
    /// uses of the same module or collide with a declaration of that module
    /// (E3006).
    fn collect_uses(&mut self, program: &Program, path: &str) {
        let mut seen: FastMap<(&str, &str), ()> = FastMap::default();
        for declared in &program.uses {
            let exists = self.module_member_exists(&declared.path)
                || program.modules.iter().any(|(_, name)| name == &declared.path)
                || program.private.iter().any(|name| name == &declared.path);
            if !exists {
                self.report(
                    "E3007",
                    &format!("'{}' is not declared", declared.path),
                    "Name a declared module member or module, e.g. 'use math::add;'.",
                    declared.span,
                    path,
                );
                continue;
            }
            if !self.member_accessible_from(&declared.path, &declared.module) {
                self.report(
                    "E3051",
                    &format!("'{}' is private to its module", declared.path),
                    "Mark it 'pub' inside its 'mod' block to use it from outside.",
                    declared.span,
                    path,
                );
                continue;
            }
            if seen.contains_key(&(declared.module.as_ref(), declared.bound.as_ref())) {
                self.report(
                    "E3006",
                    &format!("'{}' is already bound by another 'use'", declared.bound),
                    "Give the second import an alias: 'use path::name as other;'.",
                    declared.span,
                    path,
                );
                continue;
            }
            let local_member = if declared.module.is_empty() {
                declared.bound.to_string()
            } else {
                format!("{}::{}", declared.module, declared.bound)
            };
            if self.module_member_exists(&local_member)
                || program.modules.iter().any(|(_, name)| name == &local_member)
            {
                self.report(
                    "E3006",
                    &format!("'{}' is already declared in this module", declared.bound),
                    "Give the import an alias: 'use path::name as other;'.",
                    declared.span,
                    path,
                );
                continue;
            }
            seen.insert((declared.module.as_ref(), declared.bound.as_ref()), ());
            self.uses.push(declared.clone());
        }
    }

    /// Resolve a name through the `use` declarations in scope for the module
    /// being checked, innermost module first (ADR-740): `add` bound by `use
    /// math::add;` answers `math::add`; a module alias prefix `g::sum` answers
    /// `geo::sum` (the parser already rewrote qualified prefixes; this covers
    /// names built after parsing).
    fn use_target(&self, name: &str) -> Option<Cow<'static, str>> {
        if self.uses.is_empty() {
            return None;
        }
        let (first, rest) = match name.split_once("::") {
            Some((first, rest)) => (first, Some(rest)),
            None => (name, None),
        };
        let mut scope: Option<&str> = Some(self.current_module.as_str());
        while let Some(module) = scope {
            if let Some(decl) = self.uses.iter().rev()
                .find(|decl| decl.module == module && decl.bound == first)
            {
                return Some(match rest {
                    Some(rest) => Cow::Owned(format!("{}::{}", decl.path, rest)),
                    None => decl.path.clone(),
                });
            }
            scope = if module.is_empty() {
                None
            } else {
                match module.rfind("::") {
                    Some(index) => Some(&module[..index]),
                    None => Some(""),
                }
            };
        }
        None
    }

    /// Whether `name` is a declared member of any kind in the program's tables
    /// (functions, generic templates, externs, structs, enums, variants,
    /// constants and constant tables).
    fn module_member_exists(&self, name: &str) -> bool {
        self.arities.contains_key(name)
            || self.generics.contains_key(name)
            || self.externs.contains_key(name)
            || self.variant_owners.contains_key(name)
            || self.structs.contains_key(name)
            || self.enums.contains_key(name)
            || self.consts.contains_key(name)
            || self.const_tables.contains_key(name)
    }

    /// Resolve a member name against the enclosing module scopes, innermost
    /// first (ADR-739): inside `a::b`, `helper` resolves to `a::b::helper` and
    /// then `a::helper` when one exists, and a relative path like `inner::f`
    /// resolves to `a::b::inner::f`. Builtins and names shadowed by a local
    /// binding are never rewritten; a name with no scoped member keeps its
    /// meaning (top-level or a diagnostic).
    fn resolve_scoped_name(&self, name: &str) -> Option<Cow<'static, str>> {
        if is_builtin(name) || self.current_module.is_empty() {
            return None;
        }
        // A local binding shadows module members in this function.
        if !name.contains("::") && self.bindings.contains_key(name) {
            return None;
        }
        let mut module = self.current_module.as_str();
        loop {
            let candidate = format!("{module}::{name}");
            if self.module_member_exists(&candidate) {
                return Some(Cow::Owned(candidate));
            }
            match module.rfind("::") {
                Some(index) => module = &module[..index],
                None => return None,
            }
        }
    }

    /// Report E3051 when `name` is a declared member that the module currently
    /// being checked cannot see (ADR-739). Answers whether access is allowed.
    fn check_member_access(&mut self, name: &str, span: Span, path: &str) -> bool {
        if self.member_accessible(name) {
            return true;
        }
        self.report(
            "E3051",
            &format!("'{}' is private to its module", name),
            "Mark it 'pub' inside its 'mod' block to use it from outside.",
            span,
            path,
        );
        false
    }

    #[cold]
    #[inline(never)]
    fn report(&mut self, code: &str, message: &str, fix: &str, span: Span, path: &str) {
        self.diagnostics.push(Diagnostic::new(code, message, fix, span, path));
    }

    /// The value slots of an aggregate type, or None for a scalar, array or slice.
    fn aggregate_slots(&self, type_name: &str) -> Option<i64> {
        if let Some(id) = self.struct_id(type_name) {
            return self.structs.get(&self.struct_names[id as usize]).map(|layout| layout.slots);
        }
        if let Some(id) = self.enum_id(type_name) {
            return self.enums.get(&self.enum_names[id as usize]).map(|layout| layout.slots);
        }
        None
    }

    /// The enum id a declared type name refers to, if any.
    fn enum_id(&self, type_name: &str) -> Option<u16> {
        self.enum_names.iter().position(|name| name == type_name).map(|id| id as u16)
    }

    /// Intern a canonical `fn(a,b)->r` signature string for fn-typed bindings
    /// and parameters (ADR-737).
    fn intern_fn_sig(&mut self, signature: &str) -> u16 {
        if let Some(id) = self.fn_sigs.iter().position(|known| known == signature) {
            return id as u16;
        }
        self.fn_sigs.push(signature.to_string());
        (self.fn_sigs.len() - 1) as u16
    }

    /// The function-value type `fn(p1,...)->r` of a declared function, when it
    /// is representable as a function value: a user function (not an extern or
    /// builtin) of at most four scalar parameters returning a scalar (ADR-737).
    fn function_value_type(&self, name: &str) -> Option<String> {
        let params = self.params.get(name)?;
        let types = params.types.as_deref()?;
        if types.len() > 4 || !types.iter().all(|t| is_scalar_type_name(t)) {
            return None;
        }
        let ret = self.returns.get(name)?;
        if !is_scalar_type_name(ret) {
            return None;
        }
        Some(format!("fn({})->{}", types.join(","), ret))
    }

    /// The canonical function signature an expression carries, if any: a named
    /// function (`FnRef`), a fn-typed binding, a call returning a fn type, or
    /// an indirect call's own signature (ADR-737).
    fn expression_fn_signature(&self, expression: &Expr) -> Option<String> {
        match expression.unwrap_parens() {
            Expr::FnRef { name, .. } => self.function_value_type(name),
            Expr::Name { name, .. } => {
                let binding = self.bindings.get(name.as_ref())?;
                if binding.fn_sig == NO_FN { return None; }
                self.fn_sigs.get(binding.fn_sig as usize).cloned()
            }
            Expr::Call { name, .. } => self.returns.get(name.as_ref())
                .filter(|declared| declared.starts_with("fn("))
                .cloned(),
            Expr::IndirectCall { signature, .. } => Some(signature.to_string()),
            _ => None,
        }
    }

    /// `f(args)` where `f` is a fn-typed binding: check the arguments against
    /// the stored signature and rewrite the call into an `IndirectCall`
    /// (ADR-737).
    fn rewrite_indirect_call(&mut self, expression: &mut Expr, binding: Binding, path: &str) {
        let signature = self.fn_signature_text(binding.fn_sig).unwrap_or_default();
        let (params, _) = fn_signature_parts(&signature).unwrap_or((Vec::new(), "i64"));
        let (span, mut arguments) = {
            let Expr::Call { span, arguments, .. } = expression else { return };
            (*span, std::mem::take(arguments))
        };
        for argument in arguments.iter_mut() {
            self.check_expression(argument, path);
        }
        if arguments.len() != params.len() {
            self.report(
                "E3004",
                &format!("this function value takes {} argument(s), not {}", params.len(), arguments.len()),
                &format!("Pass exactly {} argument(s).", params.len()),
                span,
                path,
            );
        }
        for (index, argument) in arguments.iter().enumerate() {
            let Some(param) = params.get(index) else { continue };
            let wants_float = *param == "f64";
            let got_float = self.float_of(argument);
            if wants_float && !got_float {
                self.report(
                    "E3020",
                    &format!("argument {} of the function value must be f64", index + 1),
                    "Cast it: 'expr as f64'.",
                    argument.span(),
                    path,
                );
            }
            if !wants_float && got_float {
                self.report(
                    "E3020",
                    &format!("argument {} of the function value is f64 but the parameter is i64", index + 1),
                    "Cast it: 'expr as i64'.",
                    argument.span(),
                    path,
                );
            }
        }
        *expression = Expr::IndirectCall {
            span,
            slot: binding.slot,
            arguments,
            signature: Cow::Owned(signature),
        };
    }

    fn fn_signature_text(&self, id: u16) -> Option<String> {
        self.fn_sigs.get(id as usize).cloned()
    }

    /// A fn-typed parameter takes a function value of exactly its signature
    /// (ADR-737).
    fn check_function_argument(&mut self, argument: &Expr, callee: &str, index: usize, declared: &str, path: &str) {
        let got = self.expression_fn_signature(argument);
        if got.as_deref() != Some(declared) {
            self.report(
                "E3049",
                &format!("argument {} of '{}' must be a function of type '{}'", index + 1, callee, declared),
                "Pass a named function or a fn-typed binding with the same signature.",
                argument.span(),
                path,
            );
        }
    }

    /// The declared layout of an enum binding, or None.
    fn binding_enum(&self, binding: Binding) -> Option<Arc<EnumLayout>> {
        if binding.enum_id == NO_ENUM { return None; }
        let name = self.enum_names.get(binding.enum_id as usize)?;
        self.enums.get(name).cloned()
    }

    /// The enum that declares a variant name, if any.
    fn variant_owner(&self, variant: &str) -> Option<u16> {
        self.variant_owners.get(variant).map(|&(id, _)| id as u16)
    }

    /// Fold every `const` in declaration order; later constants may refer to
    /// earlier ones. Only integer scalars are folded in this wave (ADR-396).
    fn collect_consts(&mut self, program: &mut Program, path: &str) {
        for declared in &mut program.consts {
            if self.consts.contains_key(&declared.name) {
                self.report("E3039", &format!("constant '{}' is defined twice", declared.name), "Keep one definition, or rename one.", declared.span, path);
                continue;
            }
            if is_builtin(&declared.name) || self.arities.contains_key(&declared.name) {
                self.report("E3039", &format!("'{}' is already a function or builtin", declared.name), "Rename the constant.", declared.span, path);
                continue;
            }
            if self.struct_id(&declared.name).is_some() || self.enum_id(&declared.name).is_some() {
                self.report("E3039", &format!("'{}' is already a type", declared.name), "Rename the constant.", declared.span, path);
                continue;
            }
            if let Some(count) = declared.array_size {
                self.collect_table(declared, count, path);
                continue;
            }
            if !matches!(declared.type_name.as_str(), "i64" | "usize" | "u8" | "u32" | "u64") {
                self.report("E3039", &format!("constant '{}' has type '{}'", declared.name, declared.type_name), "A constant is an integer scalar in this wave.", declared.span, path);
                continue;
            }
            match self.eval_const(&declared.value, path) {
                Some(value) => {
                    if !const_fits(value, &declared.type_name) {
                        self.report("E3039", &format!("constant '{}' does not fit '{}'", declared.name, declared.type_name), "Use a value the declared type can hold.", declared.span, path);
                        continue;
                    }
                    self.consts.insert(declared.name.clone(), value);
                }
                None => self.report("E3039", &format!("constant '{}' is not a constant expression", declared.name), "Use integer literals, earlier constants and arithmetic.", declared.span, path),
            }
        }
    }

    /// `const NAME: [n]T = [...]`: every element must fold to a value that fits
    /// `T`; the elements are rewritten to literals for the backend (ADR-397).
    fn collect_table(&mut self, declared: &mut ConstDecl, count: usize, path: &str) {
        if !matches!(declared.type_name.as_str(), "i64" | "usize" | "u8" | "u32" | "u64") {
            self.report("E3039", &format!("table '{}' has element type '{}'", declared.name, declared.type_name), "A table holds an integer scalar in this wave.", declared.span, path);
            return;
        }
        if !(1..=MAX_ARRAY_ELEMENTS).contains(&count) {
            self.report("E3039", &format!("table '{}' declares {} element(s)", declared.name, count), "Declare between 1 and 65536 elements.", declared.span, path);
            return;
        }
        let Expr::ArrayLiteral { elements, .. } = &mut declared.value else {
            self.report("E3039", &format!("table '{}' is not initialized with a list", declared.name), "Write 'const T: [n]i64 = [a, b, ...];'.", declared.span, path);
            return;
        };
        if elements.len() != count {
            self.report("E3039", &format!("table '{}' declares {} element(s) but lists {}", declared.name, count, elements.len()), "List exactly one value per element.", declared.span, path);
            return;
        }
        let mut folded = Vec::with_capacity(elements.len());
        for element in elements.iter_mut() {
            match self.eval_const(element, path) {
                Some(value) if const_fits(value, &declared.type_name) => {
                    *element = Expr::IntLiteral { span: element.span(), value };
                    folded.push(value);
                }
                Some(_) => {
                    self.report("E3039", &format!("an element of '{}' does not fit '{}'", declared.name, declared.type_name), "Use a value the element type can hold.", element.span(), path);
                    return;
                }
                None => {
                    self.report("E3039", &format!("an element of '{}' is not a constant expression", declared.name), "Use integer literals and earlier constants.", element.span(), path);
                    return;
                }
            }
        }
        let width = match declared.type_name.as_str() { "u8" => 1, "u32" => 4, _ => 8 };
        if let Some(&byte) = declared.name.as_bytes().first() {
            self.const_table_first[(byte >> 6) as usize] |= 1u64 << (byte & 63);
        }
        self.const_tables.insert(declared.name.clone(), TableInfo { size: count, width });
        let _ = folded;
    }
    /// Fold one constant expression; `None` when it is not compile-time known.
    fn eval_const(&self, expression: &Expr, path: &str) -> Option<i128> {
        let _ = path;
        match expression.unwrap_parens() {
            Expr::IntLiteral { value, .. } => Some(*value),
            Expr::Name { name, .. } => self.consts.get(name).copied(),
            Expr::Unary { op, operand, .. } => {
                let inner = self.eval_const(operand, path)?;
                match op.as_str() {
                    "-" => Some(-inner),
                    "~" => Some(!inner),
                    "!" => Some(if inner == 0 { 1 } else { 0 }),
                    _ => None,
                }
            }
            Expr::Binary { op, children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                let left = self.eval_const(left, path)?;
                let right = self.eval_const(right, path)?;
                crate::optimize::fold_constant(op.as_str(), left, right)
            }
            _ => None,
        }
    }
    /// Register every `enum`: integer payloads only, unique variant names across
    /// ADR-730: the one predeclared type. Every program has `Outcome`, `Ok`
    /// and `Err` before its own declarations; the names are reserved and the
    /// layout is fixed: tag 0 is Ok, tag 1 is Err, each carrying one i64.
    fn predeclare_outcome(&mut self) {
        self.enum_names.push(Cow::Borrowed("Outcome"));
        self.enums.insert(Cow::Borrowed("Outcome"), Arc::new(EnumLayout {
            variants: vec![
                (Cow::Borrowed("Ok"), vec![FieldInfo::scalar(Cow::Borrowed(""), 0, 0, false, false)]),
                (Cow::Borrowed("Err"), vec![FieldInfo::scalar(Cow::Borrowed(""), 0, 0, false, false)]),
            ],
            payload: 1,
            slots: 2,
            resolved: true,
        }));
        self.variant_owners.insert(Cow::Borrowed("Ok"), (0, 0));
        self.variant_owners.insert(Cow::Borrowed("Err"), (0, 1));
    }

    /// Register every `enum`: names first so a payload may name an enum
    /// declared later (ADR-736), then variants and payload types in declaration
    /// order, then aggregate payload layouts in `resolve_aggregates`.
    fn collect_enums(&mut self, program: &Program, path: &str) {
        // Phase 1: enum names, ids in declaration order.
        let mut accepted: Vec<Option<usize>> = vec![None; program.enums.len()];
        for (index, declared) in program.enums.iter().enumerate() {
            if declared.name == "Outcome" {
                self.report("E3031", "enum 'Outcome' is predeclared", "Rename the enum; Outcome, Ok and Err are built in (ADR-730).", declared.span, path);
                continue;
            }
            if self.enums.contains_key(&declared.name) || self.structs.contains_key(&declared.name) {
                self.report("E3031", &format!("enum '{}' is declared twice", declared.name), "Keep one definition, or rename one of them.", declared.span, path);
                continue;
            }
            if self.arities.contains_key(&declared.name) || is_builtin(&declared.name) {
                self.report("E3031", &format!("'{}' is already a function or builtin", declared.name), "Rename the enum.", declared.span, path);
                continue;
            }
            let enum_id = self.enum_names.len();
            self.enum_names.push(declared.name.clone());
            self.enums.insert(declared.name.clone(), Arc::new(EnumLayout {
                variants: Vec::new(),
                payload: 0,
                slots: 0,
                resolved: false,
            }));
            accepted[index] = Some(enum_id);
        }
        // Phase 2: variants in declaration order; a variant name is only
        // reserved when every payload type is a valid declared type.
        for (index, declared) in program.enums.iter().enumerate() {
            let Some(enum_id) = accepted[index] else { continue };
            let mut variants: Vec<(Cow<'static, str>, Vec<FieldInfo>)> = Vec::new();
            let mut payload = 0i64;
            for variant in &declared.variants {
                if let Some(&(owner, _)) = self.variant_owners.get(variant.name.as_ref()) {
                    if owner == enum_id {
                        self.report("E3031", &format!("variant '{}' is declared twice", variant.name), "Give each variant a distinct name.", variant.span, path);
                    } else if owner == 0 {
                        self.report("E3031", &format!("variant '{}' is predeclared by Outcome", variant.name), "Rename the variant; Ok and Err belong to the predeclared Outcome enum (ADR-730).", variant.span, path);
                    } else {
                        self.report("E3031", &format!("variant '{}' is already used by another enum", variant.name), "Variant constructors share one namespace; rename one.", variant.span, path);
                    }
                    continue;
                }
                if self.arities.contains_key(&variant.name) || is_builtin(&variant.name) {
                    self.report("E3031", &format!("variant '{}' collides with a function", variant.name), "Rename the variant.", variant.span, path);
                    continue;
                }
                let mut fields = Vec::new();
                let mut bad = false;
                let mut payload_slots = 0i64;
                for type_name in &variant.payload {
                    match self.payload_member(type_name, payload_slots) {
                        Some(field) => {
                            payload_slots += field.slots;
                            fields.push(field);
                        }
                        None => {
                            self.report("E3031", &format!("variant '{}' has payload type '{}'", variant.name, type_name), "A payload is one integer scalar, f64, a []T slice or a declared struct or enum (ADR-736).", variant.span, path);
                            bad = true;
                        }
                    }
                }
                if bad { continue; }
                payload = payload.max(payload_slots);
                self.variant_owners.insert(variant.name.clone(), (enum_id, variants.len()));
                variants.push((variant.name.clone(), fields));
            }
            self.enums.insert(declared.name.clone(), Arc::new(EnumLayout {
                variants,
                payload,
                slots: 1 + payload,
                resolved: false,
            }));
        }
    }

    /// Classify one payload type at `offset` (ADR-736): a scalar, f64, `[]T`
    /// slice, or a declared struct or enum (aggregate `slots` stay 0 until
    /// `resolve_aggregates` sizes them).
    fn payload_member(&self, type_name: &str, offset: i64) -> Option<FieldInfo> {
        let empty = Cow::Borrowed("");
        if type_name.starts_with("[]") {
            return Some(FieldInfo::slice(empty, offset, slice_stride(type_name)));
        }
        if matches!(type_name, "i64" | "usize" | "u8" | "u32" | "u64" | "f64" | "str") {
            return Some(FieldInfo::scalar(empty, offset, width_of_type(type_name), type_name == "f64", type_name == "str"));
        }
        if let Some(id) = self.struct_id(type_name) {
            if self.structs.get(type_name).is_some_and(|layout| !layout.builtin) {
                return Some(FieldInfo::aggregate(empty, offset, AggregateKind::Struct, id, 0));
            }
            // Buf and Map are builtin handles, not field or payload types.
            return None;
        }
        if let Some(id) = self.enum_id(type_name) {
            return Some(FieldInfo::aggregate(empty, offset, AggregateKind::Enum, id, 0));
        }
        None
    }

    /// The aggregate a type name refers to when it is a user-declared struct
    /// or any declared enum (ADR-736); Buf and Map are excluded. Answers
    /// `(kind, id, name)`.
    fn field_aggregate(&self, type_name: &str) -> Option<(AggregateKind, u16, Cow<'static, str>)> {
        if let Some(id) = self.struct_id(type_name) {
            if !self.structs.get(type_name).is_some_and(|layout| layout.builtin) {
                return Some((AggregateKind::Struct, id, self.struct_names[id as usize].clone()));
            }
            return None;
        }
        if let Some(id) = self.enum_id(type_name) {
            return Some((AggregateKind::Enum, id, self.enum_names[id as usize].clone()));
        }
        None
    }

    /// Resolve every aggregate layout (ADR-736): a field or payload may name
    /// any accepted struct or enum, declared before or after it. Recursive
    /// aggregates are refused with E3027 (struct field) or E3031 (payload).
    fn resolve_aggregates(&mut self, program: &Program, path: &str) {
        let mut resolving: Vec<(AggregateKind, String)> = Vec::new();
        for declared in &program.structs {
            self.resolve_struct(&declared.name, program, path, &mut resolving);
        }
        for declared in &program.enums {
            self.resolve_enum(&declared.name, program, path, &mut resolving);
        }
    }

    fn resolve_struct(&mut self, name: &Cow<'static, str>, program: &Program, path: &str,
                      resolving: &mut Vec<(AggregateKind, String)>) {
        match self.structs.get(name) {
            Some(layout) if layout.resolved || layout.builtin => return,
            Some(_) => {}
            None => return,
        }
        let Some(declared) = program.structs.iter().find(|declared| declared.name == *name) else { return };
        resolving.push((AggregateKind::Struct, name.to_string()));
        let mut fields: Vec<FieldInfo> = Vec::new();
        let mut slots = 0i64;
        // Small layouts are cheap to scan; index wider ones to avoid
        // comparing each field with every preceding field.
        let mut field_names = (declared.fields.len() > 32).then(HashSet::new);
        for field in &declared.fields {
            if is_builtin(&field.name) {
                self.report("E3025", &format!("field '{}' is a builtin name", field.name), "Rename the field.", field.span, path);
                continue;
            }
            let duplicate = match &field_names {
                Some(names) => names.contains(field.name.as_ref()),
                None => fields.iter().any(|known| known.name == field.name),
            };
            if duplicate {
                self.report("E3026", &format!("field '{}' is declared twice", field.name), "Give each field a distinct name.", field.span, path);
                continue;
            }
            let type_name = field.type_name.as_str();
            if matches!(type_name, "i64" | "usize" | "u8" | "u32" | "u64" | "f64" | "str") {
                if let Some(names) = &mut field_names {
                    names.insert(field.name.as_ref());
                }
                // Scalar field width stays 1 (the historical field record).
                fields.push(FieldInfo::scalar(field.name.clone(), slots, 1, type_name == "f64", type_name == "str"));
                slots += 1;
                continue;
            }
            if type_name.starts_with("[]") {
                if let Some(names) = &mut field_names {
                    names.insert(field.name.as_ref());
                }
                // Two slots: data pointer then length, the slice binding layout.
                fields.push(FieldInfo::slice(field.name.clone(), slots, slice_stride(type_name)));
                slots += 2;
                continue;
            }
            if let Some((kind, id, inner_name)) = self.field_aggregate(type_name) {
                if resolving.contains(&(kind, inner_name.to_string())) {
                    self.report("E3027", &format!("field '{}' has recursive type '{}'", field.name, type_name), "A struct cannot contain itself, directly or through another aggregate.", field.span, path);
                    continue;
                }
                let inner_slots = match kind {
                    AggregateKind::Struct => {
                        self.resolve_struct(&inner_name, program, path, resolving);
                        self.structs.get(&inner_name).map(|layout| layout.slots).unwrap_or(0)
                    }
                    AggregateKind::Enum => {
                        self.resolve_enum(&inner_name, program, path, resolving);
                        self.enums.get(&inner_name).map(|layout| layout.slots).unwrap_or(0)
                    }
                };
                if let Some(names) = &mut field_names {
                    names.insert(field.name.as_ref());
                }
                fields.push(FieldInfo::aggregate(field.name.clone(), slots, kind, id, inner_slots));
                slots += inner_slots;
                continue;
            }
            self.report("E3027", &format!("field '{}' has type '{}'", field.name, type_name), "A field is one integer scalar, f64, a []T slice, or a declared struct or enum (ADR-736).", field.span, path);
        }
        resolving.pop();
        self.structs.insert(name.clone(), Arc::new(StructLayout {
            slots,
            fields,
            builtin: false,
            resolved: true,
        }));
    }

    fn resolve_enum(&mut self, name: &Cow<'static, str>, program: &Program, path: &str,
                    resolving: &mut Vec<(AggregateKind, String)>) {
        match self.enums.get(name) {
            Some(layout) if layout.resolved => return,
            Some(_) => {}
            None => return,
        }
        let Some(declared) = program.enums.iter().find(|declared| declared.name == *name) else { return };
        let Some(provisional) = self.enums.get(name).cloned() else { return };
        resolving.push((AggregateKind::Enum, name.to_string()));
        let mut variants: Vec<(Cow<'static, str>, Vec<FieldInfo>)> =
            Vec::with_capacity(provisional.variants.len());
        let mut payload = 0i64;
        for (variant_name, payload_infos) in &provisional.variants {
            let mut infos = Vec::with_capacity(payload_infos.len());
            let mut offset = 0i64;
            for info in payload_infos {
                let mut info = info.clone();
                info.offset = offset;
                if let Some((kind, id)) = info.aggregate {
                    let inner_name = match kind {
                        AggregateKind::Struct => self.struct_names.get(id as usize).cloned(),
                        AggregateKind::Enum => self.enum_names.get(id as usize).cloned(),
                    };
                    if let Some(inner_name) = inner_name {
                        if resolving.contains(&(kind, inner_name.to_string())) {
                            self.report("E3031", &format!("variant '{}' has recursive payload type '{}'", variant_name, inner_name), "An enum cannot contain itself in its payload.", declared.span, path);
                            info.aggregate = None;
                            info.slots = 0;
                        } else {
                            let inner_slots = match kind {
                                AggregateKind::Struct => {
                                    self.resolve_struct(&inner_name, program, path, resolving);
                                    self.structs.get(&inner_name).map(|layout| layout.slots).unwrap_or(0)
                                }
                                AggregateKind::Enum => {
                                    self.resolve_enum(&inner_name, program, path, resolving);
                                    self.enums.get(&inner_name).map(|layout| layout.slots).unwrap_or(0)
                                }
                            };
                            info.slots = inner_slots;
                        }
                    }
                }
                offset += info.slots;
                infos.push(info);
            }
            payload = payload.max(offset);
            variants.push((variant_name.clone(), infos));
        }
        resolving.pop();
        self.enums.insert(name.clone(), Arc::new(EnumLayout {
            variants,
            payload,
            slots: 1 + payload,
            resolved: true,
        }));
    }
    /// The struct id a declared type name refers to, if any.
    fn struct_id(&self, type_name: &str) -> Option<u16> {
        self.struct_names.iter().position(|name| name == type_name).map(|id| id as u16)
    }

    /// The declared type name of an aggregate id (ADR-736).
    fn aggregate_type_name(&self, kind: AggregateKind, id: u16) -> Option<Cow<'static, str>> {
        match kind {
            AggregateKind::Struct => self.struct_names.get(id as usize).cloned(),
            AggregateKind::Enum => self.enum_names.get(id as usize).cloned(),
        }
    }

    /// The declared aggregate a value expression carries (ADR-736): a binding's
    /// struct or enum type, or a struct-typed field's inner aggregate.
    fn expr_aggregate_type(&self, expression: &Expr) -> Option<(AggregateKind, u16)> {
        match expression.unwrap_parens() {
            Expr::Name { name, .. } => {
                let binding = self.bindings.get(name)?;
                if binding.struct_id != NO_STRUCT {
                    return Some((AggregateKind::Struct, binding.struct_id));
                }
                if binding.enum_id != NO_ENUM {
                    return Some((AggregateKind::Enum, binding.enum_id));
                }
                None
            }
            Expr::Field { operand, name, .. } => {
                match self.expr_aggregate_type(operand)? {
                    (AggregateKind::Struct, id) => {
                        let layout = self.structs.get(self.struct_names.get(id as usize)?)?;
                        layout.fields.iter().find(|field| field.name == *name)
                            .and_then(|field| field.aggregate)
                    }
                    (AggregateKind::Enum, _) => None,
                }
            }
            _ => None,
        }
    }

    /// The declared result type of a builtin that produces a value, if any.
    fn builtin_return(&self, callee: &str) -> Option<&'static str> {
        match callee {
            "str_concat" | "str_from_bytes" | "str_from_i64" | "str_from_f64" | "str_slice" => Some("str"),
            "buf_new" | "buf_push" | "buf_set" | "buf_set_u16_le" | "buf_set_u32_le" | "buf_set_u16_be" | "buf_set_u32_be" | "buf_set_u64_le" | "buf_set_u64_be" | "buf_set_f32_le" | "buf_set_f32_be" | "buf_set_f64_le" | "buf_set_f64_be" | "buf_at" | "buf_clear" | "buf_pop" | "buf_truncate"
            | "buf_push_str" | "buf_push_i64" | "buf_push_hex" | "buf_push_f64" | "buf_push_f64_le" | "buf_push_f64_be" | "buf_push_f32_le" | "buf_push_f32_be" | "buf_push_repeat" | "buf_push_u16_le" | "buf_push_u16_be" | "buf_push_u32_le" | "buf_push_i64_le" | "buf_push_u32_be" | "buf_push_i64_be" => Some("Buf"),
            "map_new" | "map_set" | "map_del" => Some("Map"),
            "arena_alloc" | "heap_alloc" | "slice_from" | "buf_view" | "fs_read" | "env_get" | "arg_slice"
            | "fs_cwd" | "fs_temp_dir" | "stdin_read_all" | "stdin_read_line" | "bytes_trim" | "bytes_trim_left" | "bytes_trim_right" | "bytes_to_lower" | "bytes_to_upper"
            | "bytes_sub" | "bytes_concat" | "bytes_replace" | "bytes_replace_nocase" | "bytes_swap_case" | "bytes_capitalize" | "bytes_title_case" | "bytes_json_escape" | "bytes_json_unescape" | "bytes_html_escape" | "bytes_html_unescape" | "bytes_c_escape" | "bytes_c_unescape" | "bytes_form_encode" | "bytes_form_decode" | "bytes_csv_escape" | "bytes_csv_unescape" | "bytes_between" | "bytes_repeat_byte" | "bytes_xor_bytes" | "bytes_utf8_truncate" | "bytes_shell_quote" | "bytes_shell_unquote" | "bytes_rot13" | "bytes_decapitalize" | "bytes_squeeze_whitespace" | "bytes_last_line" | "bytes_reverse_words" | "bytes_utf8_substr" | "bytes_trim_byte" | "bytes_squeeze" | "bytes_remove_byte" | "bytes_lstrip_byte" | "bytes_rstrip_byte" | "bytes_split_char" | "bytes_center" | "bytes_repeat" | "bytes_reverse" | "bytes_pad_left" | "bytes_pad_right" | "bytes_strip_prefix" | "bytes_strip_suffix" | "bytes_before" | "bytes_after" | "bytes_before_last" | "bytes_after_last" | "hex_encode" | "hex_decode" | "base64_encode" | "base64_decode" | "url_encode" | "url_decode" | "path_join" | "path_ext" | "path_basename" | "path_dirname" | "path_stem" | "path_without_ext" | "bytes_escape_regex" | "bytes_unescape_regex" | "bytes_trim_left_chars" | "bytes_trim_right_chars" | "bytes_rotate_left" | "bytes_rotate_right" | "bytes_utf8_encode" | "bytes_utf16le_encode" | "bytes_utf16le_decode" | "bytes_utf16be_encode" | "bytes_utf16be_decode" | "bytes_strip_bom" | "bytes_utf8_with_bom" | "bytes_utf16le_encode_bom" | "bytes_utf16be_encode_bom" | "bytes_utf16_decode_auto" | "bytes_utf32le_encode" | "bytes_utf32le_decode" | "bytes_utf32be_encode" | "bytes_utf32be_decode" | "bytes_utf32le_encode_bom" | "bytes_utf32be_encode_bom" | "bytes_utf32_decode_auto" | "hash_sha256" | "hash_sha256_hex" | "hash_sha1" | "hash_sha1_hex" | "hash_sha512" | "hash_sha512_hex" | "hash_sha384" | "hash_sha384_hex" | "hash_sha224" | "hash_sha224_hex" | "base64url_encode" | "base64url_encode_unpadded" | "base64url_decode" | "hash_hmac_sha256" | "hash_hmac_sha256_hex" | "hash_hmac_sha1" | "hash_hmac_sha1_hex" | "hash_hmac_sha512" | "hash_hmac_sha512_hex" | "hash_sha512_256" | "hash_sha512_256_hex" | "hash_hmac_sha384" | "hash_hmac_sha384_hex" | "bytes_hexdump" | "bytes_line" | "bytes_trim_chars" | "bytes_chomp" | "bytes_split_whitespace" | "bytes_strip_prefix_nocase" | "path_normalize" => Some("[]u8"),
            _ => None,
        }
    }
    /// The value slots of a struct or enum binding.
    fn binding_aggregate_slots(&self, binding: Binding) -> Option<i64> {
        if binding.struct_id != NO_STRUCT {
            return self.structs.get(&self.struct_names[binding.struct_id as usize]).map(|layout| layout.slots);
        }
        if binding.enum_id != NO_ENUM {
            return self.enums.get(&self.enum_names[binding.enum_id as usize]).map(|layout| layout.slots);
        }
        None
    }

    /// The declared type name of a struct or enum binding.
    fn binding_aggregate_name(&self, binding: Binding) -> Option<Cow<'static, str>> {
        if binding.struct_id != NO_STRUCT {
            return self.struct_names.get(binding.struct_id as usize).cloned();
        }
        if binding.enum_id != NO_ENUM {
            return self.enum_names.get(binding.enum_id as usize).cloned();
        }
        None
    }

    /// The declared layout of a binding, or None for a scalar, array or slice.
    fn binding_struct(&self, binding: Binding) -> Option<&StructLayout> {
        if binding.struct_id == NO_STRUCT { return None; }
        let name = self.struct_names.get(binding.struct_id as usize)?;
        self.structs.get(name).map(Arc::as_ref)
    }
    /// Register every `struct` name, rejecting duplicates and names that
    /// collide with a type or a function (ADR-392). Field layouts resolve in
    /// `resolve_aggregates` (ADR-736), so a field may name any declared
    /// struct or enum, declared before or after it.
    fn collect_structs(&mut self, program: &Program, path: &str) {
        for declared in &program.structs {
            if self.structs.contains_key(&declared.name) {
                self.report("E3025", &format!("struct '{}' is defined twice", declared.name), "Keep one definition, or rename one of them.", declared.span, path);
                continue;
            }
            if self.enums.contains_key(&declared.name) {
                let message = if declared.name == "Outcome" {
                    "struct 'Outcome' collides with the predeclared enum".to_string()
                } else {
                    format!("'{}' is already an enum", declared.name)
                };
                self.report("E3025", &message, "Rename the struct.", declared.span, path);
                continue;
            }
            if self.arities.contains_key(&declared.name) || is_builtin(&declared.name) {
                self.report("E3025", &format!("'{}' is already a function or builtin", declared.name), "Rename the struct.", declared.span, path);
                continue;
            }
            self.struct_names.push(declared.name.clone());
            self.structs.insert(declared.name.clone(), Arc::new(StructLayout {
                slots: 0,
                fields: Vec::new(),
                builtin: false,
                resolved: false,
            }));
        }
        // `Buf` is built in: three integer slots, no AST declaration (ADR-399).
        if !self.structs.contains_key("Buf") {
            self.struct_names.push(Cow::Borrowed("Buf"));
            self.structs.insert(Cow::Borrowed("Buf"), Arc::new(StructLayout {
                slots: 3,
                fields: vec![
                    FieldInfo::scalar(Cow::Borrowed("data"), 0, 3, false, false),
                    FieldInfo::scalar(Cow::Borrowed("len"), 1, 3, false, false),
                    FieldInfo::scalar(Cow::Borrowed("cap"), 2, 3, false, false),
                ],
                builtin: true,
                resolved: true,
            }));
        }
        // `Map` is built in: parallel key and value arrays, {keys, values, len, cap}.
        // Two eight-byte arrays keep the x86 scale factor legal (ADR-401).
        if !self.structs.contains_key("Map") {
            self.struct_names.push(Cow::Borrowed("Map"));
            self.structs.insert(Cow::Borrowed("Map"), Arc::new(StructLayout {
                slots: 4,
                fields: vec![
                    FieldInfo::scalar(Cow::Borrowed("keys"), 0, 3, false, false),
                    FieldInfo::scalar(Cow::Borrowed("values"), 1, 3, false, false),
                    FieldInfo::scalar(Cow::Borrowed("len"), 2, 3, false, false),
                    FieldInfo::scalar(Cow::Borrowed("cap"), 3, 3, false, false),
                ],
                builtin: true,
                resolved: true,
            }));
        }
        // A function and a struct cannot share a name: `Point(...)` would be ambiguous.
        for function in &program.functions {
            if self.structs.contains_key(&function.name) {
                self.report("E3025", &format!("'{}' is both a struct and a function", function.name), "Rename one of them.", function.span, path);
            }
        }
    }
    /// Register top-level names and reject duplicates, redefinitions and arity overflow.
    fn collect_functions(&mut self, program: &Program, path: &str) {
        for function in &program.functions {
            if is_builtin(&function.name) {
                self.report(
                    "E3012",
                    &format!("'{}' is a builtin and cannot be redefined", function.name),
                    "Rename the function; the builtin keeps its meaning.",
                    function.span,
                    path,
                );
                continue;
            }
            if self.arities.contains_key(&function.name) || self.generics.contains_key(&function.name) {
                self.report(
                    "E3001",
                    &format!("function '{}' is defined twice", function.name),
                    "Keep one definition, or rename one of them.",
                    function.span,
                    path,
                );
                continue;
            }
            if !function.type_params.is_empty() {
                // A generic declaration (ADR-738): registered as a template;
                // its body is checked per instantiation, never on its own.
                self.check_generic_template(function, path);
                self.generics.insert(function.name.clone(), GenericTemplate { function: function.clone() });
                continue;
            }
            if function.parameters.len() > MAX_PARAMETERS {
                self.report(
                    "E3010",
                    &format!(
                        "function '{}' takes {} parameters; Cairn carries four in registers",
                        function.name,
                        function.parameters.len()
                    ),
                    &format!(
                        "Reduce the parameters to {} or fewer, packing the extras into one i64.",
                        MAX_PARAMETERS
                    ),
                    function.span,
                    path,
                );
            }
            self.register_signature(function);
        }
    }

    /// Register a concrete function's call signature so call sites check
    /// against it (used for declared functions and generic instantiations).
    fn register_signature(&mut self, function: &Function) {
        self.arities.insert(function.name.clone(), function.parameters.len());
        self.params.insert(function.name.clone(), Rc::new(ParamSignature {
            arrays: function.parameters.iter().map(|p| p.array_size).collect(),
            floats: function.parameters.iter().map(|p| p.type_name == "f64").collect(),
            strs: function.parameters.iter().map(|p| p.type_name == "str").collect(),
            widths: function.parameters.iter().map(|p| width_of_type(&p.type_name)).collect(),
            types: Some(function.parameters.iter().map(|p| p.type_name.clone()).collect()),
        }));
        self.returns.insert(
            function.name.clone(),
            function.return_type.clone(),
        );
    }

    /// Validate a generic template's declaration (ADR-738): every parameter
    /// and return type is a type parameter or a known concrete type, and every
    /// type parameter appears as the whole type of at least one parameter so
    /// that a call can infer it.
    fn check_generic_template(&mut self, function: &Function, path: &str) {
        let type_params = &function.type_params;
        let is_known = |analyzer: &Self, type_name: &str| {
            type_params.iter().any(|param| param.as_ref() == type_name)
                || matches!(type_name, "i64" | "f64" | "usize" | "u8" | "u32" | "u64" | "str")
                || type_name.starts_with("[]")
                || type_name.starts_with("fn(")
                || type_name.starts_with('*')
                || analyzer.struct_id(type_name).is_some()
                || analyzer.enum_id(type_name).is_some()
        };
        for parameter in &function.parameters {
            if !is_known(self, &parameter.type_name) {
                self.report(
                    "E2002",
                    &format!("unknown type '{}'", parameter.type_name),
                    "Use a type parameter, a scalar name, a slice, a function type or a declared struct or enum.",
                    parameter.span,
                    path,
                );
            }
        }
        if !is_known(self, &function.return_type) {
            self.report(
                "E2002",
                &format!("unknown return type '{}'", function.return_type),
                "Use a type parameter, a scalar name, a slice, a function type or a declared struct or enum.",
                function.span,
                path,
            );
        }
        for type_param in type_params {
            let inferable = function.parameters.iter()
                .any(|parameter| parameter.type_name == type_param.as_ref());
            if !inferable {
                self.report(
                    "E3050",
                    &format!("type parameter '{}' of '{}' cannot be inferred from its parameters", type_param, function.name),
                    "Use the type parameter as the type of at least one parameter, e.g. 'a: T'.",
                    function.span,
                    path,
                );
            }
        }
    }

    /// Register the imported functions declared with `extern fn` (ADR-403).
    fn collect_externs(&mut self, program: &Program, path: &str) {
        for declared in &program.externs {
            if is_builtin(&declared.name) || self.arities.contains_key(&declared.name) {
                self.report("E3042", &format!("'{}' is already defined", declared.name), "Give the foreign function a distinct name.", declared.span, path);
                continue;
            }
            if self.struct_id(&declared.name).is_some() || self.enum_id(&declared.name).is_some()
                || self.consts.contains_key(&declared.name) {
                self.report("E3042", &format!("'{}' is already a type or constant", declared.name), "Give the foreign function a distinct name.", declared.span, path);
                continue;
            }
            if declared.parameters.len() > MAX_PARAMETERS {
                self.report("E3042", &format!("'{}' takes {} parameters", declared.name, declared.parameters.len()), "An imported function carries at most sixteen parameters.", declared.span, path);
            }
            if let Some(dll) = &declared.dll {
                let bare = dll.len() > 4
                    && dll.to_ascii_lowercase().ends_with(".dll")
                    && dll.bytes().all(|byte| (0x21..=0x7e).contains(&byte)
                        && !matches!(byte, b'/' | b'\\' | b':' | b'"'));
                if !bare {
                    self.report("E3042", &format!("'{dll}' is not a bare DLL name"), "Name a system DLL like \"ws2_32.dll\", or omit the qualifier to import from kernel32.dll.", declared.span, path);
                }
            }
            let mut widths = Vec::with_capacity(declared.parameters.len());
            let mut floats = Vec::with_capacity(declared.parameters.len());
            let mut strs = Vec::with_capacity(declared.parameters.len());
            let mut fn_signatures: Vec<Option<Cow<'static, str>>> =
                Vec::with_capacity(declared.parameters.len());
            let mut struct_pointers: Vec<Option<Cow<'static, str>>> =
                Vec::with_capacity(declared.parameters.len());
            for parameter in &declared.parameters {
                if parameter.type_name.starts_with("fn(") {
                    // ADR-757: a fn-typed parameter takes a callback; the
                    // parser guarantees the shape (at most four scalar
                    // parameters and a scalar return), and the value marshals
                    // as one word like any scalar.
                    fn_signatures.push(Some(Cow::Owned(parameter.type_name.clone())));
                    struct_pointers.push(None);
                    widths.push(0);
                    floats.push(false);
                    strs.push(false);
                    continue;
                }
                if let Some(target) = parameter.type_name.strip_prefix('*') {
                    // `*u8` keeps the byte-pointer checks; `*Struct` names a
                    // declared user struct passed by pointer in the C layout.
                    if target == "u8" {
                        struct_pointers.push(None);
                    } else if program.structs.iter().any(|declared| declared.name == target) {
                        struct_pointers.push(Some(Cow::Owned(target.to_string())));
                    } else {
                        self.report(
                            "E3042",
                            &format!("parameter '{}' has unknown struct pointer type '{}'", parameter.name, parameter.type_name),
                            "A '*Name' parameter names a declared struct; '*u8' is the byte pointer.",
                            parameter.span,
                            path,
                        );
                        struct_pointers.push(None);
                    }
                    widths.push(0);
                    floats.push(false);
                    strs.push(false);
                    fn_signatures.push(None);
                    continue;
                }
                if parameter.array_size.is_some() || parameter.type_name.starts_with("[]")
                    || self.struct_id(&parameter.type_name).is_some()
                    || self.enum_id(&parameter.type_name).is_some() {
                    self.report("E3042", &format!("parameter '{}' has non-scalar type '{}'", parameter.name, parameter.type_name), "An imported function takes scalar parameters only, a []u8 (its data word), a `*u8` pointer or a `*Struct` pointer; wrap the value.", parameter.span, path);
                    struct_pointers.push(None);
                    fn_signatures.push(None);
                    continue;
                }
                struct_pointers.push(None);
                fn_signatures.push(None);
                widths.push(width_of_type(&parameter.type_name));
                floats.push(parameter.type_name == "f64");
                strs.push(parameter.type_name == "str");
            }
            if let Some(return_type) = &declared.return_type {
                if !matches!(return_type.as_str(), "i64" | "usize" | "u8" | "u32" | "u64" | "f64" | "str") {
                    self.report("E3042", &format!("return type '{}' is not scalar", return_type), "An imported function returns a scalar, or nothing.", declared.span, path);
                }
            }
            self.arities.insert(declared.name.clone(), declared.parameters.len());
            self.params.insert(declared.name.clone(), Rc::new(ParamSignature {
                arrays: vec![None; declared.parameters.len()].into(),
                floats: floats.into(),
                strs: strs.into(),
                widths: widths.into(),
                types: None,
            }));
            if let Some(return_type) = &declared.return_type {
                self.returns.insert(declared.name.clone(), return_type.clone());
            }
            if let Some(&byte) = declared.name.as_bytes().first() {
                self.extern_pointer_first[(byte >> 6) as usize] |= 1u64 << (byte & 63);
            }
            self.extern_pointers.insert(declared.name.clone(),
                declared.parameters.iter().map(|p| p.type_name == "*u8").collect());
            self.extern_struct_pointers.insert(declared.name.clone(), struct_pointers);
            if fn_signatures.iter().any(|signature| signature.is_some()) {
                if let Some(&byte) = declared.name.as_bytes().first() {
                    self.extern_fn_first[(byte >> 6) as usize] |= 1u64 << (byte & 63);
                }
                self.extern_fn_params.insert(declared.name.clone(), fn_signatures);
            }
            self.externs.insert(declared.name.clone(), declared.return_type.is_some());
        }
    }
    /// `fn main() -> i64` is the entry point and must take no parameters.
    fn check_entry_point(&mut self, program: &Program, path: &str) {
        let main = program.functions.iter().find(|function| function.name == "main");
        match main {
            None => self.report(
                "E3011",
                "the program has no 'fn main() -> i64'",
                "Add 'fn main() -> i64 { return 0; }' as the entry point.",
                program.span,
                path,
            ),
            Some(main) if !main.parameters.is_empty() => self.report(
                "E3011",
                "main must take no parameters",
                "Declare 'fn main() -> i64' and read inputs from helpers instead.",
                main.span,
                path,
            ),
            Some(main) if main.return_type != "i64" => self.report(
                "E3011",
                "main must return i64",
                "Declare 'fn main() -> i64'; its return value is the process exit code.",
                main.span,
                path,
            ),
            Some(_) => {}
        }
    }

    /// Check one function body with a fresh flat scope.
    fn check_function(&mut self, function: &mut Function, path: &str) {
        self.bindings.clear();
        self.forget_binding_cache();
        self.slots = 0;
        self.loop_depth = 0;
        self.current_return = function.return_type.clone();
        // The module scope of this function ("a::b" for `a::b::f`, empty at
        // top level) drives scoped member resolution and visibility (ADR-739).
        self.current_module = match function.name.rfind("::") {
            Some(index) => function.name[..index].to_string(),
            None => String::new(),
        };
        // A wide aggregate return uses a hidden destination pointer (ADR-732):
        // slot 0 is reserved for that pointer before any parameter or local,
        // so a sret function's parameter slots start at 1.
        if self.aggregate_slots(&function.return_type)
            .is_some_and(return_uses_sret)
        {
            self.new_slot();
        }
        if (self.struct_id(&function.return_type).is_some() || self.enum_id(&function.return_type).is_some())
            && !self.member_accessible(&function.return_type)
        {
            let type_name = function.return_type.clone();
            self.check_member_access(&type_name, function.span, path);
        }
        if function.return_type != "i64" && function.return_type != "f64" && function.return_type != "usize" && function.return_type != "str" && width_of_type(&function.return_type) == 0 && !function.return_type.starts_with("[]") && !function.return_type.starts_with("fn(") && self.aggregate_slots(&function.return_type).is_none() {
            self.report(
                "E2002",
                &format!("unknown return type '{}'", function.return_type),
                "Return types are 'i64', 'f64', 'usize', 'str', 'u8', 'u32', a slice, 'fn(T, ...) -> R', a struct or an enum.",
                function.span,
                path,
            );
        }
        for parameter in &mut function.parameters {
            if is_builtin(&parameter.name) {
                self.report(
                    "E3012",
                    &format!("'{}' is a builtin and cannot be redefined", parameter.name),
                    "Rename the parameter; the builtin keeps its meaning.",
                    parameter.span,
                    path,
                );
                continue;
            }
            if self.bindings.contains_key(&parameter.name) {
                self.report(
                    "E3006",
                    &format!("parameter '{}' is declared twice", parameter.name),
                    "Give each parameter a distinct name.",
                    parameter.span,
                    path,
                );
                continue;
            }
            let parameter_struct = self.struct_id(&parameter.type_name);
            let parameter_enum = self.enum_id(&parameter.type_name);
            if (parameter_struct.is_some() || parameter_enum.is_some())
                && !self.member_accessible(&parameter.type_name)
            {
                let type_name = parameter.type_name.clone();
                let span = parameter.span;
                self.check_member_access(&type_name, span, path);
            }
            // A multi-word parameter (a slice, a struct or an enum) takes one
            // slot and one argument word per value word (ADR-391, ADR-394).
            let extra_slots = if parameter.type_name.starts_with("[]") {
                1
            } else if let Some(id) = parameter_struct {
                self.structs.get(&self.struct_names[id as usize])
                    .map(|layout| (layout.slots - 1).max(0)).unwrap_or(0)
            } else if let Some(id) = parameter_enum {
                self.enums.get(&self.enum_names[id as usize])
                    .map(|layout| (layout.slots - 1).max(0)).unwrap_or(0)
            } else {
                0
            };
            parameter.slot = self.new_slot();
            for _ in 0..extra_slots {
                self.new_slot();
            }
            let parameter_fn_sig = if parameter.type_name.starts_with("fn(") {
                self.intern_fn_sig(&parameter.type_name)
            } else {
                NO_FN
            };
            self.forget_binding_cache();
            self.bindings.insert(
                parameter.name.clone(),
                Binding {
                    slot: parameter.slot,
                    mutable: true,
                    // An `[N]i64` parameter is a reference: its slot holds the
                    // caller array's element-0 address, so indexing and the
                    // array-argument rules treat it exactly like an array.
                    // An `[N]f64` parameter is the same reference with f64
                    // elements; `float` names the element type for indexing.
                    array_size: parameter.array_size,
                    float: parameter.type_name == "f64",
                    str: parameter.type_name == "str",
                    unsigned: parameter.type_name == "usize",
                    width: width_of_type(&parameter.type_name),
                    slice: parameter.type_name.starts_with("[]"),
                    slice_width: slice_stride(&parameter.type_name),
                    struct_id: parameter_struct.unwrap_or(NO_STRUCT),
                    enum_id: parameter_enum.unwrap_or(NO_ENUM),
                    fn_sig: parameter_fn_sig,
                },
            );
        }
        self.check_block(&mut function.body, path);
        function.slots = self.slots as usize;
        if !emitted_return(&function.body) {
            self.report(
                "E3009",
                &format!("function '{}' can finish without returning", function.name),
                "End every path with 'return expression;'.",
                function.span,
                path,
            );
        }
    }

    /// Allocate the next 8-byte frame slot.
    fn new_slot(&mut self) -> i64 {
        let slot = self.slots;
        self.slots += 1;
        slot
    }

    /// Allocate `count` consecutive 8-byte frame slots; the first is the base.
    fn new_array_slots(&mut self, count: usize, element_size: usize) -> i64 {
        let slot = self.slots;
        self.slots += ((count * element_size + 7) / 8) as i64;
        slot
    }

    /// Check statements in order; the scope is flat and function-wide.
    fn check_block(&mut self, block: &mut Block, path: &str) {
        for statement in &mut block.statements {
            self.check_statement(statement, path);
        }
    }

    fn check_statement(&mut self, statement: &mut Stmt, path: &str) {
        match statement {
            Stmt::Match { .. } => self.check_match(statement, path),
            Stmt::Let { .. } => self.check_binding(statement, path),
            Stmt::Assign { .. } => self.check_assign(statement, path),
            Stmt::If { condition, then_block, else_block, .. } => {
                self.check_expression(condition, path);
                if self.float_of(condition) {
                    self.report(
                        "E3020",
                        "a float value is used as a condition",
                        "Compare explicitly: 'if x == y' or 'if x < y'.",
                        condition.span(),
                        path,
                    );
                }
                if self.str_of(condition) {
                    self.report(
                        "E3054",
                        "a str value is used as a condition",
                        "Conditions are scalar: compare with str_eq or str_cmp (ADR-755).",
                        condition.span(),
                        path,
                    );
                }
                self.check_block(then_block, path);
                if let Some(else_block) = else_block {
                    self.check_block(else_block, path);
                }
            }
            Stmt::While { condition, body, .. } => {
                self.check_expression(condition, path);
                if self.float_of(condition) {
                    self.report(
                        "E3020",
                        "a float value is used as a condition",
                        "Compare explicitly: 'while x < y'.",
                        condition.span(),
                        path,
                    );
                }
                if self.str_of(condition) {
                    self.report(
                        "E3054",
                        "a str value is used as a condition",
                        "Conditions are scalar: compare with str_eq or str_cmp (ADR-755).",
                        condition.span(),
                        path,
                    );
                }
                self.loop_depth += 1;
                self.check_block(body, path);
                self.loop_depth -= 1;
            }
            Stmt::For { .. } => self.check_for(statement, path),
            Stmt::Return { value, .. } => {
                if let Some(id) = self.enum_id(&self.current_return) {
                    // ADR-730: `return Ok(v);` and `return Err(c);` build the same
                    // EnumLiteral a binding would; a foreign variant reports E3034.
                    let return_type = self.current_return.clone();
                    self.rewrite_enum_literal(value, &return_type, id, path);
                }
                if self.aggregate_slots(&self.current_return).is_some() {
                    let acceptable = match value.unwrap_parens() {
                        Expr::Name { name: source, .. } => self.lookup_binding(source).is_some_and(|binding| {
                            let struct_id = self.struct_id(&self.current_return);
                            let enum_id = self.enum_id(&self.current_return);
                            binding.struct_id == struct_id.unwrap_or(NO_STRUCT)
                                && binding.enum_id == enum_id.unwrap_or(NO_ENUM)
                        }),
                        Expr::EnumLiteral { .. } => true,
                        Expr::Call { name: callee, .. } => {
                            // A same-module call names its callee bare while
                            // the returns table keys the qualified name
                            // (ADR-739); resolve before the lookup.
                            let key = self.resolve_scoped_name(callee.as_ref());
                            let looked = match key.as_deref() {
                                Some(qualified) => self.returns.get(qualified).cloned(),
                                None => self.returns.get(callee.as_ref()).cloned(),
                            };
                            looked.is_some_and(|declared| declared == self.current_return)
                                || self.builtin_return(callee.as_ref()) == Some(self.current_return.as_str())
                        }
                        _ => false,
                    };
                    if !acceptable {
                        self.report("E3038", &format!("this function returns '{}'", self.current_return), "Return a binding of that type, or a call that returns it; a literal or scalar has no slots of its own.", value.span(), path);
                    }
                } else if let Expr::Call { name: callee, .. } = value.unwrap_parens() {
                    if let Some(owner) = self.variant_owner(callee) {
                        let owner_name = self.enum_names[owner as usize].clone();
                        let fix = format!("Return a value of the declared type, or change the return type to '{}'.", owner_name);
                        self.report("E3038", &format!("this function returns '{}'; '{}' builds a value of '{}'", self.current_return, callee, owner_name), &fix, value.span(), path);
                    }
                }
                let saved_literal_max = self.literal_max;
                if width_of_type(&self.current_return) == 3 {
                    self.literal_max = u64::MAX as i128;
                }
                self.check_expression(value, path);
                if self.current_return.starts_with("fn(") {
                    // A function-typed return takes a function value of that
                    // exact signature (ADR-737).
                    let declared = self.current_return.clone();
                    let got = self.expression_fn_signature(value);
                    if got.as_deref() != Some(declared.as_str()) {
                        self.report("E3049", &format!("this function returns '{}'", declared), "Return a function value with the declared signature.", value.span(), path);
                    }
                }
                let value_float = self.float_of(value);
                let value_str = self.str_of(value);
                if !self.current_return.starts_with("fn(") {
                    if self.current_return == "str" && !value_str {
                        self.report(
                            "E3055",
                            &format!("a scalar value returns from '{}' which returns str",
                                     self.current_return_name()),
                            "Return a string literal, or a str-producing call (ADR-755).",
                            value.span(),
                            path,
                        );
                    }
                    if self.current_return != "f64" && self.current_return != "str" && value_str {
                        self.report(
                            "E3054",
                            &format!("a str value returns from '{}' which returns a scalar",
                                     self.current_return_name()),
                            "Return a scalar, or change the return type to 'str' (ADR-755).",
                            value.span(),
                            path,
                        );
                    }
                    if self.current_return == "f64" && !value_float {
                        self.report(
                            "E3020",
                            &format!("an i64 value returns from '{}' which returns f64",
                                     self.current_return_name()),
                            "Cast the value: 'return expr as f64;'.",
                            value.span(),
                            path,
                        );
                    }
                    if self.current_return != "f64" && value_float {
                        self.report(
                            "E3020",
                            &format!("an f64 value returns from '{}' which returns i64",
                                     self.current_return_name()),
                            "Cast the value: 'return expr as i64;'.",
                            value.span(),
                            path,
                        );
                    }
                }
                let return_width = width_of_type(&self.current_return);
                if return_width > 0 {
                    let callee = self.current_return_name().into_owned();
                    self.check_width_value(value, return_width, &callee, value.span(), path, "is returned from");
                }
                self.literal_max = saved_literal_max;
            }
            Stmt::Break { span } if self.loop_depth == 0 => self.report(
                "E3008",
                "'break' is only valid inside a 'while' loop",
                "Move it inside a loop, or remove it.",
                *span,
                path,
            ),
            Stmt::Continue { span } if self.loop_depth == 0 => self.report(
                "E3008",
                "'continue' is only valid inside a 'while' loop",
                "Move it inside a loop, or remove it.",
                *span,
                path,
            ),
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::Block(block) => self.check_block(block, path),
            Stmt::ExprStmt { expression, .. } => {
                if let Expr::Call { name, .. } = expression.unwrap_parens() {
                    if stops_program(name) {
                        self.check_call(expression, true, path);
                        return;
                    }
                }
                self.check_expression(expression, path);
            }
        }
    }

    /// A `for` declares one scoped, mutable loop variable for its body, then restores.
    fn check_for(&mut self, statement: &mut Stmt, path: &str) {
        let Stmt::For { name, start, end, body, slot, span, .. } = statement else {
            return;
        };
        if is_builtin(name) {
            self.report(
                "E3012",
                &format!("'{}' is a builtin and cannot be redefined", name),
                "Rename the loop variable.",
                *span,
                path,
            );
            return;
        }
        self.check_expression(start, path);
        let outer = self.lookup_binding(name);
        *slot = self.new_slot();
        self.forget_binding_cache();
        self.bindings.insert(
            name.clone(),
            Binding { slot: *slot, mutable: true, array_size: None, float: false, str: false, unsigned: false, width: 0, slice: false, slice_width: 0, struct_id: NO_STRUCT, enum_id: NO_ENUM, fn_sig: NO_FN },
        );
        self.check_expression(end, path);
        if self.float_of(start) || self.float_of(end) {
            self.report(
                "E3020",
                "a 'for' range runs over floats",
                "Count an i64 and scale inside the loop: 'for i in 0..n' with 'i as f64'.",
                start.span(),
                path,
            );
        }
        if self.str_of(start) || self.str_of(end) {
            self.report(
                "E3054",
                "a 'for' range runs over a str value",
                "Count an i64; a str handle is not a number (ADR-755).",
                start.span(),
                path,
            );
        }
        self.loop_depth += 1;
        self.check_block(body, path);
        self.loop_depth -= 1;
        match outer {
            None => {
                self.bindings.remove(name);
                self.forget_binding_cache();
            }
            Some(binding) => {
                self.bindings.insert(name.clone(), binding);
                self.forget_binding_cache();
            }
        }
    }

    /// A `let`/`var` declares one new name: a scalar from one i64 expression, an array from a
    /// literal of exactly the declared length, reserving that many consecutive frame slots.
    fn check_binding(&mut self, statement: &mut Stmt, path: &str) {
        let Stmt::Let { name, span, value, slot, array_size, mutable, type_name } = statement
        else {
            return;
        };
        let known_type = matches!(type_name.as_str(),
            "i64" | "f64" | "usize" | "u8" | "u32" | "u64" | "str")
            || type_name.starts_with("[]")
            || type_name.starts_with("fn(")
            || self.struct_id(type_name).is_some()
            || self.enum_id(type_name).is_some();
        if !known_type {
            self.report("E2002", &format!("unknown type '{}'", type_name), "Cairn has seven scalar types (including 'str', ADR-755), '[]T' slices, 'fn(T, ...) -> R' function values and declared structs.", *span, path);
        }
        let declared_float = type_name == "f64";
        let declared_str = type_name == "str";
        let declared_usize = type_name == "usize";
        let declared_width = width_of_type(type_name);
        let declared_slice = type_name.starts_with("[]");
        // A fn(...)->R binding holds a function pointer word (ADR-737).
        let declared_fn_sig = if type_name.starts_with("fn(") {
            self.intern_fn_sig(type_name)
        } else {
            NO_FN
        };
        let saved_literal_max = self.literal_max;
        if declared_width == 3 {
            self.literal_max = u64::MAX as i128;
        }
        if is_builtin(name) {
            self.report(
                "E3012",
                &format!("'{}' is a builtin and cannot be redefined", name),
                "Rename the variable.",
                *span,
                path,
            );
            self.check_binding_initializer(value, name, type_name, *span, None, path);
            self.literal_max = saved_literal_max;
            return;
        }
        if self.bindings.contains_key(name) {
            self.report(
                "E3006",
                &format!("'{}' is already declared in this function", name),
                "Use a new name; Cairn has no shadowing.",
                *span,
                path,
            );
            self.check_binding_initializer(value, name, type_name, *span, None, path);
            self.literal_max = saved_literal_max;
            return;
        }
        let mut size = *array_size;
        let struct_id = if size.is_none() && !declared_slice { self.struct_id(type_name) } else { None };
        let enum_id = if size.is_none() && !declared_slice && struct_id.is_none() { self.enum_id(type_name) } else { None };
        // A type private to another module is refused wherever it is named
        // (ADR-739): the binding cannot construct or hold the value.
        if (struct_id.is_some() || enum_id.is_some()) && !self.member_accessible(type_name) {
            let type_name_owned = type_name.to_string();
            let at = *span;
            self.check_member_access(&type_name_owned, at, path);
        }
        if let Some(count) = size {
            if !(1..=MAX_ARRAY_ELEMENTS).contains(&count) {
                self.report(
                    "E3014",
                    &format!("array '{}' declares {} element(s)", name, count),
                    "Declare between 1 and 65536 elements.",
                    *span,
                    path,
                );
                size = None;
            }
        }
        if let Some(id) = struct_id {
            self.rewrite_struct_literal(value, type_name, id, path);
        }
        if let Some(id) = enum_id {
            self.rewrite_enum_literal(value, type_name, id, path);
        }
        if let Expr::Call { name: callee, .. } = value.unwrap_parens() {
            if self.externs.get(callee.as_ref()) == Some(&false) {
                self.report("E3042", &format!("'{}' returns no value", callee), "Call it as a statement, or declare a return type.", value.span(), path);
            }
        }
        let try_binding = self.check_try_initializer(value, type_name, size.is_some(), path);
        self.check_binding_initializer(value, name, type_name, *span, size, path);
        if size.is_some() {
            // Array elements share the declared element type: an i64 array
            // rejects float elements, an f64 array rejects i64 elements.
            let element_mismatch = |this: &Self, element: &Expr| {
                (this.float_of(element) != declared_float) || (this.str_of(element) != declared_str)
            };
            let (message, fix) = if declared_str {
                ("a scalar element lands in a str array", "Use a string literal or a str-producing call (ADR-755).")
            } else if declared_float {
                ("an i64 element lands in an f64 array", "Cast it: 'element as f64'.")
            } else {
                ("a float or str element lands in an i64 array", "Cast floats: 'element as i64'; use a string literal only in str arrays.")
            };
            match &*value {
                Expr::ArrayLiteral { elements, .. } => {
                    for element in elements {
                        if element_mismatch(self, element.as_ref()) {
                            self.report(
                                "E3020",
                                message,
                                fix,
                                element.span(),
                                path,
                            );
                        }
                    }
                }
                Expr::ArrayFill { value: filled, .. } => {
                    if element_mismatch(self, filled.as_ref()) {
                        self.report(
                            "E3020",
                            if declared_str {
                                "a scalar fill lands in a str array"
                            } else if declared_float {
                                "an i64 fill lands in an f64 array"
                            } else {
                                "a float or str fill lands in an i64 array"
                            },
                            fix,
                            filled.span(),
                            path,
                        );
                    }
                }
                _ => {}
            }
            if declared_usize {
                match &*value {
                    Expr::ArrayLiteral { elements, .. } => {
                        for element in elements {
                            if negative_literal(element) {
                                self.report(
                                    "E3022",
                                    &format!("a negative element initializes usize array '{}'", name),
                                    "Use elements in 0..=9223372036854775807, or declare an i64 array.",
                                    element.span(),
                                    path,
                                );
                            }
                        }
                    }
                    Expr::ArrayFill { value: filled, .. } => {
                        if negative_literal(filled) {
                            self.report(
                                "E3022",
                                &format!("a negative fill initializes usize array '{}'", name),
                                "Use a fill in 0..=9223372036854775807, or declare an i64 array.",
                                filled.span(),
                                path,
                            );
                        }
                    }
                    _ => {}
                }
            }
            if declared_width > 0 {
                match &*value {
                    Expr::ArrayLiteral { elements, .. } => {
                        for element in elements {
                            self.check_width_value(element, declared_width, name, element.span(), path, "initializes element of");
                        }
                    }
                    Expr::ArrayFill { value: filled, .. } => {
                        self.check_width_value(filled, declared_width, name, filled.span(), path, "initializes fill of");
                    }
                    _ => {}
                }
            }
        } else if declared_slice {
            match value.unwrap_parens() {
                Expr::StrLiteral { bytes: true, .. } | Expr::Name { .. } => {}
                Expr::Index { slice_all: true, .. } => {}
                Expr::Try { .. } => {}
                Expr::Field { slice: true, .. } => {}
                Expr::Call { name: callee, .. } => {
                    let returns_slice = self.builtin_return(callee.as_ref())
                        .is_some_and(|declared| declared.starts_with("[]"))
                        || self.returns.get(callee.as_ref())
                        .is_some_and(|declared| declared.starts_with("[]"));
                    if !returns_slice {
                        self.report(
                            "E3020",
                            &format!("the initializer of slice '{}' is not a slice", name),
                            "Use a byte literal, another slice name, or a function that returns a slice.",
                            *span,
                            path,
                        );
                    }
                }
                _ => self.report(
                    "E3020",
                    &format!("the initializer of slice '{}' is not a slice", name),
                    "Use a byte literal or another slice name.",
                    *span,
                    path,
                ),
            }
        } else if let Some(id) = struct_id {
            match value.unwrap_parens() {
                Expr::StructLiteral { .. } => {}
                Expr::Try { .. } => {}
                // A matching aggregate field initializer (ADR-736) was already
                // validated in check_binding_initializer.
                Expr::Field { .. } => {}
                Expr::Call { name: callee, .. }
                    if self.returns.get(callee.as_ref()).is_some_and(|t| t == type_name)
                        || self.builtin_return(callee.as_ref()) == Some(type_name.as_str()) => {}
                Expr::Name { name: source, span: at, .. } => {
                    let same = self.lookup_binding(source)
                        .is_some_and(|binding| binding.struct_id == id);
                    if !same {
                        self.report("E3028", &format!("the initializer of struct '{}' is not that struct", name), "Construct it as 'Type(...)', or copy another binding of the same struct.", *at, path);
                    }
                }
                other => self.report("E3028", &format!("the initializer of struct '{}' is not a struct", name), "Construct it as 'Type(value, ...)' in field order.", *span, path),
            }
        } else if let Some(id) = enum_id {
            match value.unwrap_parens() {
                Expr::EnumLiteral { .. } => {}
                Expr::Try { .. } => {}
                // A matching aggregate field initializer (ADR-736) was already
                // validated in check_binding_initializer.
                Expr::Field { .. } => {}
                Expr::Call { name: callee, .. }
                    if self.returns.get(callee.as_ref()).is_some_and(|t| t == type_name) => {}
                Expr::Name { name: source, span: at, .. } => {
                    let same = self.lookup_binding(source)
                        .is_some_and(|binding| binding.enum_id == id);
                    if !same {
                        self.report("E3033", &format!("the initializer of enum '{}' is not that enum", name), "Construct a variant, or copy another binding of the same enum.", *at, path);
                    }
                }
                other => self.report("E3033", &format!("the initializer of enum '{}' is not a variant", name), "Construct it as 'Variant(value, ...)'.", other.span(), path),
            }
        } else if !try_binding {
            let value_float = self.float_of(value);
            let value_str = self.str_of(value);
            if declared_str && !value_str {
                self.report(
                    "E3055",
                    &format!("the scalar initializer of '{}' does not fill a str", name),
                    "Use a string literal, or a str-producing call: str_concat, str_from_bytes, str_from_i64, str_from_f64 or str_slice.",
                    *span,
                    path,
                );
            }
            if !declared_str && !declared_float && value_str {
                self.report(
                    "E3054",
                    &format!("the str initializer of '{}' does not fill a scalar", name),
                    "Declare 'let x: str', or use a scalar expression.",
                    *span,
                    path,
                );
            }
            if declared_float && !value_float {
                self.report(
                    "E3020",
                    &format!("the i64 initializer of '{}' does not fill an f64", name),
                    "Cast it: 'let x: f64 = expr as f64;'.",
                    *span,
                    path,
                );
            }
            if !declared_float && value_float {
                self.report(
                    "E3020",
                    &format!("the f64 initializer of '{}' does not fill an i64", name),
                    "Declare 'let x: f64', or cast: 'expr as i64'.",
                    *span,
                    path,
                );
            }
            if declared_usize && negative_literal(value) {
                self.report(
                    "E3022",
                    &format!("a negative value initializes usize '{}'", name),
                    "Use a value in 0..=9223372036854775807, or declare it 'i64'.",
                    *span,
                    path,
                );
            }
            if declared_width > 0 {
                self.check_width_value(value, declared_width, name, *span, path, "initializes");
            }
        }
        *slot = match size {
            Some(count) => self.new_array_slots(
                count,
                match declared_width { 1 => 1, 2 => 4, _ => 8 },
            ),
            None if declared_slice => self.new_array_slots(2, 8),
            None if enum_id.is_some() => {
                let count = enum_id
                    .and_then(|id| self.enums.get(&self.enum_names[id as usize]).map(|layout| layout.slots))
                    .unwrap_or(1);
                self.new_array_slots(count.max(1) as usize, 8)
            }            None if struct_id.is_some() => {
                let count = struct_id
                    .and_then(|id| self.structs.get(&self.struct_names[id as usize]).map(|layout| layout.slots))
                    .unwrap_or(1);
                self.new_array_slots(count.max(1) as usize, 8)
            }
            None => self.new_slot(),
        };
        self.forget_binding_cache();
        self.bindings.entry(name.clone()).or_insert(Binding {
            slot: *slot,
            mutable: *mutable,
            array_size: size,
            float: declared_float,
            str: declared_str,
            unsigned: declared_usize,
            width: declared_width,
            slice: declared_slice,
            slice_width: if declared_slice { slice_stride(type_name) } else { 0 },
            struct_id: struct_id.unwrap_or(NO_STRUCT),
            enum_id: enum_id.unwrap_or(NO_ENUM),
            fn_sig: declared_fn_sig,
        });
        self.literal_max = saved_literal_max;
    }

    /// `Variant(a, b)` in an enum binding becomes an `EnumLiteral`, with each
    /// argument checked against the variant's payload (ADR-393).
    fn rewrite_enum_literal(&mut self, value: &mut Expr, type_name: &str, id: u16, path: &str) {
        let Some(layout) = self.enums.get(type_name) else { return };
        let enum_name = self.enum_names[id as usize].clone();
        let mut rewrite = None;
        if let Expr::Call { name: callee, arguments, span } = value {
            // `use geo::Dot;` binds the variant constructor name to its
            // canonical path (ADR-740); inside a module a variant of this enum
            // may also be written unqualified (`Dot(41)` for `geo::Dot`;
            // ADR-739).
            let aliased = self.use_target(callee);
            let callee_path = aliased.as_deref().unwrap_or(callee.as_ref());
            let index = layout.variants.iter().position(|(v, _)| v == callee_path).or_else(|| {
                if callee_path.contains("::") {
                    None
                } else {
                    layout.variants.iter().position(|(v, _)| v.rsplit("::").next() == Some(callee_path))
                }
            });
            if let Some(index) = index {
                let variant_name = layout.variants[index].0.clone();
                let callee = &variant_name;
                let payload = layout.variants[index].1.clone();
                if arguments.len() != payload.len() {
                    self.report("E3033", &format!("variant '{}' takes {} value(s), found {}", callee, payload.len(), arguments.len()), "Pass one value per payload field.", *span, path);
                }
                for (position, argument) in arguments.iter_mut().enumerate() {
                    self.check_expression(argument, path);
                    if let Some(info) = payload.get(position) {
                        if let Some((kind, id)) = info.aggregate {
                            let inner_name = self.aggregate_type_name(kind, id).unwrap_or_default();
                            let matches = match argument.unwrap_parens() {
                                Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| match kind {
                                    AggregateKind::Struct => binding.struct_id == id,
                                    AggregateKind::Enum => binding.enum_id == id,
                                }),
                                _ => false,
                            };
                            if !matches {
                                self.report("E3020", &format!("payload {} of '{}' must be a '{}' binding", position + 1, callee, inner_name), "Bind the inner struct or enum first and pass the binding.", argument.span(), path);
                            }
                        } else if info.slice.is_some() {
                            if !self.slice_expression(argument) {
                                self.report("E3020", &format!("payload {} of '{}' is a slice", position + 1, callee), "Pass a slice: a byte literal, a slice binding or a call that returns a slice.", argument.span(), path);
                            }
                        } else if self.float_of(argument) != info.float || self.str_of(argument) != info.str {
                            self.report("E3020", &format!("payload {} of '{}' is not the declared type", position + 1, callee), "Pass a value of the payload's type.", argument.span(), path);
                        }
                    }
                }
                rewrite = Some((*span, variant_name.clone(), index as u16, std::mem::take(arguments)));
            } else if let Some(owner) = self.variant_owner(callee) {
                let owner_name = self.enum_names[owner as usize].clone();
                self.report("E3034", &format!("'{}' is a variant of '{}', not of '{}'", callee, owner_name, enum_name), "Construct the variant of the binding's own enum.", *span, path);
            }
        }
        if let Some((span, variant, tag, arguments)) = rewrite {
            *value = Expr::EnumLiteral { span, enum_name, variant, arguments, tag, base_slot: -1 };
        }
    }

    /// `let x: i64 = expr?;` (ADR-730): `?` unwraps the Ok payload of an
    /// Outcome value or returns the Err outcome from the enclosing function.
    /// Answers whether `value` is a `?` expression, valid or not, so the caller
    /// skips its ordinary initializer type checks and does not double-report.
    fn check_try_initializer(&mut self, value: &Expr, type_name: &str, sized: bool, path: &str) -> bool {
        let Expr::Try { span, inner } = value.unwrap_parens() else { return false };
        if sized || type_name != "i64" {
            self.report(
                "E3047",
                &format!("a binding initialized with '?' must be i64, not '{}'", type_name),
                "Declare it 'let name: i64 = call(...)?;'.",
                *span,
                path,
            );
        }
        if self.current_return != "Outcome" {
            self.report(
                "E3045",
                "'?' needs a function returning Outcome",
                "Return Outcome from this function, or match the outcome explicitly.",
                *span,
                path,
            );
            return true;
        }
        let outcome = match inner.unwrap_parens() {
            Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| binding.enum_id == 0),
            Expr::Call { name, .. } => self.returns.get(name.as_ref()).is_some_and(|declared| declared == "Outcome"),
            _ => false,
        };
        if !outcome {
            self.report(
                "E3046",
                "'?' needs an Outcome value",
                "Apply it to a call returning Outcome or to a binding of Outcome.",
                inner.span(),
                path,
            );
        }
        true
    }

    /// `match value { ... }`: exhaustive, one arm per variant, payload bindings
    /// are immutable aliases of the value's payload slots.
    fn check_match(&mut self, statement: &mut Stmt, path: &str) {
        let Stmt::Match { span, scrutinee, arms, tag_slot, payload_slots } = statement else { return };
        let binding = match scrutinee.as_ref() {
            Expr::Name { name, span: at, .. } => match self.lookup_binding(name) {
                Some(binding) if binding.enum_id != NO_ENUM => binding,
                Some(_) => {
                    self.report("E3033", &format!("'{}' is not an enum", name), "Match an enum binding.", *at, path);
                    return;
                }
                None => {
                    self.report("E3007", &format!("'{}' is not declared", name), "Declare the enum binding first.", *at, path);
                    return;
                }
            },
            other => {
                self.report("E3033", "match takes an enum binding name", "Write 'match value { ... }'.", other.span(), path);
                return;
            }
        };

        let layout = match self.binding_enum(binding) {
            Some(layout) => layout,
            None => return,
        };
        *tag_slot = binding.slot;
        *payload_slots = layout.payload as usize;
        let saved = self.bindings.clone();
        let mut seen = vec![false; layout.variants.len()];
        for arm in arms.iter_mut() {
            // `use geo::Dot;` lets the arm name the variant through the alias
            // (ADR-740); inside the enum's module an arm may also name the
            // variant unqualified (`Dot(v)` for `geo::Dot`; ADR-739).
            if let Some(target) = self.use_target(arm.variant.as_ref()) {
                arm.variant = target;
            }
            let mut index = self.variant_owners.get(arm.variant.as_ref())
                .and_then(|&(owner, index)| (owner == binding.enum_id as usize).then_some(index));
            if index.is_none() && !arm.variant.contains("::") {
                let qualified = layout.variants.iter()
                    .position(|(v, _)| v.rsplit("::").next() == Some(arm.variant.as_ref()))
                    .map(|position| (position, layout.variants[position].0.clone()));
                if let Some((position, name)) = qualified {
                    index = Some(position);
                    arm.variant = name;
                }
            }
            let Some(index) = index else {
                self.report("E3033", &format!("'{}' is not a variant of this enum", arm.variant), "Match a declared variant.", arm.span, path);
                continue;
            };
            let variant_name = arm.variant.clone();
            let arm_span = arm.span;
            if self.private.contains_key(variant_name.as_ref())
                && !self.check_member_access(&variant_name, arm_span, path)
            {
                continue;
            }
            if seen[index] {
                self.report("E3033", &format!("variant '{}' is matched twice", arm.variant), "Keep one arm per variant.", arm.span, path);
                continue;
            }
            seen[index] = true;
            arm.tag = index as u16;
            let payload = &layout.variants[index].1;
            if arm.bindings.len() != payload.len() {
                self.report("E3033", &format!("variant '{}' has {} payload field(s), the arm binds {}", arm.variant, payload.len(), arm.bindings.len()), "Bind every payload field, or none.", arm.span, path);
            }
            let mut binding_slots = Vec::with_capacity(payload.len());
            let mut source_offsets = Vec::with_capacity(payload.len());
            let mut binding_widths = Vec::with_capacity(payload.len());
            for info in payload.iter() {
                source_offsets.push(info.offset);
                if info.slots > 1 {
                    // A slice or nested aggregate payload binding is a
                    // multi-slot run (ADR-735, ADR-736).
                    binding_slots.push(self.new_array_slots(info.slots as usize, 8));
                    binding_widths.push(info.slots.min(255) as u8);
                } else {
                    binding_slots.push(self.new_slot());
                    binding_widths.push(1);
                }
            }
            arm.offsets = binding_slots.clone();
            arm.source_offsets = source_offsets;
            arm.binding_widths = binding_widths;
            for (position, name) in arm.bindings.iter().enumerate() {
                if self.bindings.contains_key(name) {
                    self.report("E3006", &format!("'{}' is already declared in this function", name), "Use a new name; Cairn has no shadowing.", arm.span, path);
                    continue;
                }
                let info = payload.get(position);
                let slice = info.is_some_and(|field| field.slice.is_some());
                let width = info.map_or(0, |field| field.width);
                let float = info.is_some_and(|field| field.float);
                let is_str = info.is_some_and(|field| field.str);
                let (struct_id, enum_id) = match info.and_then(|field| field.aggregate) {
                    Some((AggregateKind::Struct, id)) => (id, NO_ENUM),
                    Some((AggregateKind::Enum, id)) => (NO_STRUCT, id),
                    None => (NO_STRUCT, NO_ENUM),
                };
                self.bindings.insert(name.clone(), Binding {
                    slot: binding_slots[position],
                    mutable: false,
                    array_size: None,
                    float: float && !slice,
                    str: is_str && !slice,
                    unsigned: !slice && width == 3,
                    width: if slice { 0 } else { width },
                    slice,
                    slice_width: info.and_then(|field| field.slice).unwrap_or(0),
                    struct_id,
                    enum_id,
                    fn_sig: NO_FN,
                });
                self.forget_binding_cache();
            }
            self.check_block(&mut arm.body, path);
            // Restore the enclosing scope while reusing the current table's
            // allocation across arms, including arms with nested matches.
            self.bindings.clone_from(&saved);
            self.forget_binding_cache();
        }
        let missing: Vec<String> = layout.variants.iter().enumerate()
            .filter(|(index, _)| !seen[*index])
            .map(|(_, (variant, _))| variant.to_string())
            .collect();
        if !missing.is_empty() {
            self.report("E3033", &format!("match is not exhaustive; missing {}", missing.join(", ")), "Add one arm per variant.", *span, path);
        }
    }
    /// `Type(a, b)` in a struct binding becomes a `StructLiteral`, with each
    /// argument checked against its field's type (ADR-392).
    fn rewrite_struct_literal(&mut self, value: &mut Expr, type_name: &str, id: u16, path: &str) {
        let mut rewrite = None;
        if let Expr::Call { name: callee, arguments, span } = value {
            // `use geo::Point;` binds the constructor name to its canonical
            // path (ADR-740); inside a module the constructor may also be
            // written unqualified (`Point(...)` for `geo::Point`; ADR-739).
            let aliased = self.use_target(callee);
            let callee_path = aliased.as_deref().unwrap_or(callee.as_ref());
            let short_match = !callee_path.contains("::")
                && type_name.rsplit("::").next() == Some(callee_path);
            if callee_path == type_name || short_match {
                // Keep the layout shared while checking arguments mutably.
                let Some(layout) = self.structs.get(type_name).cloned() else { return };
                if arguments.len() != layout.fields.len() {
                    self.report("E3028", &format!("'{}' takes {} field value(s), found {}", type_name, layout.fields.len(), arguments.len()), "Pass one value per field, in declaration order.", *span, path);
                }
                for (index, argument) in arguments.iter_mut().enumerate() {
                    self.check_expression(argument, path);
                    if let Some(field) = layout.fields.get(index) {
                        if let Some((kind, id)) = field.aggregate {
                            let inner_name = self.aggregate_type_name(kind, id).unwrap_or_default();
                            let matches = match argument.unwrap_parens() {
                                Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| match kind {
                                    AggregateKind::Struct => binding.struct_id == id,
                                    AggregateKind::Enum => binding.enum_id == id,
                                }),
                                _ => false,
                            };
                            if !matches {
                                self.report("E3020", &format!("field '{}' of '{}' must be a '{}' binding", field.name, type_name, inner_name), "Bind the inner struct or enum first and pass the binding.", argument.span(), path);
                            }
                        } else if field.slice.is_some() {
                            if !self.slice_expression(argument) {
                                self.report("E3020", &format!("field '{}' of '{}' is a slice", field.name, type_name), "Pass a slice: a byte literal, a slice binding or a call that returns a slice.", argument.span(), path);
                            }
                        } else if self.float_of(argument) != field.float || self.str_of(argument) != field.str {
                            let want = if field.str { "str" } else if field.float { "f64" } else { "i64" };
                            self.report("E3020", &format!("field '{}' of '{}' is {}", field.name, type_name, want), "Pass a value of the field's type, casting if needed.", argument.span(), path);
                        }
                    }
                }
                rewrite = Some((*span, Cow::Owned(type_name.to_string()), std::mem::take(arguments)));
            }
        }
        if let Some((span, name, arguments)) = rewrite {
            *value = Expr::StructLiteral { span, name, arguments, base_slot: -1 };
        }
        let _ = id;
    }
    /// Check one binding's initializer against the declared shape. `size is None` means a scalar
    /// initializer or a refused array declaration: elements are still walked for their own errors.
    fn check_binding_initializer(
        &mut self,
        value: &mut Expr,
        name: &str,
        type_name: &str,
        span: Span,
        size: Option<usize>,
        path: &str,
    ) {
        // A fn(...)->R binding takes a named function, a fn-typed binding or a
        // call returning one with the same signature (ADR-737).
        if type_name.starts_with("fn(") {
            self.check_expression(value, path);
            let same = self.expression_fn_signature(value).as_deref() == Some(type_name);
            if !same {
                self.report("E3049", &format!("the initializer of '{}' must be a function of type '{}'", name, type_name), "Assign a named function, a fn-typed binding or a call returning one with the same signature.", span, path);
            }
            return;
        }
        // A field initializer is resolved first: a slice field (ADR-734) or an
        // aggregate field of the same aggregate type (ADR-736) is a valid
        // initializer, while every other field keeps E3024.
        if matches!(value.unwrap_parens(), Expr::Field { .. }) {
            self.check_expression(value, path);
            if let Expr::Field { span: at, .. } = value.unwrap_parens() {
                let at = *at;
                if matches!(value.unwrap_parens(), Expr::Field { slice: true, .. }) {
                    return;
                }
                let field_aggregate = self.expr_aggregate_type(value);
                let declared_aggregate = if type_name.starts_with("[]") {
                    None
                } else if let Some(id) = self.struct_id(type_name) {
                    Some((AggregateKind::Struct, id))
                } else if let Some(id) = self.enum_id(type_name) {
                    Some((AggregateKind::Enum, id))
                } else {
                    None
                };
                if field_aggregate.is_some() && field_aggregate == declared_aggregate {
                    return;
                }
                self.report("E3024", "a struct field initializes only a struct binding", "Bind the struct first and assign the field.", at, path);
            }
            return;
        }
        match value.unwrap_parens_mut() {
            Expr::Field { span: at, .. } => {
                self.report("E3024", "a struct field initializes only a struct binding", "Bind the struct first and assign the field.", *at, path);
            }
            Expr::StructLiteral { arguments, .. } => {
                for argument in arguments.iter_mut() { self.check_expression(argument, path); }
            }
            Expr::EnumLiteral { arguments, .. } => {
                for argument in arguments.iter_mut() { self.check_expression(argument, path); }
            }
            Expr::Try { inner, .. } => {
                // Valid `?` context is checked in check_binding; here the call
                // or name inside still needs its own checks (ADR-730).
                self.check_expression(inner, path);
            }
            Expr::ArrayLiteral { elements, .. } => {
                for element in elements.iter_mut() {
                    self.check_expression(element, path);
                }
                if let Some(count) = size {
                    if elements.len() != count {
                        self.report(
                            "E3014",
                            &format!(
                                "the literal for '{}' has {} element(s), declared [{}]",
                                name,
                                elements.len(),
                                count
                            ),
                            &format!("Write exactly {} element(s) in the literal.", count),
                            value.span(),
                            path,
                        );
                    }
                }
            }
            Expr::ArrayFill { value: fill, count, .. } => {
                self.check_expression(fill, path);
                if let Some(size) = size {
                    if *count != size {
                        self.report(
                            "E3014",
                            &format!(
                                "the literal for '{}' has {} element(s), declared [{}]",
                                name, count, size
                            ),
                            &format!("Write exactly {} element(s) in the literal.", size),
                            value.span(),
                            path,
                        );
                    }
                }
            }
            Expr::FLit { .. } => {
                if size.is_some() {
                    self.report(
                        "E3014",
                        &format!("array '{}' of {} element(s) needs an array literal",
                                 name,
                                 size.unwrap()),
                        "Write '[e0, e1, ...]' with exactly the declared element(s).",
                        span,
                        path,
                    );
                    return;
                }
                self.check_expression(value, path);
            }
            Expr::FBinary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &mut **children;
                self.check_expression(left, path);
                self.check_expression(right, path);
            }
            Expr::Cast { inner, from_float, .. } => {
                self.check_expression(inner, path);
                *from_float = self.float_of(inner);
            }
            Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::Name { .. }
            | Expr::Unary { .. } | Expr::Binary { .. } | Expr::Parens { .. }
            | Expr::Call { .. } | Expr::Index { .. }
            | Expr::FnRef { .. } | Expr::IndirectCall { .. } => {
                if let Some(count) = size {
                    self.report(
                        "E3014",
                        &format!(
                            "array '{}' of {} element(s) needs an array literal",
                            name, count
                        ),
                        &format!("Write '[e0, e1, ...]' with exactly {} element(s).", count),
                        span,
                        path,
                    );
                    return;
                }
                self.check_expression(value, path);
            }
        }
    }

    /// Drop cached binding lookups after any scope or binding mutation.
    fn forget_binding_cache(&mut self) {
        self.binding_cache = [None, None, None, None];
        self.binding_cache_slot = 0;
    }

    /// Resolve a name through a four-entry cache before falling back to the map.
    /// Generated straight-line code repeats the same few names, so this
    /// removes most of the hash lookups without changing any diagnostic path.
    fn lookup_binding(&mut self, name: &Cow<'static, str>) -> Option<Binding> {
        for entry in &self.binding_cache {
            if let Some((cached, binding)) = entry {
                if cached == name {
                    return Some(*binding);
                }
            }
        }
        let found = self.bindings.get(name).copied();
        if let Some(binding) = found {
            let slot = self.binding_cache_slot & 3;
            self.binding_cache[slot] = Some((name.clone(), binding));
            self.binding_cache_slot = slot + 1;
        }
        found
    }

    /// Assignment requires an existing `var` binding; `a[i] = e;` a `var` array.
    fn check_assign(&mut self, statement: &mut Stmt, path: &str) {
        let Stmt::Assign { name, span, value, slot, index, field, temp_slot, array_size, float, elem_size, aggregate } = statement
        else {
            return;
        };
        let binding = match self.lookup_binding(name) {
            Some(binding) => Some(binding),
            None => {
                if is_builtin(name) {
                    self.report(
                        "E3012",
                        &format!("'{}' is a builtin and cannot be redefined", name),
                        "Rename the variable; the builtin keeps its meaning.",
                        *span,
                        path,
                    );
                }
                None
            }
        };
        if let Some(target) = field.as_deref() {
            let field_name = match target {
                Expr::Name { name: field_name, span: field_span, .. } => (field_name.clone(), *field_span),
                other => return self.report("E3029", "only a field name can be assigned", "Write 'p.x = value;'.", other.span(), path),
            };
            match binding {
                None => {
                    self.report("E3007", &format!("'{}' is not declared", name), "Declare the struct binding first.", *span, path);
                    return;
                }
                Some(binding) if binding.struct_id == NO_STRUCT => {
                    self.report("E3029", &format!("'{}' is not a struct", name), "Field assignment needs a struct binding.", field_name.1, path);
                    return;
                }
                Some(binding) if !binding.mutable => {
                    self.report("E3005", &format!("'{}' is immutable", name), "Declare it with 'var' to change its fields.", *span, path);
                    return;
                }
                Some(binding) => {
                    let found = self.binding_struct(binding).and_then(|layout| layout.fields.iter()
                        .find(|field| field.name == field_name.0)
                        .cloned());
                    match found {
                        Some(field) if field.aggregate.is_some() => {
                            // A nested aggregate field store copies the inner
                            // run from a binding of the same aggregate (ADR-736).
                            let (kind, id) = field.aggregate.unwrap();
                            let inner_name = self.aggregate_type_name(kind, id).unwrap_or_default();
                            *slot = binding.slot + field.offset;
                            *float = false;
                            *elem_size = 8;
                            *aggregate = field.slots.min(255) as u8;
                            self.check_expression(value, path);
                            let matches = match value.unwrap_parens() {
                                Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|other| match kind {
                                    AggregateKind::Struct => other.struct_id == id,
                                    AggregateKind::Enum => other.enum_id == id,
                                }),
                                _ => false,
                            };
                            if !matches {
                                self.report("E3020", &format!("a non-'{}' value is stored into field '{}'", inner_name, field_name.0), "Assign a binding of the field's aggregate type.", *span, path);
                            }
                        }
                        Some(field) if field.slice.is_some() => {
                            // A slice field store copies two words (ADR-734).
                            *slot = binding.slot + field.offset;
                            *float = false;
                            *elem_size = 8;
                            self.check_expression(value, path);
                            if !self.slice_expression(value) {
                                self.report("E3020", &format!("a non-slice value is stored into slice field '{}'", field_name.0), "Assign a slice: a byte literal, a slice binding or a call that returns a slice.", *span, path);
                            }
                            *aggregate = 2;
                        }
                        Some(field) => {
                            *slot = binding.slot + field.offset;
                            *float = field.float;
                            *elem_size = 8;
                            self.check_expression(value, path);
                            let value_float = self.float_of(value);
                            let value_str = self.str_of(value);
                            if field.float && !value_float {
                                self.report("E3020", &format!("an i64 value is stored into f64 field '{}'", field_name.0), "Cast it: 'p.x = expr as f64;'.", *span, path);
                            }
                            if field.str && !value_str {
                                self.report("E3055", &format!("a scalar value is stored into str field '{}'", field_name.0), "Store a string literal or a str-producing call (ADR-755).", *span, path);
                            }
                            if !field.float && !field.str && value_float {
                                self.report("E3020", &format!("an f64 value is stored into i64 field '{}'", field_name.0), "Cast it: 'p.x = expr as i64;'.", *span, path);
                            }
                            if !field.float && !field.str && value_str {
                                self.report("E3054", &format!("a str value is stored into scalar field '{}'", field_name.0), "Store a scalar, or declare the field as str (ADR-755).", *span, path);
                            }
                        }
                        None => self.report("E3029", &format!("this struct has no field '{}'", field_name.0), "Use a field declared in the struct.", field_name.1, path),
                    }
                }
            }
            return;
        }
        if index.is_some() {
            self.check_element_store(
                name,
                binding,
                slot,
                index.as_deref_mut(),
                value,
                temp_slot,
                array_size,
                float,
                elem_size,
                *span,
                path,
            );
            return;
        }
        match binding {
            None => {
                if self.consts.contains_key(name) {
                    self.report(
                        "E3039",
                        &format!("'{}' is a constant", name),
                        "A constant cannot be assigned; declare it with 'var' if it must change.",
                        *span,
                        path,
                    );
                    return;
                }
                if !is_builtin(name) {
                    self.report(
                        "E3007",
                        &format!("'{}' is not declared", name),
                        "Declare it first with 'var name: i64 = value;'.",
                        *span,
                        path,
                    );
                }
            }
            Some(binding) if !binding.mutable => self.report(
                "E3005",
                &format!("'{}' is immutable", name),
                "Declare it with 'var' if it must change, otherwise remove the assignment.",
                *span,
                path,
            ),
            Some(binding) => *slot = binding.slot,
        }
        // `q = p` or `q = make()` copies the whole aggregate run (ADR-400).
        if let Some(binding) = binding {
            if let Some(slots) = self.binding_aggregate_slots(binding) {
                *aggregate = slots as u8;
                let want = self.binding_aggregate_name(binding);
                let same = match value.unwrap_parens() {
                    Expr::Name { name: source, .. } => self.lookup_binding(source).is_some_and(|other| {
                        other.struct_id == binding.struct_id && other.enum_id == binding.enum_id
                    }),
                    Expr::Call { name: callee, .. } => want.as_ref().is_some_and(|want| {
                        // A same-module call names its callee bare while the
                        // returns table keys the qualified name (ADR-739);
                        // resolve before the lookup.
                        let key = self.resolve_scoped_name(callee.as_ref());
                        let looked = match key.as_deref() {
                            Some(qualified) => self.returns.get(qualified).cloned(),
                            None => self.returns.get(callee.as_ref()).cloned(),
                        };
                        looked.is_some_and(|declared| declared == *want.as_ref())
                            || self.builtin_return(callee.as_ref()) == Some(want.as_ref())
                    }),
                    _ => false,
                };
                if !same {
                    self.report("E3041", &format!("'{}' is an aggregate", name), "Assign a value of the same type, or a call that returns it.", *span, path);
                }
                self.check_expression(value, path);
                return;
            }
        }
        if let Expr::Call { name: callee, .. } = value.unwrap_parens() {
            if self.externs.get(callee.as_ref()) == Some(&false) {
                self.report("E3042", &format!("'{}' returns no value", callee), "Call it as a statement, or declare a return type.", value.span(), path);
            }
        }
        let saved_literal_max = self.literal_max;
        if binding.map_or(false, |binding| binding.width == 3) {
            self.literal_max = u64::MAX as i128;
        }
        // The generated self-update shape names the target again on the left of
        // the sum. Its binding was resolved above, so reuse it instead of
        // repeating the builtin test and hash lookup in check_name.
        let reuse = binding.filter(|binding| binding.array_size.is_none()).is_some()
            && match &mut *value {
                Expr::Binary {children, ..} => {
                    let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
                    matches!(&mut *left, Expr::Name { name: found, .. } if found == name)
                        && matches!(&mut *right, Expr::IntLiteral { .. })
                }
                _ => false,
            };
        if reuse {
            if let Expr::Binary {children, ..} = &mut *value {
                let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
                if let Expr::Name { slot: left_slot, .. } = &mut *left {
                    *left_slot = binding.unwrap().slot;
                }
                if let Expr::IntLiteral { span, value: literal } = &mut *right {
                    if *literal > INT64_MAX {
                        self.report(
                            "E1003",
                            &format!("integer literal {} does not fit in i64", literal),
                            "Write a value between -9223372036854775808 and 9223372036854775807.",
                            *span,
                            path,
                        );
                    }
                }
            }
        } else {
            self.check_expression(value, path);
        }
        if let Some(binding) = binding {
            if binding.array_size.is_none() && *slot >= 0 {
                if binding.fn_sig != NO_FN {
                    // A fn-typed target takes a function value of its exact
                    // signature (ADR-737).
                    let declared = self.fn_signature_text(binding.fn_sig).unwrap_or_default();
                    let got = self.expression_fn_signature(value);
                    if got.as_deref() != Some(declared.as_str()) {
                        self.report(
                            "E3049",
                            &format!("'{}' holds a function of type '{}'", name, declared),
                            "Assign a named function or a fn-typed binding with the same signature.",
                            *span,
                            path,
                        );
                    }
                }
                let value_float = self.float_of(value);
                if binding.unsigned && negative_literal(value) {
                    self.report(
                        "E3022",
                        &format!("a negative value is stored into usize '{}'", name),
                        "Store a value in 0..=9223372036854775807, or declare the binding as i64.",
                        *span,
                        path,
                    );
                }
                if binding.width > 0 {
                    self.check_width_value(value, binding.width, name, *span, path, "is stored into");
                }
                self.literal_max = saved_literal_max;
                let value_str = self.str_of(value);
                if binding.float && !value_float {
                    self.report(
                        "E3020",
                        &format!("an i64 value is stored into f64 '{}'", name),
                        "Cast it: 'x = expr as f64;'.",
                        *span,
                        path,
                    );
                }
                if binding.str && !value_str {
                    self.report(
                        "E3055",
                        &format!("a scalar value is stored into str '{}'", name),
                        "Store a string literal, or a str-producing call (ADR-755).",
                        *span,
                        path,
                    );
                }
                if !binding.float && !binding.str && value_float {
                    self.report(
                        "E3020",
                        &format!("an f64 value is stored into i64 '{}'", name),
                        "Cast it: 'x = expr as i64;'.",
                        *span,
                        path,
                    );
                }
                if !binding.float && !binding.str && value_str {
                    self.report(
                        "E3054",
                        &format!("a str value is stored into scalar '{}'", name),
                        "Store a scalar, or declare the binding as str (ADR-755).",
                        *span,
                        path,
                    );
                }
            }
        }
    }

    /// `a[index] = value;` needs a declared `var` array; scalars refuse indexing. A dynamic index
    /// reserves one scratch slot so the computed address survives the value expression.
    #[allow(clippy::too_many_arguments)]
    fn check_element_store(
        &mut self,
        name: &str,
        binding: Option<Binding>,
        slot: &mut i64,
        index: Option<&mut Expr>,
        value: &mut Expr,
        temp_slot: &mut Option<usize>,
        array_size: &mut Option<usize>,
        float: &mut bool,
        elem_size: &mut u8,
        span: Span,
        path: &str,
    ) {
        if self.const_table(name).is_some() {
            self.report("E3040", &format!("'{}' is a constant table", name), "A table in '.rodata' cannot be written; copy it into a local array first.", span, path);
            return;
        }
        match binding {
            None => self.report(
                "E3007",
                &format!("'{}' is not declared", name),
                "Declare it first with 'var a: [N]i64 = [...];'.",
                span,
                path,
            ),
            Some(binding) if binding.array_size.is_none() => self.report(
                "E3015",
                &format!("'{}' is not an array", name),
                "Index only arrays declared as '[N]i64' or '[N]f64'.",
                span,
                path,
            ),
            Some(binding) if !binding.mutable => self.report(
                "E3005",
                &format!("'{}' is immutable", name),
                "Declare the array with 'var' to change its elements.",
                span,
                path,
            ),
            Some(binding) => {
                *slot = binding.slot;
                *float = binding.float;
                *elem_size = match binding.width {
                    1 => 1,
                    2 => 4,
                    _ => 8,
                };
            }
        }
        let size = binding.and_then(|binding| binding.array_size);
        if *slot >= 0 {
            *array_size = size;
        }
        let saved_literal_max = self.literal_max;
        if binding.map_or(false, |binding| binding.width == 3) {
            self.literal_max = u64::MAX as i128;
        }
        let dynamic = index.as_ref().and_then(|index| literal_index(index)).is_none();
        if let Some(index) = index {
            self.check_element_index(index, size, path);
        }
        self.check_expression(value, path);
        if let Some(binding) = binding {
            if binding.unsigned && negative_literal(value) {
                self.report(
                    "E3022",
                    &format!("a negative value is stored into usize array '{}'", name),
                    "Store a value in 0..=9223372036854775807, or declare an i64 array.",
                    span,
                    path,
                );
            }
            if binding.width > 0 {
                self.check_width_value(value, binding.width, name, span, path, "is stored into array");
            }
        }
        // The stored value must share the element type: an f64 element takes
        // an f64 value, an i64 element an i64 value, casts bridging both.
        if *slot >= 0 && size.is_some() {
            let value_float = self.float_of(value);
            if *float && !value_float {
                self.report(
                    "E3020",
                    &format!("an i64 value is stored into f64 array '{}'", name),
                    "Cast it: 'a[i] = expr as f64;'.",
                    span,
                    path,
                );
            }
            if !*float && value_float {
                self.report(
                    "E3020",
                    &format!("an f64 value is stored into i64 array '{}'", name),
                    "Cast it: 'a[i] = expr as i64;'.",
                    span,
                    path,
                );
            }
        }
        if *slot >= 0 && size.is_some() && dynamic {
            *temp_slot = Some(self.new_slot() as usize);
        }
        self.literal_max = saved_literal_max;
    }

    /// A `*u8` parameter takes a slice (its data word), a literal (a
    /// NUL-terminated copy) or an integer address (ADR-404).
    fn check_pointer_argument(&mut self, argument: &Expr, callee: &str, index: usize, path: &str) {
        match argument.unwrap_parens() {
            Expr::Name { name, .. } => {
                if let Some(binding) = self.lookup_binding(name) {
                    if binding.struct_id != NO_STRUCT || binding.enum_id != NO_ENUM {
                        self.report("E3043", &format!("argument {} of '{}' is an aggregate", index + 1, callee), "Pass a slice, a literal or an address to a '*u8' parameter.", argument.span(), path);
                    }
                }
            }
            Expr::Call { name, .. } => {
                if self.struct_id(name.as_ref()).is_some() || self.variant_owner(name).is_some() {
                    self.report("E3043", &format!("argument {} of '{}' is an aggregate", index + 1, callee), "Bind an aggregate first; a '*u8' parameter takes a slice or an address.", argument.span(), path);
                }
            }
            _ => {}
        }
    }
    /// A `*Name` parameter names a declared struct and takes a binding of
    /// that struct: the generator passes a pointer to a call-site copy in the
    /// C-facing byte layout (ADR-732).
    fn check_struct_pointer_argument(&mut self, argument: &Expr, callee: &str, index: usize, declared: &str, path: &str) {
        let want_struct = self.struct_id(declared);
        let matches = match argument.unwrap_parens() {
            Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| {
                want_struct.is_some() && binding.struct_id == want_struct.unwrap()
            }),
            _ => false,
        };
        if !matches {
            self.report(
                "E3048",
                &format!("argument {} of '{}' must be a '{}' binding", index + 1, callee, declared),
                "Pass a binding of the struct; the pointer is a call-site copy in the C layout.",
                argument.span(),
                path,
            );
        }
    }
    /// Whether an expression denotes a slice value (ADR-734): a byte literal,
    /// a slice binding, an `a[..]` whole-array slice, a slice field, or a call
    /// that returns a slice. Used to validate slice field initializers and
    /// stores; the element stride is not cross-checked, matching slice bindings.
    fn slice_expression(&mut self, expression: &Expr) -> bool {
        match expression.unwrap_parens() {
            Expr::StrLiteral { bytes: true, .. } => true,
            Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| binding.slice),
            Expr::Index { slice_all: true, .. } => true,
            Expr::Field { slice: true, .. } => true,
            Expr::Call { name, .. } => {
                self.builtin_return(name.as_ref()).is_some_and(|declared| declared.starts_with("[]"))
                    || self.returns.get(name.as_ref()).is_some_and(|declared| declared.starts_with("[]"))
            }
            _ => false,
        }
    }

    /// An aggregate parameter takes a binding of the same struct or enum; a
    /// literal has no run of its own to pass in this wave (ADR-394).
    fn check_aggregate_argument(&mut self, argument: &Expr, callee: &str, index: usize, declared: &str, path: &str) {
        let want_struct = self.struct_id(declared);
        let want_enum = self.enum_id(declared);
        if want_struct.is_none() && want_enum.is_none() {
            return;
        }
        let matches = match argument.unwrap_parens() {
            Expr::Name { name, .. } => self.lookup_binding(name).is_some_and(|binding| {
                binding.struct_id == want_struct.unwrap_or(NO_STRUCT)
                    && binding.enum_id == want_enum.unwrap_or(NO_ENUM)
            }),
            _ => false,
        };
        if !matches {
            self.report(
                "E3036",
                &format!("argument {} of '{}' must be a '{}' binding", index + 1, callee, declared),
                "Bind the value with 'let' first; an aggregate literal cannot be passed directly in this wave.",
                argument.span(),
                path,
            );
        }
    }
    /// Check one index expression; a literal index must land inside the array. A dynamic index
    /// stays unchecked at compile time, matching Cairn's zero-overhead memory contract.
    fn check_element_index(&mut self, index: &mut Expr, size: Option<usize>, path: &str) {
        self.check_expression(index, path);
        if self.str_of(index) {
            self.report(
                "E3054",
                "an array index is a str value",
                "Index with a scalar; convert a str with parse_i64 (ADR-755).",
                index.span(),
                path,
            );
        }
        if let Some(count) = size {
            if let Some(position) = literal_index(index) {
                if position < 0 || position >= count as i128 {
                    self.report(
                        "E3017",
                        &format!(
                            "index {} is outside an array of {} element(s)",
                            position, count
                        ),
                        &format!("Use an index between 0 and {}.", count - 1),
                        index.span(),
                        path,
                    );
                }
            }
        }
    }

    /// Dispatch one expression to its checker, then apply the float rewrite.
    /// The match stays in this one function so a deeply nested expression
    /// costs a single frame per level (ADR-003's 12,000-paren cap).
    fn check_expression(&mut self, expression: &mut Expr, path: &str) {
        // Module scope (ADR-739): an unqualified member name inside a module
        // resolves to the enclosing module first (constants, constant tables,
        // helpers). Local bindings and builtins are never rewritten.
        if let Expr::Name { name, .. } = expression {
            // A local binding shadows module members and `use` aliases.
            if !is_builtin(name.as_ref()) && !self.bindings.contains_key(name.as_ref()) {
                if let Some(resolved) = self.resolve_scoped_name(name) {
                    *name = resolved;
                } else if let Some(resolved) = self.use_target(name) {
                    // `use math::K;` or a module prefix in a constant's scope
                    // (ADR-740).
                    *name = resolved;
                }
            }
        }
        // A top-level constant is a compile-time alias: substitute its folded
        // literal so every later stage sees a plain integer (ADR-396).
        let mut constant = None;
        if !self.consts.is_empty() {
            if let Expr::Name { name, span, .. } = expression {
                if let Some(value) = self.consts.get(name).copied() {
                    let accessible = self.member_accessible(name);
                    constant = Some((*span, value, name.clone(), accessible));
                }
            }
        }
        if let Some((span, value, name, accessible)) = constant {
            if !accessible {
                self.check_member_access(&name, span, path);
            }
            *expression = Expr::IntLiteral { span, value };
            return;
        }
        if let Expr::Field { operand, name, slot, width, float, slice, span } = expression {
            self.check_expression(operand, path);
            // A slice field (ADR-734) is a slice value: the data word is the
            // field slot, `width` the element stride; a scalar or f64 field
            // carries its width and float flag; an aggregate field (ADR-736) is
            // read only through a binding initializer.
            let project = |field: &FieldInfo| -> (i64, u8, bool, bool) {
                match field.slice {
                    Some(stride) => (field.offset, stride, false, true),
                    None => (field.offset, field.width, field.float, false),
                }
            };
            let resolved = match operand.as_ref() {
                Expr::Name { name: base, .. } => match self.lookup_binding(base) {
                    Some(binding) if binding.struct_id != NO_STRUCT => {
                        let found = self.binding_struct(binding).and_then(|layout| {
                            layout.fields.iter().find(|field| field.name == *name).cloned()
                        });
                        match found {
                            Some(field) => {
                                let (offset, field_width, field_float, field_slice) = project(&field);
                                Some((binding.slot + offset, field_width, field_float, field_slice))
                            }
                            None => {
                                self.report("E3029", &format!("this struct has no field '{}'", name), "Use a field declared in the struct.", *span, path);
                                None
                            }
                        }
                    }
                    Some(_) => {
                        self.report("E3029", &format!("'{}' is not a struct", base), "Field access needs a struct binding.", *span, path);
                        None
                    }
                    None => {
                        self.report("E3007", &format!("'{}' is not declared", base), "Declare the struct binding first.", *span, path);
                        None
                    }
                },
                Expr::Field { slot: base_slot, .. } => {
                    // A chained access `o.inner.x` (ADR-736): the operand is a
                    // struct-typed field and the inner field sits relative to it.
                    match self.expr_aggregate_type(operand) {
                        Some((AggregateKind::Struct, id)) => {
                            let found = self.struct_names.get(id as usize)
                                .and_then(|struct_name| self.structs.get(struct_name))
                                .and_then(|layout| layout.fields.iter()
                                    .find(|field| field.name == *name).cloned());
                            match found {
                                Some(field) => {
                                    let (offset, field_width, field_float, field_slice) = project(&field);
                                    Some((*base_slot + offset, field_width, field_float, field_slice))
                                }
                                None => {
                                    self.report("E3029", &format!("this struct has no field '{}'", name), "Use a field declared in the struct.", *span, path);
                                    None
                                }
                            }
                        }
                        Some((AggregateKind::Enum, _)) => {
                            self.report("E3029", "an enum has no fields", "Field access needs a struct binding or field.", *span, path);
                            None
                        }
                        None => {
                            self.report("E3029", "only a struct name or struct field can be followed by a field", "Write 'p.x' or 'p.inner.x'.", *span, path);
                            None
                        }
                    }
                }
                other => {
                    self.report("E3029", "only a struct name can be followed by a field", "Write 'p.x'.", other.span(), path);
                    None
                }
            };
            if let Some((found, field_width, field_float, field_slice)) = resolved {
                *slot = found;
                *width = field_width;
                *float = field_float;
                *slice = field_slice;
            }
            return;
        }
        match expression {
            // A field is resolved above; the match only proves exhaustion.
            Expr::Field { .. } => {}
            Expr::StructLiteral { arguments, .. } => {
                for argument in arguments.iter_mut() { self.check_expression(argument, path); }
            }
            Expr::EnumLiteral { arguments, .. } => {
                for argument in arguments.iter_mut() { self.check_expression(argument, path); }
            }
            Expr::Try { span, .. } => {
                self.report(
                    "E3044",
                    "'?' is only valid as the whole initializer of a binding",
                    "Write 'let name: i64 = call(...)?;' in a function returning Outcome.",
                    *span,
                    path,
                );
            }
            // A function reference was validated when check_name made it; an
            // indirect call had its arguments checked by check_call (ADR-737).
            Expr::FnRef { .. } => {}
            Expr::IndirectCall { .. } => {}
            Expr::IntLiteral { span, value } => {
                if *value > self.literal_max {
                    self.report(
                        "E1003",
                        &format!("integer literal {} does not fit in i64", value),
                        "Write a value between -9223372036854775808 and 9223372036854775807.",
                        *span,
                        path,
                    );
                }
            }
            Expr::StrLiteral { .. } => {}
            Expr::Parens { inner, .. } => self.check_expression(inner, path),
            Expr::Name { .. } => self.check_name(expression, path),
            Expr::Unary { operand, .. } => self.check_expression(operand, path),
            Expr::Binary {children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
                self.check_expression(left, path);
                self.check_expression(right, path);
            }
            Expr::Index { .. } => self.check_index_load(expression, path),
            Expr::Call { .. } => self.check_call(expression, false, path),
            Expr::ArrayLiteral { elements, .. } => {
                for element in elements.iter_mut() {
                    self.check_expression(element, path);
                }
            }
            Expr::ArrayFill { value, .. } => self.check_expression(value, path),
            Expr::FLit { .. } => {}
            Expr::FBinary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &mut **children;
                self.check_expression(left, path);
                self.check_expression(right, path);
            }
            Expr::Cast { inner, from_float, .. } => {
                self.check_expression(inner, path);
                *from_float = self.float_of(inner);
            }
        }
        if matches!(expression, Expr::Binary { .. } | Expr::Unary { .. }) {
            self.float_rewrite(expression, path);
        }
    }

    /// The storage width of an expression: 0 = i64/usize identity, 1 = u8, 2 = u32.
    fn width_of(&self, expression: &Expr) -> u8 {
        match expression.unwrap_parens() {
            Expr::Name { name, .. } => {
                for entry in &self.binding_cache {
                    if let Some((cached, binding)) = entry {
                        if cached == name {
                            return binding.width;
                        }
                    }
                }
                self.bindings.get(name).map_or(0, |binding| binding.width)
            }
            Expr::Cast { to_width, .. } => *to_width,
            Expr::Index { width, .. } => *width,
            Expr::Call { name, .. } => self
                .returns
                .get(name)
                .map_or(0, |type_name| width_of_type(type_name)),
            Expr::IndirectCall { signature, .. } => {
                fn_signature_parts(signature).map_or(0, |(_, ret)| width_of_type(ret))
            }
            _ => 0,
        }
    }

    /// Enforce an exact unsigned width at a binding, call, return or element store.
    /// A literal is range-checked; any other expression must already have the width.
    fn check_width_value(&mut self, value: &Expr, width: u8, name: &str, span: Span, path: &str, action: &str) {
        let type_name = match width {
            1 => "u8",
            2 => "u32",
            3 => "u64",
            _ => "unsigned",
        };
        if let Some(literal) = literal_value(value) {
            if literal < 0 {
                self.report(
                    "E3022",
                    &format!("a negative value {} {} '{}'", action, type_name, name),
                    &format!("Use a value in 0..={}, or cast explicitly.", width_max(width)),
                    span,
                    path,
                );
            } else if literal > width_max(width) {
                self.report(
                    "E3023",
                    &format!("integer literal {} does not fit in {} '{}'", literal, type_name, name),
                    &format!("Write a value in 0..={}, or cast: 'expr as {}'.", width_max(width), type_name),
                    span,
                    path,
                );
            }
        } else if self.width_of(value) != width {
            self.report(
                "E3020",
                &format!("an {} value {} {} '{}'", "i64", action, type_name, name),
                &format!("Cast it: 'expr as {}'.", type_name),
                span,
                path,
            );
        }
    }

    /// Whether an expression evaluates to an f64. Comparisons always yield
    /// i64, so only the four arithmetic forms count as float results.
    fn float_of(&self, expression: &Expr) -> bool {
        match expression.unwrap_parens() {
            Expr::FLit { .. } => true,
            Expr::FBinary { op, .. } => {
                matches!(op.as_str(), "+" | "-" | "*" | "/")
            }
            Expr::Cast { to_float, .. } => *to_float,
            Expr::Field { float, .. } => *float,
            Expr::Name { name, .. } => {
                for entry in &self.binding_cache {
                    if let Some((cached, binding)) = entry {
                        if cached == name {
                            return binding.float;
                        }
                    }
                }
                self.bindings.get(name).map_or(false, |binding| binding.float)
            }
            Expr::Index { float, .. } => *float,
            Expr::Call { name, .. } => {
                matches!(name.as_ref(),
                    "sqrt" | "floor" | "ceil" | "fabs" | "ftrunc" | "fround"
                    | "fmin" | "fmax" | "f64_from_bits" | "parse_f64" | "bytes_read_f64_le" | "bytes_read_f64_be" | "bytes_read_f32_le" | "bytes_read_f32_be")
                    || self.returns.get(name).map_or(false, |t| t == "f64")
            }
            Expr::IndirectCall { signature, .. } => {
                fn_signature_parts(signature).is_some_and(|(_, ret)| ret == "f64")
            }
            _ => false,
        }
    }

    /// The name of the function being checked, for diagnostics only.
    fn current_return_name(&self) -> Cow<'static, str> {
        Cow::Owned(self.current_return.clone())
    }

    /// Whether an expression's value is a `str` handle (ADR-755): a string
    /// literal, a str binding, a field/index of str type, or a call that
    /// returns `str`. Mirrors `float_of`; no syntax node carries the flag.
    fn str_of(&self, expression: &Expr) -> bool {
        match expression.unwrap_parens() {
            Expr::StrLiteral { bytes: false, .. } => true,
            Expr::Name { name, .. } => {
                for entry in &self.binding_cache {
                    if let Some((cached, binding)) = entry {
                        if cached == name {
                            return binding.str;
                        }
                    }
                }
                self.bindings.get(name).map_or(false, |binding| binding.str)
            }
            Expr::Field { operand, name, slice, .. } => {
                !*slice && self.struct_field_of(operand, name.as_ref()).is_some_and(|field| field.str)
            }
            Expr::Index { operand, slice_all, slice, .. } => {
                if *slice_all || *slice {
                    return false;
                }
                if let Expr::Name { name, .. } = operand.unwrap_parens() {
                    self.bindings.get(name).map_or(false, |binding| binding.str && binding.array_size.is_some())
                } else {
                    false
                }
            }
            Expr::Call { name, .. } => {
                self.builtin_return(name.as_ref()) == Some("str")
                    || self.returns.get(name).map_or(false, |t| t == "str")
            }
            Expr::IndirectCall { signature, .. } => {
                fn_signature_parts(signature).is_some_and(|(_, ret)| ret == "str")
            }
            Expr::Cast { to_str, .. } => *to_str,
            _ => false,
        }
    }

    /// Whether an expression can serve where a NUL-terminated text is read:
    /// a `str` value, or either literal kind (byte literals are NUL-terminated
    /// in `.rdata`, so the scan builtins accept them as today, ADR-755).
    fn nul_string_of(&self, expression: &Expr) -> bool {
        matches!(expression.unwrap_parens(), Expr::StrLiteral { .. }) || self.str_of(expression)
    }

    /// The struct layout a field expression reads through: the operand's
    /// struct type (one `Name`, or a nested field chain of struct-typed
    /// fields), or None. Returns the field's own info with it.
    fn struct_field_of(&self, operand: &Expr, field_name: &str) -> Option<&FieldInfo> {
        let owner = self.struct_type_of(operand)?;
        let layout = self.structs.get(owner.as_str())?;
        layout.fields.iter().find(|field| field.name.as_ref() == field_name)
    }

    /// The declared struct type name of an expression in value position: a
    /// struct binding, or a field chain ending in a struct-typed field.
    fn struct_type_of(&self, expression: &Expr) -> Option<String> {
        match expression.unwrap_parens() {
            Expr::Name { name, .. } => {
                let binding = self.bindings.get(name)?;
                if binding.struct_id == NO_STRUCT { return None; }
                self.struct_names.get(binding.struct_id as usize).map(|name| name.to_string())
            }
            Expr::Field { operand, name, slice, .. } => {
                if *slice { return None; }
                let owner = self.struct_type_of(operand)?;
                let layout = self.structs.get(owner.as_str())?;
                let field = layout.fields.iter().find(|field| field.name.as_ref() == name.as_ref())?;
                match field.aggregate {
                    Some((AggregateKind::Struct, id)) => self.struct_names.get(id as usize).map(|name| name.to_string()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// After a subtree is checked, rewrite float shapes the integer tree cannot
    /// carry: a Binary over two f64 operands becomes an FBinary, and unary
    /// minus over f64 becomes `0.0 - x`. Mixed operands and operators without
    /// an f64 form are rejected here, so no later stage sees an ambiguous tree.
    fn float_rewrite(&mut self, expression: &mut Expr, path: &str) {
        let plan = match expression {
            Expr::Binary { op, children, .. } => {
                let pair: &crate::syntax::ExprPair = &**children;
                let left_float = self.float_of(&pair.left);
                let right_float = self.float_of(&pair.right);
                if self.str_of(&pair.left) || self.str_of(&pair.right) {
                    self.report(
                        "E3054",
                        "a str value takes no operators",
                        "Join strings with str_concat; compare them with str_eq or str_cmp (ADR-755).",
                        expression.span(),
                        path,
                    );
                    return;
                }
                if left_float || right_float {
                    Some((op.as_str().to_string(), left_float && right_float))
                } else {
                    None
                }
            }
            Expr::Unary { op, operand, .. } => {
                if self.str_of(operand) {
                    self.report(
                        "E3054",
                        "a str value takes no operators",
                        "Join strings with str_concat; compare them with str_eq or str_cmp (ADR-755).",
                        expression.span(),
                        path,
                    );
                    return;
                }
                if self.float_of(operand) && op.as_str() == "-" {
                    Some(("-".to_string(), true))
                } else if self.float_of(operand) {
                    let op_text = op.as_str().to_string();
                    self.report(
                        "E3019",
                        &format!("operator '{}' has no f64 form", op_text),
                        "Only + - * / and the six comparisons accept f64 operands.",
                        expression.span(),
                        path,
                    );
                    None
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some((op_text, both_float)) = plan else { return };
        match expression {
            Expr::Binary { span, op, children } => {
                if !both_float {
                    self.report(
                        "E3019",
                        "i64 and f64 are mixed without a cast",
                        "Write 'expr as f64' or 'expr as i64' so both sides share a type.",
                        *span,
                        path,
                    );
                    return;
                }
                if !matches!(
                    op_text.as_str(),
                    "+" | "-" | "*" | "/" | "==" | "!=" | "<" | "<=" | ">" | ">="
                ) {
                    self.report(
                        "E3019",
                        &format!("operator '{}' has no f64 form", op_text),
                        "Only + - * / and the six comparisons accept f64 operands.",
                        *span,
                        path,
                    );
                    return;
                }
                let span = *span;
                let op = op.clone();
                let children = std::mem::replace(
                    children,
                    Box::new(crate::syntax::ExprPair {
                        left: Expr::IntLiteral { span, value: 0 },
                        right: Expr::IntLiteral { span, value: 0 },
                    }),
                );
                *expression = Expr::FBinary { span, op, children };
            }
            Expr::Unary { span, operand, .. } => {
                let span = *span;
                let inner = *std::mem::replace(
                    operand,
                    Box::new(Expr::IntLiteral { span, value: 0 }),
                );
                *expression = Expr::FBinary {
                    span,
                    op: crate::syntax::Op::new("-"),
                    children: Box::new(crate::syntax::ExprPair {
                        left: Expr::FLit { span, value: 0.0 },
                        right: inner,
                    }),
                };
            }
            _ => {}
        }
    }

    fn extern_pointer_flags(&self, name: &str) -> Option<Vec<bool>> {
        let &byte = name.as_bytes().first()?;
        if self.extern_pointer_first[(byte >> 6) as usize] & (1u64 << (byte & 63)) == 0 {
            return None;
        }
        self.extern_pointers.get(name).cloned()
    }

    fn extern_struct_pointer_flags(&self, name: &str) -> Option<Vec<Option<Cow<'static, str>>>> {
        let &byte = name.as_bytes().first()?;
        if self.extern_pointer_first[(byte >> 6) as usize] & (1u64 << (byte & 63)) == 0 {
            return None;
        }
        self.extern_struct_pointers.get(name).cloned()
    }

    /// The fn-typed parameters of an extern, positionally (ADR-757): `Some`
    /// carries the canonical `fn(...)->r` signature the argument must match.
    fn extern_fn_param_signatures(&self, name: &str) -> Option<Vec<Option<Cow<'static, str>>>> {
        let &byte = name.as_bytes().first()?;
        if self.extern_fn_first[(byte >> 6) as usize] & (1u64 << (byte & 63)) == 0 {
            return None;
        }
        self.extern_fn_params.get(name).cloned()
    }

    fn const_table(&self, name: &str) -> Option<TableInfo> {
        let &byte = name.as_bytes().first()?;
        if self.const_table_first[(byte >> 6) as usize] & (1u64 << (byte & 63)) == 0 {
            return None;
        }
        self.const_tables.get(name).copied()
    }

    /// `a[i]` loads one element; it needs a declared array, never a scalar.
    fn check_index_load(&mut self, expression: &mut Expr, path: &str) {
        let Expr::Index { operand, index, slot, size, float, width, slice, slice_all, .. } = expression else {
            return;
        };
        // Module scope (ADR-739): a constant table named unqualified inside its
        // module resolves to the module's table; a table private to another
        // module is refused.
        if let Expr::Name { name, span, .. } = operand.as_mut() {
            if !is_builtin(name.as_ref()) && !self.bindings.contains_key(name.as_ref()) {
                if let Some(resolved) = self.resolve_scoped_name(name) {
                    *name = resolved;
                } else if let Some(resolved) = self.use_target(name) {
                    *name = resolved;
                }
            }
            if self.const_table(name).is_some() {
                let table_name = name.clone();
                let at = *span;
                if !self.check_member_access(&table_name, at, path) {
                    return;
                }
            }
        }
        if *slice_all {
            if let Expr::Name { name, .. } = operand.as_ref() {
                if let Some(table) = self.const_table(name) {
                    *slot = -1;
                    *size = table.size;
                    *width = table.width;
                    *float = false;
                    return;
                }
            }
            if let Expr::Name { name, span, .. } = operand.as_ref() {
                match self.lookup_binding(name) {
                    Some(binding) if binding.array_size.is_some() => {
                        *slot = binding.slot;
                        *size = binding.array_size.unwrap();
                        *width = binding.width;
                        *float = binding.float;
                    }
                    None => self.report("E3007", &format!("'{}' is not declared", name), "Declare the array before slicing it.", *span, path),
                    _ => self.report("E3015", &format!("'{}' is not an array", name), "Slice only an array.", *span, path),
                }
            }
            return;
        }
        if let Expr::Name { name, .. } = operand.as_ref() {
            if let Some(table) = self.const_table(name) {
                *slot = -1;
                *size = table.size;
                *width = table.width;
                *float = false;
                *slice = false;
                self.check_element_index(index, Some(table.size), path);
                return;
            }
        }
        let mut binding = None;
        match operand.as_ref() {
            Expr::Name { name, span, .. } if is_builtin(name) => self.report(
                "E3015",
                &format!("'{}' is not an array", name),
                "Index only arrays declared as '[N]i64'.",
                *span,
                path,
            ),
            Expr::Name { name, span, .. } => match self.lookup_binding(name) {
                None => self.report(
                    "E3007",
                    &format!("'{}' is not declared", name),
                    "Declare it with 'let a: [N]i64 = [...];' before this line.",
                    *span,
                    path,
                ),
                Some(found) if found.array_size.is_none() && !found.slice => self.report(
                    "E3015",
                    &format!("'{}' is not an array", name),
                    "Index only arrays declared as '[N]i64' or '[N]f64'.",
                    *span,
                    path,
                ),
                Some(found) => binding = Some(found),
            },
            other => self.report(
                "E3015",
                "only an array name can be indexed",
                "Write 'a[index]' with `a` an array variable.",
                other.span(),
                path,
            ),
        }
        let array_size = binding.and_then(|binding| binding.array_size);
        self.check_element_index(index, array_size, path);
        if let Some(binding) = binding {
            *slot = binding.slot;
            *size = array_size.unwrap_or(0);
            *float = binding.float && !binding.slice;
            *width = if binding.slice { binding.slice_width } else { binding.width };
            *slice = binding.slice;
        }
    }

    /// A name must be a declared local; a builtin is callable but not a value.
    fn check_name(&mut self, expression: &mut Expr, path: &str) {
        // A `use` alias naming a function (`use math::double; let f: fn(i64) ->
        // i64 = double;`) resolves before the value lookup; local bindings win
        // (ADR-740).
        if let Expr::Name { name, .. } = expression {
            if self.lookup_binding(name).is_none() && !is_builtin(name.as_ref()) {
                if let Some(resolved) = self.use_target(name) {
                    *name = resolved;
                }
            }
        }
        if let Expr::Name { name, span, .. } = expression {
            if self.const_table(name).is_some() {
                self.report("E3040", &format!("'{}' is a constant table", name), "Index it, pass it to an '[N]T' parameter, or slice it with 'a[..]'.", *span, path);
                return;
            }
        }
        let Expr::Name { span, name, slot } = expression else {
            return;
        };
        match self.lookup_binding(name) {
            None => {
                // A user function in value position is a function value
                // (ADR-737): only a scalar signature of up to four parameters
                // can be one.
                if self.function_value_type(name).is_some() {
                    let fn_name = name.clone();
                    let fn_span = *span;
                    if !self.check_member_access(&fn_name, fn_span, path) {
                        return;
                    }
                    *expression = Expr::FnRef { span: fn_span, name: fn_name };
                    return;
                }
                if self.generics.contains_key(name.as_ref()) {
                    self.report(
                        "E3050",
                        &format!("'{}' is a generic function and cannot be used as a value", name),
                        "Call it with concrete arguments; a function value needs one concrete signature (ADR-737).",
                        *span,
                        path,
                    );
                } else if self.arities.contains_key(name) {
                    self.report(
                        "E3049",
                        &format!("'{}' cannot be used as a function value", name),
                        "Only a function of up to four scalar parameters returning a scalar can be a value (ADR-737).",
                        *span,
                        path,
                    );
                } else if is_builtin(name) {
                    self.report(
                        "E3012",
                        &format!("'{}' is a builtin function, not a value", name),
                        &format!("Call it as '{}(value)'.", name),
                        *span,
                        path,
                    );
                } else {
                    self.report(
                        "E3007",
                        &format!("'{}' is not declared", name),
                        "Declare it with 'let name: i64 = value;' before this line.",
                        *span,
                        path,
                    );
                }
            }
            Some(binding) => {
                *slot = binding.slot;
                if binding.array_size.is_some() {
                    self.report(
                        "E3016",
                        &format!("array '{}' is not a value", name),
                        "Index it ('a[i]'); a whole array cannot be read or passed.",
                        *span,
                        path,
                    );
                }
            }
        }
    }

    /// The concrete scalar type name of an expression for generic inference
    /// (ADR-738): f64 when the expression is a float, the binding's exact
    /// scalar type for a plain name, and i64 for every other integer
    /// expression (literals, arithmetic, calls returning integers).
    fn scalar_type_of(&self, expression: &Expr) -> Option<&'static str> {
        if self.float_of(expression) {
            return Some("f64");
        }
        match expression.unwrap_parens() {
            Expr::Name { name, .. } => {
                let binding = self.bindings.get(name)?;
                Some(if binding.width == 1 {
                    "u8"
                } else if binding.width == 2 {
                    "u32"
                } else if binding.width == 3 {
                    "u64"
                } else if binding.unsigned {
                    "usize"
                } else {
                    "i64"
                })
            }
            Expr::Cast { to_width, .. } => Some(match to_width {
                1 => "u8",
                2 => "u32",
                3 => "u64",
                _ => "i64",
            }),
            Expr::Index { width, .. } => Some(match width {
                1 => "u8",
                2 => "u32",
                3 => "u64",
                _ => "i64",
            }),
            _ => Some("i64"),
        }
    }

    /// Instantiate the generic template `name` for the concrete scalar types
    /// inferred from `arguments` (ADR-738), answering the mangled name of the
    /// concrete function (`name$i64`) or None when inference failed (the
    /// diagnostic is reported). The concrete function's signature is
    /// registered so the ordinary call checks validate the arguments, and the
    /// body is queued for checking.
    fn instantiate_generic(&mut self, name: &str, arguments: &[Expr], span: Span, path: &str) -> Option<String> {
        let Some(template) = self.generics.get(name).cloned() else { return None };
        let function = &template.function;
        let type_params = &function.type_params;
        if arguments.len() != function.parameters.len() {
            self.report(
                "E3004",
                &format!("'{}' takes {} argument(s), found {}", name, function.parameters.len(), arguments.len()),
                &format!("Pass exactly {} argument(s).", function.parameters.len()),
                span,
                path,
            );
            return None;
        }
        let mut inferred: Vec<Option<&'static str>> = vec![None; type_params.len()];
        let mut ok = true;
        for (index, parameter) in function.parameters.iter().enumerate() {
            let Some(position) = type_params.iter().position(|param| param.as_ref() == parameter.type_name.as_str()) else { continue };
            let argument = &arguments[index];
            let Some(concrete) = self.scalar_type_of(argument) else {
                self.report(
                    "E3050",
                    &format!("cannot infer type parameter '{}' of '{}' from argument {}", type_params[position], name, index + 1),
                    "Pass a scalar binding, literal or cast expression.",
                    argument.span(),
                    path,
                );
                ok = false;
                continue;
            };
            match inferred[position] {
                Some(known) if known != concrete => {
                    self.report(
                        "E3050",
                        &format!("conflicting types for type parameter '{}' of '{}': {} and {}", type_params[position], name, known, concrete),
                        "Pass arguments of one concrete type; cast where needed.",
                        argument.span(),
                        path,
                    );
                    ok = false;
                }
                Some(_) => {}
                None => inferred[position] = Some(concrete),
            }
        }
        for (position, type_param) in type_params.iter().enumerate() {
            if inferred[position].is_none() {
                if ok {
                    self.report(
                        "E3050",
                        &format!("cannot infer type parameter '{}' of '{}'", type_param, name),
                        "Every type parameter must be the whole type of at least one parameter.",
                        span,
                        path,
                    );
                }
                ok = false;
            }
        }
        if !ok {
            return None;
        }
        let concrete: Vec<&'static str> = inferred.into_iter().map(|known| known.unwrap()).collect();
        let mangled = format!("{}${}", name, concrete.join("$"));
        if self.instantiated.contains_key(&mangled) {
            return Some(mangled);
        }
        self.instantiated.insert(mangled.clone(), ());
        let mut concrete_function = template.function.clone();
        concrete_function.name = Cow::Owned(mangled.clone());
        concrete_function.type_params.clear();
        concrete_function.slots = 0;
        substitute_function_types(&mut concrete_function, type_params, &concrete);
        self.register_signature(&concrete_function);
        self.pending_instantiations.push(concrete_function);
        Some(mangled)
    }

    /// A call names a function (or a builtin) and passes exactly its arity of arguments. A
    /// stop-program builtin carries no value, so only a statement may walk it in directly.
    fn check_call(&mut self, expression: &mut Expr, allow_stop: bool, path: &str) {
        // Module scope and visibility (ADR-739): inside a module an unqualified
        // callee name resolves to the enclosing module's member first; a
        // private member (or a member of a private nested module) is callable
        // only from inside its defining module.
        {
            let Expr::Call { name, span, .. } = expression else { return };
            // A local binding (a fn-typed value) shadows module members and
            // `use` aliases; otherwise the enclosing module's own member wins,
            // then a `use` alias in scope (ADR-739, ADR-740).
            if !is_builtin(name.as_ref()) && self.lookup_binding(name).is_none() {
                if let Some(resolved) = self.resolve_scoped_name(name) {
                    *name = resolved;
                } else if let Some(resolved) = self.use_target(name) {
                    *name = resolved;
                }
            }
            let name_text = name.clone();
            let at = *span;
            let is_member = self.arities.contains_key(name.as_ref())
                || self.generics.contains_key(name.as_ref())
                || self.externs.contains_key(name.as_ref())
                || self.variant_owner(name.as_ref()).is_some()
                || self.struct_id(name.as_ref()).is_some();
            if is_member && !self.check_member_access(&name_text, at, path) {
                return;
            }
        }
        // A call to a generic function instantiates the template for the
        // concrete argument types and rewrites the call to the mangled
        // instantiation name, so the ordinary checks below run against the
        // concrete signature (ADR-738).
        let generic_call = {
            let Expr::Call { name, .. } = expression else { return };
            self.generics.contains_key(name.as_ref())
        };
        if generic_call {
            let instantiated = {
                let Expr::Call { span, name, arguments } = expression else { return };
                let template_name = name.clone();
                let at = *span;
                self.instantiate_generic(&template_name, arguments, at, path)
            };
            let Some(mangled) = instantiated else { return };
            if let Expr::Call { name, .. } = expression {
                *name = Cow::Owned(mangled);
            }
        }
        // A call whose name is a binding of function type is an indirect call
        // through the stored pointer (ADR-737).
        let binding_call = {
            let Expr::Call { name, .. } = expression else { return };
            let known = is_builtin(name.as_ref()) || self.arities.contains_key(name.as_ref())
                || self.variant_owner(name.as_ref()).is_some()
                || self.struct_id(name.as_ref()).is_some();
            if known {
                None
            } else {
                self.lookup_binding(name).filter(|binding| binding.fn_sig != NO_FN)
            }
        };
        if let Some(binding) = binding_call {
            self.rewrite_indirect_call(expression, binding, path);
            return;
        }
        let Expr::Call { span, name, arguments } = expression else {
            return;
        };
        if stops_program(name) && !allow_stop {
            self.report(
                "E3013",
                &format!("'{}()' stops the program and has no value", name),
                "Call it as its own statement, not inside another expression.",
                *span,
                path,
            );
        }
        // A builtin that takes a handle needs a binding of that built-in type.
        let aggregate_first = match name.as_ref() {
            "buf_push" | "buf_view" | "buf_set" | "buf_len" | "buf_clear"
            | "buf_push_str" | "buf_push_i64" | "buf_push_hex" => Some("Buf"),
            "map_set" | "map_get" | "map_has" | "map_len" | "map_del"
            | "map_key_at" | "map_val_at" => Some("Map"),
            _ => None,
        };
        if let Some(want) = aggregate_first {
            if let Some(argument) = arguments.get(0) {
                self.check_aggregate_argument(argument, name, 0, want, path);
            }
        }
        // Share the signature while nested argument checks borrow the analyzer mutably.
        let params = self.params.get(name).cloned();
        let kinds = params.as_ref().map(|p| p.arrays.as_ref());
        let float_args = params.as_ref().map(|p| p.floats.as_ref());
        let str_args = params.as_ref().map(|p| p.strs.as_ref());
        let width_args = params.as_ref().map(|p| p.widths.as_ref());
        let type_args = params.as_ref().and_then(|p| p.types.as_deref());
        let pointer_flags = self.extern_pointer_flags(name);
        let struct_pointer_args = self.extern_struct_pointer_flags(name);
        let fn_param_args = self.extern_fn_param_signatures(name);
        let unsigned_call = width_args.map_or(false, |widths| widths.iter().any(|w| *w == 3))
            || matches!(name.as_ref(), "ucmp_lt" | "ucmp_le" | "ucmp_gt" | "ucmp_ge" | "udiv" | "umod" | "ushr");
        let saved_literal_max = self.literal_max;
        if unsigned_call {
            self.literal_max = u64::MAX as i128;
        }
        for (index, argument) in arguments.iter_mut().enumerate() {
            match kinds.and_then(|k| k.get(index)).copied().flatten() {
                Some(want) => self.check_array_argument(argument, name, index, want, path),
                None => {
                    self.check_expression(argument, path);
                    if let Some(declared) = type_args.and_then(|types| types.get(index)) {
                        if declared.starts_with("fn(") {
                            self.check_function_argument(argument, name, index, declared, path);
                        } else {
                            self.check_aggregate_argument(argument, name, index, declared, path);
                        }
                    }
                    if pointer_flags.as_ref().and_then(|flags| flags.get(index)).copied().unwrap_or(false) {
                        self.check_pointer_argument(argument, name, index, path);
                    }
                    if let Some(declared) = struct_pointer_args.as_ref()
                        .and_then(|flags| flags.get(index)).cloned().flatten()
                    {
                        self.check_struct_pointer_argument(argument, name, index, declared.as_ref(), path);
                    }
                    if let Some(declared) = fn_param_args.as_ref()
                        .and_then(|flags| flags.get(index)).cloned().flatten()
                    {
                        // ADR-757: a fn-typed extern parameter takes a
                        // function value of exactly its signature.
                        self.check_function_argument(argument, name, index, declared.as_ref(), path);
                    }
                    let argument_float = self.float_of(argument);
                    let wants_float = float_args.and_then(|k| k.get(index)).copied();
                    if wants_float == Some(true) && !argument_float {
                        self.report(
                            "E3020",
                            &format!(
                                "argument {} of '{}' must be f64",
                                index + 1,
                                name
                            ),
                            "Cast it: 'expr as f64'.",
                            argument.span(),
                            path,
                        );
                    }
                    if wants_float == Some(false) && argument_float {
                        self.report(
                            "E3020",
                            &format!(
                                "argument {} of '{}' is f64 but the parameter is i64",
                                index + 1,
                                name
                            ),
                            "Cast it: 'expr as i64'.",
                            argument.span(),
                            path,
                        );
                    }
                    let wants_str = str_args.and_then(|k| k.get(index)).copied();
                    let pointer_at = pointer_flags.as_ref().and_then(|flags| flags.get(index)).copied().unwrap_or(false)
                        || struct_pointer_args.as_ref().and_then(|flags| flags.get(index)).cloned().flatten().is_some();
                    if wants_str == Some(true) && !pointer_at && !self.str_of(argument) {
                        self.report(
                            "E3055",
                            &format!(
                                "argument {} of '{}' must be str",
                                index + 1,
                                name
                            ),
                            "Pass a string literal, a str binding or a str-producing call (ADR-755).",
                            argument.span(),
                            path,
                        );
                    }
                    if wants_str == Some(false) && !pointer_at && self.str_of(argument) {
                        self.report(
                            "E3054",
                            &format!(
                                "argument {} of '{}' is str but the parameter is a scalar",
                                index + 1,
                                name
                            ),
                            "Pass a scalar value; convert a str with parse_i64 or str_byte (ADR-755).",
                            argument.span(),
                            path,
                        );
                    }
                    // A str argument into a builtin that takes no str is a
                    // mixing error (ADR-755): the registry decides per position.
                    if params.is_none()
                        && self.str_of(argument)
                        && !str_builtin_position(name.as_ref(), index)
                    {
                        self.report(
                            "E3054",
                            &format!(
                                "argument {} of '{}' is str but '{}' takes no str there",
                                index + 1,
                                name,
                                name
                            ),
                            "Pass a scalar value, or use the string builtins (ADR-755).",
                            argument.span(),
                            path,
                        );
                    }
                    if let Some(width) = width_args.and_then(|w| w.get(index)).copied() {
                        if width > 0 {
                            self.check_width_value(argument, width, name, argument.span(), path, "is passed to");
                        }
                    }
                }
            }
        }
        if &**name == "thread_spawn" && arguments.len() == 2 {
            self.check_function_argument(&arguments[0], name, 0, "fn(i64)->i64", path);
            if self.float_of(&arguments[1]) {
                self.report(
                    "E3020",
                    "argument 2 of 'thread_spawn' is f64 but the parameter is i64",
                    "Cast it: 'expr as i64'.",
                    arguments[1].span(),
                    path,
                );
            }
        }
        if &**name == "thread_join" && arguments.len() == 1 && self.float_of(&arguments[0]) {
            self.report(
                "E3020",
                "argument 1 of 'thread_join' is f64 but the parameter is i64",
                "Cast it: 'expr as i64'.",
                arguments[0].span(),
                path,
            );
        }
        if matches!(&**name, "atomic_load" | "atomic_store" | "atomic_add" | "atomic_swap" | "atomic_cas") {
            if let Some(argument) = arguments.first() {
                if !self.slice_expression(argument) {
                    self.report(
                        "E3020",
                        &format!("argument 1 of '{}' must be a []u8 slice", name),
                        "Pass a []u8 binding, a byte literal or a call that returns a slice.",
                        argument.span(),
                        path,
                    );
                }
            }
        }
        self.literal_max = saved_literal_max;
        if matches!(&**name,
            "print_float" | "sqrt" | "floor" | "ceil" | "fabs" | "ftrunc" | "fround"
            | "is_nan" | "is_inf" | "f64_bits")
            && arguments.len() == 1
            && !self.float_of(&arguments[0])
        {
            self.report(
                "E3020",
                &format!("'{name}' takes an f64"),
                &format!("Cast it: '{name}(expr as f64)' or pass a float variable."),
                arguments[0].span(),
                path,
            );
        }
        if matches!(&**name, "fmin" | "fmax") && arguments.len() == 2 {
            for (index, argument) in arguments.iter().enumerate() {
                if !self.float_of(argument) {
                    self.report(
                        "E3020",
                        &format!("argument {} of '{name}' must be f64", index + 1),
                        "Cast it: 'expr as f64'.",
                        argument.span(),
                        path,
                    );
                }
            }
        }
        if &**name == "buf_push_f64" && arguments.len() == 3 && !self.float_of(&arguments[1]) {
            self.report(
                "E3020",
                "argument 2 of 'buf_push_f64' must be f64",
                "Cast it: 'expr as f64'.",
                arguments[1].span(),
                path,
            );
        }
        if matches!(&**name, "buf_push_f64_le" | "buf_push_f64_be" | "buf_push_f32_le" | "buf_push_f32_be") && arguments.len() == 2 && !self.float_of(&arguments[1]) {
            self.report(
                "E3020",
                &format!("argument 2 of '{name}' must be f64"),
                "Cast it: 'expr as f64'.",
                arguments[1].span(),
                path,
            );
        }
        if matches!(&**name, "bytes_write_f64_le" | "bytes_write_f64_be" | "bytes_write_f32_le" | "bytes_write_f32_be" | "buf_set_f64_le" | "buf_set_f64_be" | "buf_set_f32_le" | "buf_set_f32_be") && arguments.len() == 3 && !self.float_of(&arguments[2]) {
            self.report(
                "E3020",
                &format!("argument 3 of '{name}' must be f64"),
                "Cast it: 'expr as f64'.",
                arguments[2].span(),
                path,
            );
        }
        if &**name == "f64_from_bits" && arguments.len() == 1 && self.float_of(&arguments[0]) {
            self.report(
                "E3020",
                "'f64_from_bits' takes an i64",
                "Cast it: 'f64_from_bits(expr as i64)'.",
                arguments[0].span(),
                path,
            );
        }
        // ADR-755: the string builtins require str handles.
        if matches!(&**name, "print_str" | "eprint_str" | "str_len")
            && arguments.len() == 1 && !self.nul_string_of(&arguments[0])
        {
            self.report(
                "E3055",
                &format!("'{name}' takes a str"),
                "Pass a string literal, a str binding or a str-producing call (ADR-755).",
                arguments[0].span(),
                path,
            );
        }
        if matches!(&**name, "str_eq" | "str_cmp" | "str_str" | "str_starts_with" | "str_ends_with") && arguments.len() == 2 {
            for (index, argument) in arguments.iter().enumerate() {
                if !self.str_of(argument) {
                    self.report(
                        "E3055",
                        &format!("argument {} of '{name}' must be str", index + 1),
                        "Pass a string literal, a str binding or a str-producing call (ADR-755).",
                        argument.span(),
                        path,
                    );
                }
            }
        }
        if matches!(&**name, "str_byte" | "str_chr" | "str_rchr") && arguments.len() == 2 && !self.str_of(&arguments[0]) {
            self.report(
                "E3055",
                &format!("argument 1 of '{name}' must be str"),
                "Pass a string literal, a str binding or a str-producing call (ADR-755).",
                arguments[0].span(),
                path,
            );
        }
        if &**name == "buf_push_str" && arguments.len() == 2 && !self.nul_string_of(&arguments[1]) {
            self.report(
                "E3055",
                "argument 2 of 'buf_push_str' must be str",
                "Pass a string literal, a str binding or a str-producing call (ADR-755).",
                arguments[1].span(),
                path,
            );
        }
        let expected = match &params {
            Some(signature) => Some(signature.arrays.len()),
            None => builtin_arity(name).or_else(|| self.arities.get(name).copied()),
        };
        if expected.is_none() && self.variant_owner(name).is_some() {
            self.report(
                "E3036",
                &format!("'{}' is a variant constructor", name),
                "Bind it first: 'let v: Enum = Variant(...);' then read its payload with 'match'.",
                *span,
                path,
            );
        } else if expected.is_none() && self.struct_id(name).is_some() {
            self.report(
                "E3036",
                &format!("'{}' is a struct constructor", name),
                "Bind it first: 'let v: Type = Type(...);' an aggregate literal cannot be passed directly in this wave.",
                *span,
                path,
            );
        }
        match expected {
            None => self.report(
                "E3003",
                &format!("function '{}' is not defined", name),
                "Define it with 'fn', or call a name that exists.",
                *span,
                path,
            ),
            Some(expected) if arguments.len() != expected => self.report(
                "E3004",
                &format!(
                    "'{}' takes {} argument(s), not {}",
                    name,
                    expected,
                    arguments.len()
                ),
                &format!("Pass exactly {} i64 value(s).", expected),
                *span,
                path,
            ),
            Some(_) => {}
        }
    }

    /// An array parameter's argument is an array name of the declared size,
    /// never a value: the call passes the caller array's element-0 address.
    fn check_array_argument(&mut self, expression: &mut Expr, callee: &str,
                            position: usize, want: usize, path: &str) {
        let mut current = expression;
        while let Expr::Parens { inner, .. } = current {
            current = &mut **inner;
        }
        let Expr::Name { span, name, slot } = current else {
            self.report(
                "E3018",
                &format!(
                    "argument {} of '{}' must be an array of {} element(s)",
                    position + 1,
                    callee,
                    want
                ),
                "Pass a '[N]i64' array by name; arrays are shared by reference.",
                current.span(),
                path,
            );
            return;
        };
        if let Some(table) = self.const_table(name) {
            let wants_float = self.params.get(callee)
                .and_then(|params| params.floats.get(position)).copied().unwrap_or(false);
            if table.size != want {
                self.report("E3018", &format!("argument {} of '{}' must be an array of {} element(s)", position + 1, callee, want), "The table's element count must equal the parameter's.", *span, path);
            } else if wants_float {
                self.report("E3018", &format!("argument {} of '{}' must be an f64 array", position + 1, callee), "A constant table holds integers in this wave.", *span, path);
            } else {
                *slot = -1;
            }
            return;
        }        match self.lookup_binding(name) {
            None => self.report(
                "E3007",
                &format!("'{}' is not declared", name),
                "Declare it with 'let a: [N]i64 = [...];' before this line.",
                *span,
                path,
            ),
            Some(binding) if binding.array_size == Some(want) => {
                // The element types must match too: an f64 array parameter
                // takes an f64 array argument, an i64 one an i64 array.
                let wants_float = self.params.get(callee)
                    .and_then(|params| params.floats.get(position)).copied().unwrap_or(false);
                if binding.float != wants_float {
                    self.report(
                        "E3018",
                        &format!(
                            "argument {} of '{}' must be an {} array",
                            position + 1,
                            callee,
                            if wants_float { "f64" } else { "i64" }
                        ),
                        "The array's element type must equal the parameter's.",
                        *span,
                        path,
                    );
                } else {
                    *slot = binding.slot;
                }
            }
            Some(_) => self.report(
                "E3018",
                &format!(
                    "argument {} of '{}' must be an array of {} element(s)",
                    position + 1,
                    callee,
                    want
                ),
                "The array's element count must equal the parameter's.",
                *span,
                path,
            ),
        }
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

/// The enclosing module of a declared name (`a::b::f` -> `a::b`, top-level -> "").
fn module_of(name: &str) -> &str {
    match name.rfind("::") {
        Some(index) => &name[..index],
        None => "",
    }
}

/// Rewrite `type_name` through the `use` aliases in scope for `module`
/// (ADR-740): unqualified `Point` bound by `use geo::Point;` becomes
/// `geo::Point`; a qualified prefix `g::Point` with `use geo as g;` becomes
/// `geo::Point`. Scalars, slices, function types and pointer types are left
/// untouched; a name without an alias keeps its meaning.
fn rewrite_type_name_with_uses(uses: &[UseDecl], module: &str, type_name: &mut String) {
    if uses.is_empty()
        || is_scalar_type_name(type_name)
        || type_name.starts_with("[]")
        || type_name.starts_with("fn(")
        || type_name.starts_with('*')
    {
        return;
    }
    let (first, rest) = match type_name.split_once("::") {
        Some((first, rest)) => (first, Some(rest)),
        None => (type_name.as_str(), None),
    };
    let mut scope: Option<&str> = Some(module);
    while let Some(current) = scope {
        if let Some(decl) = uses.iter().rev()
            .find(|decl| decl.module == current && decl.bound == first)
        {
            *type_name = match rest {
                Some(rest) => format!("{}::{}", decl.path, rest),
                None => decl.path.to_string(),
            };
            return;
        }
        scope = if current.is_empty() {
            None
        } else {
            match current.rfind("::") {
                Some(index) => Some(&current[..index]),
                None => Some(""),
            }
        };
    }
}

fn apply_block_type_uses(uses: &[UseDecl], module: &str, block: &mut Block) {
    for statement in &mut block.statements {
        match statement {
            Stmt::Let { type_name, .. } => rewrite_type_name_with_uses(uses, module, type_name),
            Stmt::If { then_block, else_block, .. } => {
                apply_block_type_uses(uses, module, then_block);
                if let Some(other) = else_block {
                    apply_block_type_uses(uses, module, other);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => {
                apply_block_type_uses(uses, module, body);
            }
            Stmt::Block(inner) => apply_block_type_uses(uses, module, inner),
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    apply_block_type_uses(uses, module, &mut arm.body);
                }
            }
            _ => {}
        }
    }
}

/// Resolve declaration type names through `use` aliases before layouts are
/// collected (ADR-740): struct fields, enum payloads, function signatures and
/// local binding annotations. Value-position names resolve in sema where
/// local bindings are visible and can shadow the alias.
/// Qualify a bare type annotation to the enclosing module's member when one
/// exists (ADR-739): inside `std::json`, the annotation `JOut` names
/// `std::json::JOut`. The struct and enum tables key qualified names, so an
/// unqualified local annotation would answer no aggregate at all and every
/// return of such a binding would report E3038. Walks the module scopes
/// innermost first; an already-qualified, scalar, slice, pointer or function
/// type keeps its meaning.
fn qualify_scoped_type_name(module: &str, type_name: &mut String, declared: &std::collections::HashSet<String>) {
    if type_name.contains("::")
        || is_scalar_type_name(type_name)
        || type_name.starts_with("[]")
        || type_name.starts_with("fn(")
        || type_name.starts_with('*')
    {
        return;
    }
    let mut scope = module;
    loop {
        let candidate = if scope.is_empty() {
            type_name.clone()
        } else {
            format!("{scope}::{type_name}")
        };
        if declared.contains(&candidate) {
            *type_name = candidate;
            return;
        }
        match scope.rfind("::") {
            Some(index) => scope = &scope[..index],
            None => return,
        }
    }
}

fn apply_type_uses(program: &mut Program) {
    let uses = program.uses.clone();
    let declared: std::collections::HashSet<String> = program.structs.iter().map(|s| s.name.to_string())
        .chain(program.enums.iter().map(|e| e.name.to_string())).collect();
    if uses.is_empty() && declared.is_empty() {
        return;
    }
    for declared_struct in &mut program.structs {
        let module = module_of(&declared_struct.name).to_string();
        for field in &mut declared_struct.fields {
            rewrite_type_name_with_uses(&uses, &module, &mut field.type_name);
            qualify_scoped_type_name(&module, &mut field.type_name, &declared);
        }
    }
    for declared_enum in &mut program.enums {
        let module = module_of(&declared_enum.name).to_string();
        for variant in &mut declared_enum.variants {
            for type_name in &mut variant.payload {
                rewrite_type_name_with_uses(&uses, &module, type_name);
                qualify_scoped_type_name(&module, type_name, &declared);
            }
        }
    }
    for function in &mut program.functions {
        let module = module_of(&function.name).to_string();
        rewrite_type_name_with_uses(&uses, &module, &mut function.return_type);
        qualify_scoped_type_name(&module, &mut function.return_type, &declared);
        for parameter in &mut function.parameters {
            rewrite_type_name_with_uses(&uses, &module, &mut parameter.type_name);
            qualify_scoped_type_name(&module, &mut parameter.type_name, &declared);
        }
        apply_block_type_uses(&uses, &module, &mut function.body);
        apply_block_type_scopes(&module, &mut function.body, &declared);
    }
}

/// The scoped-qualification half of the type-annotation pass: same walk as
/// `apply_block_type_uses`, resolving bare annotations to the enclosing
/// module's declared aggregates.
fn apply_block_type_scopes(module: &str, block: &mut Block, declared: &std::collections::HashSet<String>) {
    for statement in &mut block.statements {
        match statement {
            Stmt::Let { type_name, .. } => qualify_scoped_type_name(module, type_name, declared),
            Stmt::If { then_block, else_block, .. } => {
                apply_block_type_scopes(module, then_block, declared);
                if let Some(other) = else_block {
                    apply_block_type_scopes(module, other, declared);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => {
                apply_block_type_scopes(module, body, declared);
            }
            Stmt::Block(inner) => apply_block_type_scopes(module, inner, declared),
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    apply_block_type_scopes(module, &mut arm.body, declared);
                }
            }
            _ => {}
        }
    }
}

/// Whether a type name is one of the seven scalar types (ADR-737 uses this to
/// decide which function signatures can be function values; ADR-755 adds `str`).
fn is_scalar_type_name(name: &str) -> bool {
    matches!(name, "i64" | "f64" | "usize" | "u8" | "u32" | "u64" | "str")
}

/// Whether builtin `name` accepts a `str` handle at argument `index`
/// (ADR-755): the enforced registry of str-taking builtin positions. A str
/// argument to any other builtin position is E3054.
fn str_builtin_position(name: &str, index: usize) -> bool {
    match name {
        "print_str" | "eprint_str" | "str_len" => index == 0,
        "str_eq" | "str_cmp" | "str_str" | "str_starts_with" | "str_ends_with" => index <= 1,
        "str_byte" | "str_chr" | "str_rchr" => index == 0,
        "buf_push_str" => index == 1,
        "str_concat" => index <= 1,
        "str_slice" => index == 0,
        _ => false,
    }
}

/// Split a canonical `fn(a,b)->r` signature into its parameter types and its
/// return type. Answers None for anything that is not a well-formed function
/// type (at most four scalar parameters, scalar return).
fn fn_signature_parts(signature: &str) -> Option<(Vec<&str>, &str)> {
    let rest = signature.strip_prefix("fn(")?;
    let (params, ret) = rest.split_once(")->")?;
    if !is_scalar_type_name(ret) {
        return None;
    }
    let list: Vec<&str> = if params.is_empty() { Vec::new() } else { params.split(',').collect() };
    if list.len() > 4 || !list.iter().all(|param| is_scalar_type_name(param)) {
        return None;
    }
    Some((list, ret))
}

/// Replace a type parameter name with its concrete scalar type (ADR-738).
fn substitute_type_name(type_name: &mut String, type_params: &[Cow<'static, str>], concrete: &[&'static str]) {
    if let Some(position) = type_params.iter().position(|param| param.as_ref() == type_name.as_str()) {
        *type_name = concrete[position].to_string();
    }
}

fn substitute_block_types(block: &mut Block, type_params: &[Cow<'static, str>], concrete: &[&'static str]) {
    for statement in &mut block.statements {
        match statement {
            Stmt::Let { type_name, .. } => substitute_type_name(type_name, type_params, concrete),
            Stmt::If { then_block, else_block, .. } => {
                substitute_block_types(then_block, type_params, concrete);
                if let Some(other) = else_block {
                    substitute_block_types(other, type_params, concrete);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => {
                substitute_block_types(body, type_params, concrete);
            }
            Stmt::Block(inner) => substitute_block_types(inner, type_params, concrete),
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    substitute_block_types(&mut arm.body, type_params, concrete);
                }
            }
            _ => {}
        }
    }
}

/// Substitute the concrete types of one generic instantiation throughout a
/// function clone: parameters, return type and every local binding type
/// (ADR-738).
fn substitute_function_types(function: &mut Function, type_params: &[Cow<'static, str>], concrete: &[&'static str]) {
    for parameter in &mut function.parameters {
        substitute_type_name(&mut parameter.type_name, type_params, concrete);
    }
    substitute_type_name(&mut function.return_type, type_params, concrete);
    substitute_block_types(&mut function.body, type_params, concrete);
}

/// A statically known index, or None for a dynamic one; parens are unwrapped.
/// The storage width of a type name: 0 = i64/usize identity, 1 = u8, 2 = u32.
fn width_of_type(name: &str) -> u8 {
    match name {
        "u8" => 1,
        "u32" => 2,
        "u64" => 3,
        _ => 0,
    }
}

/// The byte stride of one slice element: `[]u8` is one byte, `[]u32` four,
/// every other slice element is eight.
fn slice_stride(type_name: &str) -> u8 {
    match type_name {
        "[]u8" => 1,
        "[]u32" => 4,
        _ => 8,
    }
}

/// Whether a folded constant fits its declared integer type.
fn const_fits(value: i128, type_name: &str) -> bool {
    match type_name {
        "u8" => (0..=255).contains(&value),
        "u32" => (0..=4_294_967_295).contains(&value),
        "u64" => (0..=u64::MAX as i128).contains(&value),
        "usize" => (0..=i64::MAX as i128).contains(&value),
        _ => (i64::MIN as i128..=i64::MAX as i128).contains(&value),
    }
}
/// The largest value a width can hold.
fn width_max(width: u8) -> i128 {
    match width {
        1 => 255,
        2 => 4_294_967_295,
        3 => u64::MAX as i128,
        _ => i64::MAX as i128,
    }
}

/// The value of an integer literal, including a negated one.
fn literal_value(expression: &Expr) -> Option<i128> {
    match expression.unwrap_parens() {
        Expr::IntLiteral { value, .. } => Some(*value),
        Expr::Unary { op, operand, .. } if op.as_str() == "-" => match operand.unwrap_parens() {
            Expr::IntLiteral { value, .. } => Some(-*value),
            _ => None,
        },
        _ => None,
    }
}

/// Whether this expression is a negative integer literal, including `-N`.
fn negative_literal(expression: &Expr) -> bool {
    literal_value(expression).map_or(false, |value| value < 0)
}

fn literal_index(expression: &Expr) -> Option<i128> {
    match expression.unwrap_parens() {
        Expr::IntLiteral { value, .. } => Some(*value),
        _ => None,
    }
}

/// Whether every path through `block` ends in a `return` or an `exit` statement.
pub fn emitted_return(block: &Block) -> bool {
    let Some(last) = block.statements.last() else {
        return false;
    };
    match last {
        Stmt::Return { .. } => true,
        Stmt::ExprStmt { expression, .. } => matches!(
            expression.unwrap_parens(),
            Expr::Call { name, .. } if stops_program(name)
        ),
        Stmt::Block(inner) => emitted_return(inner),
        Stmt::If { then_block, else_block: Some(else_block), .. } => {
            emitted_return(then_block) && emitted_return(else_block)
        }
        Stmt::Match { arms, .. } => arms.iter().all(|arm| emitted_return(&arm.body)),
        _ => false,
    }
}

/// Run semantic analysis over one parsed program, mutating its slots.
pub fn analyze(program: &mut Program, path: &str) -> Result<(), DiagnosticError> {
    Analyzer::new().analyze(program, path)
}

/// Convenience: tokenize, parse and analyze a source text in one step.
pub fn analyze_source(source: &str, path: &str) -> Result<Program, DiagnosticError> {
    let mut program = crate::parser::parse(source, path)?;
    analyze(&mut program, path)?;
    Ok(program)
}

/// The verdict of the heap_free origin lint (ADR-754): whether a freed block
/// provably does, provably does not, or maybe does trace to a `heap_alloc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeapOrigin {
    Traced,
    NotTraced,
    Unknown,
}

impl Analyzer {
    /// The heap_free origin lint (ADR-754): a `heap_free` whose block provably
    /// cannot trace to a `heap_alloc` in the same function warns E3053. The
    /// scope is the flat function-wide binding set; a binding through any
    /// other call or a parameter is unknowable and never flagged.
    fn lint_heap_frees(&mut self, function: &Function, path: &str) {
        let mut bindings: Vec<(Cow<'static, str>, &Expr)> = Vec::new();
        collect_heap_bindings(&function.body, &mut bindings);
        let mut frees: Vec<&Expr> = Vec::new();
        collect_heap_frees(&function.body, &mut frees);
        for call in frees {
            let Expr::Call { span, arguments, .. } = call else { continue };
            let Some(block) = arguments.first() else { continue };
            let mut visiting: Vec<Cow<'static, str>> = Vec::new();
            if free_origin(block, &bindings, &mut visiting) == HeapOrigin::NotTraced {
                self.warnings.push(Diagnostic {
                    code: "E3053".to_string(),
                    message: "this heap_free block provably does not trace to a heap_alloc in this function".to_string(),
                    fix: "Free the block heap_alloc returned, or drop this heap_free.".to_string(),
                    span: *span,
                    path: path.to_string(),
                    severity: "warning".to_string(),
                });
            }
        }
    }
}

fn collect_heap_bindings<'a>(block: &'a Block, bindings: &mut Vec<(Cow<'static, str>, &'a Expr)>) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { name, value, .. } => bindings.push((name.clone(), value)),
            Stmt::Assign { name, value, .. } => bindings.push((name.clone(), value)),
            Stmt::If { then_block, else_block, .. } => {
                collect_heap_bindings(then_block, bindings);
                if let Some(else_block) = else_block {
                    collect_heap_bindings(else_block, bindings);
                }
            }
            Stmt::While { body, .. } => collect_heap_bindings(body, bindings),
            Stmt::For { body, .. } => collect_heap_bindings(body, bindings),
            Stmt::Block(inner) => collect_heap_bindings(inner, bindings),
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    collect_heap_bindings(&arm.body, bindings);
                }
            }
            _ => {}
        }
    }
}

fn collect_heap_frees<'a>(block: &'a Block, frees: &mut Vec<&'a Expr>) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { value, .. } => collect_free_calls(value, frees),
            Stmt::Assign { value, .. } => collect_free_calls(value, frees),
            Stmt::If { condition, then_block, else_block, .. } => {
                collect_free_calls(condition, frees);
                collect_heap_frees(then_block, frees);
                if let Some(else_block) = else_block {
                    collect_heap_frees(else_block, frees);
                }
            }
            Stmt::While { condition, body, .. } => {
                collect_free_calls(condition, frees);
                collect_heap_frees(body, frees);
            }
            Stmt::For { start, end, body, .. } => {
                collect_free_calls(start, frees);
                collect_free_calls(end, frees);
                collect_heap_frees(body, frees);
            }
            Stmt::Return { value, .. } => collect_free_calls(value, frees),
            Stmt::ExprStmt { expression, .. } => collect_free_calls(expression, frees),
            Stmt::Match { scrutinee, arms, .. } => {
                collect_free_calls(scrutinee, frees);
                for arm in arms {
                    collect_heap_frees(&arm.body, frees);
                }
            }
            Stmt::Block(inner) => collect_heap_frees(inner, frees),
            _ => {}
        }
    }
}

fn collect_free_calls<'a>(expr: &'a Expr, frees: &mut Vec<&'a Expr>) {
    match expr {
        Expr::Call { name, arguments, .. } => {
            if name.as_ref() == "heap_free" {
                frees.push(expr);
            }
            for argument in arguments {
                collect_free_calls(argument, frees);
            }
        }
        Expr::Unary { operand, .. } => collect_free_calls(operand, frees),
        Expr::Binary { children, .. } => {
            collect_free_calls(&children.left, frees);
            collect_free_calls(&children.right, frees);
        }
        Expr::Parens { inner, .. } => collect_free_calls(inner, frees),
        Expr::Index { operand, index, .. } => {
            collect_free_calls(operand, frees);
            collect_free_calls(index, frees);
        }
        Expr::Field { operand, .. } => collect_free_calls(operand, frees),
        _ => {}
    }
}

fn free_origin(expr: &Expr, bindings: &[(Cow<'static, str>, &Expr)], visiting: &mut Vec<Cow<'static, str>>) -> HeapOrigin {
    match expr {
        Expr::Call { name, .. } if name.as_ref() == "heap_alloc" => HeapOrigin::Traced,
        Expr::Call { name, arguments, .. }
            if name.as_ref() == "slice_from" || name.as_ref() == "buf_view" =>
        {
            let Some(first) = arguments.first() else { return HeapOrigin::Unknown };
            free_origin(first, bindings, visiting)
        }
        Expr::Call { name, .. }
            if name.as_ref() == "buf_new" || name.as_ref() == "arena_alloc" =>
        {
            HeapOrigin::NotTraced
        }
        Expr::StrLiteral { .. } => HeapOrigin::NotTraced,
        Expr::Name { name, .. } => {
            if visiting.iter().any(|seen| seen == name) {
                return HeapOrigin::Unknown;
            }
            visiting.push(name.clone());
            let mut verdict = HeapOrigin::NotTraced;
            let mut found = false;
            for (bound_name, value) in bindings {
                if bound_name.as_ref() == name.as_ref() {
                    found = true;
                    match free_origin(value, bindings, visiting) {
                        HeapOrigin::Traced => {
                            visiting.pop();
                            return HeapOrigin::Traced;
                        }
                        HeapOrigin::Unknown => verdict = HeapOrigin::Unknown,
                        HeapOrigin::NotTraced => {}
                    }
                }
            }
            visiting.pop();
            if found { verdict } else { HeapOrigin::Unknown }
        }
        _ => HeapOrigin::Unknown,
    }
}
