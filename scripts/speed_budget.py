"""Speed budget gate for the Cairn front end.

The arena gate guards memory; this one guards time. It measures the two
workloads every front-end wave touches - walking the whole library and
compiling it - and fails when either drifts past its budget. Timing is noisy,
so each workload runs once untimed, then three times, and the best run is
kept; the budgets sit just under twice the warmed measurement, so a doubling
fails and noise does not.

Targets are fixed here, not derived from the last run (G-005): a wave that
moves them needs an ADR, and an optimization that only re-measures is a
failure.

ADR-548 halved both budgets on the user's instruction. ADR-638 lowered both to
100 ms on the user's instruction after the memory layouts and helper lowerings
brought the warmed best-of-five runs to roughly 72-87 ms walk and 77-98 ms
compile, depending on host load.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIBRARY = ROOT / "lib" / "core.crn"
COMPILER = ROOT / "rust" / "target" / "debug" / "cairn-rs.exe"

BUDGET = {
    "walk": 100,       # compile the library and type_check every function
    "compile": 100,    # compile the library and emit every function
}
ROUNDS = 5

COMMON = """
extern fn CreateFileA(name: *u8, access: i64, share: i64, security: *u8, disposition: i64, flags: i64, template: *u8) -> i64;
extern fn GetFileSize(handle: i64, high: *u8) -> i64;
extern fn ReadFile(handle: i64, buffer: *u8, to_read: i64, read: *u8, overlapped: *u8) -> i64;
extern fn CloseHandle(handle: i64) -> i64;
fn null_ptr() -> []u8 {
    let zero: []u8 = slice_from(0, 0);
    return zero;
}
fn main() -> i64 {
    let name: []u8 = b"__PATH__";
    let handle: i64 = CreateFileA(name, 2147483648, 1, null_ptr(), 3, 0, null_ptr());
    if handle == 0 - 1 { print(0 - 1); return 0; }
    let size: i64 = GetFileSize(handle, null_ptr());
    let joined: Buf = buf_new(size);
    let filled: Buf = buf_reserve(joined, size);
    let space: []u8 = buf_view(filled);
    let counter: []u8 = arena_alloc(8);
    let ok: i64 = ReadFile(handle, space, size, counter, null_ptr());
    CloseHandle(handle);
    let tokens: Buf = tokens_new(space);
    let count: i64 = tokenize(space, tokens);
    let tv: []u8 = buf_view(tokens);
__BODY__
}
"""

BODIES = {
    "walk": """    let nodes: Buf = nodes_new(8192);
    let types: Buf = types_new(4096);
    let sigs: Buf = sigs_new(1024);
    let errors: Buf = errors_new(2048);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    print(functions);
    print(error_count(errors));
    return 0;""",
    "compile": """    let nodes: Buf = nodes_new(8192);
    let text: Buf = compile_program(space, tv, nodes);
    print(slice_len(buf_view(text)));
    return 0;""",
}


def fail(why: str, fix: str) -> int:
    print("Why: " + why)
    print("Fix: " + fix)
    return 1


def timed(probe: Path) -> tuple[float, str, int]:
    # One warm-up run pays the page cache and the antivirus scan; timing it would
    # make the gate a measure of the machine's mood rather than of the compiler.
    subprocess.run([str(COMPILER), "run", str(probe)], capture_output=True, text=True, timeout=600)
    best = float("inf")
    last = ""
    code = 0
    for _ in range(ROUNDS):
        start = time.perf_counter()
        result = subprocess.run(
            [str(COMPILER), "run", str(probe)],
            capture_output=True,
            text=True,
            timeout=600,
        )
        elapsed = (time.perf_counter() - start) * 1000.0
        code = result.returncode
        last = result.stdout.strip()
        if code != 0:
            return elapsed, last, code
        best = min(best, elapsed)
    return best, last, code


def main() -> int:
    if not COMPILER.is_file():
        return fail(str(COMPILER) + " is not built", "run `cargo build --quiet --manifest-path rust/Cargo.toml` first")
    library = LIBRARY.read_text()
    print("speed budget: best of " + str(ROUNDS) + " runs, " + str(len(library)) + " bytes of library")
    worst = 0
    with tempfile.TemporaryDirectory(prefix="cairn-speed-") as folder:
        for name, budget in BUDGET.items():
            body = BODIES[name]
            script = Path(folder) / (name + ".crn")
            script.write_text(library + "\n" + COMMON.replace("__PATH__", LIBRARY.as_posix()).replace("__BODY__", body))
            elapsed, output, code = timed(script)
            if code != 0:
                return fail(name + " exited " + str(code) + ": " + output[:200], "fix the workload before timing it")
            print("  " + name.ljust(8) + str(round(elapsed)).rjust(7) + " ms   budget " + str(budget).rjust(6) + " ms")
            if elapsed > budget:
                worst = max(worst, elapsed)
    if worst:
        return fail(
            "a workload ran past its budget: " + str(round(worst)) + " ms",
            "profile it, fix the regression, or move the budget with an ADR",
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())