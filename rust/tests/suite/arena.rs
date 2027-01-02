//! P3: the bump arena, slices from addresses, and Buf handles (ADR-399).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-arena-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_source(name: &str, source: &str) -> String {
    let (code, stdout, stderr) = run_output(name, source);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}


#[test]
fn arena_alloc_returns_a_checked_slice() {
    assert_eq!(
        run_source(
            "alloc",
            "fn main() -> i64 {\n\
                let a: []u8 = arena_alloc(16);\n\
                print(slice_len(a));\n\
                let b: []u8 = arena_alloc(4);\n\
                print(slice_len(b));\n\
                return 0;\n\
            }",
        ),
        "16\n4\n"
    );
}

#[test]
fn an_arena_size_out_of_range_traps_instead_of_moving_the_cursor_back() {
    // Each size wraps the bump, so the next allocation would overlap `kept`.
    for (name, size, request) in [
        ("alloc-negative", "0 - 8", "let r: []u8 = arena_alloc(n);"),
        ("buf-negative", "0 - 8", "let r: Buf = buf_new(n);"),
        ("map-negative", "0 - 1", "let r: Map = map_new(n);"),
        ("map-wrapping", "1 << 61", "let r: Map = map_new(n);"),
        ("alloc-literal", "0", "let r: []u8 = arena_alloc(0 - 8);"),
    ] {
        let (code, stdout, _) = run_output(name, &format!(
            "fn main() -> i64 {{\n\
                var n: i64 = {size};\n\
                let kept: []u8 = arena_alloc(16);\n\
                print(slice_len(kept));\n\
                {request}\n\
                print(1);\n\
                return 0;\n\
            }}"
        ));
        assert_eq!((code, stdout.as_str()), (Some(3), "16\n"), "{name}");
    }
}

#[test]
fn arena_sizes_at_the_bounds_still_succeed() {
    assert_eq!(
        run_source(
            "size-bounds",
            "fn main() -> i64 {\n\
                var none: i64 = 0;\n\
                var all: i64 = 16777216;\n\
                print(slice_len(arena_alloc(none)));\n\
                var b: Buf = buf_new(none);\n\
                b = buf_push(b, 65);\n\
                print(buf_len(b));\n\
                arena_reset(0);\n\
                print(slice_len(arena_alloc(all)));\n\
                return 0;\n\
            }",
        ),
        "0\n1\n16777216\n"
    );
}

#[test]
fn slice_from_builds_a_slice_from_an_address() {
    assert_eq!(
        run_source(
            "slice-from",
            "fn main() -> i64 {\n\
                let c: []u8 = slice_from(0, 3);\n\
                print(slice_len(c));\n\
                return 0;\n\
            }",
        ),
        "3\n"
    );
}

#[test]
fn buf_push_appends_and_buf_view_reads_back() {
    assert_eq!(
        run_source(
            "buf",
            "fn main() -> i64 {\n\
                var buf: Buf = buf_new(8);\n\
                buf = buf_push(buf, 72);\n\
                buf = buf_push(buf, 105);\n\
                print(buf.len);\n\
                print(buf.cap);\n\
                let view: []u8 = buf_view(buf);\n\
                print(slice_len(view));\n\
                print(view[0]);\n\
                print(view[1]);\n\
                return 0;\n\
            }",
        ),
        "2\n8\n2\n72\n105\n"
    );
}

#[test]
fn arena_exhaustion_traps_after_flushing() {
    let size = cairn_rs::runtime::ARENA_SIZE;
    let source = format!(
        "fn main() -> i64 {{\n\
            let a: []u8 = arena_alloc({size});\n\
            print(slice_len(a));\n\
            let b: []u8 = arena_alloc(1);\n\
            print(999);\n\
            return 0;\n\
        }}"
    );
    let (code, stdout, stderr) = run_output("exhaust", &source);
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert_eq!(stdout, format!("{size}\n"), "the trap must flush what was printed");
}

#[test]
fn buf_push_grows_a_full_buffer() {
    assert_eq!(
        run_source(
            "grow",
            "fn main() -> i64 {\n\
                var b: Buf = buf_new(2);\n\
                b = buf_push(b, 65);\n\
                b = buf_push(b, 66);\n\
                b = buf_push(b, 67);\n\
                b = buf_push(b, 68);\n\
                b = buf_push(b, 69);\n\
                print(b.len);\n\
                print(b.cap);\n\
                let v: []u8 = buf_view(b);\n\
                print(v[0]);\n\
                print(v[4]);\n\
                return 0;\n\
            }",
        ),
        "5\n8\n65\n69\n"
    );
}

#[test]
fn map_set_and_get_overwrite_a_key() {
    assert_eq!(
        run_source(
            "map",
            "fn main() -> i64 {\n\
                var m: Map = map_new(4);\n\
                m = map_set(m, 7, 70);\n\
                m = map_set(m, 9, 90);\n\
                m = map_set(m, 7, 71);\n\
                print(m.len);\n\
                print(map_get(m, 7));\n\
                print(map_get(m, 9));\n\
                return 0;\n\
            }",
        ),
        "2\n71\n90\n"
    );
}

#[test]
fn map_lookup_misses_return_zero() {
    assert_eq!(
        run_source(
            "map-miss",
            "fn main() -> i64 {\n\
                var m: Map = map_new(4);\n\
                m = map_set(m, 3, 33);\n\
                print(map_get(m, 8));\n\
                print(map_has(m, 3));\n\
                print(map_has(m, 8));\n\
                return 0;\n\
            }",
        ),
        "0\n1\n0\n"
    );
}

#[test]
fn map_full_traps_after_flushing() {
    let (code, stdout, stderr) = run_output(
        "map-full",
        "fn main() -> i64 {\n\
            var m: Map = map_new(1);\n\
            m = map_set(m, 1, 10);\n\
            print(m.len);\n\
            m = map_set(m, 2, 20);\n\
            print(999);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert_eq!(stdout, "1\n");
}

#[test]
fn arena_exhaustion_blocks_later_allocations() {
    let size = cairn_rs::runtime::ARENA_SIZE;
    let source = format!(
        "fn main() -> i64 {{\n\
            let big: []u8 = arena_alloc({size});\n\
            print(slice_len(big));\n\
            var b: Buf = buf_new(8);\n\
            print(999);\n\
            return 0;\n\
        }}"
    );
    let (code, stdout, stderr) = run_output("arena-exhaust", &source);
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert_eq!(stdout, format!("{size}\n"));
}

#[test]
fn arena_mark_and_reset_reclaim_space() {
    let source = "fn main() -> i64 {\n\
        let m0: i64 = arena_mark();\n\
        let a: []u8 = arena_alloc(64);\n\
        let m1: i64 = arena_mark();\n\
        let r: i64 = arena_reset(m0);\n\
        let m2: i64 = arena_mark();\n\
        let b: []u8 = arena_alloc(64);\n\
        print(m0);\n\
        print(m1 - m0);\n\
        print(r);\n\
        print(m2);\n\
        print(slice_data(a) == slice_data(b));\n\
        return 0;\n\
    }";
    assert_eq!(run_source("arena-reset", source), "0\n64\n0\n0\n1\n");
}

#[test]
fn arena_reset_out_of_range_traps() {
    let (code, _stdout, stderr) = run_output(
        "arena-reset-oob",
        "fn main() -> i64 {\n\
            let r: i64 = arena_reset(-1);\n\
            print(r);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn buf_len_and_buf_clear_reuse_capacity() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(8);\n\
        print(buf_len(b));\n\
        b = buf_push(b, 65);\n\
        b = buf_push(b, 66);\n\
        print(buf_len(b));\n\
        let p0: usize = slice_data(buf_view(b));\n\
        b = buf_clear(b);\n\
        print(buf_len(b));\n\
        b = buf_push(b, 67);\n\
        print(buf_len(b));\n\
        let v: []u8 = buf_view(b);\n\
        print(v[0]);\n\
        print(slice_data(v) == p0);\n\
        return 0;\n\
    }";
    assert_eq!(run_source("buf-clear", source), "0\n2\n0\n1\n67\n1\n");
}

#[test]
fn map_len_and_map_del_update_entries() {
    let source = "fn main() -> i64 {\n\
        var m: Map = map_new(4);\n\
        print(map_len(m));\n\
        m = map_set(m, 10, 100);\n\
        m = map_set(m, 20, 200);\n\
        m = map_set(m, 30, 300);\n\
        print(map_len(m));\n\
        m = map_del(m, 99);\n\
        print(map_len(m));\n\
        m = map_del(m, 20);\n\
        print(map_len(m));\n\
        print(map_has(m, 20));\n\
        print(map_get(m, 10));\n\
        print(map_get(m, 30));\n\
        m = map_set(m, 40, 400);\n\
        print(map_len(m));\n\
        print(map_get(m, 40));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("map-del", source),
        "0\n3\n3\n2\n0\n100\n300\n3\n400\n"
    );
}

#[test]
fn mem_set_copy_and_cmp_work_and_bounds_check() {
    let source = "fn main() -> i64 {\n\
        let a: []u8 = arena_alloc(8);\n\
        let b: []u8 = arena_alloc(8);\n\
        print(mem_set(a, 65, 4));\n\
        print(mem_set(b, 65, 4));\n\
        print(mem_cmp(a, b, 4));\n\
        let c: []u8 = b\"ABZD\";\n\
        print(mem_copy(b, c, 4));\n\
        print(mem_cmp(a, b, 4));\n\
        print(mem_cmp(b, a, 4));\n\
        print(b[2]);\n\
        return 0;\n\
    }";
    assert_eq!(run_source("mem-ops", source), "4\n4\n0\n4\n-1\n1\n90\n");

    let (code, _stdout, stderr) = run_output(
        "mem-set-oob",
        "fn main() -> i64 {\n\
            let a: []u8 = arena_alloc(4);\n\
            print(mem_set(a, 1, 5));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn parse_i64_and_is_i64_handle_signs_min_and_invalid() {
    let source = "fn main() -> i64 {\n\
        print(is_i64(b\"42\"));\n\
        print(is_i64(b\"-12345\"));\n\
        print(is_i64(b\"+99\"));\n\
        print(is_i64(b\"\"));\n\
        print(is_i64(b\"-\"));\n\
        print(is_i64(b\"12a\"));\n\
        print(parse_i64(b\"0\"));\n\
        print(parse_i64(b\"42\"));\n\
        print(parse_i64(b\"-12345\"));\n\
        print(parse_i64(b\"+99\"));\n\
        print(parse_i64(b\"-9223372036854775808\"));\n\
        print(parse_i64(b\"bad\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("parse-i64", source),
        "1\n1\n1\n0\n0\n0\n0\n42\n-12345\n99\n-9223372036854775808\n0\n"
    );
}

#[test]
fn eprint_str_writes_to_stderr_without_touching_stdout() {
    let (code, stdout, stderr) = run_output(
        "eprint-str",
        "fn main() -> i64 {\n\
            print(1);\n\
            let n: i64 = eprint_str(b\"err-msg\\n\");\n\
            print(n);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "1\n8\n");
    assert_eq!(stderr, "err-msg\n");
}

#[test]
fn fs_write_read_exists_and_remove_round_trip() {
    let dir = std::env::temp_dir();
    let target = dir.join(format!("cairn-fs-test-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&target);
    let path_str = target.to_string_lossy().replace('\\', "/");
    let source = format!(
        "fn main() -> i64 {{\n\
            let p: []u8 = b\"{path_str}\";\n\
            print(fs_exists(p));\n\
            let missing: []u8 = fs_read(p);\n\
            print(slice_len(missing));\n\
            let wrote: i64 = fs_write(p, b\"hello-cairn!\");\n\
            print(wrote);\n\
            print(fs_exists(p));\n\
            let got: []u8 = fs_read(p);\n\
            print(slice_len(got));\n\
            print(mem_cmp(got, b\"hello-cairn!\", 12));\n\
            print(fs_remove(p));\n\
            print(fs_exists(p));\n\
            print(fs_remove(p));\n\
            return 0;\n\
        }}"
    );
    assert_eq!(
        run_source("fs-roundtrip", &source),
        "0\n0\n12\n1\n12\n0\n1\n0\n0\n"
    );
    let _ = std::fs::remove_file(&target);
}

#[test]
fn time_ms_and_sleep_ms_advance_monotonically() {
    let source = "fn main() -> i64 {\n\
        let t0: i64 = time_ms();\n\
        let s: i64 = sleep_ms(15);\n\
        let t1: i64 = time_ms();\n\
        print(t0 > 0);\n\
        print(s);\n\
        print(t1 >= t0);\n\
        print(sleep_ms(0));\n\
        return 0;\n\
    }";
    assert_eq!(run_source("time-sleep", source), "1\n15\n1\n0\n");
}

#[test]
fn fs_mkdir_rename_rmdir_and_slice_eq_work() {
    let dir = std::env::temp_dir().join(format!("cairn-dir-test-{}", std::process::id()));
    let f1 = dir.join("a.txt");
    let f2 = dir.join("b.txt");
    let _ = std::fs::remove_file(&f1);
    let _ = std::fs::remove_file(&f2);
    let _ = std::fs::remove_dir(&dir);
    let d_str = dir.to_string_lossy().replace('\\', "/");
    let f1_str = f1.to_string_lossy().replace('\\', "/");
    let f2_str = f2.to_string_lossy().replace('\\', "/");
    let source = format!(
        "fn main() -> i64 {{\n\
            let d: []u8 = b\"{d_str}\";\n\
            let f1: []u8 = b\"{f1_str}\";\n\
            let f2: []u8 = b\"{f2_str}\";\n\
            print(fs_mkdir(d));\n\
            print(fs_write(f1, b\"wave5\"));\n\
            print(fs_rename(f1, f2));\n\
            print(fs_exists(f1));\n\
            print(fs_exists(f2));\n\
            let got: []u8 = fs_read(f2);\n\
            print(slice_eq(got, b\"wave5\"));\n\
            print(slice_eq(got, b\"wave4\"));\n\
            print(slice_eq(got, b\"wave55\"));\n\
            print(fs_remove(f2));\n\
            print(fs_rmdir(d));\n\
            print(fs_exists(d));\n\
            return 0;\n\
        }}"
    );
    assert_eq!(
        run_source("fs-dir-rename", &source),
        "1\n5\n1\n0\n1\n1\n0\n0\n1\n1\n0\n"
    );
    let _ = std::fs::remove_file(&f1);
    let _ = std::fs::remove_file(&f2);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn env_get_and_rand_u64_work() {
    let source = "fn main() -> i64 {\n\
        let missing: []u8 = env_get(b\"CAIRN_DEFINITELY_MISSING_VAR_987654\");\n\
        print(slice_len(missing));\n\
        let path_var: []u8 = env_get(b\"PATH\");\n\
        print(slice_len(path_var) > 0);\n\
        let r1: i64 = rand_u64();\n\
        let r2: i64 = rand_u64();\n\
        print(r1 != r2);\n\
        return 0;\n\
    }";
    assert_eq!(run_source("env-rand", source), "0\n1\n1\n");
}

#[test]
fn fs_cwd_chdir_and_env_set_work() {
    let dir = std::env::temp_dir().join(format!("cairn-cwd-test-{}", std::process::id()));
    let _ = std::fs::remove_dir(&dir);
    let d_str = dir.to_string_lossy().replace('\\', "/");
    let source = format!(
        "fn main() -> i64 {{\n\
            let orig: []u8 = fs_cwd();\n\
            print(slice_len(orig) > 0);\n\
            print(fs_mkdir(b\"{d_str}\"));\n\
            print(fs_chdir(b\"{d_str}\"));\n\
            let cur: []u8 = fs_cwd();\n\
            print(bytes_find(cur, b\"cairn-cwd-test-\") >= 0);\n\
            print(fs_chdir(orig));\n\
            print(fs_rmdir(b\"{d_str}\"));\n\
            print(env_set(b\"CAIRN_WAVE6_VAR\", b\"ok123\"));\n\
            let v: []u8 = env_get(b\"CAIRN_WAVE6_VAR\");\n\
            print(slice_eq(v, b\"ok123\"));\n\
            return 0;\n\
        }}"
    );
    assert_eq!(run_source("cwd-env-set", &source), "1\n1\n1\n1\n1\n1\n1\n1\n");
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn buf_push_str_bytes_find_and_bytes_trim_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_str(b, b\"  hello\");\n\
        b = buf_push_str(b, b\" world!\\t\\n\");\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        let t: []u8 = bytes_trim(v);\n\
        print(slice_eq(t, b\"hello world!\"));\n\
        print(bytes_find(t, b\"world\"));\n\
        print(bytes_find(t, b\"xyz\"));\n\
        print(bytes_find(t, b\"\"));\n\
        print(slice_len(bytes_trim(b\"   \\t\\n  \")));\n\
        return 0;\n\
    }";
    assert_eq!(run_source("buf-bytes-ops", source), "16\n1\n6\n-1\n0\n0\n");
}

#[test]
fn buf_push_i64_and_bytes_prefix_suffix_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_i64(b, 0);\n\
        b = buf_push_str(b, b\",\");\n\
        b = buf_push_i64(b, 42);\n\
        b = buf_push_str(b, b\",\");\n\
        b = buf_push_i64(b, -12345);\n\
        b = buf_push_str(b, b\",\");\n\
        b = buf_push_i64(b, -9223372036854775807 - 1);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_eq(v, b\"0,42,-12345,-9223372036854775808\"));\n\
        print(bytes_starts_with(v, b\"0,42\"));\n\
        print(bytes_starts_with(v, b\"42\"));\n\
        print(bytes_ends_with(v, b\"5808\"));\n\
        print(bytes_ends_with(v, b\"5809\"));\n\
        print(bytes_starts_with(b\"hi\", b\"hello\"));\n\
        print(bytes_ends_with(b\"hi\", b\"hello\"));\n\
        return 0;\n\
    }";
    assert_eq!(run_source("buf-i64-prefix", source), "1\n1\n0\n1\n0\n0\n0\n");
}

#[test]
fn fs_append_fs_size_and_proc_run_work() {
    let target = std::env::temp_dir().join(format!("cairn-append-test-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&target);
    let p_str = target.to_string_lossy().replace('\\', "/");
    let source = format!(
        "fn main() -> i64 {{\n\
            let p: []u8 = b\"{p_str}\";\n\
            print(fs_size(p));\n\
            print(fs_append(p, b\"abc\"));\n\
            print(fs_append(p, b\"defg\"));\n\
            print(fs_size(p));\n\
            let got: []u8 = fs_read(p);\n\
            print(slice_eq(got, b\"abcdefg\"));\n\
            print(fs_remove(p));\n\
            print(proc_run(b\"cmd /c exit 0\"));\n\
            print(proc_run(b\"cmd /c exit 7\"));\n\
            return 0;\n\
        }}"
    );
    assert_eq!(
        run_source("fs-append-proc", &source),
        "-1\n3\n4\n7\n1\n1\n0\n7\n"
    );
    let _ = std::fs::remove_file(&target);
}

#[test]
fn epoch_ms_buf_push_hex_case_and_bytes_chr_work() {
    let source = "fn main() -> i64 {\n\
        let now: i64 = epoch_ms();\n\
        print(now > 1577836800000);\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_hex(b, 0);\n\
        b = buf_push_str(b, b\",\");\n\
        b = buf_push_hex(b, 255);\n\
        b = buf_push_str(b, b\",\");\n\
        b = buf_push_hex(b, -1);\n\
        print(slice_eq(buf_view(b), b\"0,ff,ffffffffffffffff\"));\n\
        let lo: []u8 = bytes_to_lower(b\"HeLLo-123!\");\n\
        let hi: []u8 = bytes_to_upper(b\"HeLLo-123!\");\n\
        print(slice_eq(lo, b\"hello-123!\"));\n\
        print(slice_eq(hi, b\"HELLO-123!\"));\n\
        print(bytes_chr(b\"abacaba\", 98));\n\
        print(bytes_rchr(b\"abacaba\", 98));\n\
        print(bytes_chr(b\"abacaba\", 122));\n\
        print(bytes_rchr(b\"abacaba\", 122));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("epoch-hex-case-chr", source),
        "1\n1\n1\n1\n1\n5\n-1\n-1\n"
    );
}

#[test]
fn hash_fnv64_map_iter_bytes_sub_concat_and_print_bytes_work() {
    let source = "fn main() -> i64 {\n\
        print(hash_fnv64(b\"\") == -3750763034362895579);\n\
        print(hash_fnv64(b\"hello\") == hash_fnv64(b\"hello\"));\n\
        print(hash_fnv64(b\"hello\") != hash_fnv64(b\"world\"));\n\
        var m: Map = map_new(4);\n\
        m = map_set(m, 10, 100);\n\
        m = map_set(m, 20, 200);\n\
        var sum_k: i64 = 0;\n\
        var sum_v: i64 = 0;\n\
        for i in 0..map_len(m) {\n\
            sum_k = sum_k + map_key_at(m, i);\n\
            sum_v = sum_v + map_val_at(m, i);\n\
        }\n\
        print(sum_k);\n\
        print(sum_v);\n\
        let sub: []u8 = bytes_sub(b\"abcdef\", 2, 3);\n\
        print(slice_eq(sub, b\"cde\"));\n\
        let joined: []u8 = bytes_concat(b\"foo-\", sub);\n\
        print(print_bytes(joined));\n\
        print_char(10);\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave9-stdlib", source),
        "1\n1\n1\n30\n300\n1\nfoo-cde7\n\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-sub-oob",
        "fn main() -> i64 {\n\
            let bad: []u8 = bytes_sub(b\"abc\", 2, 5);\n\
            print(slice_len(bad));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn fs_is_dir_proc_pid_parse_hex_bytes_count_and_bytes_replace_work() {
    let source = "fn main() -> i64 {\n\
        let dir: []u8 = b\"cairn_w10_dir_test\";\n\
        let file: []u8 = b\"cairn_w10_dir_test/f.txt\";\n\
        fs_remove(file);\n\
        fs_rmdir(dir);\n\
        print(fs_is_dir(dir));\n\
        fs_mkdir(dir);\n\
        print(fs_is_dir(dir));\n\
        fs_write(file, b\"hi\");\n\
        print(fs_is_dir(file));\n\
        fs_remove(file);\n\
        fs_rmdir(dir);\n\
        let pid: i64 = proc_pid();\n\
        print(pid > 0);\n\
        print(pid == proc_pid());\n\
        print(parse_hex(b\"0xFF\"));\n\
        print(parse_hex(b\"0X1a2B\"));\n\
        print(parse_hex(b\"deadbeef\"));\n\
        print(parse_hex(b\"\") + parse_hex(b\"0x\") + parse_hex(b\"zz\"));\n\
        print(is_hex(b\"0xFF\") * 1000 + is_hex(b\"0x\") * 100 + is_hex(b\"\") * 10 + is_hex(b\"1g\"));\n\
        print(bytes_count(b\"banana\", b\"an\"));\n\
        print(bytes_count(b\"aaaa\", b\"aa\"));\n\
        print(bytes_count(b\"abc\", b\"\") + bytes_count(b\"abc\", b\"z\"));\n\
        print(slice_eq(bytes_replace(b\"foo bar foo\", b\"foo\", b\"quux\"), b\"quux bar quux\"));\n\
        print(slice_eq(bytes_replace(b\"a--b--c\", b\"--\", b\":\"), b\"a:b:c\"));\n\
        print(slice_eq(bytes_replace(b\"hello\", b\"z\", b\"x\"), b\"hello\"));\n\
        print(slice_eq(bytes_replace(b\"abc\", b\"\", b\"x\"), b\"abc\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave10-stdlib", source),
        "0\n1\n0\n1\n1\n255\n6699\n3735928559\n0\n1000\n2\n2\n0\n1\n1\n1\n1\n"
    );
}

#[test]
fn map_set_small_keys_and_wave11_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var m: Map = map_new(8);\n\
        for k in 0..8 {\n\
            m = map_set(m, k, k * 10 + 1);\n\
        }\n\
        print(map_len(m));\n\
        print(map_get(m, 0));\n\
        print(map_get(m, 7));\n\
        print(slice_eq(bytes_repeat(b\"ab\", 3), b\"ababab\"));\n\
        print(slice_len(bytes_repeat(b\"ab\", 0)) + slice_len(bytes_repeat(b\"ab\", -2)) + slice_len(bytes_repeat(b\"\", 5)));\n\
        print(slice_eq(bytes_reverse(b\"abcdef\"), b\"fedcba\"));\n\
        print(slice_len(bytes_reverse(b\"\")));\n\
        print(bytes_cmp(b\"abc\", b\"abc\"));\n\
        print(bytes_cmp(b\"abc\", b\"abd\"));\n\
        print(bytes_cmp(b\"abd\", b\"abc\"));\n\
        print(bytes_cmp(b\"ab\", b\"abc\"));\n\
        print(bytes_cmp(b\"abc\", b\"ab\"));\n\
        let dir: []u8 = b\"cairn_w11_test_dir\";\n\
        let src: []u8 = b\"cairn_w11_test_dir/a.txt\";\n\
        let dst: []u8 = b\"cairn_w11_test_dir/b.txt\";\n\
        fs_remove(src);\n\
        fs_remove(dst);\n\
        fs_rmdir(dir);\n\
        fs_mkdir(dir);\n\
        fs_write(src, b\"hello copy\");\n\
        print(fs_is_file(dir));\n\
        print(fs_is_file(src));\n\
        print(fs_copy(src, dst));\n\
        print(fs_is_file(dst));\n\
        print(slice_eq(fs_read(dst), b\"hello copy\"));\n\
        print(fs_copy(b\"cairn_w11_no_such_file\", dst));\n\
        fs_remove(src);\n\
        fs_remove(dst);\n\
        fs_rmdir(dir);\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave11-stdlib", source),
        "8\n1\n71\n1\n0\n1\n0\n0\n-1\n1\n-1\n1\n0\n1\n1\n1\n1\n0\n"
    );

    // Verify stdin_read_all with piped input
    let folder = scratch("wave11-stdin");
    let src_path = folder.join("stdin_test.crn");
    let exe_path = folder.join(if cfg!(windows) { "stdin_test.exe" } else { "stdin_test" });
    std::fs::write(
        &src_path,
        "fn main() -> i64 {\n\
            let data: []u8 = stdin_read_all();\n\
            print(slice_len(data));\n\
            print(slice_eq(data, b\"hello\\nworld!\"));\n\
            return 0;\n\
        }",
    )
    .unwrap();
    let build = std::process::Command::new(binary())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&exe_path)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut child = std::process::Command::new(&exe_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child.stdin.as_mut().unwrap().write_all(b"hello\nworld!").unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "12\n1\n");
}

#[test]
fn wave12_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_eq_ignore_case(b\"Hello, World!\", b\"hELLo, wORld!\"));\n\
        print(bytes_eq_ignore_case(b\"abc\", b\"abd\"));\n\
        print(bytes_eq_ignore_case(b\"ab\", b\"abc\"));\n\
        env_set(b\"CAIRN_W12_VAR\", b\"ok\");\n\
        print(slice_eq(env_get(b\"CAIRN_W12_VAR\"), b\"ok\"));\n\
        print(env_unset(b\"CAIRN_W12_VAR\"));\n\
        print(slice_len(env_get(b\"CAIRN_W12_VAR\")));\n\
        let td: []u8 = fs_temp_dir();\n\
        print(slice_len(td) > 0);\n\
        print(fs_is_dir(td));\n\
        print(parse_f64(b\"3.25\") == 3.25);\n\
        print(parse_f64(b\"-12.5\") == -12.5);\n\
        print(parse_f64(b\"42\") == 42.0);\n\
        print(parse_f64(b\".5\") == 0.5);\n\
        print(parse_f64(b\"bad\") == 0.0);\n\
        print(is_f64(b\"-3.14\") * 1000 + is_f64(b\"42\") * 100 + is_f64(b\".5\") * 10 + is_f64(b\"1.2.3\"));\n\
        print(is_f64(b\"\") + is_f64(b\".\") + is_f64(b\"-\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave12-stdlib", source),
        "1\n0\n0\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1110\n0\n"
    );

    // Verify stdin_read_line with piped multi-line CRLF/LF/EOF input
    let folder = scratch("wave12-readline");
    let src_path = folder.join("readline_test.crn");
    let exe_path = folder.join(if cfg!(windows) { "readline_test.exe" } else { "readline_test" });
    std::fs::write(
        &src_path,
        "fn main() -> i64 {\n\
            let l1: []u8 = stdin_read_line();\n\
            let l2: []u8 = stdin_read_line();\n\
            let l3: []u8 = stdin_read_line();\n\
            let l4: []u8 = stdin_read_line();\n\
            print(slice_eq(l1, b\"first line\"));\n\
            print(slice_eq(l2, b\"second line\"));\n\
            print(slice_eq(l3, b\"third\"));\n\
            print(slice_len(l4));\n\
            return 0;\n\
        }",
    )
    .unwrap();
    let build = std::process::Command::new(binary())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&exe_path)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut child = std::process::Command::new(&exe_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"first line\r\nsecond line\nthird")
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1\n1\n1\n0\n");
}

