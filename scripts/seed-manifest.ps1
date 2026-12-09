<#
.SYNOPSIS
  Write bootstrap/manifest.json for a Cairn seed executable.
.DESCRIPTION
  Reads the seed's own `capabilities` object, hashes the executable, records the
  current git revision and writes the manifest described by manifest.schema.json.
  Run from the project root after `cargo build --release`.
#>
[CmdletBinding()]
param(
    [string]$Seed = "rust/target/release/cairn-rs.exe",
    [string]$Out = "bootstrap/manifest.json",
    [string]$Revision = "",
    [string]$TestLog = "",
    [switch]$Release,
    [switch]$Verified
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not [IO.Path]::IsPathRooted($Seed)) { $Seed = Join-Path $root $Seed }
if (-not [IO.Path]::IsPathRooted($Out)) { $Out = Join-Path $root $Out }
if (-not (Test-Path -LiteralPath $Seed)) {
    throw "seed not found: $Seed. Run: cargo build --release --manifest-path rust/Cargo.toml"
}
if ([string]::IsNullOrWhiteSpace($Revision)) {
    $Revision = (& git -C $root rev-parse HEAD).Trim()
}
if ($Revision -notmatch '^[0-9a-f]{40}$') {
    throw "source revision is not a 40-character git hash: $Revision"
}

$capabilities = (& $Seed capabilities) | ConvertFrom-Json
if ($Verified -and [string]::IsNullOrWhiteSpace($TestLog)) {
    throw "a verified manifest needs a captured test log: -TestLog target/verified-tests.log"
}
if (-not [string]::IsNullOrWhiteSpace($TestLog) -and -not [IO.Path]::IsPathRooted($TestLog)) {
    $TestLog = Join-Path $root $TestLog
}

# The certificate (ADR-390) travels inside the manifest, not beside it.
$certifyArgs = @("certify", "--root", $root, "--output", $Seed)
if (-not [string]::IsNullOrWhiteSpace($TestLog)) { $certifyArgs += @("--tests", $TestLog) }
$certificate = (& $Seed @certifyArgs) | ConvertFrom-Json

$file = Get-Item -LiteralPath $Seed
$hash = (Get-FileHash -LiteralPath $Seed -Algorithm SHA256).Hash.ToLowerInvariant()

$manifest = [ordered]@{
    schema_version   = 1
    release          = [bool]$Release
    compiler         = [ordered]@{ name = "cairn"; version = $capabilities.version }
    language_version = $capabilities.language_version
    target           = [ordered]@{
        os     = $capabilities.target.os
        arch   = $capabilities.target.architecture
        format = $capabilities.target.format
    }
    build            = [ordered]@{
        profile   = "release"
        toolchain = "stable-x86_64-pc-windows-gnu"
        rustflags = ""
    }
    source_revision  = $Revision
    seed             = [ordered]@{
        path   = ($Seed.Substring($root.Length + 1) -replace '\\', '/')
        sha256 = $hash
        bytes  = $file.Length
    }
    stages           = @()
    conformance      = [ordered]@{
        behavioural  = [bool]$Verified
        shape        = [bool]$Verified
        golden_entries = 591
        result       = $(if ($Verified) { "pass" } else { "not-run" })
    }
    certificate      = $certificate
    created_at       = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    notes            = $(if ($Release) { "release seed; conformance recorded at this revision" } elseif ($Verified) { "development seed; conformance passed at this revision; regenerate with -Release for a shipped manifest" } else { "development seed; conformance not recorded; regenerate with -Verified after the gates pass" })
}

$json = $manifest | ConvertTo-Json -Depth 8
[IO.File]::WriteAllText($Out, $json + "`n", (New-Object Text.UTF8Encoding($false)))
Write-Output "wrote $Out"
Write-Output "seed sha256 $hash"