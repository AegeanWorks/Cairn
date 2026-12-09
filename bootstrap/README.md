# Bootstrap manifest

`manifest.json` is the identity record for one Cairn seed build and the self-hosted
stages built from it. `manifest.schema.json` is its contract.

## Stages

| Stage | Built by | Meaning |
|---|---|---|
| C0 | `cargo build --release` | The pinned Rust seed, the only trusted input. |
| C1 | C0 | First Cairn-written compiler. |
| C2 | C1 | Second generation; its hash begins the fixed-point check. |
| C3 | C2 | Third generation; `sha256(C2) == sha256(C3)` is the gate. |

C0 is recorded in `seed`; C1-C3 are appended to `stages` as they are built.

## The certificate

A manifest written with `-Verified` also carries a `certificate` object (ADR-390):
the digest of the compiler sources, the compiler identity, the target, the pinned
release flags, the seed's own path, size and SHA-256, and the totals and digest of
the captured `cargo test` log. It is produced by the compiler itself:

```powershell
rust/target/release/cairn-rs.exe certify --output rust/target/release/cairn-rs.exe
```

The certificate is not a parallel artifact; `seed-manifest.ps1` embeds it in
`manifest.json`. SHA-256 lives in `rust/src/certify.rs` so the proof does not
depend on a hasher outside the no-dependency rule it records.

## Generating a manifest

```powershell
cargo build --release --manifest-path rust/Cargo.toml
powershell -NoProfile -File scripts/seed-manifest.ps1 -Verified -TestLog rust/target/verified-tests.log
```

The script reads `cairn-rs.exe capabilities` for the compiler and language versions,
hashes the seed, records the current `git rev-parse HEAD`, and asks the seed for its own
certificate. After the gates pass, capture the suite output and pass `-Verified` with
`-TestLog` so the conformance block records `pass` and the certificate records the test
totals and log digest; `-Verified` without a log is refused. A release also passes
`-Release` so the manifest is marked shipped. A development build leaves both false.
The seed hash is a record of the shipped artifact, not a promise that another
machine's Rust build is byte-identical.

## Why there is no CI yet

The canonical gate is local and machine-checkable:

```text
aikit check cairn --strict
```

It runs hygiene, guidelines (README tree, ADR register, codebase map), secret scan,
the full Rust suite, the detected Rust gate and the 591-entry golden parity. A GitHub
workflow is deferred until the release pipeline exists, because the toolchain is a
pinned `stable-x86_64-pc-windows-gnu` build and the current gate is reproducible on
the development host. Adding a workflow that cannot install that toolchain would
replace a real gate with a green check that proves less.