#[test]
fn wave13_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(bytes_trim_left(b\"  \\t\\nhi  \"), b\"hi  \"));\n\
        print(slice_eq(bytes_trim_right(b\"  hi  \\t\\n\"), b\"  hi\"));\n\
        print(slice_len(bytes_trim_left(b\"   \")) + slice_len(bytes_trim_right(b\"   \")));\n\
        print(bytes_contains(b\"hello world\", b\"world\"));\n\
        print(bytes_contains(b\"hello world\", b\"xyz\"));\n\
        print(bytes_contains(b\"hello\", b\"\"));\n\
        print(bytes_rfind(b\"ab-cd-ab-ef\", b\"ab\"));\n\
        print(bytes_rfind(b\"ab-cd-ab-ef\", b\"zz\"));\n\
        print(bytes_rfind(b\"hello\", b\"\"));\n\
        var ok: i64 = 1;\n\
        for i in 0..32 {\n\
            let r: i64 = rand_range(10, 20);\n\
            if r < 10 || r >= 20 {\n\
                ok = 0;\n\
            }\n\
        }\n\
        print(ok);\n\
        print(rand_range(42, 42));\n\
        print(rand_range(42, 10));\n\
        let f: []u8 = b\"cairn_w13_mtime_test.txt\";\n\
        fs_write(f, b\"mtime\");\n\
        let mt: i64 = fs_mtime(f);\n\
        print(mt > 1700000000);\n\
        fs_remove(f);\n\
        print(fs_mtime(f));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave13-stdlib", source),
        "1\n1\n0\n1\n0\n1\n6\n-1\n5\n1\n42\n42\n1\n-1\n"
    );
}

#[test]
fn wave14_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_is_ascii(b\"Hello, 123!\"));\n\
        print(bytes_is_ascii(b\"\"));\n\
        var nb: Buf = buf_new(4);\n\
        nb = buf_push(nb, 65);\n\
        nb = buf_push(nb, 200);\n\
        print(bytes_is_ascii(buf_view(nb)));\n\
        print(hash_crc32(b\"123456789\"));\n\
        print(hash_crc32(b\"\"));\n\
        print(slice_eq(bytes_pad_left(b\"42\", 5, 48), b\"00042\"));\n\
        print(slice_eq(bytes_pad_right(b\"hi\", 5, 46), b\"hi...\"));\n\
        print(slice_eq(bytes_pad_left(b\"long\", 2, 48), b\"long\"));\n\
        print(slice_eq(bytes_pad_right(b\"long\", 2, 46), b\"long\"));\n\
        var fb: Buf = buf_new(32);\n\
        fb = buf_push_f64(fb, 3.14159, 2);\n\
        print(slice_eq(buf_view(fb), b\"3.14\"));\n\
        fb = buf_clear(fb);\n\
        fb = buf_push_f64(fb, -12.5, 3);\n\
        print(slice_eq(buf_view(fb), b\"-12.500\"));\n\
        fb = buf_clear(fb);\n\
        fb = buf_push_f64(fb, 42.0, 0);\n\
        print(slice_eq(buf_view(fb), b\"42\"));\n\
        let z: f64 = 0.0;\n\
        fb = buf_clear(fb);\n\
        fb = buf_push_f64(fb, z / z, 2);\n\
        print(slice_eq(buf_view(fb), b\"nan\"));\n\
        fb = buf_clear(fb);\n\
        fb = buf_push_f64(fb, 1.0 / z, 2);\n\
        print(slice_eq(buf_view(fb), b\"inf\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave14-stdlib", source),
        "1\n1\n0\n3421780262\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n"
    );

    // Verify arg_slice with real CLI arguments
    let folder = scratch("wave14-args");
    let src_path = folder.join("args_test.crn");
    let exe_path = folder.join(if cfg!(windows) { "args_test.exe" } else { "args_test" });
    std::fs::write(
        &src_path,
        "fn main() -> i64 {\n\
            print(slice_eq(arg_slice(1), b\"alpha\"));\n\
            print(slice_eq(arg_slice(2), b\"beta-42\"));\n\
            print(slice_len(arg_slice(99)));\n\
            print(slice_len(arg_slice(-1)));\n\
            return 0;\n\
        }",
    )
    .unwrap();
    let build = std::process::Command::new(binary())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&exe_path)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let out = std::process::Command::new(&exe_path)
        .args(["alpha", "beta-42"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1\n1\n0\n0\n");
}

#[test]
fn wave15_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(hex_encode(b\"Hi!\"), b\"486921\"));\n\
        print(slice_len(hex_encode(b\"\")));\n\
        print(slice_eq(hex_decode(b\"486921\"), b\"Hi!\"));\n\
        print(slice_eq(hex_decode(b\"4A6b\"), b\"Jk\"));\n\
        print(slice_len(hex_decode(b\"abc\")) + slice_len(hex_decode(b\"zz\")));\n\
        print(slice_len(base64_encode(b\"\")));\n\
        print(slice_eq(base64_encode(b\"f\"), b\"Zg==\"));\n\
        print(slice_eq(base64_encode(b\"fo\"), b\"Zm8=\"));\n\
        print(slice_eq(base64_encode(b\"foo\"), b\"Zm9v\"));\n\
        print(slice_eq(base64_encode(b\"foobar\"), b\"Zm9vYmFy\"));\n\
        print(slice_eq(base64_decode(b\"Zg==\"), b\"f\"));\n\
        print(slice_eq(base64_decode(b\"Zm8=\"), b\"fo\"));\n\
        print(slice_eq(base64_decode(b\"Zm9v\"), b\"foo\"));\n\
        print(slice_eq(base64_decode(b\"Zm9vYmFy\"), b\"foobar\"));\n\
        print(slice_len(base64_decode(b\"abc\")) + slice_len(base64_decode(b\"!!!!\")));\n\
        print(slice_eq(path_join(b\"dir\", b\"file.txt\"), b\"dir/file.txt\"));\n\
        print(slice_eq(path_join(b\"dir/\", b\"file.txt\"), b\"dir/file.txt\"));\n\
        print(slice_eq(path_join(b\"dir\", b\"/file.txt\"), b\"dir/file.txt\"));\n\
        print(slice_eq(path_join(b\"\", b\"file.txt\"), b\"file.txt\"));\n\
        print(slice_eq(path_join(b\"dir\", b\"\"), b\"dir\"));\n\
        print(slice_eq(path_ext(b\"a/b/archive.tar.gz\"), b\"gz\"));\n\
        print(slice_eq(path_ext(b\"foo.crn\"), b\"crn\"));\n\
        print(slice_len(path_ext(b\"a.b/readme\")) + slice_len(path_ext(b\".gitignore\")) + slice_len(path_ext(b\"dir/.env\")));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave15-stdlib", source),
        "1\n0\n1\n1\n0\n0\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n0\n"
    );
}

#[test]
fn wave16_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(path_basename(b\"a/b/file.txt\"), b\"file.txt\"));\n\
        print(slice_eq(path_basename(b\"a/b/\"), b\"b\"));\n\
        print(slice_eq(path_basename(b\"file.txt\"), b\"file.txt\"));\n\
        print(slice_len(path_basename(b\"/\")));\n\
        print(slice_eq(path_dirname(b\"a/b/file.txt\"), b\"a/b\"));\n\
        print(slice_eq(path_dirname(b\"a/b/\"), b\"a\"));\n\
        print(slice_len(path_dirname(b\"file.txt\")));\n\
        print(slice_eq(path_stem(b\"a/b/archive.tar.gz\"), b\"archive.tar\"));\n\
        print(slice_eq(path_stem(b\"foo.crn\"), b\"foo\"));\n\
        print(slice_eq(path_stem(b\".gitignore\"), b\".gitignore\"));\n\
        print(slice_eq(path_stem(b\"dir/.env\"), b\".env\"));\n\
        print(slice_eq(bytes_strip_prefix(b\"https://cairn.dev\", b\"https://\"), b\"cairn.dev\"));\n\
        print(slice_eq(bytes_strip_prefix(b\"cairn.dev\", b\"https://\"), b\"cairn.dev\"));\n\
        print(slice_eq(bytes_strip_suffix(b\"hello.crn\", b\".crn\"), b\"hello\"));\n\
        print(slice_eq(bytes_strip_suffix(b\"hello.rs\", b\".crn\"), b\"hello.rs\"));\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_str(b, b\"[\");\n\
        b = buf_push_repeat(b, 61, 6);\n\
        b = buf_push_repeat(b, 42, 0);\n\
        b = buf_push_repeat(b, 42, -3);\n\
        b = buf_push_str(b, b\"]\");\n\
        print(slice_eq(buf_view(b), b\"[======]\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave16-stdlib", source),
        "1\n1\n1\n0\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n"
    );
}

#[test]
fn wave17_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(url_encode(b\"hello world! a-z_0.9~\"), b\"hello%20world%21%20a-z_0.9~\"));\n\
        print(slice_len(url_encode(b\"\")));\n\
        print(slice_eq(url_decode(b\"hello%20world%21%20a-z_0.9~\"), b\"hello world! a-z_0.9~\"));\n\
        print(slice_eq(url_decode(b\"%61%62%63\"), b\"abc\"));\n\
        print(slice_len(url_decode(b\"bad%2\")) + slice_len(url_decode(b\"bad%zz\")));\n\
        print(slice_eq(bytes_before(b\"key=val=extra\", b\"=\"), b\"key\"));\n\
        print(slice_eq(bytes_after(b\"key=val=extra\", b\"=\"), b\"val=extra\"));\n\
        print(slice_eq(bytes_before(b\"nosep\", b\"=\"), b\"nosep\"));\n\
        print(slice_len(bytes_after(b\"nosep\", b\"=\")));\n\
        print(slice_eq(bytes_before(b\"a::b::c\", b\"::\"), b\"a\"));\n\
        print(slice_eq(bytes_after(b\"a::b::c\", b\"::\"), b\"b::c\"));\n\
        var b: Buf = buf_new(16);\n\
        b = buf_push_str(b, b\"abcdef\");\n\
        b = buf_pop(b);\n\
        print(slice_eq(buf_view(b), b\"abcde\"));\n\
        b = buf_truncate(b, 3);\n\
        print(slice_eq(buf_view(b), b\"abc\"));\n\
        b = buf_truncate(b, 10);\n\
        print(slice_eq(buf_view(b), b\"abc\"));\n\
        b = buf_truncate(b, -5);\n\
        print(buf_len(b));\n\
        b = buf_pop(b);\n\
        print(buf_len(b));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave17-stdlib", source),
        "1\n0\n1\n1\n0\n1\n1\n1\n0\n1\n1\n1\n1\n1\n0\n0\n"
    );
}

#[test]
fn wave18_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(bytes_before_last(b\"a::b::c\", b\"::\"), b\"a::b\"));\n\
        print(slice_eq(bytes_after_last(b\"a::b::c\", b\"::\"), b\"c\"));\n\
        print(slice_eq(bytes_before_last(b\"nosep\", b\"::\"), b\"nosep\"));\n\
        print(slice_len(bytes_after_last(b\"nosep\", b\"::\")));\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_u32_le(b, 305419896);\n\
        b = buf_push_i64_le(b, -1234567890123456);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        print(bytes_read_u32_le(v, 0));\n\
        print(bytes_read_i64_le(v, 4));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave18-stdlib", source),
        "1\n1\n1\n0\n12\n305419896\n-1234567890123456\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-read-u32-oob",
        "fn main() -> i64 {\n\
            print(bytes_read_u32_le(b\"abc\", 0));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave19_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_u16_le(b, 4660);\n\
        b = buf_push_u32_be(b, 305419896);\n\
        b = buf_push_i64_be(b, -1234567890123456);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 0, 6)), b\"341212345678\"));\n\
        print(bytes_read_u16_le(v, 0));\n\
        print(bytes_read_u32_be(v, 2));\n\
        print(bytes_read_i64_be(v, 6));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave19-stdlib", source),
        "14\n1\n4660\n305419896\n-1234567890123456\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-read-u16-oob",
        "fn main() -> i64 {\n\
            print(bytes_read_u16_le(b\"x\", 0));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave20_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_u16_be(b, 4660);\n\
        b = buf_push_f64_le(b, 1.5);\n\
        b = buf_push_f64_le(b, -2.25);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 0, 2)), b\"1234\"));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 2, 8)), b\"000000000000f83f\"));\n\
        print(bytes_read_u16_be(v, 0));\n\
        print(f64_bits(bytes_read_f64_le(v, 2)) == f64_bits(1.5));\n\
        print(f64_bits(bytes_read_f64_le(v, 10)) == f64_bits(-2.25));\n\
        print((bytes_read_f64_le(v, 10) * 4.0) as i64);\n\
        var w: Buf = buf_new(16);\n\
        w = buf_push_repeat(w, 0, 16);\n\
        let s: []u8 = buf_view(w);\n\
        print(bytes_write_u32_le(s, 4, 305419896));\n\
        print(bytes_write_i64_le(s, 8, -1234567890123456));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 4, 4)), b\"78563412\"));\n\
        print(bytes_read_u32_le(s, 4));\n\
        print(bytes_read_i64_le(s, 8));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave20-stdlib", source),
        "18\n1\n1\n4660\n1\n1\n-9\n4\n8\n1\n305419896\n-1234567890123456\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-read-u16-be-oob",
        "fn main() -> i64 {\n\
            print(bytes_read_u16_be(b\"x\", 0));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-u32-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_u32_le(b\"x\", 0, 7));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-i64-offset-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_i64_le(b\"12345678\", 1, 9));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave21_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_f64_be(b, 1.5);\n\
        b = buf_push_f64_be(b, -2.25);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        print(slice_eq(hex_encode(v), b\"3ff8000000000000c002000000000000\"));\n\
        print(f64_bits(bytes_read_f64_be(v, 0)) == f64_bits(1.5));\n\
        print((bytes_read_f64_be(v, 8) * 4.0) as i64);\n\
        var w: Buf = buf_new(16);\n\
        w = buf_push_repeat(w, 0, 16);\n\
        let s: []u8 = buf_view(w);\n\
        print(bytes_write_u16_le(s, 0, 4660));\n\
        print(bytes_write_u16_be(s, 2, 4660));\n\
        print(bytes_write_u32_be(s, 4, 305419896));\n\
        print(bytes_write_i64_be(s, 8, -1234567890123456));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 0, 4)), b\"34121234\"));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 4, 4)), b\"12345678\"));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 8, 8)), b\"fffb9d2ac3754540\"));\n\
        print(bytes_read_u16_le(s, 0));\n\
        print(bytes_read_u16_be(s, 2));\n\
        print(bytes_read_u32_be(s, 4));\n\
        print(bytes_read_i64_be(s, 8));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave21-stdlib", source),
        "16\n1\n1\n-9\n2\n2\n4\n8\n1\n1\n1\n4660\n4660\n305419896\n-1234567890123456\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-write-u16-le-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_u16_le(b\"x\", 0, 7));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-u32-be-offset-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_u32_be(b\"1234\", 1, 9));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-i64-be-negative-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_i64_be(b\"12345678\", -1, 9));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-read-f64-be-oob",
        "fn main() -> i64 {\n\
            print((bytes_read_f64_be(b\"1234\", 0) * 2.0) as i64);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave22_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var w: Buf = buf_new(16);\n\
        w = buf_push_repeat(w, 0, 16);\n\
        let s: []u8 = buf_view(w);\n\
        print(bytes_write_f64_le(s, 0, 1.5));\n\
        print(bytes_write_f64_be(s, 8, -2.25));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 0, 8)), b\"000000000000f83f\"));\n\
        print(slice_eq(hex_encode(bytes_sub(s, 8, 8)), b\"c002000000000000\"));\n\
        print(f64_bits(bytes_read_f64_le(s, 0)) == f64_bits(1.5));\n\
        print(f64_bits(bytes_read_f64_be(s, 8)) == f64_bits(-2.25));\n\
        var u: Buf = buf_new(8);\n\
        u = buf_push_repeat(u, 0, 8);\n\
        u = buf_set_u16_le(u, 0, 4660);\n\
        u = buf_set_u16_be(u, 2, 4660);\n\
        u = buf_set_u32_le(u, 4, 305419896);\n\
        let v: []u8 = buf_view(u);\n\
        print(buf_len(u));\n\
        print(slice_eq(hex_encode(v), b\"3412123478563412\"));\n\
        print(bytes_read_u16_le(v, 0));\n\
        print(bytes_read_u16_be(v, 2));\n\
        print(bytes_read_u32_le(v, 4));\n\
        u = buf_set_u32_be(u, 4, 305419896);\n\
        print(slice_eq(hex_encode(buf_view(u)), b\"3412123412345678\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave22-stdlib", source),
        "8\n8\n1\n1\n1\n1\n8\n1\n4660\n4660\n305419896\n1\n"
    );

    let (code, _stdout, stderr) = run_output(
        "buf-set-u16-le-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(1);\n\
            b = buf_push(b, 0);\n\
            b = buf_set_u16_le(b, 0, 7);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-u32-be-negative-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(8);\n\
            b = buf_push_repeat(b, 0, 8);\n\
            b = buf_set_u32_be(b, -1, 9);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-f64-le-offset-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_f64_le(b\"12345678\", 1, 1.5));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-f64-be-short-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_f64_be(b\"1234\", 0, 1.5));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave23_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(4);\n\
        b = buf_push_f32_le(b, 1.5);\n\
        b = buf_push_f32_le(b, -2.25);\n\
        b = buf_push_f32_be(b, 1.5);\n\
        let v: []u8 = buf_view(b);\n\
        print(slice_len(v));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 0, 4)), b\"0000c03f\"));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 4, 4)), b\"000010c0\"));\n\
        print(slice_eq(hex_encode(bytes_sub(v, 8, 4)), b\"3fc00000\"));\n\
        print(f64_bits(bytes_read_f32_le(v, 0)) == f64_bits(1.5));\n\
        print((bytes_read_f32_le(v, 4) * 4.0) as i64);\n\
        print(f64_bits(bytes_read_f32_be(v, 8)) == f64_bits(1.5));\n\
        var r: Buf = buf_new(4);\n\
        r = buf_push_f32_le(r, 0.1);\n\
        let rv: []u8 = buf_view(r);\n\
        print((bytes_read_f32_le(rv, 0) - 0.1) < 0.0000001);\n\
        print((bytes_read_f32_le(rv, 0) - 0.1) > 0.0);\n\
        var w: Buf = buf_new(8);\n\
        w = buf_push_repeat(w, 0, 8);\n\
        let s: []u8 = buf_view(w);\n\
        print(bytes_write_f32_le(s, 0, 1.5));\n\
        print(bytes_write_f32_be(s, 4, -2.25));\n\
        print(slice_eq(hex_encode(s), b\"0000c03fc0100000\"));\n\
        print(f64_bits(bytes_read_f32_le(s, 0)) == f64_bits(1.5));\n\
        print((bytes_read_f32_be(s, 4) * 4.0) as i64);\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave23-stdlib", source),
        "12\n1\n1\n1\n1\n-9\n1\n1\n1\n4\n4\n1\n1\n-9\n"
    );

    let (code, _stdout, stderr) = run_output(
        "bytes-read-f32-le-oob",
        "fn main() -> i64 {\n\
            print((bytes_read_f32_le(b\"abc\", 0) * 2.0) as i64);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-read-f32-be-offset-oob",
        "fn main() -> i64 {\n\
            print((bytes_read_f32_be(b\"1234\", 1) * 2.0) as i64);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-f32-le-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_f32_le(b\"123\", 0, 1.5));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "bytes-write-f32-be-offset-oob",
        "fn main() -> i64 {\n\
            print(bytes_write_f32_be(b\"1234\", 1, -2.25));\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave24_builtins_work() {
    let source = "fn main() -> i64 {\n\
        var b: Buf = buf_new(8);\n\
        b = buf_push_repeat(b, 0, 8);\n\
        b = buf_set_f32_le(b, 0, 1.5);\n\
        b = buf_set_f32_be(b, 4, -2.25);\n\
        let v: []u8 = buf_view(b);\n\
        print(buf_len(b));\n\
        print(slice_eq(hex_encode(v), b\"0000c03fc0100000\"));\n\
        print(f64_bits(bytes_read_f32_le(v, 0)) == f64_bits(1.5));\n\
        print((bytes_read_f32_be(v, 4) * 4.0) as i64);\n\
        var d: Buf = buf_new(16);\n\
        d = buf_push_repeat(d, 0, 16);\n\
        d = buf_set_f64_le(d, 0, 1.5);\n\
        d = buf_set_f64_be(d, 8, -2.25);\n\
        let dv: []u8 = buf_view(d);\n\
        print(slice_eq(hex_encode(dv), b\"000000000000f83fc002000000000000\"));\n\
        print(f64_bits(bytes_read_f64_le(dv, 0)) == f64_bits(1.5));\n\
        print((bytes_read_f64_be(dv, 8) * 4.0) as i64);\n\
        var u: Buf = buf_new(16);\n\
        u = buf_push_repeat(u, 0, 16);\n\
        u = buf_set_u64_le(u, 0, -1234567890123456);\n\
        u = buf_set_u64_be(u, 8, -1234567890123456);\n\
        let uv: []u8 = buf_view(u);\n\
        print(slice_eq(hex_encode(bytes_sub(uv, 0, 8)), b\"404575c32a9dfbff\"));\n\
        print(slice_eq(hex_encode(bytes_sub(uv, 8, 8)), b\"fffb9d2ac3754540\"));\n\
        print(bytes_read_i64_le(uv, 0));\n\
        print(bytes_read_i64_be(uv, 8));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave24-stdlib", source),
        "8\n1\n1\n-9\n1\n1\n-9\n1\n1\n-1234567890123456\n-1234567890123456\n"
    );

    let (code, _stdout, stderr) = run_output(
        "buf-set-f32-le-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(3);\n\
            b = buf_push_repeat(b, 0, 3);\n\
            b = buf_set_f32_le(b, 0, 1.5);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-f32-be-negative-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(8);\n\
            b = buf_push_repeat(b, 0, 8);\n\
            b = buf_set_f32_be(b, -1, 1.5);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-f64-le-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(4);\n\
            b = buf_push_repeat(b, 0, 4);\n\
            b = buf_set_f64_le(b, 0, 1.5);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-f64-be-offset-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(8);\n\
            b = buf_push_repeat(b, 0, 8);\n\
            b = buf_set_f64_be(b, 1, 1.5);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-u64-le-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(7);\n\
            b = buf_push_repeat(b, 0, 7);\n\
            b = buf_set_u64_le(b, 0, 9);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");

    let (code, _stdout, stderr) = run_output(
        "buf-set-u64-be-offset-oob",
        "fn main() -> i64 {\n\
            var b: Buf = buf_new(16);\n\
            b = buf_push_repeat(b, 0, 16);\n\
            b = buf_set_u64_be(b, 9, 9);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
}

