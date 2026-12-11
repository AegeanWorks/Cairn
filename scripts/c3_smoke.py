"""C3 smoke harness: one fixed configuration, printed once.

The C3 experiment that compiles the library plus a driver, writes an ELF and runs
it has been rebuilt by hand many times with different arena sizes and driver
texts, and the same pair of cases flipped between builds (ADR-577). This script
pins the configuration so a measurement means something:

  * one driver per ELF, embedded as a byte literal (no escapes),
  * a fixed 256 KiB arena in the data segment, cursor word first,
  * the payload layout (arena only), no markers to patch,
  * the library read from the working tree, the probe rebuilt from it,
  * the reference computed by the same driver under the VM.

It reports the reference and the compiled answer; it is a diagnostic, not a gate
(exit 0 unless the toolchain or WSL is missing).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COMPILER = ROOT / "rust" / "target" / "debug" / "cairn-rs.exe"
LIBRARY = ROOT / "lib" / "core.crn"
ARENA = 262144

# The ladder: each case adds one feature, so the first divergence from the VM
# reference names the construct that breaks (ADR-578).
DRIVERS = {
    # The baseline: if this fails, the ELF itself (or the library around it) is broken.
    "hello": 'fn main() -> i64 { return 7; }',
    # Symbolic, not a cast: the tag's numeric value is an implementation detail, the
    # arm that matches is the behaviour a differential may compare.
    "atonly": 'fn main() -> i64 { let t: Token = token_at(b"ab", 0); return 1; }',
    "picklocal": 'fn pick(t: Token) -> i64 { match t { Word(s, l) => { return 10 + l; } End(z) => { return 0 - 1; } Number(v, w) => { return 0 - 2; } Punct(b, n) => { return 0 - 3; } Operator(c, n) => { return 0 - 4; } Bytes(a, e) => { return 0 - 5; } } return 0 - 9; } fn main() -> i64 { let t: Token = Number(42, 0); return pick(t); }',
    "at": 'fn pick(t: Token) -> i64 { match t { Word(s, l) => { return 10 + l; } End(z) => { return 0 - 1; } Number(v, w) => { return 0 - 2; } Punct(b, n) => { return 0 - 3; } Operator(c, n) => { return 0 - 4; } Bytes(a, e) => { return 0 - 5; } } return 0 - 9; } fn main() -> i64 { let t: Token = token_at(b"ab", 0); return pick(t); }',
    "count": 'fn main() -> i64 { return token_count(b"abc"); }',
    "writebyte": 'fn main() -> i64 { let t: Buf = buf_new(16); let q: Buf = buf_set(t, 0, 42); return read_i64_le(buf_view(q), 0); }',
    "write64": 'fn main() -> i64 { let t: Buf = buf_new(16); let q: Buf = buf_set_i64_le(t, 0, 42); return read_i64_le(buf_view(q), 0); }',
    "w1": 'fn main() -> i64 { let t: Buf = buf_new(32); let q: Buf = buf_set_i64_le(t, 0, 42); return read_i64_le(buf_view(q), 0); }',
    "w2": 'fn main() -> i64 { let t: Buf = buf_new(32); let q: Buf = buf_set_i64_le(t, 0, 42); return slice_len(buf_view(q)); }',
    "w3": 'fn main() -> i64 { let t: Buf = buf_new(32); let q: Buf = buf_set_i64_le(t, 0, 42); return token_a(buf_view(q), 0); }',
    "w2r": 'fn main() -> i64 { let t: Buf = buf_new(32); let r: Buf = buf_reserve(t, 32); let q: Buf = buf_set_i64_le(r, 0, 42); return slice_len(buf_view(q)); }',
    "w1r": 'fn main() -> i64 { let t: Buf = buf_new(32); let r: Buf = buf_reserve(t, 32); let q: Buf = buf_set_i64_le(r, 0, 42); return read_i64_le(buf_view(q), 0); }',
    "dbg1": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); print(slice_len(buf_view(t))); let q: Buf = token_record(t, 0, 1, 42); print(slice_len(buf_view(q))); print(token_a(buf_view(q), 0)); return 7; }',
    "z1": 'fn main() -> i64 { let s: []u8 = b"x"; var pos: i64 = 0; let tok: Token = token_at(s, pos); var out: i64 = 0; match tok { Number(v, n) => { out = 1; } Bytes(a, z) => { out = 2; } Word(a, z) => { out = 3; } Punct(b, n) => { out = 4; } Operator(c, n) => { out = 5; } End(sz) => { out = 6; } } return out; }',
    "z2": 'fn main() -> i64 { let s: []u8 = b"x"; var pos: i64 = 0; var out: i64 = 0; let tok: Token = token_at(s, pos); match tok { Number(v, n) => { pos = n; out = 1; } Bytes(a, z) => { pos = z + 1; out = 2; } Word(a, z) => { pos = a + z; out = 3; } Punct(b, n) => { pos = n; out = 4; } Operator(c, n) => { pos = n; out = 5; } End(sz) => { pos = 0; out = 6; } } return out + pos; }',
    "z3": 'fn main() -> i64 { let s: []u8 = b"x"; var count: i64 = 0; var pos: i64 = 0; var done: i64 = 0; while done == 0 { let tok: Token = token_at(s, pos); match tok { Number(v, n) => { pos = n; } Bytes(a, z) => { pos = z + 1; } Word(a, z) => { pos = a + z; } Punct(b, n) => { pos = n; } Operator(c, n) => { pos = n; } End(sz) => { done = 1; } } count = count + 1; } return count; }',
    "z4": 'fn main() -> i64 { let s: []u8 = b"x"; var buf: Buf = tokens_new(s); var count: i64 = 0; var pos: i64 = 0; var done: i64 = 0; while done == 0 { let tok: Token = token_at(s, pos); match tok { Number(v, n) => { buf = token_record(buf, count, 1, v); pos = n; } Bytes(a, z) => { buf = token_record(buf, count, 6, (a << 32) + (z - a)); pos = z + 1; } Word(a, z) => { buf = token_record(buf, count, 2, (a << 32) + z); pos = a + z; } Punct(b, n) => { buf = token_record(buf, count, 3, b); pos = n; } Operator(c, n) => { buf = token_record(buf, count, 4, c); pos = n; } End(sz) => { buf = token_record(buf, count, 5, sz); done = 1; } } count = count + 1; } return count; }',
    "ra": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); let v: []u8 = buf_view(q); return slice_len(v); }',
    "rb": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); let v: []u8 = buf_view(q); return token_a(v, 0); }',
    "rc": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); return slice_len(buf_view(t)); }',
    "rd": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return slice_len(buf_view(q)); }',
    "bytes": 'fn main() -> i64 { let src: []u8 = b"fn add(a: i64, b: i64) -> i64 { return a + b; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); let v: []u8 = buf_view(text); var i: i64 = 0; while i < slice_len(v) { print(v[i] as i64); i = i + 1; } return slice_len(v); }',
    "len0": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); return slice_len(buf_view(text)); }',
    "len1": 'fn main() -> i64 { let src: []u8 = b"fn m(a: i64) -> i64 { return a; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); return slice_len(buf_view(text)); }',
    "len2": 'fn main() -> i64 { let src: []u8 = b"fn m(a: i64, b: i64) -> i64 { return a + b; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); return slice_len(buf_view(text)); }',
    "len3": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 1 + 2; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); return slice_len(buf_view(text)); }',
    "dump0": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); let v: []u8 = buf_view(text); var i: i64 = 0; while i < slice_len(v) { print(v[i] as i64); i = i + 1; } return slice_len(v); }',
    "prt": 'fn main() -> i64 { print(42); print(7); return 3; }',
    "cb0": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_block(src, tv, nodes, 6); let block: i64 = unpack_node(parsed); let stmt: i64 = node_field(nodes, block, 2); print(node_field(nodes, stmt, 0)); print(node_field(nodes, stmt, 3)); let labels: Buf = labels_new(16); let fixups: Buf = fixups_new(64); let body: Buf = compile_body(src, nodes, block, labels, fixups, 0); print(slice_len(buf_view(body))); var i: i64 = 0; let bv: []u8 = buf_view(body); while i < slice_len(bv) { print(bv[i] as i64); i = i + 1; } return 7; }',
    "cb1": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); print(token_kind(tv, 7)); print(token_a(tv, 7)); print(word_is(src, tv, 7, b"return")); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_stmt(src, tv, nodes, 7); print(node_field(nodes, unpack_node(parsed), 0)); print(unpack_next(parsed)); return 7; }',
    "cb2": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); var i: i64 = 0; while i < 8 { print(token_a(tv, i)); i = i + 1; } return token_a(tv, 7); }',
    "bps": 'fn main() -> i64 { let b0: Buf = buf_new(16); let b: Buf = buf_reserve(b0, 16); let q: Buf = buf_put_str(b, b"hello"); return slice_len(buf_view(q)); }',
    "bpc": 'fn main() -> i64 { let b0: Buf = buf_new(16); let b: Buf = buf_reserve(b0, 16); let q: Buf = buf_put_char(b, 65); return slice_len(buf_view(q)); }',
    "bpi": 'fn main() -> i64 { let b0: Buf = buf_new(16); let b: Buf = buf_reserve(b0, 16); let q: Buf = buf_put_i64(b, 42); return slice_len(buf_view(q)); }',
    "cb3": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); let v: []u8 = buf_view(text); print(slice_len(v)); print(v[32] as i64); print(v[33] as i64); var i: i64 = 23; while i < slice_len(v) { print(v[i] as i64); i = i + 1; } return 7; }',
    "cb4": 'fn main() -> i64 { let b0: Buf = buf_new(16); let b: Buf = buf_reserve(b0, 16); let s0: Buf = buf_new(8); var t: Buf = buf_reserve(s0, 8); t = buf_set(t, 0, 65); t = buf_set(t, 1, 195); t = buf_set(t, 2, 66); let q: Buf = buf_put_str(b, buf_view(t)); let v: []u8 = buf_view(q); print(v[16] as i64); print(v[17] as i64); print(v[18] as i64); return slice_len(v); }',
    "cb5": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_block(src, tv, nodes, 6); let block: i64 = unpack_node(parsed); let labels: Buf = labels_new(1024); let fixups: Buf = fixups_new(8192); let shape: Buf = compile_body(src, nodes, block, labels, fixups, 23); print(slice_len(buf_view(shape))); let sv: []u8 = buf_view(shape); print(sv[10] as i64); let fresh: Buf = buf_new(4096); var out: Buf = emit_linux_entry(fresh); out = buf_put_str(out, buf_view(shape)); let v: []u8 = buf_view(out); print(slice_len(v)); print(v[33] as i64); return 7; }',
    "cb6": 'fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_block(src, tv, nodes, 6); let block: i64 = unpack_node(parsed); let l1: Buf = labels_new(16); let f1: Buf = fixups_new(64); let b1: Buf = compile_body(src, nodes, block, l1, f1, 0); let v1: []u8 = buf_view(b1); print(v1[10] as i64); let l2: Buf = labels_new(16); let f2: Buf = fixups_new(64); let b2: Buf = compile_body(src, nodes, block, l2, f2, 23); let v2: []u8 = buf_view(b2); print(v2[10] as i64); let l3: Buf = labels_new(1024); let f3: Buf = fixups_new(8192); let b3: Buf = compile_body(src, nodes, block, l3, f3, 0); let v3: []u8 = buf_view(b3); print(v3[10] as i64); return 7; }',
    "cb7": 'fn main() -> i64 { let s: []u8 = b"0123456789AB"; print(s[10] as i64); var i: i64 = 10; print(s[i] as i64); print(s[0] as i64); return 7; }',
    "cb8": 'fn probe(src: []u8, tv: []u8, nodes: Buf) -> i64 { let parsed: i64 = parse_block(src, tv, nodes, 6); let block: i64 = unpack_node(parsed); let labels: Buf = labels_new(1024); let fixups: Buf = fixups_new(8192); let shape: Buf = compile_body(src, nodes, block, labels, fixups, 23); let sv: []u8 = buf_view(shape); var i: i64 = 0; while i < slice_len(sv) { print(sv[i] as i64); i = i + 1; } return 7; } fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); return probe(src, tv, nodes); }',
    "cb9": 'fn probe(src: []u8, tv: []u8, nodes: Buf, base: i64, big: i64) -> i64 { let parsed: i64 = parse_block(src, tv, nodes, 6); let block: i64 = unpack_node(parsed); let labels: Buf = labels_new(big); let fixups: Buf = fixups_new(big * 8); let shape: Buf = compile_body(src, nodes, block, labels, fixups, base); let sv: []u8 = buf_view(shape); print(sv[10] as i64); return 7; } fn main() -> i64 { let src: []u8 = b"fn m() -> i64 { return 0; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); print(probe(src, tv, nodes, 0, 16)); print(probe(src, tv, nodes, 23, 16)); print(probe(src, tv, nodes, 0, 1024)); print(probe(src, tv, nodes, 23, 1024)); return 7; }',
    "cb10": 'fn probe(code: Buf) -> i64 { let c2: Buf = emit_mov_rax_imm64(code, 0); let c3: Buf = emit_ret(c2); let v: []u8 = buf_view(c3); var i: i64 = 0; while i < slice_len(v) { print(v[i] as i64); i = i + 1; } return 7; } fn main() -> i64 { let b0: Buf = buf_new(32); var b: Buf = buf_reserve(b0, 32); return probe(b); }',
    "cb11": 'fn main() -> i64 { let b0: Buf = buf_new(32); var b: Buf = buf_reserve(b0, 32); let q: Buf = emit_ret(b); let v: []u8 = buf_view(q); print(v[32] as i64); print(slice_len(v)); return 7; }',
    "cb12": 'fn probe(b: Buf) -> i64 { let q: Buf = buf_push(b, 195); let v: []u8 = buf_view(q); print(v[32] as i64); return slice_len(v); } fn main() -> i64 { let b0: Buf = buf_new(32); var b: Buf = buf_reserve(b0, 32); print(probe(b)); return 7; }',
    "cb13": 'fn main() -> i64 { let b0: Buf = buf_new(32); var b: Buf = buf_reserve(b0, 32); let q: Buf = buf_push(b, 195); let v: []u8 = buf_view(q); print(v[32] as i64); print(slice_len(v)); return 7; }',
    "sub1": 'fn g(n: i64) -> i64 { return n; } fn main() -> i64 { return g(10 - 1); }',
    "sub2": 'fn g(n: i64) -> i64 { return n; } fn main() -> i64 { var n: i64 = 10; return g(n - 1); }',
    "sub3": 'fn g(n: i64) -> i64 { return n; } fn main() -> i64 { var n: i64 = 10; return g(n - 1) + g(n - 2); }',
    "fib1": 'fn main() -> i64 { let src: []u8 = b"fn fib(n: i64) -> i64 { if n < 2 { return n; } return fib(n - 1) + fib(n - 2); }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_block(src, tv, nodes, 9); let block: i64 = unpack_node(parsed); let labels: Buf = labels_new(1024); let fixups: Buf = fixups_new(8192); let params: Buf = signature_params(src, tv, 9); let fresh: Buf = buf_new(256); let body2: Buf = emit_general_body(src, nodes, block, labels, fixups, 0, fresh, params); let v: []u8 = buf_view(body2); print(slice_len(v)); var i: i64 = 0; while i < slice_len(v) { print(v[i] as i64); i = i + 1; } return 7; }',
    "fib2": 'fn main() -> i64 { let src: []u8 = b"fn fib(n: i64) -> i64 { if n < 2 { return n; } return fib(n - 1) + fib(n - 2); }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let parsed: i64 = parse_block(src, tv, nodes, 9); let block: i64 = unpack_node(parsed); let stmt2: i64 = node_field(nodes, node_field(nodes, block, 2), 3); print(node_field(nodes, stmt2, 0)); let expr: i64 = node_field(nodes, stmt2, 2); print(node_field(nodes, expr, 0)); let call1: i64 = node_field(nodes, expr, 2); print(node_field(nodes, call1, 0)); let arg1: i64 = node_field(nodes, call1, 2); print(node_field(nodes, arg1, 0)); print(node_field(nodes, arg1, 2)); print(node_field(nodes, node_field(nodes, arg1, 2), 0)); return 7; }',
    "fib3": 'fn main() -> i64 { let src: []u8 = b"fn f(n: i64) -> i64 { return n - 1; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); print(token_kind(tv, 12)); print(token_a(tv, 12)); print(binary_at(tv, 12)); print(precedence_of(45)); print(precedence_of(token_a(tv, 12))); let nodes: Buf = nodes_new(1024); let px: i64 = parse_expr(src, tv, nodes, 11, 0); print(node_field(nodes, unpack_node(px), 0)); print(unpack_next(px)); return 7; }',
    "map1": 'fn main() -> i64 { let m: Map = map_new(8); let m2: Map = map_set(m, 42, 7); return map_get(m2, 42); }',
    "map2": 'fn main() -> i64 { let m: Map = map_new(8); let a: Map = map_set(m, 1, 10); let b: Map = map_set(a, 2, 20); let c: Map = map_set(b, 1, 11); return map_has(c, 1) * 100 + map_get(c, 2) + map_has(c, 9); }',
    "mapd": 'fn main() -> i64 { let m: Map = map_new(8); print(1); let m2: Map = map_set(m, 42, 7); print(2); print(map_get(m2, 42)); print(3); return 7; }',
    "mapg": 'fn main() -> i64 { let m: Map = map_new(8); print(map_get(m, 42)); return 7; }',
    "maps": 'fn main() -> i64 { let m: Map = map_new(8); let m2: Map = map_set(m, 42, 7); print(9); return 7; }',
    "hash1": 'fn main() -> i64 { let v: []u8 = b"hello world hello world"; var h: i64 = 1469598103934665603; var i: i64 = 0; while i < slice_len(v) { h = (h ^ (v[i] as i64)) * 1099511628211; i = i + 1; } print(h); return 0; }',
    "hash2": 'fn main() -> i64 { let v: []u8 = b"hello"; var h: i64 = 1469598103934665603; var i: i64 = 0; while i < slice_len(v) { print((h ^ (v[i] as i64))); h = (h ^ (v[i] as i64)) * 1099511628211; print(h); i = i + 1; } return 0; }',
    "hash3": 'fn main() -> i64 { let v: []u8 = b"hello"; var h: i64 = 1469598103934665603; print(h); print(v[0] as i64); var i: i64 = 0; print(v[i] as i64); print(h ^ (v[i] as i64)); return 0; }',
    "mod1": 'mod math { fn add(a: i64, b: i64) -> i64 { return a + b; } fn twice(n: i64) -> i64 { return math::add(n, n); } const T: [3]i64 = [10, 20, 30]; } fn main() -> i64 { return math::twice(21) + math::T[1]; }',
    "mod2": 'mod math { fn add(a: i64, b: i64) -> i64 { return a + b; } fn twice(n: i64) -> i64 { return math::add(n, n); } const T: [3]i64 = [10, 20, 30]; } fn main() -> i64 { print(math::add(1, 2)); print(math::twice(21)); print(math::T[1]); return 7; }',
    "outcome1": 'fn main() -> i64 { let a: Outcome = outcome_ok(41); let b: Outcome = outcome_err(3); print(outcome_value(a)); print(outcome_value(b)); print(outcome_is_ok(a)); print(outcome_is_ok(b)); return outcome_value(a) + outcome_is_ok(b); }',
    "soa1": 'fn main() -> i64 { var xs: Buf = soa_column_new(); var ys: Buf = soa_column_new(); xs = soa_push(xs, 1); ys = soa_push(ys, 2); xs = soa_push(xs, 10); ys = soa_push(ys, 20); xs = soa_push(xs, 100); ys = soa_push(ys, 200); print(soa_len(xs)); var sum: i64 = 0; var i: i64 = 0; while i < soa_len(xs) { sum = sum + soa_get(xs, i) + soa_get(ys, i); i = i + 1; } return sum; }',
    "struct1": 'struct Point { x: i64, y: i64 } fn main() -> i64 { let p: Point = Point(3, 4); return p.x * 10 + p.y; }',
    "modstruct1": 'mod geo { struct Point { x: i64, y: i64 } fn sum(p: geo::Point) -> i64 { return p.x + p.y; } } fn main() -> i64 { let p: geo::Point = geo::Point(3, 4); return geo::sum(p) * 10 + p.y; }',
    "rr": 'fn main() -> i64 { let t: Buf = buf_new(80); let r: Buf = buf_reserve(t, 80); let q: Buf = token_record(r, 0, 1, 42); return token_a(buf_view(q), 0); }',
    "r2": 'fn main() -> i64 { let t: Buf = buf_new(80); let r: Buf = buf_reserve(t, 80); let q: Buf = token_record(r, 0, 1, 42); return read_i64_le(buf_view(q), 0); }',
    "r1": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return read_i64_le(buf_view(q), 0); }',
    "recordraw": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return read_i64_le(buf_view(q), 0); }',
    "recordkind": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return token_kind(buf_view(q), 0); }',
    "bnew": 'fn main() -> i64 { let t: Buf = buf_new(32); return slice_len(buf_view(t)); }',
    "breserve": 'fn main() -> i64 { let t: Buf = buf_new(32); let q: Buf = buf_reserve(t, 16); return slice_len(buf_view(q)); }',
    "reserve80": 'fn main() -> i64 { let t: Buf = buf_new(80); let q: Buf = buf_reserve(t, 80); return slice_len(buf_view(q)); }',
    "tcnt": 'fn main() -> i64 { return token_count(b"x"); }',
    "tnew1": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); return 1; }',
    "bpush": 'fn main() -> i64 { let t: Buf = buf_new(32); var q: Buf = t; q = buf_push(q, 1); q = buf_push(q, 2); q = buf_push(q, 3); return slice_len(buf_view(q)); }',
    "tnew": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); return slice_len(buf_view(t)); }',
    "trec": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return slice_len(buf_view(q)); }',
    "ta": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return token_a(buf_view(q), 0); }',
    "taset": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = buf_set_i64_le(t, 0, 42); return token_a(buf_view(q), 0); }',
    "record": 'fn main() -> i64 { let t: Buf = tokens_new(b"x"); let q: Buf = token_record(t, 0, 1, 42); return token_a(buf_view(q), 0); }',
    "tokenize": 'fn main() -> i64 { let src: []u8 = b"fn add(a: i64, b: i64) -> i64 { return a + b; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); return n; }',
    "compile": 'fn main() -> i64 { let src: []u8 = b"fn add(a: i64, b: i64) -> i64 { return a + b; }"; let tokens: Buf = tokens_new(src); let n: i64 = tokenize(src, tokens); let tv: []u8 = buf_view(tokens); let nodes: Buf = nodes_new(1024); let text: Buf = compile_program(src, tv, nodes); return slice_len(buf_view(text)); }',
}

PROBE = """extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn WriteFile(handle: i64, buffer: *u8, to_write: i64, done: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 { let zero: []u8 = slice_from(0, 0); return zero; }
fn write_at(handle: i64, ptr: i64, len: i64, counter: []u8) -> i64 {
    let view: []u8 = slice_from(ptr, len);
    return WriteFile(handle, view, len, counter, null_ptr());
}
fn file_len(name_view: []u8) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let size: i64 = GetFileSize(handle, null_ptr());
    CloseHandle(handle);
    return size;
}
fn file_load(name_view: []u8, target: Buf, size: i64) -> i64 {
    let handle: i64 = CreateFileA(name_view, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    let counter: []u8 = arena_alloc(8);
    let read: i64 = ReadFile(handle, buf_view(target), size, counter, null_ptr());
    CloseHandle(handle);
    return read;
}
fn main() -> i64 {
    let clen: i64 = file_len(b"__LIB__");
    let dlen: i64 = file_len(b"__DRIVER__");
    let library: Buf = buf_new(clen + 64);
    var c0: Buf = buf_reserve(library, clen);
    let cload: i64 = file_load(b"__LIB__", c0, clen);
    let driver: Buf = buf_new(dlen + 64);
    var d0: Buf = buf_reserve(driver, dlen);
    let dload: i64 = file_load(b"__DRIVER__", d0, dlen);
    let cv: []u8 = buf_view(c0);
    let dv: []u8 = buf_view(d0);
    let together: i64 = clen + dlen + 2;
    let joined0: Buf = buf_new(together + 64);
    var joined: Buf = buf_reserve(joined0, together);
    var i: i64 = 0;
    while i < clen { joined = buf_set(joined, i, cv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen, 10);
    i = 0;
    while i < dlen { joined = buf_set(joined, clen + 1 + i, dv[i] as i64); i = i + 1; }
    joined = buf_set(joined, clen + 1 + dlen, 10);
    let source: []u8 = buf_view(joined);
    let tokens: Buf = tokens_new(source);
    let count: i64 = tokenize(source, tokens);
    let tv: []u8 = buf_view(tokens);
    let nodes: Buf = nodes_new(6144);
    let text0: Buf = compile_program_observable(source, tv, nodes);
    let size2: i64 = slice_len(buf_view(text0));
    let pages: i64 = (size2 + 4095) / 4096;
    var data_at: i64 = 4096 * (pages + 1);
    if pages > 1 { data_at = data_at + 4096; }
    let data_va: i64 = 4194304 + data_at;
    let p0: Buf = buf_new(__ARENA__ + 64);
    var payload: Buf = buf_reserve(p0, __ARENA__);
    i = 0;
    while i < __ARENA__ { payload = buf_set(payload, i, 0); i = i + 1; }
    payload = buf_set_i64_le(payload, 0, data_va + 64);
    // The allocator's absolute cursor address travels as a marker constant that
    // the ELF writer does not rewrite: patch every occurrence to the cursor word.
    var text: Buf = text0;
    let tv2: []u8 = buf_view(text);
    var scan: i64 = 0;
    var hits: i64 = 0;
    while scan + 8 < slice_len(tv2) {
        let word: i64 = read_i64_le(tv2, scan);
        if word == 54271529542467499 {
            text = buf_set_i64_le(text, scan, data_va);
            hits = hits + 1;
        }
        scan = scan + 1;
    }
    print(hits);
    // Chunked image write (ADR-601): elf_image_rw's whole-image reserve would
    // overflow the probe arena now that the library has grown.
    let textv: []u8 = buf_view(text);
    let textlen: i64 = slice_len(textv);
    let data_size: i64 = slice_len(buf_view(payload));
    let hb0: Buf = buf_new(4096);
    var header: Buf = buf_reserve(hb0, 4096);
    header = buf_set(header, 0, 127); header = buf_set(header, 1, 69); header = buf_set(header, 2, 76); header = buf_set(header, 3, 70);
    header = buf_set(header, 4, 2); header = buf_set(header, 5, 1); header = buf_set(header, 6, 1);
    header = elf_put64(header, 24, 4198400);
    header = elf_put64(header, 32, 64);
    header = elf_put16(header, 16, 2);
    header = elf_put16(header, 18, 62);
    header = elf_put16(header, 52, 64);
    header = elf_put16(header, 54, 56);
    header = elf_put16(header, 56, 2);
    header = elf_put16(header, 58, 64);
    header = elf_put32(header, 64, 1);
    header = elf_put32(header, 68, 5);
    header = elf_put64(header, 72, 0);
    header = elf_put64(header, 80, 4194304);
    header = elf_put64(header, 88, 4194304);
    header = elf_put64(header, 96, 4096 + textlen);
    header = elf_put64(header, 104, 4096 + textlen);
    header = elf_put64(header, 112, 4096);
    header = elf_put32(header, 120, 1);
    header = elf_put32(header, 124, 6);
    header = elf_put64(header, 128, data_at);
    header = elf_put64(header, 136, 4194304 + data_at);
    header = elf_put64(header, 144, 4194304 + data_at);
    header = elf_put64(header, 152, data_size);
    header = elf_put64(header, 160, data_size);
    header = elf_put64(header, 168, 4096);
    let out: i64 = CreateFileA(b"__OUT__", 1073741824, 0, null_ptr(), 2, 0, null_ptr());
    let done: []u8 = arena_alloc(8);
    let w1: i64 = write_at(out, slice_data(buf_view(header)), 4096, done);
    var off: i64 = 0;
    while off < textlen {
        var chunk: i64 = 65536;
        if off + chunk > textlen { chunk = textlen - off; }
        let w2: i64 = write_at(out, slice_data(textv) + off, chunk, done);
        off = off + chunk;
    }
    let z0: Buf = buf_new(65536);
    let zeros: Buf = buf_reserve(z0, 65536);
    var pos: i64 = 4096 + textlen;
    while pos < data_at {
        var chunk2: i64 = 65536;
        if pos + chunk2 > data_at { chunk2 = data_at - pos; }
        let w3: i64 = write_at(out, slice_data(buf_view(zeros)), chunk2, done);
        pos = pos + chunk2;
    }
    let pv: []u8 = buf_view(payload);
    off = 0;
    while off < data_size {
        var chunk3: i64 = 65536;
        if off + chunk3 > data_size { chunk3 = data_size - off; }
        let w4: i64 = write_at(out, slice_data(pv) + off, chunk3, done);
        off = off + chunk3;
    }
    CloseHandle(out);
    print(count);
    print(slice_len(buf_view(text0)));
    print(data_at + data_size);
    return 0;
}
"""


def run(source: Path) -> tuple[int, str]:
    proc = subprocess.run(
        [str(COMPILER), "runjson", str(source)],
        cwd=str(ROOT), capture_output=True, text=True, timeout=1800,
    )
    try:
        report = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return -1, proc.stdout[:200]
    return int(report.get("returncode", 0)), str(report.get("stdout", ""))


def main(argv: list[str]) -> int:
    if not COMPILER.is_file():
        print("c3 smoke: the compiler is not built")
        print("Why: rust/target/debug/cairn-rs.exe is missing")
        print("Fix: cargo build --quiet --manifest-path rust/Cargo.toml")
        return 1
    case = argv[1] if len(argv) > 1 else "tokenize"
    if case not in DRIVERS:
        print("c3 smoke: unknown case " + case + " (have " + ", ".join(DRIVERS) + ")")
        return 1
    library = LIBRARY.read_text()
    # A workspace-local scratch folder, not the system temp: this host's temp path
    # comes back in its 8.3 short form and WSL cannot open it.
    # The scratch folder lives under LOCALAPPDATA: the project is on E: and WSL
    # mounts only the C: drive on this host, while the system temp path comes
    # back in its 8.3 short form.
    base = Path(os.environ.get("LOCALAPPDATA", str(ROOT)))
    folder = base / "cairn-c3-smoke"
    if folder.exists():
        for stale in folder.iterdir():
            stale.unlink()
    folder.mkdir(parents=True, exist_ok=True)
    driver = folder / "driver.crn"
    driver.write_text(DRIVERS[case] + "\n", encoding="utf-8")
    probe = (
        PROBE.replace("__LIB__", LIBRARY.as_posix())
        .replace("__DRIVER__", driver.as_posix())
        .replace("__OUT__", (folder / "c3.elf").as_posix())
        .replace("__ARENA__", str(ARENA))
    )
    probe_path = folder / "probe.crn"
    probe_path.write_text(library + "\n" + probe, encoding="utf-8")
    code, stdout = run(probe_path)
    if code != 0:
        print("c3 smoke: the probe failed (returncode " + str(code) + ")")
        print(stdout)
        return 0
    values = [int(v) for v in stdout.split() if v.lstrip("-").isdigit()]
    print("c3 smoke (" + case + "): tokens " + str(values[0]) + ", text " + str(values[1])
          + ", image " + str(values[2]))
    reference = folder / "reference.crn"
    reference.write_text(library + "\n" + DRIVERS[case] + "\n", encoding="utf-8")
    ref_code, _ = run(reference)
    print("  reference under the VM: returncode " + str(ref_code))
    elf = (folder / "c3.elf").as_posix()
    wsl_elf = "/mnt/" + elf[0].lower() + elf[2:]
    runner = folder / "run.sh"
    runner.write_text(
        "#!/bin/sh\n"
        # The ELF is written by the probe a moment before WSL reads it: retry.
        # Never trust a stale binary: a failed copy must not run the previous case.
        + "rm -f /tmp/cairn-c3" + "\n"
        + "ok=0; for i in 1 2 3 4 5 6 7 8; do if cp " + wsl_elf + " /tmp/cairn-c3; then ok=1; break; fi; sleep 0.2; done" + "\n"
        + "if [ " + chr(34) + "$ok" + chr(34) + " = 0 ]; then echo copy-failed; exit 9; fi" + "\n"
        + "chmod +x /tmp/cairn-c3" + "\n"
        + "timeout 20 /tmp/cairn-c3 > /tmp/cairn-c3.out\n"
        + "printf 'rc=%s\\n' \"$?\"\n"
        + "od -An -td8 /tmp/cairn-c3.out\n",
        encoding="utf-8",
        newline="\n",
    )
    runner_path = runner.as_posix()
    wsl_runner = "/mnt/" + runner_path[0].lower() + runner_path[2:]
    wsl = subprocess.run(
        ["wsl", "sh", wsl_runner],
        capture_output=True, text=True, timeout=300,
    )
    answer = (wsl.stdout or wsl.stderr or "").strip()
    print("  compiled ELF under WSL: " + (answer or "(no answer)"))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
