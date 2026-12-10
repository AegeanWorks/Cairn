"""Differential gate: the compiled parse_stmt must answer what the VM does.

The Cairn-written backend compiles the library and a four-line driver that
parses `let x: i64 = 1;` from pre-made token records; the VM runs the same
library function on the same records. ADR-570 pins the gate: the ELF's node
kind must equal the VM's, and the VM must call it a let statement (kind 6).

The assertion itself lives in the suite as
`the_compiled_parse_stmt_matches_the_vm_reference`; this script runs exactly
that test so the differential sits beside the other gates. WSL is needed for
the execution half; when it is missing the test still compares the compiler's
own report against the VM and says the execution half was skipped.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEST = "the_compiled_parse_stmt_matches_the_vm_reference"


def main() -> int:
    run = subprocess.run(
        [
            "cargo",
            "test",
            "--quiet",
            "--manifest-path",
            str(ROOT / "rust" / "Cargo.toml"),
            TEST,
            "--",
            "--nocapture",
        ],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        timeout=600,
    )
    output = (run.stdout or "") + (run.stderr or "")
    if run.returncode != 0:
        print("parse_stmt differential: FAILED")
        print(output[-1500:])
        print("Why: the compiled parser answered something else, or the ELF did not run")
        print("Fix: rerun the test by name; the two answers are in the failure text")
        return 1
    print("parse_stmt differential: compiled node kind == VM node kind (let statement, kind 6)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