#[test]
fn wave25_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_utf8_valid(b\"hello\"));\n\
        print(bytes_utf8_valid(b\"\"));\n\
        let e2a: [2]u8 = [195, 169];\n\
        let s2: []u8 = e2a[..];\n\
        print(bytes_utf8_valid(s2));\n\
        let e3a: [3]u8 = [226, 130, 172];\n\
        let s3: []u8 = e3a[..];\n\
        print(bytes_utf8_valid(s3));\n\
        let e4a: [4]u8 = [240, 159, 152, 128];\n\
        let s4: []u8 = e4a[..];\n\
        print(bytes_utf8_valid(s4));\n\
        let b1a: [1]u8 = [128];\n\
        let b1: []u8 = b1a[..];\n\
        print(bytes_utf8_valid(b1));\n\
        let b2a: [2]u8 = [192, 175];\n\
        let b2: []u8 = b2a[..];\n\
        print(bytes_utf8_valid(b2));\n\
        let b3a: [3]u8 = [237, 160, 128];\n\
        let b3: []u8 = b3a[..];\n\
        print(bytes_utf8_valid(b3));\n\
        let b4a: [4]u8 = [244, 144, 128, 128];\n\
        let b4: []u8 = b4a[..];\n\
        print(bytes_utf8_valid(b4));\n\
        let b5a: [1]u8 = [195];\n\
        let b5: []u8 = b5a[..];\n\
        print(bytes_utf8_valid(b5));\n\
        let b6a: [3]u8 = [224, 128, 128];\n\
        let b6: []u8 = b6a[..];\n\
        print(bytes_utf8_valid(b6));\n\
        let b7a: [4]u8 = [240, 128, 128, 128];\n\
        let b7: []u8 = b7a[..];\n\
        print(bytes_utf8_valid(b7));\n\
        print(bytes_utf8_len(b\"hello\"));\n\
        print(bytes_utf8_len(b\"\"));\n\
        print(bytes_utf8_len(s2));\n\
        print(bytes_utf8_len(s3));\n\
        print(bytes_utf8_len(s4));\n\
        print(bytes_utf8_len(b1));\n\
        print(bytes_utf8_codepoint_at(s2, 0));\n\
        print(bytes_utf8_codepoint_at(s3, 0));\n\
        print(bytes_utf8_codepoint_at(s4, 0));\n\
        print(bytes_utf8_codepoint_at(b\"a\", 0));\n\
        print(bytes_utf8_codepoint_at(b\"abc\", 3));\n\
        print(bytes_utf8_codepoint_at(b\"abc\", -1));\n\
        print(bytes_utf8_codepoint_at(b1, 0));\n\
        print(bytes_utf8_codepoint_at(s2, 1));\n\
        print(bytes_utf8_next(b\"abc\", 0));\n\
        print(bytes_utf8_next(b\"abc\", 2));\n\
        print(bytes_utf8_next(b\"abc\", 3));\n\
        print(bytes_utf8_next(b\"abc\", 5));\n\
        print(bytes_utf8_next(b\"abc\", -7));\n\
        print(bytes_utf8_next(s2, 0));\n\
        print(bytes_utf8_next(s3, 0));\n\
        print(bytes_utf8_next(s4, 0));\n\
        print(bytes_utf8_next(b1, 0));\n\
        print(bytes_utf8_byte_len(65));\n\
        print(bytes_utf8_byte_len(127));\n\
        print(bytes_utf8_byte_len(128));\n\
        print(bytes_utf8_byte_len(2047));\n\
        print(bytes_utf8_byte_len(2048));\n\
        print(bytes_utf8_byte_len(55295));\n\
        print(bytes_utf8_byte_len(55296));\n\
        print(bytes_utf8_byte_len(57343));\n\
        print(bytes_utf8_byte_len(57344));\n\
        print(bytes_utf8_byte_len(65535));\n\
        print(bytes_utf8_byte_len(65536));\n\
        print(bytes_utf8_byte_len(1114111));\n\
        print(bytes_utf8_byte_len(1114112));\n\
        print(bytes_utf8_byte_len(-1));\n\
        let enc1: []u8 = bytes_utf8_encode(65);\n\
        let enc2: []u8 = bytes_utf8_encode(233);\n\
        let enc3: []u8 = bytes_utf8_encode(8364);\n\
        let enc4: []u8 = bytes_utf8_encode(128512);\n\
        print(slice_eq(hex_encode(enc1), b\"41\"));\n\
        print(slice_eq(hex_encode(enc2), b\"c3a9\"));\n\
        print(slice_eq(hex_encode(enc3), b\"e282ac\"));\n\
        print(slice_eq(hex_encode(enc4), b\"f09f9880\"));\n\
        print(slice_len(bytes_utf8_encode(55296)));\n\
        print(slice_len(bytes_utf8_encode(1114112)));\n\
        print(slice_len(bytes_utf8_encode(-5)));\n\
        print(bytes_utf8_codepoint_at(enc3, 0));\n\
        print(bytes_utf8_len(b3));\n\
        print(bytes_utf8_len(b4));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave25-stdlib", source),
        "1\n1\n1\n1\n1\n0\n0\n0\n0\n0\n0\n0\n5\n0\n1\n1\n1\n-1\n233\n8364\n128512\n97\n-1\n-1\n-1\n-1\n1\n3\n3\n3\n0\n2\n3\n4\n1\n1\n1\n2\n2\n3\n3\n0\n0\n3\n3\n4\n4\n0\n0\n1\n1\n1\n1\n0\n0\n0\n8364\n-1\n-1\n"
    );
}

#[test]
fn wave26_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let odd: [1]u8 = [65];\n\
        let odds: []u8 = odd[..];\n\
        let le_h: [2]u8 = [61, 216];\n\
        let le_hs: []u8 = le_h[..];\n\
        let le_hb: [4]u8 = [61, 216, 65, 0];\n\
        let le_hbs: []u8 = le_hb[..];\n\
        let le_l: [2]u8 = [0, 222];\n\
        let le_ls: []u8 = le_l[..];\n\
        let le_p: [4]u8 = [61, 216, 0, 222];\n\
        let le_ps: []u8 = le_p[..];\n\
        let le_all: [10]u8 = [104, 0, 233, 0, 172, 32, 61, 216, 0, 222];\n\
        let le_all_s: []u8 = le_all[..];\n\
        let le_a: [2]u8 = [65, 0];\n\
        let le_a_s: []u8 = le_a[..];\n\
        let be_a: [2]u8 = [0, 65];\n\
        let be_a_s: []u8 = be_a[..];\n\
        let be_h: [2]u8 = [216, 61];\n\
        let be_h_s: []u8 = be_h[..];\n\
        let be_p: [4]u8 = [216, 61, 222, 0];\n\
        let be_p_s: []u8 = be_p[..];\n\
        let u_all: [10]u8 = [104, 195, 169, 226, 130, 172, 240, 159, 152, 128];\n\
        let u_all_s: []u8 = u_all[..];\n\
        let bad1: [1]u8 = [128];\n\
        let bad1_s: []u8 = bad1[..];\n\
        let bad2: [2]u8 = [192, 175];\n\
        let bad2_s: []u8 = bad2[..];\n\
        let bad3: [2]u8 = [226, 130];\n\
        let bad3_s: []u8 = bad3[..];\n\
        print(bytes_utf16le_valid(b\"\"));\n\
        print(bytes_utf16le_len(b\"\"));\n\
        print(bytes_utf16le_valid(odds));\n\
        print(bytes_utf16le_len(odds));\n\
        print(bytes_utf16le_valid(le_a_s));\n\
        print(bytes_utf16le_len(le_a_s));\n\
        print(bytes_utf16le_valid(le_all_s));\n\
        print(bytes_utf16le_len(le_all_s));\n\
        print(bytes_utf16le_valid(le_hs));\n\
        print(bytes_utf16le_len(le_hs));\n\
        print(bytes_utf16le_valid(le_hbs));\n\
        print(bytes_utf16le_valid(le_ls));\n\
        print(bytes_utf16le_valid(le_ps));\n\
        print(bytes_utf16le_len(le_ps));\n\
        print(bytes_utf16be_valid(be_a_s));\n\
        print(bytes_utf16be_len(be_a_s));\n\
        print(bytes_utf16be_valid(be_h_s));\n\
        print(bytes_utf16be_len(be_h_s));\n\
        print(bytes_utf16be_valid(be_p_s));\n\
        print(bytes_utf16be_len(be_p_s));\n\
        let dle: []u8 = bytes_utf16le_decode(le_all_s);\n\
        print(slice_len(dle));\n\
        print(slice_eq(hex_encode(dle), b\"68c3a9e282acf09f9880\"));\n\
        print(slice_eq(dle, u_all_s));\n\
        print(bytes_utf8_valid(dle));\n\
        let dle_p: []u8 = bytes_utf16le_decode(le_ps);\n\
        print(slice_eq(hex_encode(dle_p), b\"f09f9880\"));\n\
        print(slice_len(bytes_utf16le_decode(le_hs)));\n\
        print(slice_len(bytes_utf16le_decode(le_hbs)));\n\
        print(slice_len(bytes_utf16le_decode(le_ls)));\n\
        print(slice_len(bytes_utf16le_decode(odds)));\n\
        print(slice_len(bytes_utf16le_decode(b\"\")));\n\
        let dbe_p: []u8 = bytes_utf16be_decode(be_p_s);\n\
        print(slice_eq(hex_encode(dbe_p), b\"f09f9880\"));\n\
        print(slice_len(bytes_utf16be_decode(be_h_s)));\n\
        let ele: []u8 = bytes_utf16le_encode(u_all_s);\n\
        print(slice_len(ele));\n\
        print(slice_eq(hex_encode(ele), b\"6800e900ac203dd800de\"));\n\
        print(slice_eq(ele, le_all_s));\n\
        let ebe: []u8 = bytes_utf16be_encode(u_all_s);\n\
        print(slice_len(ebe));\n\
        print(slice_eq(hex_encode(ebe), b\"006800e920acd83dde00\"));\n\
        print(slice_len(bytes_utf16le_encode(bad1_s)));\n\
        print(slice_len(bytes_utf16le_encode(bad2_s)));\n\
        print(slice_len(bytes_utf16le_encode(bad3_s)));\n\
        print(slice_len(bytes_utf16be_encode(bad1_s)));\n\
        print(slice_len(bytes_utf16le_encode(b\"\")));\n\
        let rt_le: []u8 = bytes_utf16le_decode(bytes_utf16le_encode(u_all_s));\n\
        print(slice_eq(rt_le, u_all_s));\n\
        let rt_be: []u8 = bytes_utf16be_decode(bytes_utf16be_encode(u_all_s));\n\
        print(slice_eq(rt_be, u_all_s));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave26-stdlib", source),
        "1\n0\n0\n-1\n1\n1\n1\n5\n0\n-1\n0\n0\n1\n2\n1\n1\n0\n-1\n1\n2\n10\n1\n1\n1\n1\n0\n0\n0\n0\n0\n1\n0\n10\n1\n1\n10\n1\n0\n0\n0\n0\n0\n1\n1\n"
    );
}

#[test]
fn wave27_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let bom3: [3]u8 = [239, 187, 191];\n\
        let bom3_s: []u8 = bom3[..];\n\
        let bom2le: [2]u8 = [255, 254];\n\
        let bom2le_s: []u8 = bom2le[..];\n\
        let bom2be: [2]u8 = [254, 255];\n\
        let bom2be_s: []u8 = bom2be[..];\n\
        let plain: [3]u8 = [104, 105, 33];\n\
        let plain_s: []u8 = plain[..];\n\
        let u8bom: [6]u8 = [239, 187, 191, 104, 105, 33];\n\
        let u8bom_s: []u8 = u8bom[..];\n\
        let le_t: [4]u8 = [255, 254, 65, 0];\n\
        let le_t_s: []u8 = le_t[..];\n\
        let near: [3]u8 = [239, 187, 65];\n\
        let near_s: []u8 = near[..];\n\
        let hi_u8: [4]u8 = [104, 105, 195, 169];\n\
        let hi_u8_s: []u8 = hi_u8[..];\n\
        let emo: [4]u8 = [240, 159, 152, 128];\n\
        let emo_s: []u8 = emo[..];\n\
        let bad1: [1]u8 = [128];\n\
        let bad1_s: []u8 = bad1[..];\n\
        let nbl: [6]u8 = [104, 0, 105, 0, 233, 0];\n\
        let nbl_s: []u8 = nbl[..];\n\
        let badle: [4]u8 = [255, 254, 0, 216];\n\
        let badle_s: []u8 = badle[..];\n\
        let be100: [4]u8 = [254, 255, 1, 0];\n\
        let be100_s: []u8 = be100[..];\n\
        let beodd: [3]u8 = [254, 255, 65];\n\
        let beodd_s: []u8 = beodd[..];\n\
        print(bytes_has_bom(b\"\"));\n\
        print(bytes_has_bom(plain_s));\n\
        print(bytes_has_bom(bom3_s));\n\
        print(bytes_has_bom(u8bom_s));\n\
        print(bytes_has_bom(bom2le_s));\n\
        print(bytes_has_bom(bom2be_s));\n\
        print(bytes_has_bom(near_s));\n\
        let s1: []u8 = bytes_strip_bom(u8bom_s);\n\
        print(slice_eq(s1, plain_s));\n\
        print(slice_len(s1));\n\
        print(slice_eq(bytes_strip_bom(plain_s), plain_s));\n\
        print(slice_eq(hex_encode(bytes_strip_bom(le_t_s)), b\"4100\"));\n\
        print(slice_len(bytes_strip_bom(bom3_s)));\n\
        print(slice_len(bytes_strip_bom(bom2le_s)));\n\
        print(slice_len(bytes_strip_bom(bom2be_s)));\n\
        print(slice_eq(bytes_strip_bom(near_s), near_s));\n\
        let w1: []u8 = bytes_utf8_with_bom(plain_s);\n\
        print(slice_len(w1));\n\
        print(slice_eq(hex_encode(w1), b\"efbbbf686921\"));\n\
        print(bytes_has_bom(w1));\n\
        print(slice_eq(bytes_strip_bom(w1), plain_s));\n\
        let w0: []u8 = bytes_utf8_with_bom(b\"\");\n\
        print(slice_len(w0));\n\
        print(slice_eq(w0, bom3_s));\n\
        let le_hi: []u8 = bytes_utf16le_encode_bom(hi_u8_s);\n\
        print(slice_len(le_hi));\n\
        print(slice_eq(hex_encode(le_hi), b\"fffe68006900e900\"));\n\
        print(bytes_has_bom(le_hi));\n\
        print(bytes_utf16le_valid(le_hi));\n\
        let be_hi: []u8 = bytes_utf16be_encode_bom(hi_u8_s);\n\
        print(slice_len(be_hi));\n\
        print(slice_eq(hex_encode(be_hi), b\"feff0068006900e9\"));\n\
        print(bytes_has_bom(be_hi));\n\
        let le_em: []u8 = bytes_utf16le_encode_bom(emo_s);\n\
        print(slice_eq(hex_encode(le_em), b\"fffe3dd800de\"));\n\
        let be_em: []u8 = bytes_utf16be_encode_bom(emo_s);\n\
        print(slice_eq(hex_encode(be_em), b\"feffd83dde00\"));\n\
        print(slice_len(bytes_utf16le_encode_bom(bad1_s)));\n\
        print(slice_len(bytes_utf16be_encode_bom(bad1_s)));\n\
        let le_e0: []u8 = bytes_utf16le_encode_bom(b\"\");\n\
        print(slice_len(le_e0));\n\
        print(slice_eq(hex_encode(le_e0), b\"fffe\"));\n\
        let be_e0: []u8 = bytes_utf16be_encode_bom(b\"\");\n\
        print(slice_eq(hex_encode(be_e0), b\"feff\"));\n\
        let da_le: []u8 = bytes_utf16_decode_auto(le_hi);\n\
        print(slice_len(da_le));\n\
        print(slice_eq(da_le, hi_u8_s));\n\
        print(slice_eq(bytes_utf16_decode_auto(be_hi), hi_u8_s));\n\
        print(slice_eq(bytes_utf16_decode_auto(le_em), emo_s));\n\
        print(slice_eq(bytes_utf16_decode_auto(be_em), emo_s));\n\
        print(slice_eq(bytes_utf16_decode_auto(nbl_s), hi_u8_s));\n\
        print(slice_len(bytes_utf16_decode_auto(bom2le_s)));\n\
        print(slice_len(bytes_utf16_decode_auto(bom2be_s)));\n\
        print(slice_len(bytes_utf16_decode_auto(badle_s)));\n\
        print(slice_eq(hex_encode(bytes_utf16_decode_auto(be100_s)), b\"c480\"));\n\
        print(slice_len(bytes_utf16_decode_auto(b\"abc\")));\n\
        print(slice_len(bytes_utf16_decode_auto(b\"\")));\n\
        print(slice_len(bytes_utf16_decode_auto(beodd_s)));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave27-stdlib", source),
        "0\n0\n1\n1\n2\n3\n0\n1\n3\n1\n1\n0\n0\n0\n1\n6\n1\n1\n1\n3\n1\n8\n1\n2\n1\n8\n1\n3\n1\n1\n0\n0\n2\n1\n1\n4\n1\n1\n1\n1\n1\n0\n0\n0\n1\n0\n0\n0\n"
    );
}

#[test]
fn wave28_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(hash_sha256(b\"\")));\n\
        print(slice_eq(hex_encode(hash_sha256(b\"\")), b\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\"));\n\
        print(slice_eq(hash_sha256_hex(b\"\"), b\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\"));\n\
        print(slice_eq(hash_sha256_hex(b\"abc\"), b\"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\"));\n\
        print(slice_eq(hex_encode(hash_sha256(b\"abc\")), hash_sha256_hex(b\"abc\")));\n\
        print(slice_len(hash_sha256_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha256_hex(b\"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq\"), b\"248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1\"));\n\
        let a55: []u8 = bytes_repeat(b\"a\", 55);\n\
        print(slice_eq(hash_sha256_hex(a55), b\"9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318\"));\n\
        let a56: []u8 = bytes_repeat(b\"a\", 56);\n\
        print(slice_eq(hash_sha256_hex(a56), b\"b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a\"));\n\
        let a64: []u8 = bytes_repeat(b\"a\", 64);\n\
        print(slice_eq(hash_sha256_hex(a64), b\"ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb\"));\n\
        let long: []u8 = bytes_repeat(b\"The quick brown fox jumps over the lazy dog \", 3);\n\
        let l130: []u8 = bytes_sub(long, 0, 130);\n\
        print(slice_eq(hash_sha256_hex(l130), b\"fbf334f8840417e4aa31b599cdd0a7f0ef165678661bd3e3fe575d44793ffc71\"));\n\
        print(hash_adler32(b\"\"));\n\
        print(hash_adler32(b\"abc\"));\n\
        print(hash_adler32(b\"Wikipedia\"));\n\
        print(hash_adler32(b\"123456789\"));\n\
        print(hash_djb2(b\"\"));\n\
        print(hash_djb2(b\"abc\"));\n\
        print(hash_djb2(b\"Wikipedia\"));\n\
        print(hash_sdbm(b\"\"));\n\
        print(hash_sdbm(b\"abc\"));\n\
        print(hash_sdbm(b\"Wikipedia\"));\n\
        print(hash_crc32c(b\"\"));\n\
        print(hash_crc32c(b\"123456789\"));\n\
        print(hash_crc32c(b\"abc\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave28-stdlib", source),
        "32\n1\n1\n1\n1\n64\n1\n1\n1\n1\n1\n1\n38600999\n300286872\n152961502\n5381\n193485963\n2567971580\n0\n807794786\n2154307799\n0\n3808858755\n910901175\n"
    );
}

