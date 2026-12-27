<#
.SYNOPSIS
Packs this Sunbird build for Linux into an archive someone else can install
with one script. Runs on Windows as well as Linux.

.DESCRIPTION
Builds libphoenix.so (scripts/build-linux.ps1), bundles the plugins that run on
Linux, takes a Discord Phoenix for Linux, and packs them with
scripts/pack/setup.sh and a README. On the other PC, "sh setup.sh" puts
everything in the home folder and adds "Sunbird" to the app menu. From then on
that install updates itself from this fork's GitHub releases.

The Discord Phoenix folder is the one that holds bin/discord-phoenix, as
DiscordPhoenixPatcher writes with --platform linux. Without -Discord the newest
discord-phoenix-*-linux-x64 folder of a DiscordPhoenixPatcher checked out beside
this repository is used.

.EXAMPLE
.\scripts\pack-linux.ps1                        # build, bundle, pack with Discord
.\scripts\pack-linux.ps1 -NoDiscord             # leave Discord out; setup uses one already there
.\scripts\pack-linux.ps1 -Both                  # one archive with Discord and one without
.\scripts\pack-linux.ps1 -SkipBuild -SkipBundle # pack what the last build and bundle left
.\scripts\pack-linux.ps1 -Discord "C:\path\to\discord-phoenix-2.0.102043-linux-x64"
#>
[CmdletBinding()]
param(
   [switch]$SkipBuild,
   [switch]$SkipBundle,
   [switch]$NoDiscord,
   [switch]$Both,
   [string]$Discord,
   # Where the archive goes. -Both adds -no-discord to the second one's name.
   [string]$Out
)

$ErrorActionPreference = "Stop"
if ($NoDiscord -and ($Both -or $Discord)) { throw "-NoDiscord leaves Discord out, so it goes with neither -Both nor -Discord." }
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetDir = [IO.Path]::GetFullPath((cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $RepoRoot "Cargo.toml") | ConvertFrom-Json).target_directory)
$Lib = Join-Path $TargetDir "x86_64-unknown-linux-gnu/release/libphoenix.so"
$Work = Join-Path $TargetDir "sunbird-pack-linux"
$Stage = Join-Path $Work "Sunbird"
$Web = Join-Path $RepoRoot "web/plugins"
if (-not $Out) { $Out = Join-Path $Work "Sunbird-linux-pack.tar.gz" }
if ($Out -notlike "*.tar.gz") { throw "-Out must end in .tar.gz" }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)

function Phoenix-Program([string]$dir) {
   "bin/discord-phoenix", "bin/DiscordDevelopment" | ForEach-Object { Join-Path $dir $_ } |
      Where-Object { Test-Path $_ -PathType Leaf } | Select-Object -First 1
}

# Whether $path is an x86-64 ELF file, by its magic and e_machine.
function Test-LinuxX64([string]$path) {
   $head = New-Object byte[] 20
   $file = [IO.File]::OpenRead($path)
   try { $read = $file.Read($head, 0, 20) } finally { $file.Dispose() }
   $read -eq 20 -and $head[0] -eq 0x7F -and $head[1] -eq 0x45 -and $head[2] -eq 0x4C -and $head[3] -eq 0x46 -and
      $head[18] -eq 0x3E -and $head[19] -eq 0
}

function Find-Discord {
   $patcher = Join-Path (Split-Path $RepoRoot -Parent) "DiscordPhoenixPatcher"
   Get-ChildItem $patcher -Directory -Filter "discord-phoenix-*-linux-x64" -ErrorAction SilentlyContinue |
      Where-Object { $_.Name -match '^discord-phoenix-(\d+(\.\d+){1,3})-linux-x64$' -and (Phoenix-Program $_.FullName) } |
      Sort-Object { [version]($_.Name -replace '^discord-phoenix-|-linux-x64$') } |
      Select-Object -Last 1 -ExpandProperty FullName
}

function Copy-Text([string]$from, [string]$to) {
   # sh takes a carriage return for part of the line, so a checkout with
   # Windows line endings is written with Linux ones.
   $text = [IO.File]::ReadAllText($from) -replace "`r`n", "`n"
   [IO.File]::WriteAllText($to, $text, (New-Object Text.UTF8Encoding $false))
}

# Windows 10 and later have tar. Git's, first on some PATHs, reads C: as a host.
$tar = if ($env:OS -eq "Windows_NT") { Join-Path $env:SystemRoot "System32\tar.exe" } else { "tar" }
if (-not (Get-Command $tar -ErrorAction SilentlyContinue)) { throw "$tar not found" }

