//! P7: the Linux ELF target (ADR-420).

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-elf-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn build_linux(hello: &Path, out: &Path) {
    let status = std::process::Command::new(binary())
        .arg("build").arg(hello).arg("--target").arg("linux").arg("-o").arg(out)
        .status().expect("build the Rust binary before running this test");
    assert!(status.success(), "linux build failed");
}

#[test]
fn build_target_linux_writes_a_verified_elf() {
    let folder = scratch("one");
    let out = folder.join("hello.elf");
    build_linux(&root().join("examples").join("hello.crn"), &out);
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..4], b"\x7fELF");
    assert_eq!(bytes[4], 2, "not a 64-bit ELF");
    assert_eq!(u16::from_le_bytes([bytes[16], bytes[17]]), 2, "not ET_EXEC");
    assert_eq!(u16::from_le_bytes([bytes[18], bytes[19]]), 62, "not x86-64");
    let entry = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
    assert_eq!(entry, 0x401000, "entry is not .text");
    assert_eq!(u16::from_le_bytes([bytes[56], bytes[57]]), 2, "program headers");
    assert!(cairn_rs::elf::verify(&bytes).is_empty(), "{:?}", cairn_rs::elf::verify(&bytes));

    // Deterministic: the same source builds the same bytes.
    let again = folder.join("again.elf");
    build_linux(&root().join("examples").join("hello.crn"), &again);
    assert_eq!(bytes, std::fs::read(&again).unwrap(), "the ELF build is not deterministic");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_linux_target_has_no_imports() {
    // The runtime emits write and exit syscalls, so an artifact must carry no
    // import labels; the ELF linker rejects any fixup that names one.
    let build = cairn_rs::builder::compile_source_for(
        "fn main() -> i64 { print(7); return 0; }",
        "<target>",
        true,
        cairn_rs::target::Target::Linux,
    )
    .unwrap();
    assert_eq!(&build.image[..4], b"\x7fELF");
    assert!(build.artifact.imports.iter().all(|import| !build.artifact.text_labels.contains_key(format!("iat.{}", import.name).as_str())));
}

fn wsl_ready() -> bool {
    std::process::Command::new("wsl").arg("sh").arg("-c").arg("true")
        .output().map(|output| output.status.success()).unwrap_or(false)
}

/// A Windows path as the WSL mount path for the same file.
fn wsl_path(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    let bytes = text.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' {
        format!("/mnt/{}{}", (bytes[0] as char).to_ascii_lowercase(), &text[2..])
    } else {
        text
    }
}