#[test]
fn wave29_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let u_all: [10]u8 = [104, 195, 169, 226, 130, 172, 240, 159, 152, 128];\n\
        let u_all_s: []u8 = u_all[..];\n\
        let le_all: [16]u8 = [104, 0, 0, 0, 233, 0, 0, 0, 172, 32, 0, 0, 0, 246, 1, 0];\n\
        let le_all_s: []u8 = le_all[..];\n\
        let be_all: [16]u8 = [0, 0, 0, 104, 0, 0, 0, 233, 0, 0, 32, 172, 0, 1, 246, 0];\n\
        let be_all_s: []u8 = be_all[..];\n\
        let le_a: [4]u8 = [65, 0, 0, 0];\n\
        let le_a_s: []u8 = le_a[..];\n\
        let be_a: [4]u8 = [0, 0, 0, 65];\n\
        let be_a_s: []u8 = be_a[..];\n\
        let odd1: [1]u8 = [65];\n\
        let odd1_s: []u8 = odd1[..];\n\
        let odd3: [3]u8 = [65, 0, 0];\n\
        let odd3_s: []u8 = odd3[..];\n\
        let odd5: [5]u8 = [65, 0, 0, 0, 66];\n\
        let odd5_s: []u8 = odd5[..];\n\
        let le_surr: [4]u8 = [0, 216, 0, 0];\n\
        let le_surr_s: []u8 = le_surr[..];\n\
        let be_surr: [4]u8 = [0, 0, 216, 0];\n\
        let be_surr_s: []u8 = be_surr[..];\n\
        let le_big: [4]u8 = [0, 0, 17, 0];\n\
        let le_big_s: []u8 = le_big[..];\n\
        let be_big: [4]u8 = [0, 17, 0, 0];\n\
        let be_big_s: []u8 = be_big[..];\n\
        let le_max: [4]u8 = [255, 255, 16, 0];\n\
        let le_max_s: []u8 = le_max[..];\n\
        let be_max: [4]u8 = [0, 16, 255, 255];\n\
        let be_max_s: []u8 = be_max[..];\n\
        let bad1: [1]u8 = [128];\n\
        let bad1_s: []u8 = bad1[..];\n\
        let bad2: [2]u8 = [192, 175];\n\
        let bad2_s: []u8 = bad2[..];\n\
        let bad3: [2]u8 = [226, 130];\n\
        let bad3_s: []u8 = bad3[..];\n\
        print(bytes_utf32le_valid(b\"\"));\n\
        print(bytes_utf32le_len(b\"\"));\n\
        print(bytes_utf32le_valid(odd1_s));\n\
        print(bytes_utf32le_len(odd1_s));\n\
        print(bytes_utf32le_valid(odd3_s));\n\
        print(bytes_utf32le_len(odd3_s));\n\
        print(bytes_utf32le_valid(odd5_s));\n\
        print(bytes_utf32le_len(odd5_s));\n\
        print(bytes_utf32le_valid(le_a_s));\n\
        print(bytes_utf32le_len(le_a_s));\n\
        print(bytes_utf32le_valid(le_all_s));\n\
        print(bytes_utf32le_len(le_all_s));\n\
        print(bytes_utf32le_valid(le_surr_s));\n\
        print(bytes_utf32le_len(le_surr_s));\n\
        print(bytes_utf32le_valid(le_big_s));\n\
        print(bytes_utf32le_len(le_big_s));\n\
        print(bytes_utf32le_valid(le_max_s));\n\
        print(bytes_utf32le_len(le_max_s));\n\
        print(bytes_utf32be_valid(be_a_s));\n\
        print(bytes_utf32be_len(be_a_s));\n\
        print(bytes_utf32be_valid(be_all_s));\n\
        print(bytes_utf32be_len(be_all_s));\n\
        print(bytes_utf32be_valid(be_surr_s));\n\
        print(bytes_utf32be_len(be_surr_s));\n\
        print(bytes_utf32be_valid(be_big_s));\n\
        print(bytes_utf32be_len(be_big_s));\n\
        print(bytes_utf32be_valid(be_max_s));\n\
        print(bytes_utf32be_len(be_max_s));\n\
        print(bytes_utf32be_valid(le_a_s));\n\
        print(bytes_utf32le_valid(be_a_s));\n\
        let ele: []u8 = bytes_utf32le_encode(u_all_s);\n\
        print(slice_len(ele));\n\
        print(slice_eq(hex_encode(ele), b\"68000000e9000000ac20000000f60100\"));\n\
        print(slice_eq(ele, le_all_s));\n\
        let ebe: []u8 = bytes_utf32be_encode(u_all_s);\n\
        print(slice_len(ebe));\n\
        print(slice_eq(hex_encode(ebe), b\"00000068000000e9000020ac0001f600\"));\n\
        print(slice_eq(ebe, be_all_s));\n\
        print(slice_len(bytes_utf32le_encode(b\"\")));\n\
        print(slice_len(bytes_utf32be_encode(b\"\")));\n\
        print(slice_len(bytes_utf32le_encode(bad1_s)));\n\
        print(slice_len(bytes_utf32le_encode(bad2_s)));\n\
        print(slice_len(bytes_utf32le_encode(bad3_s)));\n\
        print(slice_len(bytes_utf32be_encode(bad1_s)));\n\
        let dle: []u8 = bytes_utf32le_decode(le_all_s);\n\
        print(slice_eq(dle, u_all_s));\n\
        print(slice_eq(hex_encode(dle), b\"68c3a9e282acf09f9880\"));\n\
        let dbe: []u8 = bytes_utf32be_decode(be_all_s);\n\
        print(slice_eq(dbe, u_all_s));\n\
        print(slice_len(bytes_utf32le_decode(b\"\")));\n\
        print(slice_len(bytes_utf32le_decode(odd1_s)));\n\
        print(slice_len(bytes_utf32le_decode(odd3_s)));\n\
        print(slice_len(bytes_utf32le_decode(odd5_s)));\n\
        print(slice_len(bytes_utf32le_decode(le_surr_s)));\n\
        print(slice_len(bytes_utf32le_decode(le_big_s)));\n\
        print(slice_len(bytes_utf32be_decode(be_surr_s)));\n\
        print(slice_len(bytes_utf32be_decode(be_big_s)));\n\
        print(slice_eq(hex_encode(bytes_utf32le_decode(le_a_s)), b\"41\"));\n\
        print(slice_eq(hex_encode(bytes_utf32be_decode(be_a_s)), b\"41\"));\n\
        let rt_le: []u8 = bytes_utf32le_decode(bytes_utf32le_encode(u_all_s));\n\
        print(slice_eq(rt_le, u_all_s));\n\
        let rt_be: []u8 = bytes_utf32be_decode(bytes_utf32be_encode(u_all_s));\n\
        print(slice_eq(rt_be, u_all_s));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave29-stdlib", source),
        "1\n0\n0\n-1\n0\n-1\n0\n-1\n1\n1\n1\n4\n0\n-1\n0\n-1\n1\n1\n1\n1\n1\n4\n0\n-1\n0\n-1\n1\n1\n0\n0\n16\n1\n1\n16\n1\n1\n0\n0\n0\n0\n0\n0\n1\n1\n1\n0\n0\n0\n0\n0\n0\n0\n0\n1\n1\n1\n1\n"
    );
}

#[test]
fn wave30_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let u_all: [10]u8 = [104, 195, 169, 226, 130, 172, 240, 159, 152, 128];\n\
        let u_all_s: []u8 = u_all[..];\n\
        let bomle4: [4]u8 = [255, 254, 0, 0];\n\
        let bomle4_s: []u8 = bomle4[..];\n\
        let bombe4: [4]u8 = [0, 0, 254, 255];\n\
        let bombe4_s: []u8 = bombe4[..];\n\
        let ff_fe_0001: [4]u8 = [255, 254, 0, 1];\n\
        let ff_fe_0001_s: []u8 = ff_fe_0001[..];\n\
        let zero3: [4]u8 = [0, 0, 254, 0];\n\
        let zero3_s: []u8 = zero3[..];\n\
        let le_bom_hi: [20]u8 = [255, 254, 0, 0, 104, 0, 0, 0, 233, 0, 0, 0, 172, 32, 0, 0, 0, 246, 1, 0];\n\
        let le_bom_hi_s: []u8 = le_bom_hi[..];\n\
        let be_bom_hi: [20]u8 = [0, 0, 254, 255, 0, 0, 0, 104, 0, 0, 0, 233, 0, 0, 32, 172, 0, 1, 246, 0];\n\
        let be_bom_hi_s: []u8 = be_bom_hi[..];\n\
        let le_nobom: [16]u8 = [104, 0, 0, 0, 233, 0, 0, 0, 172, 32, 0, 0, 0, 246, 1, 0];\n\
        let le_nobom_s: []u8 = le_nobom[..];\n\
        let be_nobom: [16]u8 = [0, 0, 0, 104, 0, 0, 0, 233, 0, 0, 32, 172, 0, 1, 246, 0];\n\
        let be_nobom_s: []u8 = be_nobom[..];\n\
        let le_utf16a: [4]u8 = [255, 254, 65, 0];\n\
        let le_utf16a_s: []u8 = le_utf16a[..];\n\
        let bomle5: [5]u8 = [255, 254, 0, 0, 0];\n\
        let bomle5_s: []u8 = bomle5[..];\n\
        let bomle_surr: [8]u8 = [255, 254, 0, 0, 0, 216, 0, 0];\n\
        let bomle_surr_s: []u8 = bomle_surr[..];\n\
        let bomle_big: [8]u8 = [255, 254, 0, 0, 0, 0, 17, 0];\n\
        let bomle_big_s: []u8 = bomle_big[..];\n\
        let be_bom_surr: [8]u8 = [0, 0, 254, 255, 0, 0, 216, 0];\n\
        let be_bom_surr_s: []u8 = be_bom_surr[..];\n\
        let be_bom_big: [8]u8 = [0, 0, 254, 255, 0, 17, 0, 0];\n\
        let be_bom_big_s: []u8 = be_bom_big[..];\n\
        let bad1: [1]u8 = [128];\n\
        let bad1_s: []u8 = bad1[..];\n\
        print(bytes_has_bom(bomle4_s));\n\
        print(bytes_has_bom(bombe4_s));\n\
        print(bytes_has_bom(ff_fe_0001_s));\n\
        print(bytes_has_bom(zero3_s));\n\
        print(bytes_has_bom(le_bom_hi_s));\n\
        print(bytes_has_bom(be_bom_hi_s));\n\
        print(bytes_has_bom(b\"abc\"));\n\
        print(slice_len(bytes_strip_bom(bomle4_s)));\n\
        print(slice_len(bytes_strip_bom(bombe4_s)));\n\
        print(slice_eq(hex_encode(bytes_strip_bom(le_bom_hi_s)), b\"68000000e9000000ac20000000f60100\"));\n\
        print(slice_eq(hex_encode(bytes_strip_bom(be_bom_hi_s)), b\"00000068000000e9000020ac0001f600\"));\n\
        print(slice_eq(hex_encode(bytes_strip_bom(le_utf16a_s)), b\"4100\"));\n\
        print(slice_eq(hex_encode(bytes_strip_bom(ff_fe_0001_s)), b\"0001\"));\n\
        print(slice_len(bytes_strip_bom(b\"abc\")));\n\
        print(slice_eq(bytes_strip_bom(b\"abc\"), b\"abc\"));\n\
        let le: []u8 = bytes_utf32le_encode_bom(u_all_s);\n\
        print(slice_len(le));\n\
        print(slice_eq(hex_encode(le), b\"fffe000068000000e9000000ac20000000f60100\"));\n\
        print(bytes_has_bom(le));\n\
        let be: []u8 = bytes_utf32be_encode_bom(u_all_s);\n\
        print(slice_len(be));\n\
        print(slice_eq(hex_encode(be), b\"0000feff00000068000000e9000020ac0001f600\"));\n\
        print(bytes_has_bom(be));\n\
        let le0: []u8 = bytes_utf32le_encode_bom(b\"\");\n\
        print(slice_len(le0));\n\
        print(slice_eq(hex_encode(le0), b\"fffe0000\"));\n\
        let be0: []u8 = bytes_utf32be_encode_bom(b\"\");\n\
        print(slice_eq(hex_encode(be0), b\"0000feff\"));\n\
        print(slice_len(bytes_utf32le_encode_bom(bad1_s)));\n\
        print(slice_len(bytes_utf32be_encode_bom(bad1_s)));\n\
        print(bytes_utf32le_valid(le));\n\
        print(bytes_utf32le_len(le));\n\
        print(bytes_utf32be_valid(be));\n\
        print(bytes_utf32be_len(be));\n\
        print(slice_eq(bytes_utf32_decode_auto(le), u_all_s));\n\
        print(slice_eq(bytes_utf32_decode_auto(be), u_all_s));\n\
        print(slice_len(bytes_utf32_decode_auto(le)));\n\
        print(slice_eq(hex_encode(bytes_utf32_decode_auto(le)), b\"68c3a9e282acf09f9880\"));\n\
        print(slice_eq(bytes_utf32_decode_auto(le_nobom_s), u_all_s));\n\
        print(slice_len(bytes_utf32_decode_auto(be_nobom_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(bomle4_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(b\"\")));\n\
        print(slice_len(bytes_utf32_decode_auto(bomle5_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(bomle_surr_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(bomle_big_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(be_bom_surr_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(be_bom_big_s)));\n\
        print(slice_len(bytes_utf32_decode_auto(b\"abc\")));\n\
        print(slice_eq(bytes_utf32le_decode(bytes_strip_bom(le)), u_all_s));\n\
        print(slice_eq(bytes_utf32be_decode(bytes_strip_bom(be)), u_all_s));\n\
        print(slice_len(bytes_utf32_decode_auto(bombe4_s)));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave30-stdlib", source),
        "4\n5\n2\n0\n4\n5\n0\n0\n0\n1\n1\n1\n1\n3\n1\n20\n1\n4\n20\n1\n5\n4\n1\n1\n0\n0\n1\n5\n1\n5\n1\n1\n10\n1\n1\n0\n0\n0\n0\n0\n0\n0\n0\n0\n1\n1\n0\n"
    );
}

#[test]
fn wave31_hash_builtins_work() {
    let source = "fn keep_homes() -> i64 {\n\
        let a: i64 = 11;\n\
        let b: i64 = 22;\n\
        let c: i64 = 33;\n\
        let d: i64 = 44;\n\
        let e: i64 = 55;\n\
        let f: i64 = 66;\n\
        let g: []u8 = hash_sha256_hex(b\"abc\");\n\
        let h: []u8 = hash_sha1_hex(b\"abc\");\n\
        let k: []u8 = hash_hmac_sha256_hex(b\"key\", b\"msg\");\n\
        print(a);\n\
        print(b);\n\
        print(c);\n\
        print(d);\n\
        print(e);\n\
        print(f);\n\
        print(slice_len(g));\n\
        print(slice_len(h));\n\
        print(slice_len(k));\n\
        return 0;\n\
    }\n\
    fn main() -> i64 {\n\
        print(slice_len(hash_sha1(b\"\")));\n\
        print(slice_eq(hash_sha1_hex(b\"\"), b\"da39a3ee5e6b4b0d3255bfef95601890afd80709\"));\n\
        print(slice_len(hash_sha1_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha1_hex(b\"abc\"), b\"a9993e364706816aba3e25717850c26c9cd0d89d\"));\n\
        print(slice_eq(hex_encode(hash_sha1(b\"abc\")), hash_sha1_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha1_hex(b\"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq\"), b\"84983e441c3bd26ebaae4aa1f95129e5e54670f1\"));\n\
        let a55: []u8 = bytes_repeat(b\"a\", 55);\n\
        print(slice_eq(hash_sha1_hex(a55), b\"c1c8bbdc22796e28c0e15163d20899b65621d65a\"));\n\
        let a56: []u8 = bytes_repeat(b\"a\", 56);\n\
        print(slice_eq(hash_sha1_hex(a56), b\"c2db330f6083854c99d4b5bfb6e8f29f201be699\"));\n\
        let a64: []u8 = bytes_repeat(b\"a\", 64);\n\
        print(slice_eq(hash_sha1_hex(a64), b\"0098ba824b5c16427bd7a1122a5a442a25ec644d\"));\n\
        let a65: []u8 = bytes_repeat(b\"a\", 65);\n\
        print(slice_eq(hash_sha1_hex(a65), b\"11655326c708d70319be2610e8a57d9a5b959d3b\"));\n\
        let a130: []u8 = bytes_repeat(b\"a\", 130);\n\
        print(slice_eq(hash_sha1_hex(a130), b\"e1cd437ec3e8a60db34e1d150a4fc73882d83b41\"));\n\
        let b_arr: [1]u8 = [11];\n\
        let b1: []u8 = b_arr[..];\n\
        let k20: []u8 = bytes_repeat(b1, 20);\n\
        let aa_arr: [1]u8 = [170];\n\
        let aa1: []u8 = aa_arr[..];\n\
        let aa20: []u8 = bytes_repeat(aa1, 20);\n\
        let dd_arr: [1]u8 = [221];\n\
        let dd1: []u8 = dd_arr[..];\n\
        let dd50: []u8 = bytes_repeat(dd1, 50);\n\
        let aa131: []u8 = bytes_repeat(aa1, 131);\n\
        let aa80: []u8 = bytes_repeat(aa1, 80);\n\
        let k64: []u8 = bytes_repeat(b\"k\", 64);\n\
        let k65: []u8 = bytes_repeat(b\"k\", 65);\n\
        print(slice_len(hash_hmac_sha256(k20, b\"Hi There\")));\n\
        print(slice_eq(hex_encode(hash_hmac_sha256(k20, b\"Hi There\")), b\"b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(k20, b\"Hi There\"), b\"b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(b\"Jefe\", b\"what do ya want for nothing?\"), b\"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(aa20, dd50), b\"773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(aa131, b\"Test Using Larger Than Block-Size Key - Hash Key First\"), b\"60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(aa131, b\"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.\"), b\"9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(b\"\", b\"\"), b\"b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(k64, b\"msg\"), b\"d62ad25bb128e96ab6ef43464aaf2bb91b5b85f013381e9ba6be747e8d0911b2\"));\n\
        print(slice_eq(hash_hmac_sha256_hex(k65, b\"msg\"), b\"c65585780e821bd312cfaa440c33cb28d6af6b323d4977ae83934834ce589e38\"));\n\
        print(slice_len(hash_hmac_sha1(k20, b\"Hi There\")));\n\
        print(slice_eq(hex_encode(hash_hmac_sha1(k20, b\"Hi There\")), b\"b617318655057264e28bc0b6fb378c8ef146be00\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(k20, b\"Hi There\"), b\"b617318655057264e28bc0b6fb378c8ef146be00\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(b\"Jefe\", b\"what do ya want for nothing?\"), b\"effcdf6ae5eb2fa2d27416d5f184df9c259a7c79\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(aa20, dd50), b\"125d7342b9ac11cd91a39af48aa17b4f63f175d3\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(aa80, b\"Test Using Larger Than Block-Size Key - Hash Key First\"), b\"aa4ae5e15272d00e95705637ce8a3b55ed402112\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(aa80, b\"Test Using Larger Than Block-Size Key and Larger Than One Block-Size Data\"), b\"e8e99d0f45237d786d6bbaa7965c7808bbff1a91\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(b\"\", b\"\"), b\"fbdb1d1b18aa6c08324b7d64b71fb76370690e1d\"));\n\
        print(slice_eq(hash_hmac_sha1_hex(k65, b\"msg\"), b\"b75a0671ed2de039c033e5440f4bf8564f37fefe\"));\n\
        keep_homes();\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave31-stdlib", source),
        "20\n1\n40\n1\n1\n1\n1\n1\n1\n1\n1\n32\n1\n1\n1\n1\n1\n1\n1\n1\n1\n20\n1\n1\n1\n1\n1\n1\n1\n1\n11\n22\n33\n44\n55\n66\n64\n40\n64\n"
    );
}

#[test]
fn wave32_sha512_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(hash_sha512(b\"\")));\n\
        print(slice_eq(hash_sha512_hex(b\"\"), b\"cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e\"));\n\
        print(slice_len(hash_sha512_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha512_hex(b\"abc\"), b\"ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f\"));\n\
        print(slice_eq(hex_encode(hash_sha512(b\"abc\")), hash_sha512_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha512_hex(b\"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopqabcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq\"), b\"7361ec4a617b6473fb751c44d1026db9442915a5fcea1a419e615d2f3bc5069494da28b8cf2e4412a1dc97d6848f9c84a254fb884ad0720a83eaa0434aeafd8c\"));\n\
        let a111: []u8 = bytes_repeat(b\"a\", 111);\n\
        print(slice_eq(hash_sha512_hex(a111), b\"fa9121c7b32b9e01733d034cfc78cbf67f926c7ed83e82200ef86818196921760b4beff48404df811b953828274461673c68d04e297b0eb7b2b4d60fc6b566a2\"));\n\
        let a112: []u8 = bytes_repeat(b\"a\", 112);\n\
        print(slice_eq(hash_sha512_hex(a112), b\"c01d080efd492776a1c43bd23dd99d0a2e626d481e16782e75d54c2503b5dc32bd05f0f1ba33e568b88fd2d970929b719ecbb152f58f130a407c8830604b70ca\"));\n\
        let a113: []u8 = bytes_repeat(b\"a\", 113);\n\
        print(slice_eq(hash_sha512_hex(a113), b\"55ddd8ac210a6e18ba1ee055af84c966e0dbff091c43580ae1be703bdb85da31acf6948cf5bd90c55a20e5450f22fb89bd8d0085e39f85a86cc46abbca75e24d\"));\n\
        let a128: []u8 = bytes_repeat(b\"a\", 128);\n\
        print(slice_eq(hash_sha512_hex(a128), b\"b73d1929aa615934e61a871596b3f3b33359f42b8175602e89f7e06e5f658a243667807ed300314b95cacdd579f3e33abdfbe351909519a846d465c59582f321\"));\n\
        let a129: []u8 = bytes_repeat(b\"a\", 129);\n\
        print(slice_eq(hash_sha512_hex(a129), b\"4f681e0bd53cda4b5a2041cc8a06f2eabde44fb16c951fbd5b87702f07aeab611565b19c47fde30587177ebb852e3971bbd8d3fd30da18d71037dfbd98420429\"));\n\
        let a256: []u8 = bytes_repeat(b\"a\", 256);\n\
        print(slice_eq(hash_sha512_hex(a256), b\"6a9169eb662f136d87374070e8828b3e615a7eca32a89446e9225b02832709be095e635c824a2bb70213ba2ea0ababac0809827843992c851903b7ac0c136699\"));\n\
        print(slice_len(hash_sha384(b\"\")));\n\
        print(slice_len(hash_sha384_hex(b\"\")));\n\
        print(slice_eq(hash_sha384_hex(b\"\"), b\"38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b\"));\n\
        print(slice_eq(hash_sha384_hex(b\"abc\"), b\"cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7\"));\n\
        print(slice_eq(hex_encode(hash_sha384(b\"abc\")), hash_sha384_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha384_hex(b\"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu\"), b\"09330c33f71147e83d192fc782cd1b4753111b173b3b05d22fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039\"));\n\
        let b_arr: [1]u8 = [11];\n\
        let b1: []u8 = b_arr[..];\n\
        let k20: []u8 = bytes_repeat(b1, 20);\n\
        let aa_arr: [1]u8 = [170];\n\
        let aa1: []u8 = aa_arr[..];\n\
        let aa20: []u8 = bytes_repeat(aa1, 20);\n\
        let aa131: []u8 = bytes_repeat(aa1, 131);\n\
        let dd_arr: [1]u8 = [221];\n\
        let dd1: []u8 = dd_arr[..];\n\
        let dd50: []u8 = bytes_repeat(dd1, 50);\n\
        let k127: []u8 = bytes_repeat(b\"k\", 127);\n\
        let k128: []u8 = bytes_repeat(b\"k\", 128);\n\
        let k129: []u8 = bytes_repeat(b\"k\", 129);\n\
        print(slice_len(hash_hmac_sha512(k20, b\"Hi There\")));\n\
        print(slice_len(hash_hmac_sha512_hex(k20, b\"Hi There\")));\n\
        print(slice_eq(hex_encode(hash_hmac_sha512(k20, b\"Hi There\")), b\"87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(k20, b\"Hi There\"), b\"87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cdedaa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(b\"Jefe\", b\"what do ya want for nothing?\"), b\"164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(aa20, dd50), b\"fa73b0089d56a284efb0f0756c890be9b1b5dbdd8ee81a3655f83e33b2279d39bf3e848279a722c806b485a47e67c807b946a337bee8942674278859e13292fb\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(aa131, b\"Test Using Larger Than Block-Size Key - Hash Key First\"), b\"80b24263c7c1a3ebb71493c1dd7be8b49b46d1f41b4aeec1121b013783f8f3526b56d037e05f2598bd0fd2215d6a1e5295e64f73f63f0aec8b915a985d786598\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(aa131, b\"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.\"), b\"e37b6a775dc87dbaa4dfa9f96e5e3ffddebd71f8867289865df5a32d20cdc944b6022cac3c4982b10d5eeb55c3e4de15134676fb6de0446065c97440fa8c6a58\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(b\"\", b\"\"), b\"b936cee86c9f87aa5d3c6f2e84cb5a4239a5fe50480a6ec66b70ab5b1f4ac6730c6c515421b327ec1d69402e53dfb49ad7381eb067b338fd7b0cb22247225d47\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(k127, b\"msg\"), b\"bce35d0ec2b9da9f1fc1cfc9ad8170a88810ef7506d9c705b1d1dc16c04e4167132c0cfaaeea169f56ac1e5b8ee1093491261d14fe5acfd94031a416f9413b03\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(k128, b\"msg\"), b\"ba15c246e6ec29c3d566b5d50b49d453cbb6dbd11daa364a042658cf6794a431ab9b4ac2d16ee1cea951caa3a1645588b4f6c26f69ef80105138f3ba374bec9d\"));\n\
        print(slice_eq(hash_hmac_sha512_hex(k129, b\"msg\"), b\"3dae3aa197b6e3e823c526c2d19edf22497995f4c1665982537854f02f50d213eb55460fc3578867bb2360e9a0304fe978d9afcd7359b16389ea431f1e8bb7f7\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave32-stdlib", source),
        "64\n1\n128\n1\n1\n1\n1\n1\n1\n1\n1\n1\n48\n96\n1\n1\n1\n1\n64\n128\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n"
    );
}

