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
    let (code, stdout, stderr) = run_output(
        "exhaust",
        "fn main() -> i64 {\n\
            let a: []u8 = arena_alloc(1048576);\n\
            print(slice_len(a));\n\
            let b: []u8 = arena_alloc(1);\n\
            print(999);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert_eq!(stdout, "1048576\n", "the trap must flush what was printed");
}

#[test]
fn buf_overflow_traps_after_flushing() {
    let (code, stdout, stderr) = run_output(
        "buf-overflow",
        "fn main() -> i64 {\n\
            var buf: Buf = buf_new(2);\n\
            buf = buf_push(buf, 1);\n\
            buf = buf_push(buf, 2);\n\
            print(buf.len);\n\
            buf = buf_push(buf, 3);\n\
            print(999);\n\
            return 0;\n\
        }",
    );
    assert_eq!(code, Some(3), "stderr: {stderr}");
    assert_eq!(stdout, "2\n", "the trap must flush what was printed");
}
