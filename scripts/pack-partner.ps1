<#
.SYNOPSIS
Packs this Sunbird build into a zip someone else can install with one file,
with no Rust, gcc or Node on their PC.

.DESCRIPTION
Builds the release phoenix.dll and launcher (phoenix-inject, shipped as
sunbird.exe), bundles the plugins, takes the Discord Phoenix this PC runs, and
zips them with scripts/pack/setup.ps1, a Setup.cmd that runs it, and a
README. On the other PC, Setup.cmd copies everything into place and makes
"Discord (Sunbird)" shortcuts. From then on that install updates itself from
this fork's GitHub releases (scripts/release.ps1), never from Sunbird's site.

Only Discord Phoenix's program folder is packed, never its data, so no login
or messages leave this PC.

.EXAMPLE
.\scripts\pack-partner.ps1                        # build, bundle, pack with this PC's Discord Phoenix
.\scripts\pack-partner.ps1 -SkipBuild -SkipBundle  # pack what the last build and bundle left
.\scripts\pack-partner.ps1 -NoDiscord              # leave Discord out; setup uses one already there
.\scripts\pack-partner.ps1 -Both                   # one zip with Discord and one without
.\scripts\pack-partner.ps1 -Discord "C:\path\to\app"   # pack this Discord Phoenix folder instead
.\scripts\pack-partner.ps1 -Out "$env:USERPROFILE\Desktop\Sunbird.zip"
#>
[CmdletBinding()]
param(
   [switch]$SkipBuild,
   [switch]$SkipBundle,
   [switch]$NoDiscord,
   # Also makes a zip without Discord, with -no-discord added to its name.
   [switch]$Both,
   [string]$Discord,
   [string]$Out
)

$ErrorActionPreference = "Stop"
if ($Both -and $NoDiscord) { throw "-Both makes a zip with Discord and one without, so leave out -NoDiscord." }
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetDir = [IO.Path]::GetFullPath((cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $RepoRoot "Cargo.toml") | ConvertFrom-Json).target_directory)
$Toolchain = "+stable-x86_64-pc-windows-gnu"
$Release = Join-Path $TargetDir "release"
$Work = Join-Path $TargetDir "sunbird-pack"
$Stage = Join-Path $Work "Sunbird"
if (-not $Out) { $Out = Join-Path $Work "Sunbird-pack.zip" }