#[test]
fn wave33_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let raw_arr: [10]u8 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];\n\
        let raw_s: []u8 = raw_arr[..];\n\
        let hi_arr: [3]u8 = [251, 255, 191];\n\
        let hi_s: []u8 = hi_arr[..];\n\
        print(slice_len(base64url_encode(b\"\")));\n\
        print(slice_eq(base64url_encode(b\"f\"), b\"Zg==\"));\n\
        print(slice_eq(base64url_encode(b\"fo\"), b\"Zm8=\"));\n\
        print(slice_eq(base64url_encode(b\"foo\"), b\"Zm9v\"));\n\
        print(slice_eq(base64url_encode(b\"foob\"), b\"Zm9vYg==\"));\n\
        print(slice_eq(base64url_encode(b\"fooba\"), b\"Zm9vYmE=\"));\n\
        print(slice_eq(base64url_encode(b\"foobar\"), b\"Zm9vYmFy\"));\n\
        print(slice_eq(base64url_encode(hi_s), b\"-_-_\"));\n\
        print(slice_eq(base64url_encode(raw_s), b\"AAECAwQFBgcICQ==\"));\n\
        print(slice_eq(base64url_encode(b\"hello world!\"), b\"aGVsbG8gd29ybGQh\"));\n\
        print(slice_len(base64url_encode_unpadded(b\"\")));\n\
        print(slice_eq(base64url_encode_unpadded(b\"f\"), b\"Zg\"));\n\
        print(slice_eq(base64url_encode_unpadded(b\"fo\"), b\"Zm8\"));\n\
        print(slice_eq(base64url_encode_unpadded(b\"foo\"), b\"Zm9v\"));\n\
        print(slice_eq(base64url_encode_unpadded(b\"foob\"), b\"Zm9vYg\"));\n\
        print(slice_eq(base64url_encode_unpadded(b\"fooba\"), b\"Zm9vYmE\"));\n\
        print(slice_eq(base64url_encode_unpadded(b\"foobar\"), b\"Zm9vYmFy\"));\n\
        print(slice_eq(base64url_encode_unpadded(hi_s), b\"-_-_\"));\n\
        print(slice_eq(base64url_encode_unpadded(raw_s), b\"AAECAwQFBgcICQ\"));\n\
        print(slice_len(base64url_encode_unpadded(b\"hello world!\")));\n\
        print(slice_eq(base64url_decode(b\"Zg==\"), b\"f\"));\n\
        print(slice_eq(base64url_decode(b\"Zg\"), b\"f\"));\n\
        print(slice_eq(base64url_decode(b\"Zm8=\"), b\"fo\"));\n\
        print(slice_eq(base64url_decode(b\"Zm8\"), b\"fo\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9v\"), b\"foo\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9vYg==\"), b\"foob\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9vYg\"), b\"foob\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9vYmE=\"), b\"fooba\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9vYmE\"), b\"fooba\"));\n\
        print(slice_eq(base64url_decode(b\"Zm9vYmFy\"), b\"foobar\"));\n\
        print(slice_eq(base64url_decode(b\"-_-_\"), hi_s));\n\
        print(slice_eq(hex_encode(base64url_decode(b\"AAECAwQFBgcICQ\")), b\"00010203040506070809\"));\n\
        print(slice_eq(base64url_decode(base64url_encode(raw_s)), raw_s));\n\
        print(slice_eq(base64url_decode(base64url_encode_unpadded(raw_s)), raw_s));\n\
        print(slice_len(base64url_decode(b\"\")));\n\
        print(slice_len(base64url_decode(b\"Z\")));\n\
        print(slice_len(base64url_decode(b\"AAAAA\")));\n\
        print(slice_len(base64url_decode(b\"Zm9v!\")));\n\
        print(slice_len(base64url_decode(b\"+/+/\")));\n\
        print(slice_len(base64url_decode(b\"Zg=\")));\n\
        print(slice_len(base64url_decode(b\"Zg=a\")));\n\
        print(slice_len(base64url_decode(b\"Z===\")));\n\
        print(slice_len(base64url_decode(b\"Zm9+\")));\n\
        print(slice_len(base64_decode(b\"-_-_\")));\n\
        print(slice_len(hash_sha224(b\"\")));\n\
        print(slice_len(hash_sha224_hex(b\"\")));\n\
        print(slice_eq(hash_sha224_hex(b\"\"), b\"d14a028c2a3a2bc9476102bb288234c415a2b01f828ea62ac5b3e42f\"));\n\
        print(slice_eq(hash_sha224_hex(b\"abc\"), b\"23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7\"));\n\
        print(slice_eq(hex_encode(hash_sha224(b\"abc\")), hash_sha224_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha224_hex(b\"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq\"), b\"75388b16512776cc5dba5da1fd890150b0c6455cb4f58b1952522525\"));\n\
        let a55: []u8 = bytes_repeat(b\"a\", 55);\n\
        print(slice_eq(hash_sha224_hex(a55), b\"fb0bd626a70c28541dfa781bb5cc4d7d7f56622a58f01a0b1ddd646f\"));\n\
        let a56: []u8 = bytes_repeat(b\"a\", 56);\n\
        print(slice_eq(hash_sha224_hex(a56), b\"d40854fc9caf172067136f2e29e1380b14626bf6f0dd06779f820dcd\"));\n\
        let a57: []u8 = bytes_repeat(b\"a\", 57);\n\
        print(slice_eq(hash_sha224_hex(a57), b\"b5d09534784ab6578128bce7f28a96a56e3b45c4f734f74739076249\"));\n\
        let a64: []u8 = bytes_repeat(b\"a\", 64);\n\
        print(slice_eq(hash_sha224_hex(a64), b\"a88cd5cde6d6fe9136a4e58b49167461ea95d388ca2bdb7afdc3cbf4\"));\n\
        let a65: []u8 = bytes_repeat(b\"a\", 65);\n\
        print(slice_eq(hash_sha224_hex(a65), b\"ff8716f600af42959d0efb52e1f21b01bb328733009344d511c299fb\"));\n\
        let a127: []u8 = bytes_repeat(b\"a\", 127);\n\
        print(slice_eq(hash_sha224_hex(a127), b\"0822db3f33424aead078f71ed05f30edc077a3c254b7c79c89a7a4a1\"));\n\
        let a128: []u8 = bytes_repeat(b\"a\", 128);\n\
        print(slice_eq(hash_sha224_hex(a128), b\"39873a2441c56608137850f4c54dde157710b9a2b83c8bdc756dd643\"));\n\
        let a129: []u8 = bytes_repeat(b\"a\", 129);\n\
        print(slice_eq(hash_sha224_hex(a129), b\"321318841bcc3d0da8185fdd8643f3e4ac629d18f298fc141324074f\"));\n\
        let bs1a: [1]u8 = [92];\n\
        let bs1: []u8 = bs1a[..];\n\
        let unc_a: [3]u8 = [92, 92, 115];\n\
        let unc: []u8 = unc_a[..];\n\
        let win_a: [4]u8 = [67, 58, 92, 120];\n\
        let win: []u8 = win_a[..];\n\
        let drive_a: [2]u8 = [67, 58];\n\
        let drive: []u8 = drive_a[..];\n\
        let rel_a: [4]u8 = [67, 58, 120, 121];\n\
        let rel: []u8 = rel_a[..];\n\
        let digit_a: [5]u8 = [49, 58, 102, 111, 111];\n\
        let digit: []u8 = digit_a[..];\n\
        print(path_is_absolute(b\"/\"));\n\
        print(path_is_absolute(b\"/etc/passwd\"));\n\
        print(path_is_absolute(bs1));\n\
        print(path_is_absolute(unc));\n\
        print(path_is_absolute(win));\n\
        print(path_is_absolute(b\"c:/x\"));\n\
        print(path_is_absolute(b\"a:/\"));\n\
        print(path_is_absolute(drive));\n\
        print(path_is_absolute(rel));\n\
        print(path_is_absolute(digit));\n\
        print(path_is_absolute(b\"a/b\"));\n\
        print(path_is_absolute(b\"abc\"));\n\
        print(path_is_absolute(b\"\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave33-stdlib", source),
        "0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n16\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n0\n0\n0\n0\n0\n0\n0\n0\n0\n28\n56\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n0\n0\n0\n0\n0\n"
    );
}

#[test]
fn wave34_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(bytes_hexdump(b\"\")));\n\
        print(slice_eq(bytes_hexdump(b\"hello\"), b\"68 65 6c 6c 6f\"));\n\
        print(slice_eq(bytes_hexdump(b\"abc\"), b\"61 62 63\"));\n\
        let b16_arr: [16]u8 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];\n\
        let b16: []u8 = b16_arr[..];\n\
        print(slice_eq(bytes_hexdump(b16), b\"00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f\"));\n\
        let b17_arr: [17]u8 = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 255];\n\
        let b17: []u8 = b17_arr[..];\n\
        print(slice_len(bytes_hexdump(b17)));\n\
        print(slice_eq(bytes_hexdump(b17), b\"00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f\\nff\"));\n\
        print(bytes_line_count(b\"\"));\n\
        print(bytes_line_count(b\"a\"));\n\
        print(bytes_line_count(b\"a\\n\"));\n\
        print(bytes_line_count(b\"a\\nb\"));\n\
        print(bytes_line_count(b\"a\\nb\\n\"));\n\
        print(bytes_line_count(b\"\\n\"));\n\
        print(bytes_line_count(b\"\\n\\n\"));\n\
        let crlf_arr: [6]u8 = [97, 13, 10, 98, 13, 10];\n\
        let crlf_s: []u8 = crlf_arr[..];\n\
        print(bytes_line_count(crlf_s));\n\
        print(slice_eq(bytes_line(b\"a\\nb\\nc\", 0), b\"a\"));\n\
        print(slice_eq(bytes_line(b\"a\\nb\\nc\", 1), b\"b\"));\n\
        print(slice_eq(bytes_line(b\"a\\nb\\nc\", 2), b\"c\"));\n\
        print(slice_len(bytes_line(b\"a\\nb\\nc\", 3)));\n\
        print(slice_len(bytes_line(b\"a\\nb\\nc\", -1)));\n\
        let crlf2_arr: [10]u8 = [111, 110, 101, 13, 10, 116, 119, 111, 13, 10];\n\
        let crlf2_s: []u8 = crlf2_arr[..];\n\
        print(slice_eq(bytes_line(crlf2_s, 0), b\"one\"));\n\
        print(slice_eq(bytes_line(crlf2_s, 1), b\"two\"));\n\
        print(slice_eq(bytes_line(b\"only\", 0), b\"only\"));\n\
        print(slice_len(bytes_line(b\"\", 0)));\n\
        print(slice_eq(bytes_line(b\"a\\n\\nb\", 1), b\"\"));\n\
        print(slice_len(bytes_line(b\"\\n\", 0)));\n\
        print(slice_eq(bytes_trim_chars(b\"  hello  \", b\" \"), b\"hello\"));\n\
        let ws_arr: [8]u8 = [9, 10, 32, 104, 105, 32, 13, 10];\n\
        let ws_s: []u8 = ws_arr[..];\n\
        let wsc_arr: [4]u8 = [32, 9, 13, 10];\n\
        let wsc_s: []u8 = wsc_arr[..];\n\
        print(slice_eq(bytes_trim_chars(ws_s, wsc_s), b\"hi\"));\n\
        print(slice_eq(bytes_trim_chars(b\"xxxhelloxxx\", b\"x\"), b\"hello\"));\n\
        print(slice_eq(bytes_trim_chars(b\"hello\", b\"x\"), b\"hello\"));\n\
        print(slice_len(bytes_trim_chars(b\"   \", b\" \")));\n\
        print(slice_eq(bytes_trim_chars(b\"abba\", b\"ab\"), b\"\"));\n\
        print(slice_eq(bytes_trim_chars(b\"a-b-c\", b\"-\"), b\"a-b-c\"));\n\
        print(slice_eq(bytes_trim_chars(b\"--a-b--\", b\"-\"), b\"a-b\"));\n\
        print(slice_eq(bytes_trim_chars(b\"\", b\" \"), b\"\"));\n\
        print(slice_eq(bytes_trim_chars(b\"hi\", b\"\"), b\"hi\"));\n\
        let nul_arr: [4]u8 = [0, 104, 105, 0];\n\
        let nul_s: []u8 = nul_arr[..];\n\
        let nul1_arr: [1]u8 = [0];\n\
        let nul1: []u8 = nul1_arr[..];\n\
        print(slice_eq(bytes_trim_chars(nul_s, nul1), b\"hi\"));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"bc\", 0));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"bc\", 2));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"bc\", 4));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"bc\", 5));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"z\", 0));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"\", 3));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"\", 99));\n\
        print(bytes_index_of_from(b\"abcabc\", b\"abc\", -5));\n\
        print(bytes_index_of_from(b\"\", b\"a\", 0));\n\
        print(bytes_index_of_from(b\"aaa\", b\"aa\", 1));\n\
        print(bytes_index_of_from(b\"aaa\", b\"aa\", 2));\n\
        print(slice_eq(path_normalize(b\"\"), b\".\"));\n\
        print(slice_eq(path_normalize(b\".\"), b\".\"));\n\
        print(slice_eq(path_normalize(b\"./\"), b\".\"));\n\
        print(slice_eq(path_normalize(b\"a\"), b\"a\"));\n\
        print(slice_eq(path_normalize(b\"a/\"), b\"a\"));\n\
        print(slice_eq(path_normalize(b\"a//b/./c/\"), b\"a/b/c\"));\n\
        print(slice_eq(path_normalize(b\"a/./b\"), b\"a/b\"));\n\
        print(slice_eq(path_normalize(b\"a/../b\"), b\"b\"));\n\
        print(slice_eq(path_normalize(b\"a/b/../../c\"), b\"c\"));\n\
        print(slice_eq(path_normalize(b\"a/..\"), b\".\"));\n\
        print(slice_eq(path_normalize(b\"../a\"), b\"../a\"));\n\
        print(slice_eq(path_normalize(b\"../../a/..\"), b\"../..\"));\n\
        print(slice_eq(path_normalize(b\"/\"), b\"/\"));\n\
        print(slice_eq(path_normalize(b\"//\"), b\"/\"));\n\
        print(slice_eq(path_normalize(b\"/a/b/../../c\"), b\"/c\"));\n\
        print(slice_eq(path_normalize(b\"/..\"), b\"/\"));\n\
        print(slice_eq(path_normalize(b\"/a/../..\"), b\"/\"));\n\
        print(slice_eq(path_normalize(b\"/a/./b/\"), b\"/a/b\"));\n\
        print(slice_eq(path_normalize(b\"\\\\a\\\\b\"), b\"/a/b\"));\n\
        print(slice_eq(path_normalize(b\"C:/a/../b\"), b\"C:/b\"));\n\
        print(slice_eq(path_normalize(b\"C:\\\\a\\\\..\\\\b\\\\\"), b\"C:/b\"));\n\
        print(slice_eq(path_normalize(b\"C:/..\"), b\"C:/\"));\n\
        print(slice_eq(path_normalize(b\"c:/a/./\"), b\"c:/a\"));\n\
        print(slice_eq(path_normalize(b\"..\"), b\"..\"));\n\
        print(slice_eq(path_normalize(b\"a/../../b\"), b\"../b\"));\n\
        print(slice_eq(path_normalize(b\"a/b/../../../c\"), b\"../c\"));\n\
        print(slice_eq(path_normalize(b\"C:relative\"), b\"C:relative\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave34-stdlib", source),
        "0\n1\n1\n1\n50\n1\n0\n1\n1\n2\n2\n1\n2\n2\n1\n1\n1\n0\n0\n1\n1\n1\n0\n1\n0\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n4\n4\n-1\n-1\n3\n-1\n0\n-1\n1\n-1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n"
    );
}

#[test]
fn wave35_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(hash_sha512_256(b\"\")));\n\
        print(slice_eq(hash_sha512_256_hex(b\"\"), b\"c672b8d1ef56ed28ab87c3622c5114069bdd3ad7b8f9737498d0c01ecef0967a\"));\n\
        print(slice_len(hash_sha512_256_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha512_256_hex(b\"abc\"), b\"53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23\"));\n\
        print(slice_eq(hex_encode(hash_sha512_256(b\"abc\")), hash_sha512_256_hex(b\"abc\")));\n\
        print(slice_eq(hash_sha512_256_hex(b\"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopqabcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq\"), b\"e63b36aff86677ea882021630e661ca288a2625df67d82cff27ae8d8d80ce9e0\"));\n\
        let b_arr: [1]u8 = [11];\n\
        let b1: []u8 = b_arr[..];\n\
        let k20: []u8 = bytes_repeat(b1, 20);\n\
        let aa_arr: [1]u8 = [170];\n\
        let aa1: []u8 = aa_arr[..];\n\
        let aa20: []u8 = bytes_repeat(aa1, 20);\n\
        let aa131: []u8 = bytes_repeat(aa1, 131);\n\
        let dd_arr: [1]u8 = [221];\n\
        let dd1: []u8 = dd_arr[..];\n\
        let dd50: []u8 = bytes_repeat(dd1, 50);\n\
        let k128: []u8 = bytes_repeat(b\"k\", 128);\n\
        let k129: []u8 = bytes_repeat(b\"k\", 129);\n\
        print(slice_len(hash_hmac_sha384(k20, b\"Hi There\")));\n\
        print(slice_len(hash_hmac_sha384_hex(k20, b\"Hi There\")));\n\
        print(slice_eq(hex_encode(hash_hmac_sha384(k20, b\"Hi There\")), b\"afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59cfaea9ea9076ede7f4af152e8b2fa9cb6\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(k20, b\"Hi There\"), b\"afd03944d84895626b0825f4ab46907f15f9dadbe4101ec682aa034c7cebc59cfaea9ea9076ede7f4af152e8b2fa9cb6\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(b\"Jefe\", b\"what do ya want for nothing?\"), b\"af45d2e376484031617f78d2b58a6b1b9c7ef464f5a01b47e42ec3736322445e8e2240ca5e69e2c78b3239ecfab21649\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(aa20, dd50), b\"88062608d3e6ad8a0aa2ace014c8a86f0aa635d947ac9febe83ef4e55966144b2a5ab39dc13814b94e3ab6e101a34f27\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(aa131, b\"Test Using Larger Than Block-Size Key - Hash Key First\"), b\"4ece084485813e9088d2c63a041bc5b44f9ef1012a2b588f3cd11f05033ac4c60c2ef6ab4030fe8296248df163f44952\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(aa131, b\"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.\"), b\"6617178e941f020d351e2f254e8fd32c602420feb0b8fb9adccebb82461e99c5a678cc31e799176d3860e6110c46523e\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(b\"\", b\"\"), b\"6c1f2ee938fad2e24bd91298474382ca218c75db3d83e114b3d4367776d14d3551289e75e8209cd4b792302840234adc\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(k128, b\"msg\"), b\"b8407dea3d822f8388f8fb4d12e82204c1aec220f49332d1d9e7da173f6cfc963504750e9e874bb91eca764df57aeb29\"));\n\
        print(slice_eq(hash_hmac_sha384_hex(k129, b\"msg\"), b\"b4aec7b9bf46ffec61fe727caa4b4ebd26caf3635bd9f09a541dfeaf7ab12f5aef86f76190d864cfed3c159f7278ccc5\"));\n\
        print(slice_eq(bytes_chomp(b\"abc\\n\"), b\"abc\"));\n\
        print(slice_len(bytes_chomp(b\"abc\\n\")));\n\
        print(slice_eq(bytes_chomp(b\"abc\"), b\"abc\"));\n\
        print(slice_len(bytes_chomp(b\"abc\")));\n\
        let lfcrlf_arr: [5]u8 = [97, 98, 99, 13, 10];\n\
        let lfcrlf_s: []u8 = lfcrlf_arr[..];\n\
        print(slice_eq(bytes_chomp(lfcrlf_s), b\"abc\"));\n\
        let cr_arr: [4]u8 = [97, 98, 99, 13];\n\
        let cr_s: []u8 = cr_arr[..];\n\
        print(slice_len(bytes_chomp(cr_s)));\n\
        print(slice_eq(bytes_chomp(cr_s), cr_s));\n\
        print(slice_len(bytes_chomp(b\"\\n\")));\n\
        let crlf_only_arr: [2]u8 = [13, 10];\n\
        let crlf_only_s: []u8 = crlf_only_arr[..];\n\
        print(slice_len(bytes_chomp(crlf_only_s)));\n\
        print(slice_len(bytes_chomp(b\"a\\n\\n\")));\n\
        print(slice_eq(bytes_chomp(b\"a\\n\\n\"), b\"a\\n\"));\n\
        print(slice_len(bytes_chomp(b\"\")));\n\
        print(slice_eq(bytes_split_whitespace(b\"  foo\\tbar\\nbaz  \", 0), b\"foo\"));\n\
        print(slice_eq(bytes_split_whitespace(b\"  foo\\tbar\\nbaz  \", 1), b\"bar\"));\n\
        print(slice_eq(bytes_split_whitespace(b\"  foo\\tbar\\nbaz  \", 2), b\"baz\"));\n\
        print(slice_len(bytes_split_whitespace(b\"  foo\\tbar\\nbaz  \", 3)));\n\
        print(slice_len(bytes_split_whitespace(b\"  foo\\tbar\\nbaz  \", -1)));\n\
        let crlf_tok_arr: [4]u8 = [97, 13, 10, 98];\n\
        let crlf_tok_s: []u8 = crlf_tok_arr[..];\n\
        print(slice_eq(bytes_split_whitespace(crlf_tok_s, 0), b\"a\"));\n\
        print(slice_eq(bytes_split_whitespace(crlf_tok_s, 1), b\"b\"));\n\
        print(slice_len(bytes_split_whitespace(crlf_tok_s, 2)));\n\
        print(slice_len(bytes_split_whitespace(b\"\", 0)));\n\
        print(slice_len(bytes_split_whitespace(b\"   \", 0)));\n\
        print(slice_eq(bytes_split_whitespace(b\"one\", 0), b\"one\"));\n\
        print(slice_len(bytes_split_whitespace(b\"one\", 1)));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave35-stdlib", source),
        "32\n1\n64\n1\n1\n1\n48\n96\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n3\n1\n3\n1\n4\n1\n0\n0\n2\n1\n0\n1\n1\n1\n0\n0\n1\n1\n0\n0\n0\n1\n0\n"
    );
}