#[test]
fn the_linux_image_runs_under_wsl() {
    // The structural checks say the image is well formed; this says it runs.
    // A host without WSL keeps the structural test and skips this one.
    if !wsl_ready() {
        eprintln!("no WSL on this host: the execution check is skipped");
        return;
    }
    let folder = scratch("wsl-run");
    let out = folder.join("hello.elf");
    build_linux(&root().join("examples").join("hello.crn"), &out);
    let mounted = wsl_path(&out);
    let script = format!("cp {} /tmp/cairn-hello && chmod +x /tmp/cairn-hello && /tmp/cairn-hello", mounted);
    let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(&script)
        .output().expect("wsl runs");
    assert!(run.status.success(), "the image failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_linux_image_reads_stdin_under_wsl() {
    if !wsl_ready() { return; }
    let folder = scratch("wsl-stdin");
    let source = folder.join("read.crn");
    std::fs::write(&source, "fn main() -> i64 {\n    let c: i64 = read_char();\n    print(c);\n    let d: i64 = read_char();\n    print(d);\n    return 0;\n}\n").unwrap();
    let out = folder.join("read.elf");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("--target").arg("linux").arg("-o").arg(&out)
        .status().expect("build runs");
    assert!(status.success());
    let script = format!("cp {} /tmp/cairn-read && chmod +x /tmp/cairn-read && printf AB | /tmp/cairn-read", wsl_path(&out));
    let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(&script).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "65\n66\n");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_linux_image_reads_its_arguments() {
    if !wsl_ready() { return; }
    let folder = scratch("wsl-argv");
    let source = folder.join("args.crn");
    std::fs::write(&source, "fn main() -> i64 {\n    print(argc());\n    print(arg_byte(0, 0));\n    print(arg_byte(1, 0));\n    print(arg_byte(1, 1));\n    return 0;\n}\n").unwrap();
    let out = folder.join("args.elf");
    let status = std::process::Command::new(binary())
        .arg("build").arg(&source).arg("--target").arg("linux").arg("-o").arg(&out)
        .status().expect("build runs");
    assert!(status.success());
    // argv[0] is the program path, argv[1] is "hello".
    let script = format!("cp {} /tmp/cairn-args && chmod +x /tmp/cairn-args && /tmp/cairn-args hello", wsl_path(&out));
    let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(&script).output().unwrap();
    let text = String::from_utf8_lossy(&run.stdout).into_owned();
    let lines: Vec<String> = text.lines().map(|line| line.trim().to_string()).collect();
    assert_eq!(lines[0], "2", "argc: {:?}", lines);
    assert_eq!(lines[1], "47", "argv[0][0] should be '/': {:?}", lines);
    assert_eq!(lines[2], "104", "argv[1][0] should be 'h': {:?}", lines);
    assert_eq!(lines[3], "101", "argv[1][1] should be 'e': {:?}", lines);
    let _ = std::fs::remove_dir_all(&folder);
}


#[test]
fn the_arena_is_bss_not_file_bytes() {
    // The writable segment is zero reservation: loaders supply it beyond the
    // file content (ELF filesz < memsz; PE VirtualSize > SizeOfRawData), so the
    // 16 MiB arena costs no file bytes and a >4 MiB allocation runs instead of
    // trapping (limits-plan milestone A1).
    let source = "fn main() -> i64 { let b: Buf = buf_new(6000000); print(slice_len(buf_view(b))); return 0; }";
    let linux = cairn_rs::builder::compile_source_for(source, "<bss>", true, cairn_rs::target::Target::Linux).unwrap();
    assert!(linux.image.len() < 1_000_000, "the ELF carries the arena in the file: {} bytes", linux.image.len());
    let filesz = u64::from_le_bytes(linux.image[64 + 56 + 32..64 + 56 + 40].try_into().unwrap());
    let memsz = u64::from_le_bytes(linux.image[64 + 56 + 40..64 + 56 + 48].try_into().unwrap());
    assert!(memsz >= cairn_rs::runtime::ARENA_SIZE as u64 && filesz < memsz, "rw segment filesz {filesz} memsz {memsz}");
    assert!(cairn_rs::elf::verify(&linux.image).is_empty(), "{:?}", cairn_rs::elf::verify(&linux.image));
    let windows = cairn_rs::builder::compile_source_for(source, "<bss>", true, cairn_rs::target::Target::Windows).unwrap();
    assert!(windows.image.len() < 1_000_000, "the PE carries the arena in the file: {} bytes", windows.image.len());
    let size_of_image = u32::from_le_bytes(windows.image[0x98 + 56..0x98 + 60].try_into().unwrap());
    assert!(size_of_image as i64 > cairn_rs::runtime::ARENA_SIZE, "SizeOfImage {size_of_image:#x} does not cover the arena");
    let problems = cairn_rs::verify::verify_image(&windows.image);
    assert!(problems.is_empty(), "PE verify: {problems:?}");
    // Behaviour: the >4 MiB allocation completes on the native runner, and the
    // same source as a Linux ELF answers under WSL when one is present.
    let folder = scratch("bss-run");
    let file = folder.join("big.crn");
    std::fs::write(&file, source).unwrap();
    let run = std::process::Command::new(binary()).arg("run").arg(&file).output().expect("the runner executes");
    assert!(run.status.success(), "6 MiB arena allocation trapped");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "0\n");
    if wsl_ready() {
        let out = folder.join("big.elf");
        build_linux(&file, &out);
        let script = format!("cp {} /tmp/cairn-big && chmod +x /tmp/cairn-big && /tmp/cairn-big", wsl_path(&out));
        let elf_run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(&script).output().unwrap();
        assert!(elf_run.status.success(), "the ELF failed: {}", String::from_utf8_lossy(&elf_run.stderr));
        assert_eq!(String::from_utf8_lossy(&elf_run.stdout), "0\n");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_syscall_builtin_writes_and_exits_on_linux() {
    // ADR-607: syscall(nr, a, b, c) is the Linux ABI (rax = number,
    // rdi/rsi/rdx = args). On Windows the same call traps with exit 3 at run
    // time; Windows programs use extern kernel32 calls instead.
    let source = "fn main() -> i64 {\n    let msg: []u8 = b\"hi\\n\";\n    let n: i64 = syscall(1, 1, slice_data(msg), slice_len(msg));\n    let e: i64 = syscall(60, 7, 0, 0);\n    print(e);\n    return 0;\n}\n";
    let folder = scratch("syscall-run");
    let file = folder.join("sys.crn");
    std::fs::write(&file, source).unwrap();
    let windows = cairn_rs::builder::compile_source_for(source, "<syscall>", true, cairn_rs::target::Target::Windows).unwrap();
    let exe = folder.join("sys.exe");
    std::fs::write(&exe, &windows.image).unwrap();
    let run = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(run.status.code(), Some(3), "syscall must trap on the Windows target");
    if !wsl_ready() {
        eprintln!("no WSL on this host: the syscall execution check is skipped");
        return;
    }
    let out = folder.join("sys.elf");
    build_linux(&file, &out);
    // A script file, not `sh -c`: wsl.exe does not preserve `$?` through its
    // argument joining, so the exit code would read back as 0.
    let probe = folder.join("probe.sh");
    std::fs::write(&probe, format!("cp {} /tmp/cairn-sys\nchmod +x /tmp/cairn-sys\n/tmp/cairn-sys\necho \"rc=$?\"\n", wsl_path(&out))).unwrap();
    let elf_run = std::process::Command::new("wsl").arg("sh").arg(&wsl_path(&probe)).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&elf_run.stdout), "hi\nrc=7\n", "write syscall output and exit code");
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn linux_syscalls_preserve_register_homes() {
    // rdi is a callee-saved home and r11 an extra one, but the Linux ABI passes
    // the first argument in rdi and SYSCALL itself overwrites r11. Every helper
    // that enters the kernel must hand both back to the function that called it.
    if !wsl_ready() {
        eprintln!("no WSL on this host: the register home check is skipped");
        return;
    }
    let source = r#"
fn by_flush(a: i64, b: i64, c: i64, d: i64) -> i64 {
    var e: i64 = a + b; var f: i64 = c + d;
    flush();
    return a * 100000 + b * 10000 + c * 1000 + d * 100 + e * 10 + f;
}
fn by_read(a: i64, b: i64, c: i64, d: i64) -> i64 {
    var e: i64 = a + b; var f: i64 = c + d;
    if read_char() != 65 { return 0; }
    return a * 100000 + b * 10000 + c * 1000 + d * 100 + e * 10 + f;
}
fn by_syscall(a: i64, b: i64, c: i64, d: i64) -> i64 {
    var e: i64 = a + b; var f: i64 = c + d; var g: i64 = d + d;
    let pid: i64 = syscall(39, 0, 0, 0);
    if pid < 1 { return 0; }
    return a * 1000000 + b * 100000 + c * 10000 + d * 1000 + e * 100 + f * 10 + g;
}
fn by_full_buffer(a: i64, b: i64, c: i64, d: i64) -> i64 {
    var e: i64 = a + b; var i: i64 = 0;
    while i < 70000 { print_char(46); i = i + 1; }
    print_char(10);
    return a * 100000000 + b * 10000000 + c * 1000000 + d * 100000 + e * 10000 + i;
}
fn main() -> i64 {
    print(1);
    let flushed: i64 = by_flush(1, 2, 3, 4);
    let read: i64 = by_read(1, 2, 3, 4);
    let called: i64 = by_syscall(1, 2, 3, 4);
    let filled: i64 = by_full_buffer(1, 2, 3, 4);
    print(flushed); print(read); print(called); print(filled);
    return 0;
}
"#;
    let folder = scratch("register-homes");
    let file = folder.join("homes.crn");
    std::fs::write(&file, source).unwrap();
    let out = folder.join("homes.elf");
    build_linux(&file, &out);
    // A clobbered loop counter never reaches its bound, so the run is capped.
    let script = format!(
        "cp {} /tmp/cairn-homes && chmod +x /tmp/cairn-homes && printf A | timeout 10 /tmp/cairn-homes | head -c 200000",
        wsl_path(&out));
    let run = std::process::Command::new("wsl").arg("sh").arg("-c").arg(&script).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let answers: Vec<&str> = stdout.lines().filter(|line| !line.starts_with('.')).collect();
    assert_eq!(answers, ["1", "123437", "123437", "1234378", "123500000"],
               "a live value did not survive a kernel call");
    let _ = std::fs::remove_dir_all(&folder);
}
