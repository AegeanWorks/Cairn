//! Entry point for the Rust compiler: the user-facing commands and the canonical
//! JSON/dump commands the parity gate compares against the frozen manifest.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;

/// One-shot bump allocator for the compiler process.
///
/// Every CLI invocation compiles exactly one source and exits, so memory the
/// AST and diagnostics release could only be handed back to a malloc arena that
/// dies moments later. Allocating by pointer bump removes the allocator
/// bookkeeping and every free on the critical path; the OS reclaims the chunks
/// at process exit, exactly as it already does for the leaked AST.
#[derive(Default)]
struct Bump {
    current: usize,
    end: usize,
}

const BUMP_CHUNK: usize = 1 << 20;

struct BumpAllocator(Mutex<Bump>);

unsafe impl GlobalAlloc for BumpAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        if size == 0 {
            return layout.align() as *mut u8;
        }
        let align = layout.align();
        let mut bump = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut start = (bump.current + align - 1) & !(align - 1);
        if start.checked_add(size).map_or(true, |end| end > bump.end) {
            let chunk = BUMP_CHUNK.max(size.saturating_add(align));
            let chunk_layout = Layout::from_size_align_unchecked(chunk, 4096.max(align));
            let block = System.alloc(chunk_layout);
            if block.is_null() {
                return std::ptr::null_mut();
            }
            bump.current = block as usize;
            bump.end = block as usize + chunk;
            start = (bump.current + align - 1) & !(align - 1);
        }
        bump.current = start + size;
        start as *mut u8
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {
        // The process exits after one command; chunks are intentionally kept.
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size <= layout.size() {
            return ptr;
        }
        let mut bump = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // A Vec or String that is growing usually owns the most recent bump
        // allocation, so extending it in place avoids both the copy and the
        // abandoned buffer that a fresh allocation would leave behind.
        if ptr as usize + layout.size() == bump.current
            && (ptr as usize).checked_add(new_size).is_some_and(|end| end <= bump.end)
        {
            bump.current = ptr as usize + new_size;
            return ptr;
        }
        drop(bump);
        let new_layout = Layout::from_size_align_unchecked(new_size, layout.align());
        let fresh = self.alloc(new_layout);
        if !fresh.is_null() {
            std::ptr::copy_nonoverlapping(ptr, fresh, layout.size());
        }
        fresh
    }
}

#[global_allocator]
static ALLOCATOR: BumpAllocator = BumpAllocator(Mutex::new(Bump { current: 0, end: 0 }));

use std::io::Write;
use std::path::{Path, PathBuf};

/// Lowercase hex of a byte buffer into one contiguous String (one allocation).
fn hex_bytes(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0xF) as usize] as char);
    }
    out
}

/// Convert CRLF and lone CR to LF without allocating another source buffer.
fn normalize_newlines(source: String) -> String {
    if !source.contains('\r') {
        return source;
    }
    let mut bytes = source.into_bytes();
    let mut read = 0;
    let mut write = 0;
    while read < bytes.len() {
        if bytes[read] == b'\r' {
            bytes[write] = b'\n';
            read += 1;
            if bytes.get(read) == Some(&b'\n') {
                read += 1;
            }
        } else {
            bytes[write] = bytes[read];
            read += 1;
        }
        write += 1;
    }
    bytes.truncate(write);
    // Only ASCII CR/LF bytes are changed; UTF-8 multibyte sequences stay intact.
    String::from_utf8(bytes).expect("newline normalization preserves UTF-8")
}

#[cfg(test)]
mod normalization_tests {
    use super::normalize_newlines;

    #[test]
    fn matches_reference_for_mixed_newlines_and_unicode() {
        let alphabet = ['a', '\r', '\n', '€', '\u{feff}'];
        for len in 0..=6 {
            for mut value in 0..alphabet.len().pow(len) {
                let mut source = String::new();
                for _ in 0..len {
                    source.push(alphabet[value % alphabet.len()]);
                    value /= alphabet.len();
                }
                let expected = source.replace("\r\n", "\n").replace('\r', "\n");
                assert_eq!(normalize_newlines(source), expected);
            }
        }
    }
}

/// Read a source file and normalise it the way the reference compiler did.
fn read_source(path: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(mut source) => {
            if source.starts_with('\u{feff}') {
                let prefix_len = source.len() - source.trim_start_matches('\u{feff}').len();
                source.drain(..prefix_len);
            }
            normalize_newlines(source)
        }
        Err(error) => {
            eprintln!("cannot read {}: {}", path, error);
            std::process::exit(2);
        }
    }
}

/// Compile or print the stable diagnostic lines and exit with the compile-error code.
// Every CLI command compiles once and then exits. Wrapping the result in
// ManuallyDrop lets the OS reclaim the AST at process exit instead of paying
// an explicit teardown of tens of thousands of nodes on the critical path.
fn compile_or_exit(source: String, path: &str, optimise: bool)
    -> std::mem::ManuallyDrop<cairn_rs::builder::Build> {
    compile_or_exit_for(source, path, optimise, cairn_rs::target::Target::Windows, false)
}

fn compile_or_exit_for(
    source: String,
    path: &str,
    optimise: bool,
    target: cairn_rs::target::Target,
    debug_info: bool,
) -> std::mem::ManuallyDrop<cairn_rs::builder::Build> {
    match cairn_rs::builder::compile_source_for_owned_debug(source, path, optimise, target, debug_info) {
        Ok(build) => std::mem::ManuallyDrop::new(build),
        Err(error) => {
            for diagnostic in &error.diagnostics {
                println!("ERROR[{},{},{},{}]", diagnostic.code,
                         diagnostic.message, diagnostic.fix, diagnostic.span.start);
            }
            std::process::exit(1);
        }
    }
}

