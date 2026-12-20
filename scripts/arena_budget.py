"""Arena budget gate for the Cairn front end.

The self-hosted front end runs inside the runtime arena (16 MiB since the BSS change). When the library grew past
it the only symptom was a trap three layers down, and finding the cause took a
day of bisecting buffer sizes by hand. This gate makes the limit explicit: it
measures every buffer the whole-library walk reserves, prints the breakdown,
and fails while the arena still has room, so growth is a red gate with a number
instead of a mystery.

The budgets are a ratchet, not a ceiling (ADR-487): they sit just above the
walk, so every few waves the gate fires and the next wave has to reclaim memory
instead of spending it. This revision sits below the previous measurement on
purpose (ADR-488): the gate failed until the walk stopped accumulating nodes.
ADR-548 halved both again on the user's instruction; the packed token record
reclaimed the token buffer (503,448 bytes), so ADR-562 lowered the budgets a
third time (the user's instruction) to 450,000 / 850,000 against a measured
503,448 / 915,696. ADR-631..633 shrank the token buffer to 4-byte records and
the walk's node/type/signature/error reservations; ADR-639 removed the stale
shape tables and folded batched pushes, leaving the gate green at 699,418 total
and 269,240 tokens.
  total  <= 850,000 bytes
  tokens <= 450,000 bytes
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIBRARY = ROOT / "lib" / "core.crn"
COMPILER = ROOT / "rust" / "target" / "debug" / "cairn-rs.exe"
ARENA_SIZE = 16 << 20
TOTAL_BUDGET = 850_000
TOKENS_BUDGET = 450_000

PROBE = """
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
    let nodes: Buf = nodes_new(__NODES__);
    let types: Buf = types_new(1024);
    let sigs: Buf = sigs_new(1024);
    let errors: Buf = errors_new(2048);
    let functions: i64 = type_check(space, tv, nodes, types, sigs, errors, count);
    print(size);
    print(slice_len(buf_view(tokens)));
    print(slice_len(buf_view(nodes)));
    print(slice_len(buf_view(types)));
    print(slice_len(buf_view(sigs)));
    print(slice_len(buf_view(errors)));
    print(functions);
    return 0;
}
"""


def fail(why: str, fix: str) -> int:
    print("Why: " + why)
    print("Fix: " + fix)
    return 1


def main() -> int:
    if not LIBRARY.is_file():
        return fail(str(LIBRARY) + " is missing", "run the gate from the repository checkout")
    if not COMPILER.is_file():
        return fail(
            str(COMPILER) + " is not built",
            "run `cargo build --quiet --manifest-path rust/Cargo.toml` first",
        )

    library = LIBRARY.read_text()
    probe = library + "\n" + PROBE.replace("__PATH__", LIBRARY.as_posix()).replace("__NODES__", "6144") + "\n"
    with tempfile.TemporaryDirectory(prefix="cairn-arena-") as folder:
        script = Path(folder) / "arena_budget.crn"
        script.write_text(probe)
        result = subprocess.run(
            [str(COMPILER), "run", str(script)],
            capture_output=True,
            text=True,
            timeout=600,
        )

    if result.returncode != 0:
        return fail(
            "the front-end walk exited " + str(result.returncode) + ", which is the arena trap",
            "lower the walk's reservations or shrink the library; see ADR-486",
        )

    words = result.stdout.split()[-7:]
    numbers = [int(word) for word in words]
    if len(numbers) != 7:
        return fail("the probe did not print seven measurements", "check the probe template")

    source, tokens, nodes, types, sigs, errors, functions = numbers
    total = source + tokens + nodes + types + sigs + errors
    rows = [
        ("source", source),
        ("tokens", tokens),
        ("nodes", nodes),
        ("types", types),
        ("sigs", sigs),
        ("errors", errors),
    ]
    width = max(len(name) for name, _ in rows) + 1
    print("arena budget: " + str(functions) + " functions walked, " + str(source) + " bytes of library")
    for name, value in rows:
        print("  " + name.ljust(width) + str(value).rjust(9) + "  " + format(value / (1 << 20), ".2f").rjust(6) + " MiB")
    print("  " + "total".ljust(width) + str(total).rjust(9) + "  " + format(total / (1 << 20), ".2f").rjust(6) + " MiB")
    print("  " + "budget".ljust(width) + str(TOTAL_BUDGET).rjust(9) + "  " + format(TOTAL_BUDGET / (1 << 20), ".2f").rjust(6) + " MiB")
    print("  " + "headroom".ljust(width) + str(TOTAL_BUDGET - total).rjust(9) + "  " + format((TOTAL_BUDGET - total) / (1 << 20), ".2f").rjust(6) + " MiB to the budget")
    print("  " + "arena".ljust(width) + str(ARENA_SIZE - total).rjust(9) + "  " + format((ARENA_SIZE - total) / (1 << 20), ".2f").rjust(6) + " MiB to the trap")

    if tokens > TOKENS_BUDGET:
        return fail(
            "the token buffer is " + str(tokens) + " bytes, over its " + str(TOKENS_BUDGET) + "-byte budget",
            "tokens_new reserves 4 + (count + 8) * 4 + 8 + wide * 8 bytes; reduce the library or its wide payloads",
        )
    if total > TOTAL_BUDGET:
        over = total - TOTAL_BUDGET
        return fail(
            "the front end reserves " + str(total) + " bytes, " + str(over) + " over its " + str(TOTAL_BUDGET) + "-byte budget",
            "shrink the largest row above - const tables for emitters, or an exact reservation",
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())