Push-Location $RepoRoot
try {
   $app = $null
   if (-not $NoDiscord) {
      $app = if ($Discord) { $Discord } else { Find-Discord }
      $program = if ($app) { Phoenix-Program $app }
      if (-not $program) {
         throw "No Discord Phoenix for Linux found$(if ($Discord) { " in $Discord" }). Pass -Discord <folder holding bin/discord-phoenix>, or -NoDiscord."
      }
      if (-not (Test-LinuxX64 $program)) { throw "$program is not an x86-64 Linux program." }
      $app = (Resolve-Path $app).Path
      # Program files only: never a folder that holds Discord's data.
      foreach ($data in "store", "sunbird", "Local Storage") {
         if (Test-Path (Join-Path $app $data)) { throw "$app holds Discord data ($data), not just its program files." }
      }
   }

   if (-not $SkipBuild) {
      & (Join-Path $PSScriptRoot "build-linux.ps1")
   }
   if (-not (Test-Path $Lib)) { throw "$Lib is missing; run without -SkipBuild" }
   if (-not (Test-LinuxX64 $Lib)) { throw "$Lib is not an x86-64 Linux library." }

   if (-not $SkipBundle) {
      if ($env:OS -eq "Windows_NT") {
         # Only npm's program can be spawned, not the scripts it puts on PATH.
         $esbuild = @(
            $(if ($env:ESBUILD -notmatch '\.(ps1|cmd)$') { $env:ESBUILD }),
            "$env:APPDATA\npm\node_modules\esbuild\node_modules\@esbuild\win32-x64\esbuild.exe",
            "$env:APPDATA\npm\node_modules\@esbuild\win32-x64\esbuild.exe",
            "$env:APPDATA\npm\node_modules\wrangler\node_modules\@esbuild\win32-x64\esbuild.exe",
            "$env:APPDATA\npm\node_modules\esbuild\esbuild.exe"
         ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
         if (-not $esbuild) { throw "esbuild not found; run: npm install -g esbuild" }
         $env:ESBUILD = $esbuild
      }
      node web/tools/bundle-plugins.ts
      if ($LASTEXITCODE -ne 0) { throw "bundling the plugins failed" }
   }
   $index = Join-Path $Web "index.json"
   if (-not (Test-Path $index)) { throw "$index is missing; run without -SkipBundle" }

   if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
   $plugins = Join-Path $Stage "plugins"
   New-Item -ItemType Directory -Force $plugins | Out-Null
   Copy-Item $Lib (Join-Path $Stage "libphoenix.so")
   Copy-Text (Join-Path $PSScriptRoot "pack/setup.sh") (Join-Path $Stage "setup.sh")
   Copy-Text (Join-Path $PSScriptRoot "sunbird-linux.sh") (Join-Path $Stage "sunbird-linux.sh")
   $marker = [regex]::Match([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Lib)), 'phoenix-version:([\w.-]+);')
   if (-not $marker.Success) { throw "$Lib carries no version" }
   [IO.File]::WriteAllText((Join-Path $Stage "version.txt"), $marker.Groups[1].Value + "`n")
   Copy-Text (Join-Path $PSScriptRoot "pack/README-linux.txt") (Join-Path $Stage "README.txt")

   # Every plugin but the example and those made for other systems only.
   foreach ($plugin in Get-Content $index -Raw | ConvertFrom-Json) {
      $platforms = @($plugin.platform | Where-Object { $_ })
      $here = -not $platforms -or @($platforms | Where-Object { $_ -match '^(desktop|linux(-x86(_64)?)?)$' }).Count
      if ($plugin.name -eq "example" -or -not $here) { continue }
      foreach ($extension in "js", "wasm") {
         $file = Join-Path $Web "$($plugin.name).$extension"
         if (Test-Path $file) { Copy-Item $file $plugins }
      }
   }
   $pluginCount = @(Get-ChildItem $plugins -File).Count

   $commit = (git -C $RepoRoot rev-parse --short HEAD).Trim()
   $branch = (git -C $RepoRoot rev-parse --abbrev-ref HEAD).Trim()
   $dirty = if (git -C $RepoRoot status --porcelain) { " (with uncommitted changes)" } else { "" }
   $discordName = if ($app) { Split-Path $app -Leaf }

   function Write-Pack([string]$to, [string]$with) {
      @(
         "Sunbird pack for Linux made $(Get-Date -Format 'yyyy-MM-dd HH:mm')",
         "Sunbird: $branch at $commit$dirty",
         "Discord Phoenix: $(if ($with) { $with } else { 'not packed' })",
         "Plugins: $pluginCount",
         ""
      ) -join "`n" | Set-Content (Join-Path $Stage "pack-info.txt") -Encoding ASCII -NoNewline
      New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
      if (Test-Path $to) { Remove-Item $to -Force }
      & $tar -czf $to -C $Work "Sunbird"
      if ($LASTEXITCODE -ne 0) { throw "packing $to failed" }
      Write-Host "Packed $to ($([Math]::Round((Get-Item $to).Length / 1MB, 1)) MB, Discord Phoenix $(if ($with) { $with } else { 'not included' }))"
   }

   if ($NoDiscord) {
      Write-Pack $Out ""
   } else {
      if ($Both) { Write-Pack ($Out -replace '\.tar\.gz$', '-no-discord.tar.gz') "" }
      Copy-Item $app (Join-Path $Stage "discord") -Recurse
      Write-Pack $Out $discordName
   }
   Write-Host "$pluginCount plugins, from $branch at $commit$dirty."
   Write-Host "On the other PC: unpack it, open a terminal in the Sunbird folder and run: sh setup.sh"
} finally {
   Pop-Location
}