/// Write an image to a process-unique temporary executable.
fn write_temp_exe(image: &[u8]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "cairn-rs-run-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    let exe = folder.join("program.exe");
    if let Err(error) = cairn_rs::builder::write_executable(&exe, image) {
        eprintln!("cannot write {}: {}", exe.display(), error);
        std::process::exit(2);
    }
    exe
}

/// A 128-bit key over the image bytes from two independent 64-bit word-wise
/// hashes; the file name also carries the length, so a colliding key cannot
/// silently substitute another program without also matching its exact size.
fn fnv128(bytes: &[u8]) -> (u64, u64) {
    let mut a: u64 = 0xcbf29ce484222325;
    let mut b: u64 = 0x6c62272e07bb0142;
    let mut chunks = bytes.chunks_exact(8);
    while let Some(chunk) = chunks.next() {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        a = (a ^ word).wrapping_mul(0x100000001b3);
        a = a.rotate_left(27) ^ (a >> 33);
        b = b.wrapping_add(word).wrapping_mul(0x9e3779b97f4a7c15);
        b = b.rotate_left(31) ^ (b >> 29);
    }
    let tail = chunks.remainder();
    let mut packed = tail.len() as u64;
    for &byte in tail {
        packed = (packed << 8) | byte as u64;
    }
    a = (a ^ packed).wrapping_mul(0x100000001b3);
    b = (b ^ packed.rotate_left(17)).wrapping_mul(0x9e3779b97f4a7c15);
    a ^= a >> 33;
    a = a.wrapping_mul(0xff51afd7ed558ccd);
    a ^= a >> 33;
    b ^= b >> 33;
    b = b.wrapping_mul(0xc4ceb9fe1a85ec53);
    b ^= b >> 33;
    (a, b)
}

/// The cache cap: entries beyond it evict oldest-first, one list pass on a
/// miss write, so the folder stays bounded without a periodic sweep.
const RUN_CACHE_CAP: usize = 256;

/// The compiled image's cached executable, kept warm so repeat runs skip the
/// first-execution scan the OS charges every freshly written exe (measured
/// 32.5 ms first run against 8.6 ms for a warm file). The image is compiled
/// fresh on every run, so the hash key is of the exact bytes about to execute
/// and a stale binary cannot be served. Returns the path and whether it is a
/// cache entry (a throwaway temp must be deleted after the run; a cache
/// entry must not be).
fn cached_executable(image: &[u8]) -> (std::path::PathBuf, bool) {
    let folder = std::env::temp_dir().join("cairn-run-cache");
    if std::fs::create_dir_all(&folder).is_err() {
        return (write_temp_exe(image), false);
    }
    let (a, b) = fnv128(image);
    let exe = folder.join(format!("{:016x}{:016x}-{}.exe", a, b, image.len()));
    if !exe.is_file() {
        if cairn_rs::builder::write_executable(&exe, image).is_err() {
            return (write_temp_exe(image), false);
        }
        evict_run_cache(&folder);
    }
    (exe, true)
}

fn evict_run_cache(folder: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .map(|entry| (entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH), entry.path()))
        .collect();
    if files.len() <= RUN_CACHE_CAP {
        return;
    }
    files.sort();
    let excess = files.len() - RUN_CACHE_CAP;
    for (_, path) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// Run a built program inheriting stdio directly (no pipe creation or reader
/// threads) for the non-JSON `run` path. Returns `None` if spawning fails.
fn execute_inherited(exe: &Path, timeout_secs: u64) -> Option<(i64, bool)> {
    let mut child = std::process::Command::new(exe).spawn().ok()?;
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(timeout_secs);
    let mut done = None;
    let started = std::time::Instant::now();
    while std::time::Instant::now() < deadline {
        // hygiene: allow the run timeout must kill after a deadline and std has no
        // event-driven timed kill.
        match child.try_wait() {
            Ok(Some(status)) => { done = Some(status); break; }
            Ok(None) => {
                let elapsed = started.elapsed();
                let step = if elapsed >= std::time::Duration::from_millis(500) { 10 }
                    else if elapsed >= std::time::Duration::from_millis(30) { 1 }
                    else { 0 };
                if step > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(step)); // hygiene: allow std has no event-driven timed wait; the hot phase above covers short programs, this sleep only backs off for long ones
                }
            }
            Err(_) => break,
        }
    }
    if done.is_none() {
        let _ = child.kill();
    }
    let status = child.wait().unwrap();
    Some((status.code().unwrap_or(-1) as u32 as i64, done.is_none()))
}