#[test]
fn wave36_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_starts_with_nocase(b\"Hello World\", b\"hello\"));\n\
        print(bytes_starts_with_nocase(b\"Hello\", b\"HELLO\"));\n\
        print(bytes_starts_with_nocase(b\"Hello\", b\"hello!\"));\n\
        print(bytes_starts_with_nocase(b\"Hello\", b\"\"));\n\
        print(bytes_starts_with_nocase(b\"\", b\"\"));\n\
        print(bytes_starts_with_nocase(b\"HeLLo\", b\"hEll\"));\n\
        print(bytes_ends_with_nocase(b\"Hello.TXT\", b\".txt\"));\n\
        print(bytes_ends_with_nocase(b\"Hello.TXT\", b\"txt\"));\n\
        print(bytes_ends_with_nocase(b\"Hello\", b\"HELLO\"));\n\
        print(bytes_ends_with_nocase(b\"Hello\", b\"helloo\"));\n\
        print(bytes_ends_with_nocase(b\"Hello\", b\"\"));\n\
        print(bytes_ends_with_nocase(b\"HeLLo\", b\"lLO\"));\n\
        print(bytes_find_nocase(b\"Hello World\", b\"WORLD\"));\n\
        print(bytes_find_nocase(b\"ABCabc\", b\"bC\"));\n\
        print(bytes_find_nocase(b\"abc\", b\"z\"));\n\
        print(bytes_find_nocase(b\"abc\", b\"\"));\n\
        print(bytes_find_nocase(b\"ABC\", b\"abcd\"));\n\
        print(bytes_find_nocase(b\"AbCdEf\", b\"cdE\"));\n\
        let hi_arr: [3]u8 = [65, 128, 66];\n\
        let hi_s: []u8 = hi_arr[..];\n\
        let hi_n: [2]u8 = [128, 98];\n\
        let hi_ns: []u8 = hi_n[..];\n\
        print(bytes_find_nocase(hi_s, hi_ns));\n\
        let hi2_arr: [4]u8 = [97, 195, 169, 98];\n\
        let hi2_s: []u8 = hi2_arr[..];\n\
        let hi2_n: [2]u8 = [195, 169];\n\
        let hi2_ns: []u8 = hi2_n[..];\n\
        print(bytes_find_nocase(hi2_s, hi2_ns));\n\
        print(slice_eq(bytes_strip_prefix_nocase(b\"HelloWorld\", b\"hello\"), b\"World\"));\n\
        print(slice_eq(bytes_strip_prefix_nocase(b\"HelloWorld\", b\"world\"), b\"HelloWorld\"));\n\
        print(slice_len(bytes_strip_prefix_nocase(b\"Hello\", b\"HELLO\")));\n\
        print(slice_eq(bytes_strip_prefix_nocase(b\"Hello\", b\"\"), b\"Hello\"));\n\
        print(slice_eq(bytes_strip_prefix_nocase(b\"HeLLoX\", b\"hEll\"), b\"oX\"));\n\
        print(bytes_count_byte(b\"banana\", 97));\n\
        print(bytes_count_byte(b\"banana\", 122));\n\
        print(bytes_count_byte(b\"\", 97));\n\
        print(bytes_count_byte(b\"aa\", 353));\n\
        let nul_cnt: [4]u8 = [0, 1, 0, 0];\n\
        let nul_cnt_s: []u8 = nul_cnt[..];\n\
        print(bytes_count_byte(nul_cnt_s, 0));\n\
        print(bytes_count_byte(b\"aaaa\", 97));\n\
        print(bytes_word_count(b\"\"));\n\
        print(bytes_word_count(b\"   \"));\n\
        print(bytes_word_count(b\"one\"));\n\
        print(bytes_word_count(b\"  foo\\tbar\\nbaz  \"));\n\
        print(bytes_word_count(b\"a  b\"));\n\
        let crlf_w: [4]u8 = [97, 13, 10, 98];\n\
        let crlf_w_s: []u8 = crlf_w[..];\n\
        print(bytes_word_count(crlf_w_s));\n\
        print(bytes_word_count(b\" one \"));\n\
        print(bytes_word_count(b\"a b c d\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave36-stdlib", source),
        "1\n1\n0\n1\n1\n1\n1\n1\n1\n0\n1\n1\n6\n1\n-1\n0\n-1\n2\n1\n1\n1\n1\n0\n1\n1\n3\n0\n0\n2\n3\n4\n0\n0\n1\n3\n2\n2\n1\n4\n"
    );
}

#[test]
fn wave37_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_contains_nocase(b\"Hello World\", b\"WORLD\"));\n\
        print(bytes_contains_nocase(b\"Hello World\", b\"xyz\"));\n\
        print(bytes_contains_nocase(b\"abc\", b\"\"));\n\
        print(bytes_contains_nocase(b\"\", b\"\"));\n\
        print(bytes_contains_nocase(b\"ABC\", b\"abcd\"));\n\
        print(bytes_rfind_nocase(b\"AbcABC\", b\"bc\"));\n\
        print(bytes_rfind_nocase(b\"Abcabc\", b\"bc\"));\n\
        print(bytes_rfind_nocase(b\"abc\", b\"z\"));\n\
        print(bytes_rfind_nocase(b\"abc\", b\"\"));\n\
        print(bytes_rfind_nocase(b\"ABC\", b\"abcd\"));\n\
        print(bytes_rfind_nocase(b\"xHELLOxhelloX\", b\"hello\"));\n\
        let hi_arr: [3]u8 = [65, 128, 66];\n\
        let hi_s: []u8 = hi_arr[..];\n\
        let hi_n: [2]u8 = [128, 98];\n\
        let hi_ns: []u8 = hi_n[..];\n\
        print(bytes_rfind_nocase(hi_s, hi_ns));\n\
        print(bytes_rfind_nocase(b\"Hello\", b\"L\"));\n\
        print(bytes_count_nocase(b\"AbcabcABC\", b\"bc\"));\n\
        print(bytes_count_nocase(b\"aaaa\", b\"aa\"));\n\
        print(bytes_count_nocase(b\"abc\", b\"z\"));\n\
        print(bytes_count_nocase(b\"abc\", b\"\"));\n\
        print(bytes_count_nocase(b\"ABC\", b\"abcd\"));\n\
        print(bytes_count_nocase(b\"fooFOOfoo\", b\"FOO\"));\n\
        print(bytes_count_nocase(hi_s, hi_ns));\n\
        let hi2_arr: [4]u8 = [97, 195, 169, 98];\n\
        let hi2_s: []u8 = hi2_arr[..];\n\
        let hi2_n: [2]u8 = [195, 169];\n\
        let hi2_ns: []u8 = hi2_n[..];\n\
        print(bytes_count_nocase(hi2_s, hi2_ns));\n\
        print(slice_eq(bytes_replace_nocase(b\"Hello World\", b\"WORLD\", b\"there\"), b\"Hello there\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"aAaA\", b\"a\", b\"x\"), b\"xxxx\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"abc\", b\"z\", b\"y\"), b\"abc\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"abc\", b\"\", b\"y\"), b\"abc\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"FooBarFoo\", b\"FOO\", b\"baz\"), b\"bazBarbaz\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"abc\", b\"abcd\", b\"x\"), b\"abc\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"aXbXc\", b\"x\", b\"--\"), b\"a--b--c\"));\n\
        print(slice_eq(bytes_replace_nocase(b\"aXXb\", b\"XX\", b\"y\"), b\"ayb\"));\n\
        print(slice_eq(bytes_swap_case(b\"Hello World!\"), b\"hELLO wORLD!\"));\n\
        print(slice_eq(bytes_swap_case(b\"abc\"), b\"ABC\"));\n\
        print(slice_eq(bytes_swap_case(b\"ABC\"), b\"abc\"));\n\
        print(slice_eq(bytes_swap_case(b\"123!@#\"), b\"123!@#\"));\n\
        print(slice_len(bytes_swap_case(b\"\")));\n\
        print(slice_eq(hex_encode(bytes_swap_case(hi2_s)), b\"41c3a942\"));\n\
        print(slice_eq(bytes_center(b\"abc\", 7, 45), b\"--abc--\"));\n\
        print(slice_eq(bytes_center(b\"abc\", 8, 45), b\"--abc---\"));\n\
        print(slice_eq(bytes_center(b\"abc\", 3, 45), b\"abc\"));\n\
        print(slice_eq(bytes_center(b\"abc\", 2, 45), b\"abc\"));\n\
        print(slice_eq(bytes_center(b\"\", 4, 46), b\"....\"));\n\
        print(slice_eq(bytes_center(b\"x\", 6, 48), b\"00x000\"));\n\
        print(slice_eq(bytes_center(b\"ab\", 5, 46), b\".ab..\"));\n\
        print(slice_eq(bytes_center(b\"x\", 3, 45), b\"-x-\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave37-stdlib", source),
        "1\n0\n1\n1\n0\n4\n4\n-1\n3\n-1\n7\n1\n3\n3\n2\n0\n0\n0\n3\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n"
    );
}

#[test]
fn wave38_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(bytes_capitalize(b\"\")));\n\
        print(slice_eq(bytes_capitalize(b\"hello WORLD\"), b\"Hello world\"));\n\
        print(slice_eq(bytes_capitalize(b\"Hello\"), b\"Hello\"));\n\
        print(slice_eq(bytes_capitalize(b\"123abc\"), b\"123abc\"));\n\
        print(slice_eq(bytes_capitalize(b\"A\"), b\"A\"));\n\
        let hi_cap_arr: [4]u8 = [97, 66, 195, 169];\n\
        let hi_cap_s: []u8 = hi_cap_arr[..];\n\
        print(slice_eq(hex_encode(bytes_capitalize(hi_cap_s)), b\"4162c3a9\"));\n\
        print(slice_len(bytes_squeeze(b\"\", 97)));\n\
        print(slice_eq(bytes_squeeze(b\"aaabbbcccaaa\", 97), b\"abbbccca\"));\n\
        print(slice_eq(bytes_squeeze(b\"aaabbbcccaaa\", 98), b\"aaabcccaaa\"));\n\
        print(slice_eq(bytes_squeeze(b\"aabb\", 122), b\"aabb\"));\n\
        print(slice_len(bytes_squeeze(b\"aaaa\", 97)));\n\
        print(slice_eq(bytes_squeeze(b\"aaaa\", 97), b\"a\"));\n\
        print(slice_len(bytes_remove_byte(b\"\", 97)));\n\
        print(slice_eq(bytes_remove_byte(b\"banana\", 97), b\"bnn\"));\n\
        print(slice_eq(bytes_remove_byte(b\"banana\", 110), b\"baaa\"));\n\
        print(slice_eq(bytes_remove_byte(b\"banana\", 122), b\"banana\"));\n\
        print(slice_len(bytes_remove_byte(b\"aaa\", 97)));\n\
        print(slice_eq(bytes_lstrip_byte(b\"///abc///\", 47), b\"abc///\"));\n\
        print(slice_len(bytes_lstrip_byte(b\"///\", 47)));\n\
        print(slice_eq(bytes_lstrip_byte(b\"abc\", 47), b\"abc\"));\n\
        print(slice_len(bytes_lstrip_byte(b\"\", 47)));\n\
        print(slice_eq(bytes_rstrip_byte(b\"///abc///\", 47), b\"///abc\"));\n\
        print(slice_len(bytes_rstrip_byte(b\"///\", 47)));\n\
        print(slice_eq(bytes_rstrip_byte(b\"abc\", 47), b\"abc\"));\n\
        print(slice_len(bytes_rstrip_byte(b\"\", 47)));\n\
        print(slice_eq(bytes_split_char(b\"a,b,c\", 44, 0), b\"a\"));\n\
        print(slice_eq(bytes_split_char(b\"a,b,c\", 44, 1), b\"b\"));\n\
        print(slice_eq(bytes_split_char(b\"a,b,c\", 44, 2), b\"c\"));\n\
        print(slice_len(bytes_split_char(b\"a,b,c\", 44, 3)));\n\
        print(slice_len(bytes_split_char(b\"a,b,c\", 44, -1)));\n\
        print(slice_len(bytes_split_char(b\"a,,b\", 44, 1)));\n\
        print(slice_eq(bytes_split_char(b\"a,,b\", 44, 2), b\"b\"));\n\
        print(slice_len(bytes_split_char(b\",a\", 44, 0)));\n\
        print(slice_eq(bytes_split_char(b\",a\", 44, 1), b\"a\"));\n\
        print(slice_len(bytes_split_char(b\"a,\", 44, 1)));\n\
        print(slice_len(bytes_split_char(b\"\", 44, 0)));\n\
        print(slice_len(bytes_split_char(b\"abc\", 44, 0)));\n\
        print(slice_eq(bytes_split_char(b\"abc\", 44, 0), b\"abc\"));\n\
        print(slice_eq(bytes_split_char(b\"a,b\", 300, 1), b\"b\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave38-stdlib", source),
        "0\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n0\n1\n1\n1\n0\n1\n0\n1\n0\n1\n0\n1\n0\n1\n1\n1\n0\n0\n0\n1\n0\n1\n0\n0\n3\n1\n1\n"
    );
}

#[test]
fn wave39_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_split_char_count(b\"\", 44));\n\
        print(bytes_split_char_count(b\"a\", 44));\n\
        print(bytes_split_char_count(b\"a,b,c\", 44));\n\
        print(bytes_split_char_count(b\",\", 44));\n\
        print(bytes_split_char_count(b\"a,,b\", 44));\n\
        print(bytes_split_char_count(b\"a,\", 44));\n\
        print(bytes_split_char_count(b\",a\", 44));\n\
        print(bytes_split_char_count(b\"a,b\", 300));\n\
        print(bytes_split_char_count(b\"abc\", 44));\n\
        print(slice_len(bytes_title_case(b\"\")));\n\
        print(slice_eq(bytes_title_case(b\"hello WORLD\"), b\"Hello World\"));\n\
        print(slice_eq(bytes_title_case(b\"hELLO wORLD\"), b\"Hello World\"));\n\
        print(slice_eq(bytes_title_case(b\"foo-bar\"), b\"Foo-Bar\"));\n\
        print(slice_eq(bytes_title_case(b\"a_b\"), b\"A_B\"));\n\
        print(slice_eq(bytes_title_case(b\"a1b c2D\"), b\"A1b C2d\"));\n\
        print(slice_eq(bytes_title_case(b\"123abc\"), b\"123abc\"));\n\
        print(slice_eq(bytes_title_case(b\"  hi\"), b\"  Hi\"));\n\
        print(slice_eq(bytes_title_case(b\"don't stop\"), b\"Don'T Stop\"));\n\
        let hi_tc_arr: [4]u8 = [97, 66, 195, 169];\n\
        let hi_tc_s: []u8 = hi_tc_arr[..];\n\
        print(slice_eq(hex_encode(bytes_title_case(hi_tc_s)), b\"4162c3a9\"));\n\

        print(slice_eq(bytes_trim_byte(b\"///abc///\", 47), b\"abc\"));\n\
        print(slice_len(bytes_trim_byte(b\"///\", 47)));\n\
        print(slice_eq(bytes_trim_byte(b\"abc\", 47), b\"abc\"));\n\
        print(slice_len(bytes_trim_byte(b\"\", 47)));\n\
        print(slice_eq(bytes_trim_byte(b\"aaabaaa\", 97), b\"b\"));\n\
        print(slice_eq(bytes_trim_byte(b\",a,b,\", 300), b\"a,b\"));\n\
        let nx_arr: [2]u8 = [0, 1];\n\
        let nx_s: []u8 = nx_arr[..];\n\
        print(slice_eq(hex_encode(bytes_trim_byte(nx_s, 0)), b\"01\"));\n\
        print(bytes_common_prefix(b\"abcde\", b\"abxyz\"));\n\
        print(bytes_common_prefix(b\"abc\", b\"abc\"));\n\
        print(bytes_common_prefix(b\"abc\", b\"\"));\n\
        print(bytes_common_prefix(b\"\", b\"\"));\n\
        print(bytes_common_prefix(b\"abc\", b\"xyz\"));\n\
        print(bytes_common_prefix(b\"abcdef\", b\"abc\"));\n\
        print(bytes_common_suffix(b\"abcde\", b\"xyzde\"));\n\
        print(bytes_common_suffix(b\"abc\", b\"abc\"));\n\
        print(bytes_common_suffix(b\"abc\", b\"\"));\n\
        print(bytes_common_suffix(b\"abc\", b\"ab\"));\n\
        print(bytes_common_suffix(b\"abcab\", b\"ab\"));\n\
        print(bytes_common_suffix(b\"aaaa\", b\"aa\"));\n\
        print(bytes_common_suffix(b\"abc\", b\"xbc\"));\n\
        print(bytes_contains_byte(b\"banana\", 97));\n\
        print(bytes_contains_byte(b\"banana\", 122));\n\
        print(bytes_contains_byte(b\"\", 97));\n\
        print(bytes_contains_byte(b\"abc\", 300));\n\
        print(bytes_contains_byte(b\"a,b\", 300));\n\
        print(bytes_contains_byte(nx_s, 0));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave39-stdlib", source),
        "0\n1\n3\n2\n3\n2\n2\n2\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n0\n1\n1\n1\n2\n3\n0\n0\n0\n3\n2\n3\n0\n0\n2\n2\n2\n1\n0\n0\n0\n1\n1\n"
    );
}

#[test]
fn wave40_builtins_work() {
    let source = "fn main() -> i64 {\n\
        let e_q: [1]u8 = [34];\n\
        let e_qs: []u8 = e_q[..];\n\
        let e_bs: [1]u8 = [92];\n\
        let e_bss: []u8 = e_bs[..];\n\
        let e_lf: [1]u8 = [10];\n\
        let e_lfs: []u8 = e_lf[..];\n\
        let e_cr: [1]u8 = [13];\n\
        let e_crs: []u8 = e_cr[..];\n\
        let e_tab: [1]u8 = [9];\n\
        let e_tabs: []u8 = e_tab[..];\n\
        let e_b8: [1]u8 = [8];\n\
        let e_b8s: []u8 = e_b8[..];\n\
        let e_f12: [1]u8 = [12];\n\
        let e_f12s: []u8 = e_f12[..];\n\
        let e_c1: [1]u8 = [1];\n\
        let e_c1s: []u8 = e_c1[..];\n\
        let e_del: [1]u8 = [127];\n\
        let e_dels: []u8 = e_del[..];\n\
        let e_hi: [1]u8 = [255];\n\
        let e_his: []u8 = e_hi[..];\n\
        let e_mix: [7]u8 = [97, 34, 92, 10, 1, 195, 169];\n\
        let e_mixs: []u8 = e_mix[..];\n\
        print(slice_len(bytes_json_escape(b\"\")));\n\
        print(slice_eq(bytes_json_escape(b\"hello\"), b\"hello\"));\n\
        print(slice_len(bytes_json_escape(b\"hello\")));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_qs)), b\"5c22\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_bss)), b\"5c5c\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_lfs)), b\"5c6e\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_crs)), b\"5c72\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_tabs)), b\"5c74\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_b8s)), b\"5c62\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_f12s)), b\"5c66\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_c1s)), b\"5c7530303031\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_dels)), b\"7f\"));\n\
        print(slice_eq(hex_encode(bytes_json_escape(e_mixs)), b\"615c225c5c5c6e5c7530303031c3a9\"));\n\
        let ju_q: [2]u8 = [92, 34];\n\
        let ju_qs: []u8 = ju_q[..];\n\
        let ju_bs: [2]u8 = [92, 92];\n\
        let ju_bss: []u8 = ju_bs[..];\n\
        let ju_sl: [2]u8 = [92, 47];\n\
        let ju_sls: []u8 = ju_sl[..];\n\
        let ju_n: [2]u8 = [92, 110];\n\
        let ju_ns: []u8 = ju_n[..];\n\
        let ju_r: [2]u8 = [92, 114];\n\
        let ju_rs: []u8 = ju_r[..];\n\
        let ju_t: [2]u8 = [92, 116];\n\
        let ju_ts: []u8 = ju_t[..];\n\
        let ju_b: [2]u8 = [92, 98];\n\
        let ju_bs8: []u8 = ju_b[..];\n\
        let ju_f: [2]u8 = [92, 102];\n\
        let ju_fs: []u8 = ju_f[..];\n\
        let ju_0041: [6]u8 = [92, 117, 48, 48, 52, 49];\n\
        let ju_0041s: []u8 = ju_0041[..];\n\
        let ju_00e9: [6]u8 = [92, 117, 48, 48, 101, 57];\n\
        let ju_00e9s: []u8 = ju_00e9[..];\n\
        let ju_20ac: [6]u8 = [92, 117, 50, 48, 97, 99];\n\
        let ju_20acs: []u8 = ju_20ac[..];\n\
        let ju_surr: [12]u8 = [92, 117, 68, 56, 51, 68, 92, 117, 68, 69, 48, 48];\n\
        let ju_surrs: []u8 = ju_surr[..];\n\
        let ju_badx: [2]u8 = [92, 120];\n\
        let ju_badxs: []u8 = ju_badx[..];\n\
        let ju_trail: [1]u8 = [92];\n\
        let ju_trails: []u8 = ju_trail[..];\n\
        let ju_trunc: [4]u8 = [92, 117, 49, 50];\n\
        let ju_truncs: []u8 = ju_trunc[..];\n\
        let ju_hi: [6]u8 = [92, 117, 68, 56, 48, 48];\n\
        let ju_his: []u8 = ju_hi[..];\n\
        let ju_lo: [6]u8 = [92, 117, 68, 67, 48, 48];\n\
        let ju_los: []u8 = ju_lo[..];\n\
        let ju_badhex: [6]u8 = [92, 117, 48, 48, 71, 49];\n\
        let ju_badhexs: []u8 = ju_badhex[..];\n\
        print(slice_len(bytes_json_unescape(b\"\")));\n\
        print(slice_eq(bytes_json_unescape(b\"hello\"), b\"hello\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_qs)), b\"22\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_bss)), b\"5c\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_sls)), b\"2f\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_ns)), b\"0a\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_rs)), b\"0d\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_ts)), b\"09\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_bs8)), b\"08\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_fs)), b\"0c\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_0041s)), b\"41\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_00e9s)), b\"c3a9\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_20acs)), b\"e282ac\"));\n\
        print(slice_eq(hex_encode(bytes_json_unescape(ju_surrs)), b\"f09f9880\"));\n\
        print(slice_len(bytes_json_unescape(ju_badxs)));\n\
        print(slice_len(bytes_json_unescape(ju_trails)));\n\
        print(slice_len(bytes_json_unescape(ju_truncs)));\n\
        print(slice_len(bytes_json_unescape(ju_his)));\n\
        print(slice_len(bytes_json_unescape(ju_los)));\n\
        print(slice_len(bytes_json_unescape(ju_badhexs)));\n\
        print(slice_len(bytes_html_escape(b\"\")));\n\
        print(slice_eq(bytes_html_escape(b\"hello\"), b\"hello\"));\n\
        print(slice_eq(hex_encode(bytes_html_escape(e_qs)), b\"2671756f743b\"));\n\
        let e_amp: [1]u8 = [38];\n\
        let e_amps: []u8 = e_amp[..];\n\
        let e_lt: [1]u8 = [60];\n\
        let e_lts: []u8 = e_lt[..];\n\
        let e_gt: [1]u8 = [62];\n\
        let e_gts: []u8 = e_gt[..];\n\
        let e_ap: [1]u8 = [39];\n\
        let e_aps: []u8 = e_ap[..];\n\
        let h_mix: [7]u8 = [97, 38, 60, 62, 34, 39, 98];\n\
        let h_mixs: []u8 = h_mix[..];\n\
        print(slice_eq(hex_encode(bytes_html_escape(e_amps)), b\"26616d703b\"));\n\
        print(slice_eq(hex_encode(bytes_html_escape(e_lts)), b\"266c743b\"));\n\
        print(slice_eq(hex_encode(bytes_html_escape(e_gts)), b\"2667743b\"));\n\
        print(slice_eq(hex_encode(bytes_html_escape(e_aps)), b\"262333393b\"));\n\
        print(slice_eq(hex_encode(bytes_html_escape(h_mixs)), b\"6126616d703b266c743b2667743b2671756f743b262333393b62\"));\n\
        let hu_amp: [5]u8 = [38, 97, 109, 112, 59];\n\
        let hu_amps: []u8 = hu_amp[..];\n\
        let hu_lt: [4]u8 = [38, 108, 116, 59];\n\
        let hu_lts: []u8 = hu_lt[..];\n\
        let hu_gt: [4]u8 = [38, 103, 116, 59];\n\
        let hu_gts: []u8 = hu_gt[..];\n\
        let hu_quot: [6]u8 = [38, 113, 117, 111, 116, 59];\n\
        let hu_quots: []u8 = hu_quot[..];\n\
        let hu_apos: [5]u8 = [38, 35, 51, 57, 59];\n\
        let hu_aposs: []u8 = hu_apos[..];\n\
        let hu_unk: [5]u8 = [38, 102, 111, 111, 59];\n\
        let hu_unks: []u8 = hu_unk[..];\n\
        let hu_part: [3]u8 = [38, 108, 116];\n\
        let hu_parts: []u8 = hu_part[..];\n\
        let hu_dbl: [6]u8 = [38, 38, 97, 109, 112, 59];\n\
        let hu_dbls: []u8 = hu_dbl[..];\n\
        let hu_nop: [5]u8 = [38, 97, 109, 112, 120];\n\
        let hu_nops: []u8 = hu_nop[..];\n\
        let hu_mix: [9]u8 = [38, 97, 109, 112, 38, 35, 51, 57, 59];\n\
        let hu_mixs: []u8 = hu_mix[..];\n\
        let hu_text: [6]u8 = [97, 38, 108, 116, 59, 98];\n\
        let hu_texts: []u8 = hu_text[..];\n\
        print(slice_len(bytes_html_unescape(b\"\")));\n\
        print(slice_eq(bytes_html_unescape(b\"hello\"), b\"hello\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_amps)), b\"26\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_lts)), b\"3c\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_gts)), b\"3e\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_quots)), b\"22\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_aposs)), b\"27\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_unks)), b\"26666f6f3b\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_parts)), b\"266c74\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_dbls)), b\"2626\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_nops)), b\"26616d7078\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_mixs)), b\"26616d7027\"));\n\
        print(slice_eq(hex_encode(bytes_html_unescape(hu_texts)), b\"613c62\"));\n\
        print(slice_len(bytes_c_escape(b\"\")));\n\
        print(slice_eq(bytes_c_escape(b\"abc\"), b\"abc\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_bss)), b\"5c5c\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_qs)), b\"5c22\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_lfs)), b\"5c6e\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_crs)), b\"5c72\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_tabs)), b\"5c74\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_c1s)), b\"5c783031\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_dels)), b\"5c783766\"));\n\
        print(slice_eq(hex_encode(bytes_c_escape(e_his)), b\"ff\"));\n\
        let cu_bs: [2]u8 = [92, 92];\n\
        let cu_bss: []u8 = cu_bs[..];\n\
        let cu_q: [2]u8 = [92, 34];\n\
        let cu_qs: []u8 = cu_q[..];\n\
        let cu_a: [2]u8 = [92, 39];\n\
        let cu_as: []u8 = cu_a[..];\n\
        let cu_n: [2]u8 = [92, 110];\n\
        let cu_ns: []u8 = cu_n[..];\n\
        let cu_r: [2]u8 = [92, 114];\n\
        let cu_rs: []u8 = cu_r[..];\n\
        let cu_t: [2]u8 = [92, 116];\n\
        let cu_ts: []u8 = cu_t[..];\n\
        let cu_0: [2]u8 = [92, 48];\n\
        let cu_0s: []u8 = cu_0[..];\n\
        let cu_x41: [4]u8 = [92, 120, 52, 49];\n\
        let cu_x41s: []u8 = cu_x41[..];\n\
        let cu_xff: [4]u8 = [92, 120, 102, 102];\n\
        let cu_xffs: []u8 = cu_xff[..];\n\
        let cu_x4a: [4]u8 = [92, 120, 52, 65];\n\
        let cu_x4as: []u8 = cu_x4a[..];\n\
        let cu_q2: [2]u8 = [92, 113];\n\
        let cu_q2s: []u8 = cu_q2[..];\n\
        let cu_bad4: [3]u8 = [92, 120, 52];\n\
        let cu_bad4s: []u8 = cu_bad4[..];\n\
        let cu_badzz: [4]u8 = [92, 120, 90, 90];\n\
        let cu_badzzs: []u8 = cu_badzz[..];\n\
        let cu_trail: [1]u8 = [92];\n\
        let cu_trails: []u8 = cu_trail[..];\n\
        print(slice_len(bytes_c_unescape(b\"\")));\n\
        print(slice_eq(bytes_c_unescape(b\"abc\"), b\"abc\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_bss)), b\"5c\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_qs)), b\"22\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_as)), b\"27\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_ns)), b\"0a\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_rs)), b\"0d\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_ts)), b\"09\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_0s)), b\"00\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_x41s)), b\"41\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_xffs)), b\"ff\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_x4as)), b\"4a\"));\n\
        print(slice_eq(hex_encode(bytes_c_unescape(cu_q2s)), b\"71\"));\n\
        print(slice_len(bytes_c_unescape(cu_bad4s)));\n\
        print(slice_len(bytes_c_unescape(cu_badzzs)));\n\
        print(slice_len(bytes_c_unescape(cu_trails)));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave40-stdlib", source),
        "0\n1\n5\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n0\n0\n0\n0\n0\n0\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n0\n0\n"
    );
}