# The same toolchain setup as scripts/dev.ps1 -Desktop.
function Get-WinTools {
   $tools = Join-Path (Split-Path $TargetDir -Parent) "wintools"
   if (-not (Test-Path (Join-Path $tools "as.exe"))) {
      New-Item -ItemType Directory -Force $tools | Out-Null
      $sysroot = rustup run stable-x86_64-pc-windows-gnu rustc --print sysroot
      Copy-Item (Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\dlltool.exe") $tools -Force
      Copy-Item (Get-Command as.exe).Source $tools -Force
   }
   $tools
}

function Find-Esbuild {
   # Node cannot spawn npm's esbuild.ps1 and esbuild.cmd, which an earlier run
   # of this script can have left in this session.
   if ($env:ESBUILD -and $env:ESBUILD -notmatch '\.(ps1|cmd)$' -and (Test-Path $env:ESBUILD)) {
      return $env:ESBUILD
   }
   $candidates = @(
      "$env:APPDATA\npm\node_modules\wrangler\node_modules\@esbuild\win32-x64\esbuild.exe",
      "$env:APPDATA\npm\node_modules\esbuild\node_modules\@esbuild\win32-x64\esbuild.exe",
      "$env:APPDATA\npm\node_modules\@esbuild\win32-x64\esbuild.exe",
      "$env:APPDATA\npm\node_modules\esbuild\esbuild.exe"
   )
   foreach ($c in $candidates) {
      if (Test-Path $c) { return $c }
   }
   $cmd = Get-Command esbuild.exe -CommandType Application -ErrorAction SilentlyContinue |
      Select-Object -First 1
   if ($cmd) { return $cmd.Source }
   throw "esbuild not found; set `$env:ESBUILD"
}

function Test-Phoenix([string]$dir) {
   ((Test-Path (Join-Path $dir "discord_media.exe")) -or (Test-Path (Join-Path $dir "discord-packaging.json"))) -and
      -not (Test-Path (Join-Path $dir "Update.exe"))
}

# The Discord Phoenix program folder the injector would start here, picked as
# scripts/dev.ps1 picks it: SUNBIRD_DISCORD, the launcher's saved install, the
# official install, then a Discord channel install's newest phoenix-<version>.
function Find-PhoenixApp {
   $local = $env:LOCALAPPDATA
   $saved = Join-Path $local "Sunbird\discord.txt"
   $dirs = if ($env:SUNBIRD_DISCORD) {
      @($env:SUNBIRD_DISCORD)
   } else {
      @(if (Test-Path $saved) { (Get-Content $saved -Raw).Trim() }) +
         @("DiscordPhoenix", "Discord", "DiscordPTB", "DiscordCanary", "DiscordDevelopment" | ForEach-Object { Join-Path $local $_ })
   }
   foreach ($dir in $dirs | Where-Object { $_ }) {
      $app = @((Join-Path $dir "app"), $dir) | Where-Object { Test-Phoenix $_ } | Select-Object -First 1
      if (-not $app -and (Test-Path (Join-Path $dir "Update.exe"))) {
         $app = Get-ChildItem $dir -Directory -Filter "phoenix-*" -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^phoenix-\d+(\.\d+){1,3}$' -and (Test-Phoenix $_.FullName) } |
            Sort-Object { [version]$_.Name.Substring(8) } |
            Select-Object -Last 1 -ExpandProperty FullName
      }
      if ($app) { return $app }
   }
   $null
}

function Phoenix-Version([string]$app) {
   $exe = Get-Item (Join-Path $app "*") -Include Discord.exe, DiscordDevelopment.exe, DiscordCanary.exe, DiscordPTB.exe |
      Select-Object -Last 1
   if (-not $exe) { return "unknown" }
   "$($exe.VersionInfo.FileVersion)".Trim() -split '\s+' | Select-Object -First 1
}

# The DLLs a PE file imports, read from its import table, so a build that
# needs MinGW's or Visual C++'s runtime DLLs is caught here rather than on
# the other PC.
function Get-Imports([string]$path) {
   $bytes = [IO.File]::ReadAllBytes($path)
   $pe = [BitConverter]::ToInt32($bytes, 0x3C)
   $sections = [BitConverter]::ToUInt16($bytes, $pe + 6)
   $optSize = [BitConverter]::ToUInt16($bytes, $pe + 20)
   $opt = $pe + 24
   $dirs = if ([BitConverter]::ToUInt16($bytes, $opt) -eq 0x20B) { $opt + 112 } else { $opt + 96 }
   $importRva = [BitConverter]::ToUInt32($bytes, $dirs + 8)
   $table = $opt + $optSize
   $toOffset = {
      param($rva)
      for ($i = 0; $i -lt $sections; $i++) {
         $s = $table + 40 * $i
         $va = [BitConverter]::ToUInt32($bytes, $s + 12)
         $size = [Math]::Max([BitConverter]::ToUInt32($bytes, $s + 8), [BitConverter]::ToUInt32($bytes, $s + 16))
         if ($rva -ge $va -and $rva -lt $va + $size) {
            return $rva - $va + [BitConverter]::ToUInt32($bytes, $s + 20)
         }
      }
      $null
   }
   $names = @()
   $at = & $toOffset $importRva
   if ($null -eq $at) { return $names }
   while ($true) {
      $nameRva = [BitConverter]::ToUInt32($bytes, $at + 12)
      if ($nameRva -eq 0) { break }
      $n = & $toOffset $nameRva
      $end = $n
      while ($bytes[$end] -ne 0) { $end++ }
      $names += [Text.Encoding]::ASCII.GetString($bytes, $n, $end - $n)
      $at += 20
   }
   $names
}

Push-Location $RepoRoot
try {
   $dll = Join-Path $Release "phoenix.dll"
   $launcher = Join-Path $Release "phoenix-inject.exe"
   if (-not $SkipBuild) {
      # Keep Git's gcc for QuickJS and SQLite.
      $env:PATH = "$(Get-WinTools);$env:PATH"
      if (-not (Get-Command gcc.exe -ErrorAction SilentlyContinue) -and (Test-Path "C:\Program Files\Git\mingw64\bin\gcc.exe")) {
         $env:PATH = "$env:PATH;C:\Program Files\Git\mingw64\bin"
         Get-ChildItem "C:\Program Files\Git\mingw64\libexec\gcc\x86_64-w64-mingw32" -Directory -ErrorAction SilentlyContinue |
            ForEach-Object { $env:PATH = "$env:PATH;$($_.FullName)" }
      }
      $env:CARGO_TARGET_DIR = $TargetDir
      # A Discord running this release build maps the DLL, so cargo can't
      # replace it, but Windows lets a mapped file be renamed.
      if (Test-Path $dll) {
         Remove-Item "$dll.old" -Force -ErrorAction SilentlyContinue
         Move-Item $dll "$dll.old" -Force -ErrorAction SilentlyContinue
      }
      Write-Host "Building phoenix-loader and phoenix-inject (release)..."
      & cargo $Toolchain build --release -p phoenix-loader -p phoenix-inject
      if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   }
   foreach ($file in $dll, $launcher) {
      if (-not (Test-Path $file)) { throw "$file is missing; run without -SkipBuild" }
   }

   if (-not $SkipBundle) {
      $env:ESBUILD = Find-Esbuild
      node web/tools/bundle-plugins.ts
      if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
   }
   $index = Join-Path $RepoRoot "web\plugins\index.json"
   if (-not (Test-Path $index)) { throw "$index is missing; run without -SkipBundle" }

   # Nothing the other PC lacks: Windows' own DLLs only.
   $foreign = foreach ($file in $dll, $launcher) {
      Get-Imports $file | Where-Object { $_ -match '^(libgcc|libwinpthread|libstdc\+\+|vcruntime|msvcp|libssp)' } |
         ForEach-Object { "$(Split-Path $file -Leaf) needs $_" }
   }
   if ($foreign) {
      throw "The build needs DLLs that a PC without MinGW or Visual C++ lacks:`n$($foreign -join "`n")"
   }

   if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
   New-Item -ItemType Directory -Force (Join-Path $Stage "plugins") | Out-Null
   Copy-Item $dll (Join-Path $Stage "phoenix.dll")
   Copy-Item $launcher (Join-Path $Stage "sunbird.exe")
   # What the launcher records after a download, so its first start keeps this
   # build until a newer release (crates/inject/src/main.rs).
   $marker = [regex]::Match([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($dll)), 'phoenix-version:([\w.-]+);')
   if (-not $marker.Success) { throw "$dll carries no version" }
   Set-Content (Join-Path $Stage "version.txt") $marker.Groups[1].Value -Encoding ASCII -NoNewline
   $site = [regex]::Match((Get-Content (Join-Path $RepoRoot "crates\inject\src\main.rs") -Raw), 'const SITE: &str = "([^"]+)"')
   if (-not $site.Success) { throw "crates\inject\src\main.rs names no SITE" }
   Set-Content (Join-Path $Stage "source.txt") $site.Groups[1].Value -Encoding ASCII -NoNewline

   # The plugins scripts/dev.ps1 -Desktop installs here.
   $names = (Get-Content $index -Raw | ConvertFrom-Json) | Where-Object { $_.name -ne "example" } | ForEach-Object { $_.name }
   foreach ($name in $names) {
      Get-ChildItem (Join-Path $RepoRoot "web\plugins") -File -Filter "$name.*" |
         Where-Object { $_.Extension -in ".js", ".wasm" } |
         Copy-Item -Destination (Join-Path $Stage "plugins")
   }
   $pluginCount = @(Get-ChildItem (Join-Path $Stage "plugins") -File).Count

   $discordVersion = "not packed"
   if (-not $NoDiscord) {
      $app = if ($Discord) { $Discord } else { Find-PhoenixApp }
      if (-not $app -or -not (Test-Phoenix $app)) {
         throw "No Discord Phoenix program folder found$(if ($Discord) { " in $Discord" }). Pass -Discord <folder holding Discord.exe>, or -NoDiscord."
      }
      $app = (Resolve-Path $app).Path
      # Program files only: never a folder that holds Discord's data.
      foreach ($data in "store", "sunbird", "Local Storage") {
         if (Test-Path (Join-Path $app $data)) {
            throw "$app holds Discord data ($data), not just its program files. Pass -Discord with the folder holding only Discord.exe and its files."
         }
      }
      $discordVersion = Phoenix-Version $app
      Write-Host "Packing Discord Phoenix $discordVersion from $app..."
      Copy-Item $app (Join-Path $Stage "discord") -Recurse
      Get-ChildItem (Join-Path $Stage "discord") -Recurse -File -Include *.log, *.old, *.dmp | Remove-Item -Force
   }

   $commit = (git -C $RepoRoot rev-parse --short HEAD).Trim()
   $branch = (git -C $RepoRoot rev-parse --abbrev-ref HEAD).Trim()
   $dirty = if (git -C $RepoRoot status --porcelain) { " (with uncommitted changes)" } else { "" }
   @(
      "Sunbird pack made $(Get-Date -Format 'yyyy-MM-dd HH:mm')",
      "Sunbird: $branch at $commit$dirty",
      "Discord Phoenix: $discordVersion",
      "Plugins: $pluginCount"
   ) -join "`r`n" | Set-Content (Join-Path $Stage "pack-info.txt") -Encoding ASCII

   Copy-Item (Join-Path $PSScriptRoot "pack\setup.ps1") $Stage
   (Get-Content (Join-Path $PSScriptRoot "pack\README.txt")) -join "`r`n" |
      Set-Content (Join-Path $Stage "README.txt") -Encoding ASCII
   @(
      "@echo off",
      "powershell -NoProfile -ExecutionPolicy Bypass -File `"%~dp0setup.ps1`" %*",
      "echo.",
      "pause"
   ) -join "`r`n" | Set-Content (Join-Path $Stage "Setup.cmd") -Encoding ASCII

   function Write-Zip([string]$to, [string]$with) {
      if (Test-Path $to) { Remove-Item $to -Force }
      New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
      [IO.Compression.ZipFile]::CreateFromDirectory($Stage, $to, [IO.Compression.CompressionLevel]::Optimal, $true)
      $mb = [Math]::Round((Get-Item $to).Length / 1MB, 1)
      Write-Host "Zip ($mb MB, Discord Phoenix $with): $to"
   }

   Add-Type -AssemblyName System.IO.Compression.FileSystem
   Write-Host ""
   Write-Host "Packed $branch at $commit$dirty, $pluginCount plugins."
   Write-Zip $Out $discordVersion
   if ($Both) {
      Remove-Item (Join-Path $Stage "discord") -Recurse -Force
      $info = Join-Path $Stage "pack-info.txt"
      (Get-Content $info) -replace '^Discord Phoenix: .*', 'Discord Phoenix: not packed' | Set-Content $info -Encoding ASCII
      Write-Zip ((Join-Path (Split-Path $Out -Parent) ([IO.Path]::GetFileNameWithoutExtension($Out))) + "-no-discord.zip") "not packed"
   }
   Write-Host "On the other PC: unzip it, open the Sunbird folder and double-click Setup.cmd."
} finally {
   Pop-Location
}