/// Run a built program with captured streams and a wall-clock timeout.
fn execute(exe: &Path, timeout_secs: u64) -> (i64, bool, Vec<u8>, Vec<u8>) {
    let child = std::process::Command::new(exe)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    match child {
        Ok(mut child) => {
            // Drain both pipes on threads while the child runs: without
            // concurrent readers a program printing more than the pipe
            // buffer blocks on WriteFile forever while the poll below
            // waits for an exit that never comes, and the timeout kills
            // a healthy program (found on hex_io's 400k-line output).
            let mut stdout_pipe = child.stdout.take();
            let mut stderr_pipe = child.stderr.take();
            let out_reader = std::thread::spawn(move || {
                let mut buffer = Vec::new();
                if let Some(pipe) = stdout_pipe.as_mut() {
                    use std::io::Read;
                    let _ = pipe.read_to_end(&mut buffer);
                }
                buffer
            });
            let err_reader = std::thread::spawn(move || {
                let mut buffer = Vec::new();
                if let Some(pipe) = stderr_pipe.as_mut() {
                    use std::io::Read;
                    let _ = pipe.read_to_end(&mut buffer);
                }
                buffer
            });
            let deadline = std::time::Instant::now()
                + std::time::Duration::from_secs(timeout_secs);
            let mut done = None;
            let started = std::time::Instant::now();
            while std::time::Instant::now() < deadline {
                // hygiene: allow the run timeout must kill after a deadline and std has no
                // event-driven timed kill. A short program pays the poll's
                // sleep as pure added latency, so the loop polls hot for the
                // first 30 ms - try_wait is one cheap syscall - then backs
                // off to 1 ms and 10 ms sleeps for long programs.
                match child.try_wait() {
                    Ok(Some(status)) => { done = Some(status); break; }
                    Ok(None) => {
                        let elapsed = started.elapsed();
                        let step = if elapsed >= std::time::Duration::from_millis(500) { 10 }
                            else if elapsed >= std::time::Duration::from_millis(30) { 1 }
                            else { 0 };
                        if step > 0 {
                            std::thread::sleep(std::time::Duration::from_millis(step)); // hygiene: allow std has no event-driven timed wait; the hot phase above covers short programs, this sleep only backs off for long ones
                        }
                    }
                    Err(_) => break,
                }
            }
            if done.is_none() {
                let _ = child.kill();
            }
            let status = child.wait().unwrap();
            let out = out_reader.join().unwrap_or_default();
            let err = err_reader.join().unwrap_or_default();
            (status.code().unwrap_or(-1) as u32 as i64,
             done.is_none(), out, err)
        }
        Err(_) => (-1, false, Vec::new(), Vec::new()),
    }
}

/// The run envelope shared by `run --json` and the parity `runjson` command.
/// When the program trapped (exit code 3 and not timed out) the envelope
/// carries a structured `trap` object `{file, line, kind}` parsed from the
/// trap message on stderr (ADR-744); a run without a trap keeps the exact
/// envelope it always had, so existing golden hashes do not move.
fn run_report(display: &str, returncode: i64, timed_out: bool,
              out: &[u8], err: &[u8]) -> String {
    let string = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let stderr = string(err);
    let trap = if returncode == 3 && !timed_out {
        cairn_rs::runtime::parse_trap(&stderr).map(|report| format!(
            ",\n  \"trap\": {{\n    \"file\": {},\n    \"line\": {},\n    \"kind\": {}\n  }}",
            cairn_rs::diagnostics::json_string(&report.file),
            report.line,
            cairn_rs::diagnostics::json_string(&report.kind)))
        .unwrap_or_default()
    } else {
        String::new()
    };
    format!("{{\n  \"ok\": {},\n  \"path\": {},\n  \"returncode\": {},\n  \"timed_out\": {},\n  \"stdout\": {},\n  \"stderr\": {}{},\n  \"diagnostics\": []\n}}",
            if timed_out || returncode != 0 { "false" } else { "true" },
            cairn_rs::diagnostics::json_string(display), returncode, timed_out,
            cairn_rs::diagnostics::json_string(&string(out)),
            cairn_rs::diagnostics::json_string(&stderr),
            trap)
}

/// Report a package failure as E2007 and exit 2 (usage or bad input).
fn package_failure(error: &cairn_rs::manifest::PackageError) -> ! {
    eprintln!("package: E2007: {}", error.message);
    eprintln!("  fix: {}", error.fix);
    std::process::exit(2);
}

fn package_command(arguments: &[String]) {
    let Some(subcommand) = arguments.first().map(|value| value.as_str()) else {
        eprintln!("package: missing subcommand (expected 'new' or 'list')");
        std::process::exit(2);
    };
    match subcommand {
        "new" => {
            let mut name: Option<&str> = None;
            let mut dir: Option<&str> = None;
            let mut force = false;
            let mut index = 1;
            while index < arguments.len() {
                match arguments[index].as_str() {
                    "--dir" => {
                        index += 1;
                        match arguments.get(index) {
                            Some(value) => dir = Some(value.as_str()),
                            None => {
                                eprintln!("package new: --dir needs a directory");
                                std::process::exit(2);
                            }
                        }
                    }
                    "--force" => force = true,
                    other if other.starts_with('-') => {
                        eprintln!("package new: unexpected argument '{}'", other);
                        std::process::exit(2);
                    }
                    other if name.is_none() => name = Some(other),
                    other => {
                        eprintln!("package new: unexpected argument '{}'", other);
                        std::process::exit(2);
                    }
                }
                index += 1;
            }
            let Some(name) = name else {
                eprintln!("package new: missing package name");
                std::process::exit(2);
            };
            let base = dir.map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("."));
            match cairn_rs::package::new(name, &base, force) {
                Ok(path) => println!("created {}", path.display()),
                Err(error) => package_failure(&error),
            }
        }
        "list" => {
            let mut target: Option<&str> = None;
            for argument in &arguments[1..] {
                if argument.starts_with('-') || target.is_some() {
                    eprintln!("package list: unexpected argument '{}'", argument);
                    std::process::exit(2);
                }
                target = Some(argument.as_str());
            }
            let path = target.map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("."));
            let report = cairn_rs::package::find_manifest(&path)
                .and_then(|manifest_path| cairn_rs::package::describe(&manifest_path));
            match report {
                Ok(text) => print!("{}", text),
                Err(error) => package_failure(&error),
            }
        }
        other => {
            eprintln!("package: unknown package subcommand '{}' (expected 'new' or 'list')", other);
            std::process::exit(2);
        }
    }
}