#[test]
fn wave41_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(bytes_form_encode(b\"\")));\n\
        print(slice_eq(bytes_form_encode(b\"hello world\"), b\"hello+world\"));\n\
        print(slice_eq(bytes_form_encode(b\"a&b=c\"), b\"a%26b%3Dc\"));\n\
        print(slice_eq(bytes_form_encode(b\"x y/z\"), b\"x+y%2Fz\"));\n\
        print(slice_eq(bytes_form_encode(b\"AZaz09-._~\"), b\"AZaz09-._~\"));\n\
        let hi_a: [2]u8 = [195, 169];\n\
        let hi_s: []u8 = hi_a[..];\n\
        print(slice_eq(bytes_form_encode(hi_s), b\"%C3%A9\"));\n\
        print(slice_len(bytes_form_encode(hi_s)));\n\
        print(slice_eq(bytes_form_decode(b\"hello+world\"), b\"hello world\"));\n\
        print(slice_eq(bytes_form_decode(b\"a%26b%3Dc\"), b\"a&b=c\"));\n\
        print(slice_eq(hex_encode(bytes_form_decode(b\"%C3%A9\")), b\"c3a9\"));\n\
        print(slice_eq(bytes_form_decode(b\"a+b+c\"), b\"a b c\"));\n\
        print(slice_len(bytes_form_decode(b\"%\")));\n\
        print(slice_len(bytes_form_decode(b\"%2\")));\n\
        print(slice_len(bytes_form_decode(b\"%zz\")));\n\
        print(slice_eq(bytes_form_decode(b\"abc\"), b\"abc\"));\n\
        print(slice_len(bytes_form_decode(b\"\")));\n\
        print(slice_len(bytes_csv_escape(b\"\", 44)));\n\
        print(slice_eq(bytes_csv_escape(b\"hello\", 44), b\"hello\"));\n\
        print(slice_eq(hex_encode(bytes_csv_escape(b\"a,b\", 44)), b\"22612c6222\"));\n\
        let q_arr: [3]u8 = [97, 34, 98];\n\
        let q_s: []u8 = q_arr[..];\n\
        print(slice_eq(hex_encode(bytes_csv_escape(q_s, 44)), b\"226122226222\"));\n\
        print(slice_eq(hex_encode(bytes_csv_escape(b\"a\\nb\", 44)), b\"22610a6222\"));\n\
        let cr_arr: [3]u8 = [97, 13, 98];\n\
        let cr_s: []u8 = cr_arr[..];\n\
        print(slice_eq(hex_encode(bytes_csv_escape(cr_s, 44)), b\"22610d6222\"));\n\
        print(slice_len(bytes_csv_escape(b\"a,b\", 59)));\n\
        print(slice_eq(hex_encode(bytes_csv_escape(b\"a,b\", 300)), b\"22612c6222\"));\n\
        let qq_arr: [2]u8 = [34, 34];\n\
        let qq_s: []u8 = qq_arr[..];\n\
        print(slice_eq(hex_encode(bytes_csv_escape(qq_s, 44)), b\"222222222222\"));\n\
        print(slice_len(bytes_csv_unescape(b\"\")));\n\
        print(slice_eq(bytes_csv_unescape(b\"hello\"), b\"hello\"));\n\
        let f_arr: [5]u8 = [34, 97, 44, 98, 34];\n\
        let f_s: []u8 = f_arr[..];\n\
        print(slice_eq(bytes_csv_unescape(f_s), b\"a,b\"));\n\
        let f2_arr: [6]u8 = [34, 97, 34, 34, 98, 34];\n\
        let f2_s: []u8 = f2_arr[..];\n\
        print(slice_eq(hex_encode(bytes_csv_unescape(f2_s)), b\"612262\"));\n\
        print(slice_len(bytes_csv_unescape(qq_s)));\n\
        let f3_arr: [1]u8 = [34];\n\
        let f3_s: []u8 = f3_arr[..];\n\
        print(slice_len(bytes_csv_unescape(f3_s)));\n\
        let f4_arr: [4]u8 = [34, 97, 98, 99];\n\
        let f4_s: []u8 = f4_arr[..];\n\
        print(slice_len(bytes_csv_unescape(f4_s)));\n\
        let f5_arr: [4]u8 = [97, 34, 98, 34];\n\
        let f5_s: []u8 = f5_arr[..];\n\
        print(slice_len(bytes_csv_unescape(f5_s)));\n\
        let f6_arr: [4]u8 = [34, 34, 34, 34];\n\
        let f6_s: []u8 = f6_arr[..];\n\
        print(slice_eq(hex_encode(bytes_csv_unescape(f6_s)), b\"22\"));\n\
        print(slice_eq(bytes_csv_unescape(bytes_csv_escape(b\"a,b\", 44)), b\"a,b\"));\n\
        print(slice_eq(bytes_csv_unescape(bytes_csv_escape(q_s, 44)), q_s));\n\
        print(slice_eq(bytes_between(b\"<a>hi</a>\", b\"<a>\", b\"</a>\"), b\"hi\"));\n\
        print(slice_eq(bytes_between(b\"https://x.y/path\", b\"://\", b\"/\"), b\"x.y\"));\n\
        print(slice_len(bytes_between(b\"abc\", b\"(\", b\")\")));\n\
        print(slice_len(bytes_between(b\"(abc\", b\"(\", b\")\")));\n\
        print(slice_eq(bytes_between(b\"a[b]c[d]e\", b\"[\", b\"]\"), b\"b\"));\n\
        print(slice_len(bytes_between(b\"xx\", b\"\", b\"x\")));\n\
        print(slice_len(bytes_between(b\"abc\", b\"\", b\"\")));\n\
        print(slice_len(bytes_between(b\"abc\", b\"b\", b\"c\")));\n\
        print(slice_eq(bytes_between(b\"a|b|c\", b\"|\", b\"|\"), b\"b\"));\n\
        print(slice_len(bytes_between(b\"\", b\"a\", b\"b\")));\n\
        print(slice_len(bytes_between(b\"\", b\"\", b\"\")));\n\
        print(slice_len(bytes_between(b\"abc\", b\"abcd\", b\"d\")));\n\
        print(slice_len(bytes_between(b\"ABC\", b\"a\", b\"C\")));\n\
        print(slice_eq(bytes_between(b\"(hi)tail\", b\"(\", b\")\"), b\"hi\"));\n\
        print(slice_eq(bytes_repeat_byte(45, 5), b\"-----\"));\n\
        print(slice_eq(hex_encode(bytes_repeat_byte(0, 3)), b\"000000\"));\n\
        print(slice_len(bytes_repeat_byte(65, 0)));\n\
        print(slice_len(bytes_repeat_byte(65, -2)));\n\
        print(slice_eq(bytes_repeat_byte(321, 2), b\"AA\"));\n\
        print(slice_eq(hex_encode(bytes_repeat_byte(300, 1)), b\"2c\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave41-stdlib", source),
        "0\n1\n1\n1\n1\n1\n6\n1\n1\n1\n1\n0\n0\n0\n1\n0\n0\n1\n1\n1\n1\n1\n3\n1\n1\n0\n1\n1\n1\n0\n1\n4\n4\n1\n1\n1\n1\n1\n0\n0\n1\n0\n0\n0\n1\n0\n0\n0\n0\n1\n1\n1\n0\n0\n1\n1\n"
    );
}


#[test]
fn wave42_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_glob_match(b\"abc\", b\"abc\"));\n\
        print(bytes_glob_match(b\"abc\", b\"*\"));\n\
        print(bytes_glob_match(b\"\", b\"*\"));\n\
        print(bytes_glob_match(b\"\", b\"\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a*\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a*c\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a*d\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a?c\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a?\"));\n\
        print(bytes_glob_match(b\"abc\", b\"???\"));\n\
        print(bytes_glob_match(b\"abc\", b\"??\"));\n\
        print(bytes_glob_match(b\"abc\", b\"\"));\n\
        print(bytes_glob_match(b\"\", b\"?\"));\n\
        print(bytes_glob_match(b\"abc\", b\"abc*\"));\n\
        print(bytes_glob_match(b\"abc\", b\"*abc*\"));\n\
        print(bytes_glob_match(b\"ababc\", b\"*abc\"));\n\
        print(bytes_glob_match(b\"abcab\", b\"*abc\"));\n\
        print(bytes_glob_match(b\"aXbXc\", b\"a*b*c\"));\n\
        print(bytes_glob_match(b\"abc\", b\"*?\"));\n\
        print(bytes_glob_match(b\"\", b\"*?\"));\n\
        print(bytes_glob_match(b\"file.txt\", b\"*.txt\"));\n\
        print(bytes_glob_match(b\"file.txt\", b\"*.md\"));\n\
        print(bytes_glob_match(b\"ab\", b\"a*b\"));\n\
        print(bytes_glob_match(b\"a\", b\"a*b\"));\n\
        print(bytes_glob_match(b\"hello\", b\"h*o\"));\n\
        print(bytes_glob_match(b\"hello\", b\"h*o*\"));\n\
        print(bytes_glob_match(b\"abc\", b\"a**c\"));\n\
        print(bytes_glob_match(b\"x\", b\"**\"));\n\
        print(bytes_glob_match(b\"\", b\"**\"));\n\
        print(slice_len(bytes_xor_bytes(b\"\", b\"\")));\n\
        let x1: [2]u8 = [1, 2];\n\
        let x1s: []u8 = x1[..];\n\
        print(slice_eq(hex_encode(bytes_xor_bytes(b\"ab\", x1s)), b\"6060\"));\n\
        let x3: [3]u8 = [0, 1, 0];\n\
        let x3s: []u8 = x3[..];\n\
        print(slice_eq(hex_encode(bytes_xor_bytes(b\"AAAA\", x3s)), b\"414041\"));\n\
        let ff2: [2]u8 = [255, 255];\n\
        let ff2s: []u8 = ff2[..];\n\
        print(slice_eq(hex_encode(bytes_xor_bytes(ff2s, ff2s)), b\"0000\"));\n\
        print(slice_eq(hex_encode(bytes_xor_bytes(b\"1234\", b\"4321\")), b\"05010105\"));\n\
        print(slice_eq(hex_encode(bytes_xor_bytes(b\"hello\", b\"hello\")), b\"0000000000\"));\n\
        print(slice_len(bytes_xor_bytes(b\"abc\", b\"\")));\n\
        print(slice_eq(bytes_utf8_truncate(b\"hello\", 3), b\"hel\"));\n\
        print(slice_len(bytes_utf8_truncate(b\"hello\", 0)));\n\
        print(slice_eq(bytes_utf8_truncate(b\"hello\", 5), b\"hello\"));\n\
        print(slice_eq(bytes_utf8_truncate(b\"hello\", 10), b\"hello\"));\n\
        print(slice_len(bytes_utf8_truncate(b\"hello\", -1)));\n\
        let u2: [3]u8 = [104, 195, 169];\n\
        let u2s: []u8 = u2[..];\n\
        print(slice_eq(bytes_utf8_truncate(u2s, 2), b\"h\"));\n\
        print(slice_eq(hex_encode(bytes_utf8_truncate(u2s, 3)), b\"68c3a9\"));\n\
        print(slice_len(bytes_utf8_truncate(u2s, 1)));\n\
        let u3: [3]u8 = [226, 130, 172];\n\
        let u3s: []u8 = u3[..];\n\
        print(slice_len(bytes_utf8_truncate(u3s, 2)));\n\
        print(slice_len(bytes_utf8_truncate(u3s, 1)));\n\
        print(slice_len(bytes_utf8_truncate(u3s, 3)));\n\
        let u4: [6]u8 = [97, 240, 159, 152, 128, 98];\n\
        let u4s: []u8 = u4[..];\n\
        print(slice_eq(bytes_utf8_truncate(u4s, 4), b\"a\"));\n\
        print(slice_len(bytes_utf8_truncate(u4s, 5)));\n\
        print(slice_len(bytes_utf8_truncate(u4s, 6)));\n\
        let u5: [2]u8 = [128, 128];\n\
        let u5s: []u8 = u5[..];\n\
        print(slice_len(bytes_utf8_truncate(u5s, 1)));\n\
        print(slice_len(bytes_shell_quote(b\"\")));\n\
        print(slice_eq(hex_encode(bytes_shell_quote(b\"\")), b\"2727\"));\n\
        print(slice_eq(bytes_shell_quote(b\"abc\"), b\"abc\"));\n\
        print(slice_len(bytes_shell_quote(b\"abc\")));\n\
        print(slice_eq(hex_encode(bytes_shell_quote(b\"a b\")), b\"2761206227\"));\n\
        let sq1: [4]u8 = [105, 116, 39, 115];\n\
        let sq1s: []u8 = sq1[..];\n\
        print(slice_eq(hex_encode(bytes_shell_quote(sq1s)), b\"276974275c27277327\"));\n\
        print(slice_len(bytes_shell_quote(sq1s)));\n\
        print(slice_eq(bytes_shell_quote(b\"a/b.c-d_e\"), b\"a/b.c-d_e\"));\n\
        print(slice_eq(hex_encode(bytes_shell_quote(b\"$HOME\")), b\"2724484f4d4527\"));\n\
        let sq2: [3]u8 = [97, 59, 98];\n\
        let sq2s: []u8 = sq2[..];\n\
        print(slice_eq(hex_encode(bytes_shell_quote(sq2s)), b\"27613b6227\"));\n\
        let sq3: [5]u8 = [97, 39, 98, 39, 99];\n\
        let sq3s: []u8 = sq3[..];\n\
        print(slice_eq(hex_encode(bytes_shell_quote(sq3s)), b\"2761275c272762275c27276327\"));\n\
        print(slice_len(bytes_shell_quote(sq3s)));\n\
        print(slice_len(bytes_shell_unquote(b\"\")));\n\
        print(slice_eq(bytes_shell_unquote(b\"abc\"), b\"abc\"));\n\
        print(slice_eq(bytes_shell_unquote(b\"'a b'\"), b\"a b\"));\n\
        let sqe: [9]u8 = [39, 105, 116, 39, 92, 39, 39, 115, 39];\n\
        let sqes: []u8 = sqe[..];\n\
        print(slice_eq(bytes_shell_unquote(sqes), sq1s));\n\
        print(slice_len(bytes_shell_unquote(b\"''\")));\n\
        print(slice_eq(bytes_shell_unquote(b\"'$HOME'\"), b\"$HOME\"));\n\
        print(slice_len(bytes_shell_unquote(b\"'\")));\n\
        print(slice_len(bytes_shell_unquote(b\"'abc\")));\n\
        print(slice_eq(bytes_shell_unquote(bytes_shell_quote(sq1s)), sq1s));\n\
        print(slice_eq(bytes_shell_unquote(bytes_shell_quote(sq3s)), sq3s));\n\
        print(bytes_contains_any(b\"abc\", b\"xyz\"));\n\
        print(bytes_contains_any(b\"abc\", b\"b\"));\n\
        print(bytes_contains_any(b\"abc\", b\"\"));\n\
        print(bytes_contains_any(b\"\", b\"abc\"));\n\
        print(bytes_contains_any(b\"hello\", b\"lo\"));\n\
        print(bytes_contains_any(b\"hello\", b\"123\"));\n\
        print(bytes_contains_any(b\"a,b\", b\" \"));\n\
        print(bytes_contains_any(b\"a b\", b\" \"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave42-stdlib", source),
        "1\n1\n1\n1\n1\n1\n0\n1\n0\n1\n0\n0\n0\n1\n1\n1\n0\n1\n1\n0\n1\n0\n1\n0\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n0\n1\n0\n1\n1\n0\n1\n1\n1\n0\n0\n3\n1\n5\n6\n0\n2\n1\n1\n3\n1\n1\n9\n1\n1\n1\n1\n13\n0\n1\n1\n1\n0\n1\n1\n4\n1\n1\n0\n1\n0\n0\n1\n0\n0\n1\n"
    );
}


