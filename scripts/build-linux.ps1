<#
.SYNOPSIS
Builds the Linux loader (libphoenix.so) on Windows, with Zig as the C compiler
and linker.

.DESCRIPTION
Needs Zig (winget install zig.zig, or pip install ziglang), cargo-zigbuild
(cargo install cargo-zigbuild) and the x86_64-unknown-linux-gnu Rust target,
which the script adds. Works on Linux and macOS too.

sunhook-sys compiles with a program named clang for Linux whatever CC says, and
Zig has none, so this builds a small one in target/linux-tools that hands its
arguments to zig cc.

.EXAMPLE
.\scripts\build-linux.ps1
.\scripts\build-linux.ps1 -Profile dev-fast
.\scripts\build-linux.ps1 -Glibc 2.31
#>
[CmdletBinding()]
param(
   # dev-fast builds sooner, release runs faster and is smaller.
   [ValidateSet("release", "dev-fast")][string]$Profile = "release",
   # The oldest glibc the library runs on.
   [ValidatePattern('^2\.\d+$')][string]$Glibc = "2.28"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path $PSScriptRoot -Parent
$Target = "x86_64-unknown-linux-gnu"
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target" }
$OnWindows = $env:OS -eq "Windows_NT"
$Exe = if ($OnWindows) { ".exe" } else { "" }

function Invoke-Checked([string]$what, [scriptblock]$run) {
   & $run
   if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

if (-not (Get-Command cargo-zigbuild -ErrorAction SilentlyContinue)) {
   throw "cargo-zigbuild not found; run: cargo install cargo-zigbuild"
}

# How to start Zig: its program, or the Python package's copy.
$zig = Get-Command "zig$Exe" -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if ($zig) {
   $zig = $zig.Source
} else {
   foreach ($python in "python", "python3") {
      if (-not (Get-Command $python -CommandType Application -ErrorAction SilentlyContinue)) { continue }
      $dir = & $python -c "import ziglang, os; print(os.path.dirname(ziglang.__file__))" 2>$null
      if ($LASTEXITCODE -eq 0 -and $dir) {
         $zig = Join-Path "$dir".Trim() "zig$Exe"
         break
      }
   }
}
if (-not $zig -or -not (Test-Path $zig)) {
   throw "Zig not found; run: winget install zig.zig, then open a new PowerShell window"
}
Write-Host "Zig: $zig ($(& $zig version))"

$tools = Join-Path $TargetDir "linux-tools"
New-Item -ItemType Directory -Force $tools | Out-Null
$source = Join-Path $tools "clang.rs"
@'
// Written by scripts/build-linux.ps1: clang by name, zig cc in fact.
use std::{env, process::{Command, exit}};

fn main() {
   let mut args = vec!["cc".to_owned(), "-target".to_owned(), env::var("SUNBIRD_ZIG_TARGET").expect("SUNBIRD_ZIG_TARGET")];
   let mut given = env::args().skip(1);
   while let Some(arg) = given.next() {
      // Zig spells the target its own way.
      if arg == "-target" || arg == "--target" {
         given.next();
      } else if !arg.starts_with("--target=") {
         args.push(arg);
      }
   }
   // Zig turns this on by itself, and the library has no runtime for it.
   args.push("-fno-sanitize=undefined".to_owned());
   let status = Command::new(env::var_os("SUNBIRD_ZIG").expect("SUNBIRD_ZIG")).args(args).status().expect("running zig");
   exit(status.code().unwrap_or(1));
}
'@ | Set-Content $source -Encoding utf8
$clang = Join-Path $tools "clang$Exe"
Invoke-Checked "building the clang stand-in" { rustc --edition 2021 -O -o $clang $source }

$saved = $env:PATH, $env:SUNBIRD_ZIG, $env:SUNBIRD_ZIG_TARGET, $env:CARGO_ZIGBUILD_ZIG_PATH
Push-Location $RepoRoot
try {
   $env:PATH = $tools + [IO.Path]::PathSeparator + $env:PATH
   $env:SUNBIRD_ZIG = $zig
   $env:SUNBIRD_ZIG_TARGET = "x86_64-linux-gnu.$Glibc"
   $env:CARGO_ZIGBUILD_ZIG_PATH = $zig
   if (Get-Command rustup -ErrorAction SilentlyContinue) {
      Invoke-Checked "adding the Rust target" { rustup target add $Target }
   }
   Invoke-Checked "the Linux build" { cargo zigbuild --profile $Profile --target "$Target.$Glibc" -p phoenix-loader }
} finally {
   Pop-Location
   $env:PATH, $env:SUNBIRD_ZIG, $env:SUNBIRD_ZIG_TARGET, $env:CARGO_ZIGBUILD_ZIG_PATH = $saved
}
$lib = Join-Path $TargetDir (Join-Path $Target (Join-Path $Profile "libphoenix.so"))
Write-Host "Built $lib"
