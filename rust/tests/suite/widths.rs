//! The 0.2 `usize` index type: bindings, parameters, returns, arrays and casts.
//!
//! `usize` is 64-bit on the only target. In 0.2.0 it is backed by a signed
//! 64-bit slot, so its supported range is 0..i64.max and a negative literal is
//! a diagnostic rather than a wrapped value.

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-widths-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_source(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn first_code(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("check").arg(&path).arg("--json")
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout);
    let marker = "\"code\": \"";
    text.find(marker)
        .map(|at| text[at + marker.len()..].chars().take_while(|c| *c != '"').collect())
        .unwrap_or_default()
}

#[test]
fn usize_binding_prints_its_value() {
    assert_eq!(
        run_source("binding", "fn main() -> i64 { let n: usize = 42; print(n); return 0; }"),
        "42\n"
    );
}

#[test]
fn usize_parameter_and_return_work() {
    assert_eq!(
        run_source("call", "fn bump(n: usize) -> usize { return n + 1; }\n\
            fn main() -> i64 { print(bump(41)); return 0; }"),
        "42\n"
    );
}

#[test]
fn usize_array_reads_and_writes() {
    assert_eq!(
        run_source("array", "fn main() -> i64 {\n\
            var a: [3]usize = [1, 2, 3];\n\
            a[1] = a[1] + 39;\n\
            print(a[1]);\n\
            return 0;\n\
        }"),
        "41\n"
    );
}

#[test]
fn usize_round_trips_through_a_cast() {
    assert_eq!(
        run_source("cast", "fn main() -> i64 {\n\
            let n: usize = 7;\n\
            print(n as i64);\n\
            let m: usize = 9 as usize;\n\
            print(m);\n\
            return 0;\n\
        }"),
        "7\n9\n"
    );
}

#[test]
fn a_negative_literal_does_not_initialize_usize() {
    assert_eq!(
        first_code("negative", "fn main() -> i64 { let n: usize = -1; return 0; }"),
        "E3022"
    );
}

#[test]
fn a_float_does_not_initialize_usize() {
    assert_eq!(
        first_code("float", "fn main() -> i64 { let n: usize = 1.5; return 0; }"),
        "E3020"
    );
}

#[test]
fn main_must_return_i64() {
    assert_eq!(
        first_code("main", "fn main() -> usize { return 0; }"),
        "E3011"
    );
}

#[test]
fn u8_binds_and_prints_max() {
    assert_eq!(
        run_source("u8-max", "fn main() -> i64 { let x: u8 = 255; print(x); return 0; }"),
        "255\n"
    );
}

#[test]
fn u8_literal_overflow_is_e3023() {
    assert_eq!(
        first_code("u8-overflow", "fn main() -> i64 { let x: u8 = 256; return 0; }"),
        "E3023"
    );
}

#[test]
fn u8_negative_is_e3022() {
    assert_eq!(
        first_code("u8-neg", "fn main() -> i64 { let x: u8 = -1; return 0; }"),
        "E3022"
    );
}

#[test]
fn u8_cast_masks_the_low_byte() {
    assert_eq!(
        run_source("u8-cast", "fn main() -> i64 { print(300 as u8); return 0; }"),
        "44\n"
    );
}

#[test]
fn u8_requires_a_cast_from_i64() {
    assert_eq!(
        first_code("u8-i64", "fn main() -> i64 { let y: i64 = 1; let x: u8 = y; return 0; }"),
        "E3020"
    );
}

#[test]
fn u8_parameter_return_and_array_work() {
    assert_eq!(
        run_source("u8-call", "fn echo(x: u8) -> u8 { return x; }\n\
            fn main() -> i64 {\n\
                var a: [2]u8 = [1, 2];\n\
                a[0] = 255;\n\
                print(echo(a[0]));\n\
                return 0;\n\
            }"),
        "255\n"
    );
}

#[test]
fn u32_binds_and_prints_max() {
    assert_eq!(
        run_source("u32-max", "fn main() -> i64 { let x: u32 = 4294967295; print(x); return 0; }"),
        "4294967295\n"
    );
}