#[test]
fn wave43_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(bytes_rot13(b\"Hello, World!\"), b\"Uryyb, Jbeyq!\"));\n\
        print(slice_eq(bytes_rot13(b\"abc\"), b\"nop\"));\n\
        print(slice_eq(bytes_rot13(b\"NOP\"), b\"ABC\"));\n\
        print(slice_len(bytes_rot13(b\"\")));\n\
        let rot_hi: [3]u8 = [195, 169, 65];\n\
        let rot_his: []u8 = rot_hi[..];\n\
        print(slice_eq(hex_encode(bytes_rot13(rot_his)), b\"c3a94e\"));\n\
        print(slice_eq(bytes_rot13(bytes_rot13(b\"Hello\")), b\"Hello\"));\n\
        print(slice_len(bytes_decapitalize(b\"\")));\n\
        print(slice_eq(bytes_decapitalize(b\"Hello\"), b\"hello\"));\n\
        print(slice_eq(bytes_decapitalize(b\"hello\"), b\"hello\"));\n\
        print(slice_eq(bytes_decapitalize(b\"ABC\"), b\"aBC\"));\n\
        print(slice_eq(bytes_decapitalize(b\"1abc\"), b\"1abc\"));\n\
        let dec_hi: [4]u8 = [65, 66, 195, 169];\n\
        let dec_his: []u8 = dec_hi[..];\n\
        print(slice_eq(hex_encode(bytes_decapitalize(dec_his)), b\"6142c3a9\"));\n\
        print(slice_eq(bytes_squeeze_whitespace(b\"  hello   world  \"), b\"hello world\"));\n\
        let ws_tab: [10]u8 = [9, 102, 111, 111, 10, 10, 98, 97, 114, 9];\n\
        let ws_tabs: []u8 = ws_tab[..];\n\
        print(slice_eq(bytes_squeeze_whitespace(ws_tabs), b\"foo bar\"));\n\
        print(slice_len(bytes_squeeze_whitespace(b\"\")));\n\
        print(slice_len(bytes_squeeze_whitespace(b\"   \")));\n\
        print(slice_eq(bytes_squeeze_whitespace(b\"one\"), b\"one\"));\n\
        print(slice_eq(bytes_squeeze_whitespace(b\"a  b  c\"), b\"a b c\"));\n\
        let ws_hi: [6]u8 = [97, 195, 169, 32, 32, 98];\n\
        let ws_his: []u8 = ws_hi[..];\n\
        print(slice_eq(hex_encode(bytes_squeeze_whitespace(ws_his)), b\"61c3a92062\"));\n\
        let crws: [11]u8 = [97, 13, 10, 32, 98, 32, 13, 10, 32, 32, 99];\n\
        let crwss: []u8 = crws[..];\n\
        print(slice_eq(bytes_squeeze_whitespace(crwss), b\"a b c\"));\n\
        print(slice_eq(bytes_last_line(b\"a\\nb\\nc\"), b\"c\"));\n\
        print(slice_len(bytes_last_line(b\"a\\nb\\n\")));\n\
        print(slice_eq(bytes_last_line(b\"abc\"), b\"abc\"));\n\
        print(slice_len(bytes_last_line(b\"\")));\n\
        print(slice_len(bytes_last_line(b\"\\n\")));\n\
        let ll_cr: [9]u8 = [111, 110, 101, 13, 10, 116, 119, 111, 13];\n\
        let ll_crs: []u8 = ll_cr[..];\n\
        print(slice_eq(bytes_last_line(ll_crs), b\"two\"));\n\
        print(slice_eq(bytes_last_line(b\"one\\ntwo\"), b\"two\"));\n\
        print(slice_len(bytes_last_line(b\"a\\n\\n\")));\n\
        print(bytes_starts_with_any(b\"abc\", b\"xyz\"));\n\
        print(bytes_starts_with_any(b\"abc\", b\"a\"));\n\
        print(bytes_starts_with_any(b\"abc\", b\"az\"));\n\
        print(bytes_starts_with_any(b\"abc\", b\"\"));\n\
        print(bytes_starts_with_any(b\"\", b\"abc\"));\n\
        print(bytes_starts_with_any(b\"hello\", b\"H\"));\n\
        print(bytes_starts_with_any(b\"hello\", b\"lo\"));\n\
        print(bytes_starts_with_any(b\"hello\", b\"_h\"));\n\
        print(bytes_ends_with_any(b\"abc\", b\"xyz\"));\n\
        print(bytes_ends_with_any(b\"abc\", b\"c\"));\n\
        print(bytes_ends_with_any(b\"abc\", b\"az\"));\n\
        print(bytes_ends_with_any(b\"abc\", b\"cx\"));\n\
        print(bytes_ends_with_any(b\"abc\", b\"\"));\n\
        print(bytes_ends_with_any(b\"\", b\"abc\"));\n\
        print(bytes_ends_with_any(b\"hello\", b\"o\"));\n\
        print(bytes_ends_with_any(b\"hello\", b\"O\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave43-stdlib", source),
        "1\n1\n1\n0\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n0\n0\n1\n1\n1\n1\n1\n0\n1\n0\n0\n1\n1\n0\n0\n1\n1\n0\n0\n0\n0\n1\n0\n1\n0\n1\n0\n0\n1\n0\n"
    );
}


#[test]
fn wave44_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_len(bytes_reverse_words(b\"\")));\n\
        print(slice_eq(bytes_reverse_words(b\"hello\"), b\"hello\"));\n\
        print(slice_eq(bytes_reverse_words(b\"one two three\"), b\"three two one\"));\n\
        print(slice_eq(bytes_reverse_words(b\"  a   b  \"), b\"b a\"));\n\
        let rw_ws: [5]u8 = [97, 9, 98, 10, 99];\n\
        let rw_wss: []u8 = rw_ws[..];\n\
        print(slice_eq(bytes_reverse_words(rw_wss), b\"c b a\"));\n\
        print(slice_eq(bytes_reverse_words(b\"  solo  \"), b\"solo\"));\n\
        let rw_hi: [4]u8 = [195, 169, 32, 98];\n\
        let rw_his: []u8 = rw_hi[..];\n\
        print(slice_eq(hex_encode(bytes_reverse_words(rw_his)), b\"6220c3a9\"));\n\
        print(slice_len(bytes_reverse_words(b\"   \")));\n\
        print(bytes_levenshtein(b\"\", b\"\"));\n\
        print(bytes_levenshtein(b\"\", b\"abc\"));\n\
        print(bytes_levenshtein(b\"abc\", b\"\"));\n\
        print(bytes_levenshtein(b\"abc\", b\"abc\"));\n\
        print(bytes_levenshtein(b\"kitten\", b\"sitting\"));\n\
        print(bytes_levenshtein(b\"flaw\", b\"lawn\"));\n\
        print(bytes_levenshtein(b\"saturday\", b\"sunday\"));\n\
        print(bytes_levenshtein(b\"a\", b\"b\"));\n\
        print(bytes_levenshtein(b\"abc\", b\"ab\"));\n\
        print(bytes_levenshtein(b\"ab\", b\"abc\"));\n\
        print(bytes_longest_run(b\"\", 97));\n\
        print(bytes_longest_run(b\"aabbbcc\", 98));\n\
        print(bytes_longest_run(b\"aaaa\", 97));\n\
        print(bytes_longest_run(b\"banana\", 97));\n\
        print(bytes_longest_run(b\"banana\", 122));\n\
        print(bytes_longest_run(b\"aaabaa\", 97));\n\
        print(bytes_longest_run(b\"a,b,c\", 300));\n\
        let lr_nul: [4]u8 = [0, 0, 0, 1];\n\
        let lr_nuls: []u8 = lr_nul[..];\n\
        print(bytes_longest_run(lr_nuls, 0));\n\
        let u2: [6]u8 = [104, 195, 169, 108, 108, 111];\n\
        let u2s: []u8 = u2[..];\n\
        let u3: [4]u8 = [226, 130, 172, 97];\n\
        let u3s: []u8 = u3[..];\n\
        let u4: [5]u8 = [240, 159, 152, 128, 98];\n\
        let u4s: []u8 = u4[..];\n\
        print(slice_eq(bytes_utf8_substr(b\"hello\", 1, 3), b\"ell\"));\n\
        print(slice_eq(bytes_utf8_substr(b\"hello\", 0, 5), b\"hello\"));\n\
        print(slice_eq(bytes_utf8_substr(b\"hello\", 0, 10), b\"hello\"));\n\
        print(slice_len(bytes_utf8_substr(b\"hello\", 5, 1)));\n\
        print(slice_len(bytes_utf8_substr(b\"hello\", -1, 2)));\n\
        print(slice_len(bytes_utf8_substr(b\"hello\", 0, 0)));\n\
        print(slice_len(bytes_utf8_substr(b\"hello\", 2, -1)));\n\
        print(slice_eq(hex_encode(bytes_utf8_substr(u2s, 1, 2)), b\"c3a96c\"));\n\
        print(slice_eq(bytes_utf8_substr(u2s, 0, 1), b\"h\"));\n\
        print(slice_eq(bytes_utf8_substr(u2s, 2, 1), b\"l\"));\n\
        print(slice_eq(hex_encode(bytes_utf8_substr(u3s, 0, 1)), b\"e282ac\"));\n\
        print(slice_eq(bytes_utf8_substr(u3s, 1, 1), b\"a\"));\n\
        print(slice_len(bytes_utf8_substr(u3s, 2, 1)));\n\
        print(slice_eq(hex_encode(bytes_utf8_substr(u4s, 0, 1)), b\"f09f9880\"));\n\
        print(slice_eq(bytes_utf8_substr(u4s, 1, 1), b\"b\"));\n\
        print(bytes_utf8_find(b\"hello\", 101));\n\
        print(bytes_utf8_find(b\"hello\", 108));\n\
        print(bytes_utf8_find(b\"hello\", 122));\n\
        print(bytes_utf8_find(u2s, 233));\n\
        print(bytes_utf8_find(u3s, 8364));\n\
        print(bytes_utf8_find(u3s, 97));\n\
        print(bytes_utf8_find(u4s, 128512));\n\
        print(bytes_utf8_find(u4s, 98));\n\
        print(bytes_utf8_find(b\"abc\", 0));\n\
        print(bytes_utf8_find(b\"\", 97));\n\
        print(bytes_utf8_find(b\"abc\", 55296));\n\
        print(bytes_utf8_byte_index(b\"hello\", 0));\n\
        print(bytes_utf8_byte_index(b\"hello\", 3));\n\
        print(bytes_utf8_byte_index(b\"hello\", 5));\n\
        print(bytes_utf8_byte_index(b\"hello\", 6));\n\
        print(bytes_utf8_byte_index(b\"hello\", -1));\n\
        print(bytes_utf8_byte_index(u2s, 0));\n\
        print(bytes_utf8_byte_index(u2s, 1));\n\
        print(bytes_utf8_byte_index(u2s, 2));\n\
        print(bytes_utf8_byte_index(u2s, 5));\n\
        print(bytes_utf8_byte_index(u2s, 6));\n\
        print(bytes_utf8_byte_index(u3s, 0));\n\
        print(bytes_utf8_byte_index(u3s, 1));\n\
        print(bytes_utf8_byte_index(u3s, 2));\n\
        print(bytes_utf8_byte_index(u3s, 3));\n\
        print(bytes_utf8_byte_index(b\"\", 0));\n\
        print(bytes_utf8_byte_index(b\"\", 1));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave44-stdlib", source),
        "0\n1\n1\n1\n1\n1\n1\n0\n0\n3\n3\n0\n3\n2\n3\n1\n1\n1\n0\n3\n4\n1\n0\n3\n1\n3\n1\n1\n1\n0\n0\n0\n0\n1\n1\n1\n1\n1\n0\n1\n1\n1\n2\n-1\n1\n0\n3\n0\n4\n-1\n-1\n-1\n0\n3\n5\n-1\n-1\n0\n1\n3\n6\n-1\n0\n3\n4\n-1\n0\n-1\n"
    );
}


#[test]
fn wave45_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(slice_eq(path_without_ext(b\"a.txt\"), b\"a\"));\n\
        print(slice_eq(path_without_ext(b\"a.tar.gz\"), b\"a.tar\"));\n\
        print(slice_eq(path_without_ext(b\".gitignore\"), b\".gitignore\"));\n\
        print(slice_eq(path_without_ext(b\"dir/.env\"), b\"dir/.env\"));\n\
        print(slice_eq(path_without_ext(b\"dir.b/file\"), b\"dir.b/file\"));\n\
        print(slice_eq(path_without_ext(b\"noext\"), b\"noext\"));\n\
        print(slice_len(path_without_ext(b\"\")));\n\
        print(slice_eq(path_without_ext(b\"a.\"), b\"a\"));\n\
        print(slice_eq(path_without_ext(b\".hidden.txt\"), b\".hidden\"));\n\
        print(slice_eq(path_without_ext(b\"dir/\"), b\"dir/\"));\n\
        let pwe_bs: [5]u8 = [97, 92, 98, 46, 99];\n\
        let pwe_bss: []u8 = pwe_bs[..];\n\
        print(slice_eq(hex_encode(path_without_ext(pwe_bss)), b\"615c62\"));\n\
        print(slice_len(bytes_escape_regex(b\"\")));\n\
        print(slice_eq(bytes_escape_regex(b\"abc\"), b\"abc\"));\n\
        print(slice_eq(hex_encode(bytes_escape_regex(b\"a.b\")), b\"615c2e62\"));\n\
        print(slice_eq(hex_encode(bytes_escape_regex(b\"a+b*c?\")), b\"615c2b625c2a635c3f\"));\n\
        print(slice_eq(hex_encode(bytes_escape_regex(b\"(x)\")), b\"5c28785c29\"));\n\
        let esc_br: [3]u8 = [91, 93, 92];\n\
        let esc_brs: []u8 = esc_br[..];\n\
        print(slice_eq(hex_encode(bytes_escape_regex(esc_brs)), b\"5c5b5c5d5c5c\"));\n\
        print(slice_eq(bytes_escape_regex(b\"a-b_c d\"), b\"a-b_c d\"));\n\
        print(slice_eq(bytes_unescape_regex(bytes_escape_regex(b\"a.b+c(d)[e]|^$*\")), b\"a.b+c(d)[e]|^$*\"));\n\
        print(slice_len(bytes_unescape_regex(b\"\")));\n\
        print(slice_eq(bytes_unescape_regex(b\"abc\"), b\"abc\"));\n\
        let un_1: [4]u8 = [97, 92, 46, 98];\n\
        let un_1s: []u8 = un_1[..];\n\
        print(slice_eq(hex_encode(bytes_unescape_regex(un_1s)), b\"612e62\"));\n\
        let un_2: [4]u8 = [92, 46, 92, 43];\n\
        let un_2s: []u8 = un_2[..];\n\
        print(slice_eq(hex_encode(bytes_unescape_regex(un_2s)), b\"2e2b\"));\n\
        let un_3: [2]u8 = [97, 92];\n\
        let un_3s: []u8 = un_3[..];\n\
        print(slice_eq(hex_encode(bytes_unescape_regex(un_3s)), b\"615c\"));\n\
        let un_4: [2]u8 = [92, 92];\n\
        let un_4s: []u8 = un_4[..];\n\
        print(slice_eq(hex_encode(bytes_unescape_regex(un_4s)), b\"5c\"));\n\
        print(slice_eq(bytes_escape_regex(bytes_unescape_regex(un_1s)), un_1s));\n\
        print(slice_eq(bytes_trim_left_chars(b\"  hi  \", b\" \"), b\"hi  \"));\n\
        print(slice_eq(bytes_trim_left_chars(b\"///abc///\", b\"/\"), b\"abc///\"));\n\
        print(slice_eq(bytes_trim_left_chars(b\"abc\", b\"x\"), b\"abc\"));\n\
        print(slice_len(bytes_trim_left_chars(b\"\", b\"x\")));\n\
        print(slice_eq(bytes_trim_left_chars(b\"abc\", b\"\"), b\"abc\"));\n\
        print(slice_eq(bytes_trim_left_chars(b\"aabbcc\", b\"ab\"), b\"cc\"));\n\
        print(slice_len(bytes_trim_left_chars(b\"ab\", b\"ab\")));\n\
        print(slice_eq(bytes_trim_right_chars(b\"  hi  \", b\" \"), b\"  hi\"));\n\
        print(slice_eq(bytes_trim_right_chars(b\"///abc///\", b\"/\"), b\"///abc\"));\n\
        print(slice_eq(bytes_trim_right_chars(b\"aabbcc\", b\"bc\"), b\"aa\"));\n\
        print(slice_eq(bytes_trim_right_chars(b\"abc\", b\"x\"), b\"abc\"));\n\
        print(slice_len(bytes_trim_right_chars(b\"\", b\"x\")));\n\
        print(slice_eq(bytes_trim_right_chars(b\"abc\", b\"\"), b\"abc\"));\n\
        print(bytes_count_any(b\"hello world\", b\"lo\"));\n\
        print(bytes_count_any(b\"abc\", b\"\"));\n\
        print(bytes_count_any(b\"\", b\"abc\"));\n\
        print(bytes_count_any(b\"banana\", b\"an\"));\n\
        print(bytes_count_any(b\"a,b\", b\", \"));\n\
        print(bytes_count_any(b\"hello\", b\"l\"));\n\
        print(bytes_count_any(b\"hello\", b\"z\"));\n\
        print(bytes_count_any(b\"aaab\", b\"a\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave45-stdlib", source),
        "1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n0\n1\n1\n1\n1\n0\n1\n5\n0\n0\n5\n1\n2\n0\n3\n"
    );
}


#[test]
fn wave46_builtins_work() {
    let source = "fn main() -> i64 {\n\
        print(bytes_is_digits(b\"\"));\n\
        print(bytes_is_digits(b\"0\"));\n\
        print(bytes_is_digits(b\"12345\"));\n\
        print(bytes_is_digits(b\"12a\"));\n\
        print(bytes_is_digits(b\"12 3\"));\n\
        print(bytes_is_digits(b\"-1\"));\n\
        print(bytes_is_digits(b\"1.5\"));\n\
        print(bytes_is_alpha(b\"\"));\n\
        print(bytes_is_alpha(b\"a\"));\n\
        print(bytes_is_alpha(b\"abcXYZ\"));\n\
        print(bytes_is_alpha(b\"abc1\"));\n\
        print(bytes_is_alpha(b\"a b\"));\n\
        let al_hi: [2]u8 = [195, 169];\n\
        let al_his: []u8 = al_hi[..];\n\
        print(bytes_is_alpha(al_his));\n\
        print(bytes_is_alnum(b\"\"));\n\
        print(bytes_is_alnum(b\"abc123\"));\n\
        print(bytes_is_alnum(b\"A1\"));\n\
        print(bytes_is_alnum(b\"abc-1\"));\n\
        print(bytes_is_alnum(b\"abc 1\"));\n\
        print(bytes_is_alnum(al_his));\n\
        print(bytes_is_printable_ascii(b\"\"));\n\
        print(bytes_is_printable_ascii(b\"Hello, World!\"));\n\
        let pr_tab: [3]u8 = [97, 9, 98];\n\
        let pr_tabs: []u8 = pr_tab[..];\n\
        print(bytes_is_printable_ascii(pr_tabs));\n\
        let pr_31: [1]u8 = [31];\n\
        let pr_31s: []u8 = pr_31[..];\n\
        print(bytes_is_printable_ascii(pr_31s));\n\
        let pr_32: [1]u8 = [32];\n\
        let pr_32s: []u8 = pr_32[..];\n\
        print(bytes_is_printable_ascii(pr_32s));\n\
        let pr_126: [1]u8 = [126];\n\
        let pr_126s: []u8 = pr_126[..];\n\
        print(bytes_is_printable_ascii(pr_126s));\n\
        let pr_127: [1]u8 = [127];\n\
        let pr_127s: []u8 = pr_127[..];\n\
        print(bytes_is_printable_ascii(pr_127s));\n\
        let pr_128: [1]u8 = [128];\n\
        let pr_128s: []u8 = pr_128[..];\n\
        print(bytes_is_printable_ascii(pr_128s));\n\
        let pr_nl: [3]u8 = [97, 10, 98];\n\
        let pr_nls: []u8 = pr_nl[..];\n\
        print(bytes_is_printable_ascii(pr_nls));\n\
        print(slice_len(bytes_rotate_left(b\"\", 3)));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", 0), b\"abcde\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", 2), b\"cdeab\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", 5), b\"abcde\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", 7), b\"cdeab\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", -1), b\"eabcd\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abcde\", -7), b\"deabc\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abc\", 1), b\"bca\"));\n\
        print(slice_eq(bytes_rotate_left(b\"abc\", -7), b\"cab\"));\n\
        print(slice_len(bytes_rotate_right(b\"\", 4)));\n\
        print(slice_eq(bytes_rotate_right(b\"abcde\", 0), b\"abcde\"));\n\
        print(slice_eq(bytes_rotate_right(b\"abcde\", 2), b\"deabc\"));\n\
        print(slice_eq(bytes_rotate_right(b\"abcde\", 1), b\"eabcd\"));\n\
        print(slice_eq(bytes_rotate_right(b\"abcde\", -1), b\"bcdea\"));\n\
        print(slice_eq(bytes_rotate_right(b\"abcde\", 7), b\"deabc\"));\n\
        print(slice_eq(bytes_rotate_right(b\"abc\", -7), b\"bca\"));\n\
        return 0;\n\
    }";
    assert_eq!(
        run_source("wave46-stdlib", source),
        "0\n1\n1\n0\n0\n0\n0\n0\n1\n1\n0\n0\n0\n0\n1\n1\n0\n0\n0\n0\n1\n0\n0\n1\n1\n0\n0\n0\n0\n1\n1\n1\n1\n1\n1\n1\n1\n0\n1\n1\n1\n1\n1\n1\n"
    );
}

#[test]
fn heap_alloc_returns_a_zeroed_checked_slice() {
    assert_eq!(
        run_source(
            "heap-zeroed",
            "fn main() -> i64 {\n\
                let h: []u8 = heap_alloc(32);\n\
                print(slice_len(h));\n\
                print(h[0]);\n\
                print(h[31]);\n\
                mem_set(h, 65, 32);\n\
                print(h[0]);\n\
                print(h[31]);\n\
                print(heap_free(h));\n\
                return 0;\n\
            }",
        ),
        "32\n0\n0\n65\n65\n0\n"
    );
}

#[test]
fn heap_alloc_round_trips_more_than_the_arena() {
    assert_eq!(
        run_source(
            "heap-20m",
            "fn main() -> i64 {\n\
                let n: i64 = 20 * 1024 * 1024;\n\
                let h: []u8 = heap_alloc(n);\n\
                print(slice_len(h));\n\
                mem_set(h, 90, n);\n\
                print(h[0]);\n\
                print(h[n - 1]);\n\
                print(heap_free(h));\n\
                return 0;\n\
            }",
        ),
        "20971520\n90\n90\n0\n"
    );
}

#[test]
fn heap_alloc_refuses_non_positive_and_impossible_sizes() {
    assert_eq!(
        run_source(
            "heap-refuse",
            "fn main() -> i64 {\n\
                let z: []u8 = heap_alloc(0);\n\
                print(slice_len(z));\n\
                let neg: []u8 = heap_alloc(0 - 5);\n\
                print(slice_len(neg));\n\
                let huge: []u8 = heap_alloc(9223372036854775807);\n\
                print(slice_len(huge));\n\
                let big: []u8 = heap_alloc(1152921504606846976);\n\
                print(slice_len(big));\n\
                print(heap_free(z));\n\
                print(heap_free(huge));\n\
                return 0;\n\
            }",
        ),
        "0\n0\n0\n0\n0\n0\n"
    );
}

#[test]
fn heap_blocks_are_independent_and_reusable() {
    assert_eq!(
        run_source(
            "heap-reuse",
            "fn main() -> i64 {\n\
                let a: []u8 = heap_alloc(16);\n\
                let b: []u8 = heap_alloc(16);\n\
                mem_set(a, 1, 16);\n\
                print(b[0]);\n\
                print(a[0]);\n\
                print(heap_free(a));\n\
                let c: []u8 = heap_alloc(16);\n\
                print(slice_len(c));\n\
                print(c[0]);\n\
                print(heap_free(b));\n\
                print(heap_free(c));\n\
                return 0;\n\
            }",
        ),
        "0\n1\n0\n16\n0\n0\n0\n"
    );
}

#[test]
fn heap_alloc_and_free_cycle_repeatedly() {
    assert_eq!(
        run_source(
            "heap-cycle",
            "fn main() -> i64 {\n\
                var bad: i64 = 0;\n\
                for i in 0..2000 {\n\
                    let h: []u8 = heap_alloc(256);\n\
                    if slice_len(h) != 256 { bad = bad + 1; }\n\
                    mem_set(h, 65, 256);\n\
                    if h[0] != 65 { bad = bad + 1; }\n\
                    if h[255] != 65 { bad = bad + 1; }\n\
                    if heap_free(h) != 0 { bad = bad + 1; }\n\
                }\n\
                print(bad);\n\
                return 0;\n\
            }",
        ),
        "0\n"
    );
}

#[test]
fn the_heap_imports_appear_only_when_used() {
    let without = cairn_rs::builder::compile_source_for(
        "fn main() -> i64 { print(1); return 0; }",
        "<no-heap>",
        true,
        cairn_rs::target::Target::Windows,
    )
    .expect("a plain program compiles");
    for name in ["HeapAlloc", "HeapFree", "GetProcessHeap"] {
        assert!(
            !without.artifact.imports.iter().any(|import| import.name == name),
            "a program without heap builtins must not import {name}"
        );
    }
    let with = cairn_rs::builder::compile_source_for(
        "fn main() -> i64 { let h: []u8 = heap_alloc(8); return heap_free(h); }",
        "<heap>",
        true,
        cairn_rs::target::Target::Windows,
    )
    .expect("a heap program compiles");
    for name in ["HeapAlloc", "HeapFree", "GetProcessHeap"] {
        assert!(
            with.artifact.imports.iter().any(|import| import.name == name),
            "a program that uses heap builtins must import {name}"
        );
    }
}
