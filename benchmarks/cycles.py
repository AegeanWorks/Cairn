"""Cycle-count evidence for the benchmark registry, resistant to window drift.

Wall-clock runs of one binary can move by 10 to 20 percent between windows when
the host is busy, which has repeatedly made ``run_benchmarks.py --save`` refuse
or, worse, record the window instead of the compiler (ADR-240, ADR-243). This
tool avoids wall clock. On Windows it reads each child's
``QueryProcessCycleTime`` after exit, interleaves Cairn, a copy of the Cairn
binary and the C twin in one session, and derives the control band from the
identical pair exactly as ``paired.py`` does for wall-clock verdicts. A verdict
outside that band therefore describes work, not the clock.

Usage: python benchmarks/cycles.py [--pin CORE] [--rounds N] [--filter TEXT]
"""
from __future__ import annotations

import ctypes
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from benchmarks import run_benchmarks as harness

ROUNDS = 21
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000


def open_for_query(pid: int):
    """A queryable handle to a live child, independent of subprocess internals."""
    kernel32 = ctypes.windll.kernel32
    kernel32.OpenProcess.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_uint32]
    kernel32.OpenProcess.restype = ctypes.c_void_p
    handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        raise RuntimeError(f"OpenProcess failed for pid {pid}")
    return handle


def close_handle(handle) -> None:
    ctypes.windll.kernel32.CloseHandle(ctypes.c_void_p(handle))


def cycles_of(executable: Path, stdin: Optional[bytes]) -> int:
    """Process cycle time of one run, in cycles (Windows only)."""
    if os.name != "nt":
        raise RuntimeError("no process cycle counter on this platform; "
                           "use benchmarks/paired.py for a wall-clock verdict")
    child = subprocess.Popen([str(executable)], stdin=subprocess.PIPE,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    query = open_for_query(child.pid)
    try:
        child.communicate(stdin, timeout=600)
        if child.returncode != 0:
            raise RuntimeError(f"{executable.name} exited {child.returncode}")
        kernel32 = ctypes.windll.kernel32
        kernel32.QueryProcessCycleTime.argtypes = [
            ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulonglong)]
        kernel32.QueryProcessCycleTime.restype = ctypes.c_int
        cycles = ctypes.c_ulonglong(0)
        if not kernel32.QueryProcessCycleTime(ctypes.c_void_p(query),
                                              ctypes.byref(cycles)):
            raise RuntimeError(f"QueryProcessCycleTime failed for {executable.name}")
        return cycles.value
    finally:
        close_handle(query)


def interleave(timers: Dict[str, Callable[[], int]],
               rounds: int) -> Dict[str, List[int]]:
    """Sample every timer in alternating order across the same rounds."""
    names = list(timers)
    samples: Dict[str, List[int]] = {name: [] for name in names}
    for index in range(rounds):
        order = names if index % 2 == 0 else list(reversed(names))
        for name in order:
            samples[name].append(timers[name]())
    return samples


def band(samples: List[float], fraction: int = 10) -> Tuple[float, float]:
    """The central 80 percent of an identical-binary control run."""
    ordered = sorted(samples)
    trim = max(1, len(ordered) // fraction)
    return ordered[trim], ordered[-trim - 1]


def verdict(ratio: float, control: Tuple[float, float]) -> str:
    """A win only when the ratio is outside the identical-binary band."""
    if ratio < control[0]:
        return "faster"
    if ratio > control[1]:
        return "slower"
    return "tie"


def measure(case, folder: Path, rounds: int):
    """Control band and Cairn/C ratios for one case, or None without a twin."""
    compiler = harness.find_c_compiler()
    if compiler is None:
        return None
    cairn = folder / f"{case.name}.cairn.exe"
    harness.build_cairn(harness.ROOT / case.cairn, cairn)
    copy = folder / f"{case.name}.copy.exe"
    copy.write_bytes(cairn.read_bytes())
    twin = folder / f"{case.name}.c.exe"
    if harness.build_c(compiler, harness.ROOT / case.c_source, twin) is None:
        return None
    samples = interleave({
        "cairn": lambda: cycles_of(cairn, case.stdin),
        "copy": lambda: cycles_of(copy, case.stdin),
        "c": lambda: cycles_of(twin, case.stdin),
    }, rounds)
    control = band([a / b for a, b in zip(samples["cairn"], samples["copy"])])
    ratios = [a / b for a, b in zip(samples["cairn"], samples["c"])]
    cairn_min = min(samples["cairn"])
    c_min = min(samples["c"])
    return {
        "control": control,
        "minimum": (cairn_min, c_min, cairn_min / c_min),
        "median": (statistics.median(samples["cairn"]),
                   statistics.median(samples["c"]),
                   statistics.median(ratios)),
        "verdict": verdict(statistics.median(ratios), control),
    }


def main(argv=None) -> int:
    arguments = list(argv if argv is not None else sys.argv[1:])
    rounds = ROUNDS
    core: Optional[int] = None
    wanted = ""
    while arguments:
        flag = arguments.pop(0)
        if flag == "--rounds" and arguments:
            rounds = int(arguments.pop(0))
        elif flag == "--pin" and arguments:
            core = int(arguments.pop(0))
        elif flag == "--filter" and arguments:
            wanted = arguments.pop(0)
        else:
            print("usage: python benchmarks/cycles.py "
                  "[--pin CORE] [--rounds N] [--filter TEXT]")
            return 2
    if os.name != "nt":
        print("this tool needs QueryProcessCycleTime; use paired.py")
        return 2
    if core is not None and not harness.pin_process(core):
        print(f"could not pin to core {core}")
        return 1
    print(f"instrument: QueryProcessCycleTime, {rounds} interleaved rounds per case")
    print(f"{'case':12s} {'c_min':>12s} {'cairn_min':>12s} {'min/c':>7s} "
          f"{'c_med':>12s} {'cairn_med':>12s} {'med/c':>7s} verdict")
    losses: List[str] = []
    with tempfile.TemporaryDirectory(prefix="cairn-cycles-") as folder:
        for case in harness.CASES:
            if wanted and wanted not in case.name:
                continue
            started = time.perf_counter()
            measured = measure(case, Path(folder), rounds)
            if measured is None:
                print(f"{case.name:12s} skipped (no C twin)")
                continue
            cairn_min, c_min, min_ratio = measured["minimum"]
            cairn_med, c_med, med_ratio = measured["median"]
            kind = measured["verdict"]
            if kind == "slower":
                losses.append(case.name)
            print(f"{case.name:12s} {c_min:12d} {cairn_min:12d} {min_ratio:7.3f} "
                  f"{c_med:12.0f} {cairn_med:12.0f} {med_ratio:7.3f} {kind} "
                  f"({time.perf_counter() - started:.1f}s)", flush=True)
    if losses:
        print("slower than C at the median: " + ", ".join(losses))
        return 1
    print("at or faster than C at the median on every case")
    return 0


if __name__ == "__main__":
    sys.exit(main())