#[test]
fn u32_literal_overflow_is_e3023() {
    assert_eq!(
        first_code("u32-overflow", "fn main() -> i64 { let x: u32 = 4294967296; return 0; }"),
        "E3023"
    );
}

#[test]
fn u32_cast_wraps_at_32_bits() {
    assert_eq!(
        run_source("u32-cast", "fn main() -> i64 { print((4294967296 + 1) as u32); return 0; }"),
        "1\n"
    );
}

#[test]
fn f64_as_u8_truncates_toward_zero() {
    assert_eq!(
        run_source("f64-u8", "fn main() -> i64 { print(3.9 as u8); return 0; }"),
        "3\n"
    );
}

#[test]
fn u8_arithmetic_widens_until_an_explicit_cast() {
    assert_eq!(
        run_source("u8-arith", "fn main() -> i64 {\n\
            let a: u8 = 200;\n\
            let b: u8 = 100;\n\
            print(a as i64 + b as i64);\n\
            print((a as i64 + b as i64) as u8);\n\
            return 0;\n\
        }"),
        "300\n44\n"
    );
}

#[test]
fn u64_holds_the_max_literal_and_compares_equal() {
    assert_eq!(
        run_source("u64-max", "fn main() -> i64 {\n\
            let x: u64 = 18446744073709551615;\n\
            print(x == x);\n\
            return 0;\n\
        }"),
        "1\n"
    );
}

#[test]
fn u64_unsigned_greater_than_works_above_i64_max() {
    assert_eq!(
        run_source("u64-gt", "fn main() -> i64 { print(ucmp_gt(18446744073709551615, 0)); return 0; }"),
        "1\n"
    );
}

#[test]
fn u64_unsigned_less_than_works_above_i64_max() {
    assert_eq!(
        run_source("u64-lt", "fn main() -> i64 { print(ucmp_lt(0, 18446744073709551615)); return 0; }"),
        "1\n"
    );
}

#[test]
fn u64_unsigned_division_is_not_signed() {
    assert_eq!(
        run_source("u64-div", "fn main() -> i64 { print(udiv(18446744073709551615, 2)); return 0; }"),
        "9223372036854775807\n"
    );
}

#[test]
fn u64_unsigned_remainder_is_not_signed() {
    assert_eq!(
        run_source("u64-mod", "fn main() -> i64 { print(umod(18446744073709551615, 2)); return 0; }"),
        "1\n"
    );
}

#[test]
fn u64_logical_shift_is_not_arithmetic() {
    assert_eq!(
        run_source("u64-shr", "fn main() -> i64 { print(ushr(18446744073709551615, 63)); return 0; }"),
        "1\n"
    );
}

#[test]
fn u64_negative_is_e3022() {
    assert_eq!(
        first_code("u64-neg", "fn main() -> i64 { let x: u64 = -1; return 0; }"),
        "E3022"
    );
}

#[test]
fn u64_requires_a_cast_from_i64() {
    assert_eq!(
        first_code("u64-i64", "fn main() -> i64 { let y: i64 = 1; let x: u64 = y; return 0; }"),
        "E3020"
    );
}

#[test]
fn u64_cast_round_trip_reaches_the_unsigned_range() {
    assert_eq!(
        run_source("u64-cast", "fn main() -> i64 {\n\
            let x: u64 = (0 - 1) as u64;\n\
            print(ucmp_gt(x, 0));\n\
            return 0;\n\
        }"),
        "1\n"
    );
}

#[test]
fn u64_parameter_and_return_work() {
    assert_eq!(
        run_source("u64-call", "fn id(x: u64) -> u64 { return x; }\n\
            fn main() -> i64 { print(ucmp_gt(id(18446744073709551615), 0)); return 0; }"),
        "1\n"
    );
}

#[test]
fn u64_literal_one_past_max_is_rejected() {
    assert_eq!(
        first_code("u64-over", "fn main() -> i64 { let x: u64 = 18446744073709551616; return 0; }"),
        "E1003"
    );
}