/// Print the verification verdict for one image and exit with its status code.
fn verify_and_report(display: &str, image: &[u8], kind: &str, json: bool) -> ! {
    let problems = cairn_rs::verify::verify_image(image);
    if json {
        let items = problems.iter().map(|problem| format!(
            "    {{\n      \"code\": {},\n      \"detail\": {}\n    }}",
            cairn_rs::diagnostics::json_string(problem.code),
            cairn_rs::diagnostics::json_string(&problem.detail)))
            .collect::<Vec<_>>().join(",\n");
        let problems_json = if problems.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n{}\n  ]", items)
        };
        println!("{{\n  \"ok\": true,\n  \"path\": {},\n  \"kind\": {},\n  \"image_bytes\": {},\n  \"problems\": {},\n  \"diagnostics\": []\n}}",
                 cairn_rs::diagnostics::json_string(display),
                 cairn_rs::diagnostics::json_string(kind),
                 image.len(), problems_json);
    } else if problems.is_empty() {
        println!("verified {} ({} bytes)", display, image.len());
    } else {
        for problem in &problems {
            println!("{} {}", problem.code, problem.detail);
        }
    }
    std::process::exit(if problems.is_empty() { 0 } else { 1 });
}

/// The CLI body, run on a dedicated large-stack worker: parse, analysis
/// and code generation all recurse per expression nesting level, and on
/// the default 1-8 MiB stack a raw stack overflow (0xC00000FD, no
/// diagnostic, exit 3221225725) ended the process around 500 nested
/// parens in debug and 1,590 in release - input depth machine-generated
/// programs can reach. A 128 MiB worker stack keeps the ceiling far past
/// the 12,000-paren E2006 cap in both profiles - the float rewrite added
/// frames to the sema walk - so the diagnostic always wins the race.
fn main() {
    let worker = std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(cli_main);
    match worker {
        Ok(handle) => {
            if handle.join().is_err() {
                std::process::exit(1);
            }
        }
        Err(_) => cli_main(),
    }
}