fn slots_of(source: &str) -> usize {
    let mut program = cairn_rs::parser::parse(source, "<compact>").expect("parse");
    cairn_rs::sema::analyze(&mut program, "<compact>").expect("analyze");
    program.functions[0].slots
}

#[test]
fn compact_u8_array_reserves_bytes_not_slots() {
    assert_eq!(
        slots_of("fn main() -> i64 { var a: [16]u8 = [0; 16]; return 0; }"),
        2,
        "16 u8 elements must occupy two 8-byte frame slots"
    );
    assert_eq!(
        slots_of("fn main() -> i64 { var a: [3]u8 = [1, 2, 3]; return 0; }"),
        1,
        "3 u8 elements must occupy one frame slot"
    );
}

#[test]
fn compact_u32_array_reserves_four_bytes_per_element() {
    assert_eq!(
        slots_of("fn main() -> i64 { var a: [4]u32 = [1, 2, 3, 4]; return 0; }"),
        2,
        "4 u32 elements occupy 16 bytes, two frame slots"
    );
    assert_eq!(
        slots_of("fn main() -> i64 { var a: [2]u32 = [1, 2]; return 0; }"),
        1,
        "2 u32 elements occupy 8 bytes, one frame slot"
    );
}

#[test]
fn compact_u8_array_reads_static_and_dynamic_indices() {
    assert_eq!(
        run_source("compact-u8-read", "fn main() -> i64 {\n\
            var a: [4]u8 = [1, 2, 3, 4];\n\
            var sum: i64 = 0;\n\
            for i in 0..4 { sum = sum + a[i]; }\n\
            print(a[2]);\n\
            print(sum);\n\
            return 0;\n\
        }"),
        "3\n10\n"
    );
}

#[test]
fn compact_u8_array_stores_bytes_without_overwriting_neighbours() {
    assert_eq!(
        run_source("compact-u8-store", "fn main() -> i64 {\n\
            var a: [4]u8 = [1, 2, 3, 4];\n\
            var keep: i64 = 77;\n\
            a[1] = 255;\n\
            a[3] = 9;\n\
            print(a[0]);\n\
            print(a[1]);\n\
            print(a[2]);\n\
            print(a[3]);\n\
            print(keep);\n\
            return 0;\n\
        }"),
        "1\n255\n3\n9\n77\n"
    );
}

#[test]
fn compact_u32_array_reads_and_writes_above_i64_max() {
    assert_eq!(
        run_source("compact-u32", "fn main() -> i64 {\n\
            var a: [3]u32 = [1, 2, 3];\n\
            var keep: i64 = 88;\n\
            a[1] = 4294967295 as u32;\n\
            print(a[0]);\n\
            print(a[1]);\n\
            print(a[2]);\n\
            print(keep);\n\
            return 0;\n\
        }"),
        "1\n4294967295\n3\n88\n"
    );
}

fn run_no_optimize(name: &str, source: &str) -> String {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path).arg("--no-optimize")
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn compact_u8_array_parameter_works_in_both_modes() {
    let source = "fn sum(a: [4]u8) -> i64 {\n\
        return a[0] as i64 + a[1] as i64 + a[2] as i64 + a[3] as i64;\n\
    }\n\
    fn main() -> i64 {\n\
        var a: [4]u8 = [1, 2, 3, 4];\n\
        print(sum(a));\n\
        return 0;\n\
    }";
    assert_eq!(run_source("compact-param-opt", source), "10\n");
    assert_eq!(run_no_optimize("compact-param-noopt", source), "10\n");
}

#[test]
fn compact_u8_array_fill_and_dynamic_store_work() {
    let source = "fn main() -> i64 {\n\
        var a: [8]u8 = [0; 8];\n\
        for i in 0..8 { a[i] = (i + 1) as u8; }\n\
        var sum: i64 = 0;\n\
        for i in 0..8 { sum = sum + a[i]; }\n\
        print(sum);\n\
        return 0;\n\
    }";
    assert_eq!(run_source("compact-fill-opt", source), "36\n");
    assert_eq!(run_no_optimize("compact-fill-noopt", source), "36\n");
}