fn cli_main() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.len() == 3 && arguments[1] == "runjson" {
        let path = &arguments[2];
        let source = read_source(path);
        let display = path.replace('/', "\\");
        let build = compile_or_exit(source, path, true);
        let exe = write_temp_exe(&build.image);
        let (returncode, timed_out, out, err) = execute(&exe, 30);
        let _ = std::fs::remove_file(&exe);
        println!("{}", run_report(&display, returncode, timed_out, &out, &err));
        return;
    }
    if arguments.len() >= 3 && arguments[1] == "test" {
        let source_path = &arguments[2];
        if arguments.len() > 3 {
            eprintln!("test: unexpected argument '{}'", arguments[3]);
            std::process::exit(2);
        }
        let text = match cairn_rs::builder::expand_imports_owned(read_source(source_path), source_path) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("test: {}", error.render(None));
                std::process::exit(2);
            }
        };
        let plan = match cairn_rs::testrunner::plan(&text, source_path) {
            Ok(plan) => plan,
            Err(message) => {
                eprintln!("test: {}", message);
                std::process::exit(2);
            }
        };
        let combined = format!("{}\n{}", text, plan.harness);
        let build = compile_or_exit(combined, source_path, true);
        let exe = write_temp_exe(&build.image);
        let (returncode, timed_out, out, err) = execute(&exe, 120);
        let _ = std::fs::remove_file(&exe);
        let completed = out.strip_suffix(cairn_rs::testrunner::COMPLETED.as_bytes());
        let _ = std::io::stdout().write_all(completed.unwrap_or(&out));
        let _ = std::io::stderr().write_all(&err);
        if timed_out {
            eprintln!("test: timed out after 120s");
            std::process::exit(1);
        }
        if completed.is_none() {
            eprintln!("test: the program stopped with exit code {} before every test finished", returncode);
            std::process::exit(1);
        }
        let failed = if returncode < 0 { 0 } else { returncode as usize };
        println!("failed {} of {}", failed, plan.names.len());
        std::process::exit(if failed == 0 { 0 } else { 1 });
    }
    if arguments.len() >= 3 && arguments[1] == "fmt" {
        let mut source: Option<&String> = None;
        let mut write = false;
        let mut check = false;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "--write" => write = true,
                "--check" => check = true,
                _ if source.is_none() => source = Some(&arguments[index]),
                other => {
                    eprintln!("fmt: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        let Some(source) = source else {
            eprintln!("fmt: missing source file");
            std::process::exit(2);
        };
        let text = read_source(source);
        let formatted = match cairn_rs::format::format_source(&text, source) {
            Ok(formatted) => formatted,
            Err(error) => {
                eprint!("{}", error.render(Some(&text)));
                std::process::exit(1);
            }
        };
        if check {
            if formatted == text {
                return;
            }
            eprintln!("fmt: {} is not canonical", source);
            std::process::exit(1);
        }
        if write {
            if formatted != text {
                if let Err(error) = std::fs::write(source, &formatted) {
                    eprintln!("fmt: cannot write {}: {}", source, error);
                    std::process::exit(2);
                }
            }
            return;
        }
        print!("{}", formatted);
        return;
    }
    if arguments.len() >= 2 && arguments[1] == "certify" {
        let mut root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut output: Option<PathBuf> = None;
        let mut tests: Option<PathBuf> = None;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "--root" | "--output" | "--tests" => {
                    let flag = arguments[index].clone();
                    index += 1;
                    let Some(value) = arguments.get(index) else {
                        eprintln!("certify: {} needs a path", flag);
                        std::process::exit(2);
                    };
                    let path = PathBuf::from(value);
                    match flag.as_str() {
                        "--root" => root = path,
                        "--output" => output = Some(path),
                        _ => tests = Some(path),
                    }
                }
                other => {
                    eprintln!("certify: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        match cairn_rs::certify::certificate_json(&root, output.as_deref(), tests.as_deref()) {
            Ok(json) => print!("{}", json),
            Err(message) => {
                eprintln!("certify: {}", message);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 2 && arguments[1] == "lsp" {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let code = match cairn_rs::lsp::serve(std::io::BufReader::new(stdin.lock()), stdout.lock()) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("lsp: {}", error);
                1
            }
        };
        std::process::exit(code);
    }
    if arguments.len() >= 2 && arguments[1] == "package" {
        package_command(&arguments[2..]);
        return;
    }
    if arguments.len() >= 2 && arguments[1] == "capabilities" {
        print!("{}", cairn_rs::capabilities::capabilities_json());
        return;
    }
    if arguments.len() >= 3 && arguments[1] == "build" {
        let mut sources: Vec<String> = Vec::new();
        let mut destination: Option<&Path> = None;
        let mut optimise = true;
        let mut json = false;
        let mut workers: usize = 1;
        let mut target = cairn_rs::target::Target::Windows;
        let mut cache_dir: Option<std::path::PathBuf> = None;
        let mut debug_info = false;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "-o" => {
                    index += 1;
                    match arguments.get(index) {
                        Some(value) => destination = Some(Path::new(value)),
                        None => {
                            eprintln!("build: -o needs a destination path");
                            std::process::exit(2);
                        }
                    }
                }
                "--no-optimize" => optimise = false,
                "--debug-info" => debug_info = true,
                "--jobs" => {
                    index += 1;
                    match arguments.get(index).and_then(|value| value.parse::<usize>().ok()) {
                        Some(value) if value > 0 => workers = value,
                        _ => {
                            eprintln!("build: --jobs needs a positive number");
                            std::process::exit(2);
                        }
                    }
                }
                "--cache" => {
                    index += 1;
                    match arguments.get(index) {
                        Some(value) => cache_dir = Some(std::path::PathBuf::from(value)),
                        None => {
                            eprintln!("build: --cache needs a directory");
                            std::process::exit(2);
                        }
                    }
                }
                "--target" => {
                    index += 1;
                    match arguments.get(index).and_then(|value| cairn_rs::target::Target::parse(value)) {
                        Some(value) => target = value,
                        None => {
                            eprintln!("build: --target needs windows or linux");
                            std::process::exit(2);
                        }
                    }
                }
                "--json" => json = true,
                _ if !arguments[index].starts_with('-') => sources.push(arguments[index].clone()),
                other => {
                    eprintln!("build: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        if debug_info {
            // The side-car line map is written from the compiled artifact, so a
            // cached image alone cannot produce it; debug builds skip the cache
            // (ADR-748).
            cache_dir = None;
        }
        if sources.is_empty() {
            eprintln!("build: missing source file");
            std::process::exit(2);
        }
        if sources.len() > 1 {
            // Several sources: one child per source, at most --jobs at a time.
            if destination.is_some() {
                eprintln!("build: -o names one output; omit it to build several sources");
                std::process::exit(2);
            }
            let jobs: Vec<cairn_rs::parallel::Job> = sources.iter().map(|source| cairn_rs::parallel::Job {
                source: source.clone(),
                output: cairn_rs::builder::output_path(std::path::Path::new(source), None)
                    .display().to_string(),
            }).collect();
            let executable = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("cairn-rs"));
            let outcomes = cairn_rs::parallel::run(&executable, &jobs, cache_dir.as_deref(), target.name(), optimise, workers, debug_info);
            let mut failures = 0;
            for outcome in &outcomes {
                if outcome.ok {
                    if json {
                        println!("{{\"output\": {}, \"cached\": {}}}", cairn_rs::diagnostics::json_string(&outcome.output), outcome.cached);
                    } else {
                        println!("{}{}", outcome.output, if outcome.cached { " (cached)" } else { "" });
                    }
                } else {
                    failures += 1;
                    eprintln!("build: {}: {}", outcome.output, outcome.message.trim());
                }
            }
            std::process::exit(if failures == 0 { 0 } else { 1 });
        }
        let source = &sources[0];
        let output = cairn_rs::builder::output_path(Path::new(source), destination);
        let text = read_source(source);
        let cached = false;
        let mut cache_key = String::new();
        if let Some(dir) = &cache_dir {
            cache_key = cairn_rs::cache::key_with(&text, target, optimise, debug_info);
            if let Some(image) = cairn_rs::cache::lookup(dir, &cache_key) {
                if let Err(error) = cairn_rs::builder::write_executable(&output, &image) {
                    eprintln!("cannot write {}: {}", output.display(), error);
                    std::process::exit(2);
                }
                if json {
                    println!("{{\n  \"ok\": true,\n  \"target\": {},\n  \"cached\": true,\n  \"source\": {},\n  \"output\": {},\n  \"image_bytes\": {},\n  \"diagnostics\": []\n}}",
                             cairn_rs::diagnostics::json_string(target.name()),
                             cairn_rs::diagnostics::json_string(source),
                             cairn_rs::diagnostics::json_string(&output.display().to_string()),
                             image.len());
                }
                return;
            }
        }
        let build = compile_or_exit_for(text, source, optimise, target, debug_info);
        if cache_dir.is_some() {
            let dir = cache_dir.as_ref().unwrap();
            if let Err(error) = cairn_rs::cache::store(dir, &cache_key, &build.image) {
                eprintln!("cache: {}", error);
            }
        }
        if let Err(error) = cairn_rs::builder::write_executable(&output, &build.image) {
            eprintln!("cannot write {}: {}", output.display(), error);
            std::process::exit(2);
        }
        if debug_info {
            if let Err(error) = cairn_rs::debug_map::write(
                &output, source, target.name(), &build.artifact.debug_functions) {
                eprintln!("cannot write {}: {}",
                    cairn_rs::debug_map::side_car_path(&output).display(), error);
                std::process::exit(2);
            }
        }
        if json {
            println!("{{\n  \"ok\": true,\n  \"target\": {},\n  \"cached\": {},\n  \"source\": {},\n  \"output\": {},\n  \"image_bytes\": {},\n  \"folded\": {},\n  \"diagnostics\": []\n}}",
                     cairn_rs::diagnostics::json_string(target.name()),
                     cached,
                     cairn_rs::diagnostics::json_string(source),
                     cairn_rs::diagnostics::json_string(&output.display().to_string()),
                     build.image.len(), build.folded);
        }
        return;
    }
    if arguments.len() >= 3 && arguments[1] == "run" {
        let mut source: Option<&String> = None;
        let mut optimise = true;
        let mut json = false;
        let mut timeout = 30u64;
        let mut debug_info = false;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "--no-optimize" => optimise = false,
                "--json" => json = true,
                "--debug-info" => debug_info = true,
                "--timeout" => {
                    index += 1;
                    match arguments.get(index).and_then(|value| value.parse().ok()) {
                        Some(seconds) => timeout = seconds,
                        None => {
                            eprintln!("run: --timeout needs a whole number of seconds");
                            std::process::exit(2);
                        }
                    }
                }
                _ if source.is_none() => source = Some(&arguments[index]),
                other => {
                    eprintln!("run: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        let Some(source) = source else {
            eprintln!("run: missing source file");
            std::process::exit(2);
        };
        let text = read_source(source);
        let display = source.replace('/', "\\");
        let build = compile_or_exit_for(text, source, optimise, cairn_rs::target::Target::Windows, debug_info);
        let (mut exe, mut cached) = cached_executable(&build.image);
        if !json {
            let result = execute_inherited(&exe, timeout);
            let (returncode, timed_out) = match result {
                Some(pair) => pair,
                None if cached => {
                    // The spawn failed: a corrupt or deleted cache entry heals
                    // through a fresh write.
                    let _ = std::fs::remove_file(&exe);
                    exe = write_temp_exe(&build.image);
                    cached = false;
                    execute_inherited(&exe, timeout).unwrap_or((-1, false))
                }
                None => (-1, false),
            };
            if !cached {
                let _ = std::fs::remove_file(&exe);
            }
            if timed_out {
                eprintln!("run: timed out after {}s", timeout);
                std::process::exit(1);
            }
            std::process::exit(returncode as i32);
        }
        let (mut returncode, mut timed_out, mut out, mut err) = execute(&exe, timeout);
        if cached && !timed_out && returncode == -1 && out.is_empty() && err.is_empty() {
            // The spawn failed: a corrupt or deleted cache entry heals
            // through a fresh write. A program that legitimately printed
            // nothing and exited -1 just runs again and answers the same.
            let _ = std::fs::remove_file(&exe);
            exe = write_temp_exe(&build.image);
            cached = false;
            let (code, done, stdout, stderr) = execute(&exe, timeout);
            returncode = code;
            timed_out = done;
            out = stdout;
            err = stderr;
        }
        if !cached {
            let _ = std::fs::remove_file(&exe);
        }
        if json {
            println!("{}", run_report(&display, returncode, timed_out, &out, &err));
            return;
        }
        let _ = std::io::stdout().write_all(&out);
        let _ = std::io::stderr().write_all(&err);
        if timed_out {
            eprintln!("run: timed out after {}s", timeout);
            std::process::exit(1);
        }
        std::process::exit(returncode as i32);
    }
    if arguments.len() >= 3 && arguments[1] == "verify" {
        let mut target: Option<&String> = None;
        let mut json = false;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "--json" => json = true,
                _ if target.is_none() => target = Some(&arguments[index]),
                other => {
                    eprintln!("verify: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        let Some(target) = target else {
            eprintln!("verify: missing source or executable");
            std::process::exit(2);
        };
        let display = target.replace('/', "\\");
        if target.to_lowercase().ends_with(".crn") {
            if json {
                let text = read_source(target);
                print!("{}", cairn_rs::cli::verify_json(&text, &display));
                return;
            }
            let text = read_source(target);
            let build = compile_or_exit(text, target, true);
            verify_and_report(&display, &build.image, "source", false);
        }
        let image = match std::fs::read(target) {
            Ok(image) => image,
            Err(error) => {
                eprintln!("cannot read {}: {}", target, error);
                std::process::exit(2);
            }
        };
        verify_and_report(&display, &image, "image", json);
    }
    if arguments.len() >= 3 && arguments[1] == "listing" {
        let mut target: Option<&String> = None;
        let mut json = false;
        let mut optimise = true;
        let mut index = 2;
        while index < arguments.len() {
            match arguments[index].as_str() {
                "--json" => json = true,
                "--no-optimize" => optimise = false,
                _ if target.is_none() => target = Some(&arguments[index]),
                other => {
                    eprintln!("listing: unexpected argument '{}'", other);
                    std::process::exit(2);
                }
            }
            index += 1;
        }
        let Some(target) = target else {
            eprintln!("listing: missing source file");
            std::process::exit(2);
        };
        let display = target.replace('/', "\\");
        let text = read_source(target);
        if json {
            print!("{}", cairn_rs::cli::listing_json(&text, &display));
            return;
        }
        let build = compile_or_exit(text, target, optimise);
        print!("{}", cairn_rs::listing::render_listing(&build.artifact).unwrap_or_default());
        return;
    }
    if arguments.len() == 3 && arguments[1] == "verifyjson" {
        let normalized = read_source(&arguments[2]);
        let display = arguments[2].replace('/', "\\");
        print!("{}", cairn_rs::cli::verify_json(&normalized, &display));
        return;
    }
    if arguments.len() == 3 && arguments[1] == "listjson" {
        let normalized = read_source(&arguments[2]);
        let display = arguments[2].replace('/', "\\");
        print!("{}", cairn_rs::cli::listing_json(&normalized, &display));
        return;
    }
    if (arguments.len() == 4 || arguments.len() == 5) && arguments[1] == "buildexe" {
        let optimize = arguments.get(4).map(|flag| flag != "--no-optimize").unwrap_or(true);
        let normalized = read_source(&arguments[2]);
        match cairn_rs::builder::compile_source_for_owned(normalized, &arguments[2], optimize, cairn_rs::target::Target::Windows) {
            Ok(build) => {
                let destination = Path::new(&arguments[3]);
                if let Err(error) =
                    cairn_rs::builder::write_executable(destination, &build.image) {
                    eprintln!("cannot write {}: {}", destination.display(), error);
                    std::process::exit(2);
                }
            }
            Err(error) => {
                for diagnostic in &error.diagnostics {
                    println!("ERROR[{},{},{},{}]", diagnostic.code,
                             diagnostic.message, diagnostic.fix,
                             diagnostic.span.start);
                }
                std::process::exit(1);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "buildimage" {
        let normalized = read_source(&arguments[2]);
        match cairn_rs::builder::compile_source_for_owned(normalized, &arguments[2], true, cairn_rs::target::Target::Windows) {
            Ok(build) => {
                let hex = hex_bytes(&build.image);
                println!("FOLDED {}", build.folded);
                println!("SIZE {}", build.image.len());
                println!("IMAGE {}", hex);
            }
            Err(error) => {
                for diagnostic in &error.diagnostics {
                    println!("ERROR[{},{},{},{}]", diagnostic.code,
                             diagnostic.message, diagnostic.fix,
                             diagnostic.span.start);
                }
            }
        }
        return;
    }
    if (arguments.len() == 3 || (arguments.len() == 4 && arguments[3] == "--json")) && arguments[1] == "check" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let display = arguments[2].replace('/', "\\");
                let (report, passed) = cairn_rs::cli::check_json_owned(normalized, &display);
                print!("{}", report);
                if !passed {
                    // ADR-003's exit contract: exit 1 is a compile failure.
                    std::process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 2 && arguments[1] == "capjson" {
        print!("{}", cairn_rs::capabilities::capabilities_json());
        return;
    }
    if arguments.len() == 2 && arguments[1] == "runtime" {
        let (asm, rodata, writable) = cairn_rs::runtime::emit_all();
        let hex = hex_bytes;
        let mut lines = vec![format!("CODE {}", hex(&asm.code))];
        let mut labels: Vec<_> = asm.labels.iter().collect();
        labels.sort_by(|left, right| left.0.cmp(right.0));
        lines.push(format!("LABELS {}", labels.iter()
            .map(|(name, offset)| format!("{}={}", name, offset))
            .collect::<Vec<_>>().join("|")));
        lines.push(format!("FIXUPS {}", asm.fixups.iter()
            .map(|(offset, target)| format!("{}={}", offset, target.as_ref()))
            .collect::<Vec<_>>().join("|")));
        lines.push(format!("RODATA {}", hex(&rodata.data)));
        lines.push(format!("ROLABELS {}", rodata.labels.iter()
            .map(|(name, offset)| format!("{}={}", name, offset))
            .collect::<Vec<_>>().join("|")));
        lines.push(format!("WRSIZE {}", writable.len()));
        lines.push(format!("WRLABELS {}", writable.labels.iter()
            .map(|(name, offset)| format!("{}={}", name, offset))
            .collect::<Vec<_>>().join("|")));
        println!("{}", lines.join("\n"));
        return;
    }
    if arguments.len() == 3 && arguments[1] == "lower" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        Ok(cairn_rs::optimize::lower_for_loops(&analysed))
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "copyprop" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let lowered = cairn_rs::optimize::lower_for_loops(&analysed);
                        let mut result = lowered;
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "codegen" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|mut parsed| {
                        cairn_rs::sema::analyze(&mut parsed, &arguments[2])?;
                        let _ = cairn_rs::pipeline::Pipeline::new()
                            .run(&mut parsed, &arguments[2]);
                        Ok(parsed)
                    });
                match program {
                    Ok(program) => {
                        let artifact = cairn_rs::generator::CodeGenerator::new()
                            .with_source(&arguments[2]).generate(&program);
                        let hex = hex_bytes;
                        let mut lines = vec![format!("TEXT {}", hex(&artifact.text))];
                        let mut text_labels: Vec<(&std::rc::Rc<str>, &usize)> = artifact.text_labels.iter().collect();
                        text_labels.sort_by(|left, right| left.0.as_ref().cmp(right.0.as_ref()));
                        lines.push(format!("LABELS {}", text_labels.iter()
                            .map(|(name, offset)| format!("{}={}", name.as_ref(), offset))
                            .collect::<Vec<_>>().join("|")));
                        lines.push(format!("FIXUPS {}", artifact.fixups.iter()
                            .map(|(offset, target)| format!("{}={}", offset, target.as_ref()))
                            .collect::<Vec<_>>().join("|")));
                        lines.push(format!("RODATA {}", hex(&artifact.rodata.data)));
                        lines.push(format!("ROLABELS {}", artifact.rodata.labels.iter()
                            .map(|(name, offset)| format!("{}={}", name, offset))
                            .collect::<Vec<_>>().join("|")));
                        let mut writable_bytes = artifact.writable.clone();
                        if artifact.writable_len() > writable_bytes.len() {
                            writable_bytes.resize(artifact.writable_len(), 0);
                        }
                        lines.push(format!("WRITABLE {}", hex(&writable_bytes)));
                        lines.push(format!("WRLABELS {}", artifact.writable_labels.iter()
                            .map(|(name, offset)| format!("{}={}", name, offset))
                            .collect::<Vec<_>>().join("|")));
                        println!("{}", lines.join("\n"));
                    }
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "magic" {
        let text = std::fs::read_to_string(&arguments[2]).unwrap_or_else(|error| {
            eprintln!("cannot read {}: {}", arguments[2], error);
            std::process::exit(2);
        });
        for line in text.lines() {
            let divisor = line.parse::<i128>().unwrap_or(0);
            match cairn_rs::codegen::magic_division_parameters(divisor) {
                Some((multiplier, shift)) => println!("{} -> {},{}", line, multiplier, shift),
                None => println!("{} -> NONE", line),
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "final" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let mut result = cairn_rs::optimize::lower_for_loops(&analysed);
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        cairn_rs::optimize::apply_algebraic_simplification(&mut result);
                        cairn_rs::optimize::apply_constant_loop_unrolling(&mut result);
                        cairn_rs::optimize::apply_countdown_latches(&mut result);
                        let first = cairn_rs::optimize::apply_odd_pair_fusion(&mut result);
                        if first > 0 {
                            result = cairn_rs::optimize::Optimizer::new().fold_program(&result);
                            cairn_rs::optimize::apply_odd_pair_fusion(&mut result);
                        }
                        cairn_rs::optimize::apply_shift_loop_unrolling(&mut result);
                        cairn_rs::optimize::apply_induction_strength_reduction(&mut result);
                        cairn_rs::optimize::apply_loop_invariant_hoisting(&mut result);
                        cairn_rs::optimize::apply_counted_loop_duplication(&mut result);
                        cairn_rs::optimize::apply_bottom_test_rotation(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "fuse" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let mut result = cairn_rs::optimize::lower_for_loops(&analysed);
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        cairn_rs::optimize::apply_algebraic_simplification(&mut result);
                        cairn_rs::optimize::apply_countdown_latches(&mut result);
                        let first = cairn_rs::optimize::apply_odd_pair_fusion(&mut result);
                        if first > 0 {
                            let mut folded = cairn_rs::optimize::Optimizer::new()
                                .fold_program(&result);
                            cairn_rs::optimize::apply_odd_pair_fusion(&mut folded);
                            result = folded;
                        }
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "inline" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let mut result = analysed;
                        cairn_rs::optimize::apply_pure_inlining(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "unroll" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let mut result = cairn_rs::optimize::lower_for_loops(&analysed);
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        cairn_rs::optimize::apply_algebraic_simplification(&mut result);
                        cairn_rs::optimize::apply_constant_loop_unrolling(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "count" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let mut result = cairn_rs::optimize::lower_for_loops(&analysed);
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        cairn_rs::optimize::apply_algebraic_simplification(&mut result);
                        cairn_rs::optimize::apply_countdown_latches(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "alg" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            Ok(source) => {
                let normalized = normalize_newlines(source);
                let program = cairn_rs::parser::parse(&normalized, &arguments[2])
                    .and_then(|parsed| {
                        let mut analysed = parsed;
                        cairn_rs::sema::analyze(&mut analysed, &arguments[2])?;
                        let lowered = cairn_rs::optimize::lower_for_loops(&analysed);
                        let mut result = lowered;
                        cairn_rs::optimize::apply_copy_propagation(&mut result);
                        cairn_rs::optimize::apply_algebraic_simplification(&mut result);
                        Ok(result)
                    });
                match program {
                    Ok(program) => println!("{}", cairn_rs::dump::program_dump(&program)),
                    Err(error) => {
                        for diagnostic in &error.diagnostics {
                            println!("ERROR[{},{},{},{}]", diagnostic.code,
                                     diagnostic.message, diagnostic.fix,
                                     diagnostic.span.start);
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "fold" {
        let text = std::fs::read_to_string(&arguments[2]).unwrap_or_else(|error| {
            eprintln!("cannot read {}: {}", arguments[2], error);
            std::process::exit(2);
        });
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let answer = match fields.as_slice() {
                ["BIN", op, left, right] => {
                    let left = left.parse::<i128>().unwrap_or(0);
                    let right = right.parse::<i128>().unwrap_or(0);
                    cairn_rs::optimize::fold_constant(op, left, right)
                }
                ["UN", op, value] => {
                    cairn_rs::optimize::fold_unary(op, value.parse::<i128>().unwrap_or(0))
                }
                _ => None,
            };
            match answer {
                Some(value) => println!("{} -> {}", line, value),
                None => println!("{} -> NONE", line),
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "pe" {
        match cairn_rs::spec::dump(Path::new(&arguments[2])) {
            Ok(dump) => print!("{}", dump),
            Err(error) => {
                eprintln!("cannot dump {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[1] == "dump" {
        let path = Path::new(&arguments[2]);
        match std::fs::read_to_string(path) {
            // Python's text-mode read translates CRLF and bare CR to LF; mirror that so spans
            // and offsets match the reference compiler exactly.
            Ok(source) => {
                let normalized = normalize_newlines(source);
                print!("{}", cairn_rs::dump::dump_source(&normalized, &arguments[2]));
            }
            Err(error) => {
                eprintln!("cannot read {}: {}", arguments[2], error);
                std::process::exit(2);
            }
        }
        return;
    }
    println!("cairn-rs {} ({})", cairn_rs::version::VERSION,
             cairn_rs::version::LANGUAGE_VERSION);
}
