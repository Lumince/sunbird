<#
.SYNOPSIS
Builds Sunbird for an Android phone from this checkout on Windows, and installs
it over USB beside the Discord already there.

.DESCRIPTION
Needs what scripts\dev.ps1 -Desktop needs, and gets the rest itself, asking
before anything big: the Rust target, cargo-ndk, Google's Android NDK, adb, and
the Discord build web\discord.json pins, checked against its SHA-256.

It carries the plugins phones support, apart from the ones turned off in
Sunbird on this PC.

.EXAMPLE
.\scripts\phone.ps1 -Check              # Says what is missing and changes nothing
.\scripts\phone.ps1                     # Build, then install on the phone plugged in
.\scripts\phone.ps1 -NoInstall          # Build the APK only
.\scripts\phone.ps1 -LoaderOnly -Release # Just Sunbird's library, for scripts\release.ps1
.\scripts\phone.ps1 -Also server-time-limit   # Add a plugin that is off on this PC
.\scripts\phone.ps1 -AllPlugins         # Every plugin phones support
#>
[CmdletBinding()]
param(
   [switch]$Check,
   [switch]$NoInstall,
   # Builds libphoenix.so and stops: no Discord, plugins or APK.
   [switch]$LoaderOnly,
   # Slower to build, faster to run and smaller.
   [switch]$Release,
   [switch]$AllPlugins,
   [string[]]$Also = @(),
   # Discord's own name replaces the Discord on the phone.
   [string]$Package = "com.discord.phoenix",
   [string]$Label = "Sunbird",
   # Answers yes to the downloads.
   [switch]$Yes
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$RepoRoot = Split-Path $PSScriptRoot -Parent
$Toolchain = "stable-x86_64-pc-windows-gnu"
$Target = "aarch64-linux-android"
$Sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk"
$NdkName = "android-ndk-r27c"
$Google = "https://dl.google.com/android/repository"

function Invoke-Checked([string]$what, [scriptblock]$run) {
   & $run
   if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}

function Get-File([string]$url, [string]$to) {
   New-Item -ItemType Directory -Force (Split-Path $to -Parent) | Out-Null
   Invoke-Checked "Downloading $url" { curl.exe -fL --retry 3 -o "$to.part" $url }
   Move-Item "$to.part" $to -Force
}

function Confirm-Get([string]$what) {
   if ($Yes) { return }
   $answer = Read-Host "$what Get it now? [y/n]"
   if ($answer -notmatch '^\s*y') { throw "Stopped. Nothing was installed on the phone." }
}

function Find-Program([string]$name, [string[]]$places) {
   $found = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
   if ($found) { return $found.Source }
   $places | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
}

function Find-Adb {
   Find-Program "adb.exe" @((Join-Path $Sdk "platform-tools\adb.exe"))
}

function Test-Ndk([string]$dir) {
   $dir -and (Test-Path (Join-Path $dir "toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe"))
}

function Find-Ndk {
   $dirs = @($env:ANDROID_NDK_HOME, $env:ANDROID_NDK_ROOT)
   $side = Join-Path $Sdk "ndk"
   if (Test-Path $side) {
      $dirs += Get-ChildItem $side -Directory | Sort-Object { [version]($_.Name -replace '[^\d.].*$', '' -replace '^$', '0.0') } -Descending |
         ForEach-Object { $_.FullName; Join-Path $_.FullName $NdkName }
   }
   $dirs | Where-Object { Test-Ndk $_ } | Select-Object -First 1
}

# bindgen loads this to read QuickJS's headers.
function Find-Libclang([string]$ndk) {
   $dirs = @($env:LIBCLANG_PATH, "$env:ProgramFiles\LLVM\bin", (Join-Path $env:USERPROFILE "scoop\apps\llvm\current\bin"))
   if ($ndk) {
      $prebuilt = Join-Path $ndk "toolchains\llvm\prebuilt\windows-x86_64"
      $dirs += "bin", "lib", "lib64" | ForEach-Object { Join-Path $prebuilt $_ }
   }
   $dirs | Where-Object { $_ -and (Test-Path (Join-Path $_ "libclang.dll")) } | Select-Object -First 1
}

function Find-Esbuild {
   $modules = Join-Path $env:APPDATA "npm\node_modules"
   Find-Program "esbuild.exe" @(
      $env:ESBUILD
      Join-Path $modules "wrangler\node_modules\@esbuild\win32-x64\esbuild.exe"
      Join-Path $modules "esbuild\node_modules\@esbuild\win32-x64\esbuild.exe"
      Join-Path $modules "@esbuild\win32-x64\esbuild.exe"
      Join-Path $modules "esbuild\esbuild.exe"
   )
}

function Test-RustTarget {
   (rustup target list --installed --toolchain $Toolchain) -contains $Target
}

function Test-CargoNdk {
   [bool](Get-Command cargo-ndk -CommandType Application -ErrorAction SilentlyContinue)
}

# The phones plugged in, by adb's word for each: `device` when it can be used.
function Get-Phones([string]$adb) {
   & $adb devices | Select-Object -Skip 1 | Where-Object { $_ -match '^\S+\s+\S+' } |
      ForEach-Object { $id, $state = $_ -split '\s+', 2; [pscustomobject]@{ Id = $id; State = $state.Trim() } }
}

# The plugins turned off in the Sunbird on this PC.
function Get-Disabled {
   $homes = @("DiscordPhoenix\sunbird") + ('Discord', 'DiscordPTB', 'DiscordCanary' | ForEach-Object { "$_\phoenix\sunbird" })
   $list = $homes | ForEach-Object { Join-Path $env:LOCALAPPDATA "$_\plugins.json" } | Where-Object { Test-Path $_ } |
      Sort-Object { (Get-Item $_).LastWriteTime } -Descending | Select-Object -First 1
   if ($list) { @((Get-Content $list -Raw | ConvertFrom-Json).disabled) }
}

function Test-ForPhone($plugin) {
   $platforms = @($plugin.platform | Where-Object { $_ })
   -not $platforms -or ($platforms | Where-Object { $_ -in "mobile", "android", "android-arm64", "android-aarch64", "android-arm" })
}

if ($env:OS -ne "Windows_NT") { throw "This script is for Windows. On Linux, use nix develop and scripts/dev.nu." }

$adb = Find-Adb
$ndk = Find-Ndk
$libclang = Find-Libclang $ndk
$esbuild = Find-Esbuild
$phones = if ($adb) { @(Get-Phones $adb) } else { @() }
$discord = (Get-Content (Join-Path $RepoRoot "web\discord.json") -Raw | ConvertFrom-Json).android

if ($Check) {
   $rows = @(
      @("Rust's Android target", (Test-RustTarget), "the script adds it"),
      @("cargo-ndk", (Test-CargoNdk), "the script installs it"),
      @("Android NDK", $ndk, "the script downloads it from Google, about 700 MB"),
      @("libclang", $libclang, "maybe in the NDK, else: winget install LLVM.LLVM"),
      @("Node", (Find-Program "node.exe" @()), "winget install OpenJS.NodeJS"),
      @("esbuild", $esbuild, "npm install -g esbuild"),
      @("adb", $adb, "the script downloads it from Google"),
      @("A phone over USB", ($phones | Where-Object State -eq "device"), "plug it in with USB debugging on, and allow this PC on its screen")
   )
   foreach ($row in $rows) {
      if ($row[1]) { Write-Host "[ok]      $($row[0])" } else { Write-Host "[missing] $($row[0]): $($row[2])" }
   }
   exit 0
}

if (-not (Find-Program "node.exe" @())) { throw "Node is missing: winget install OpenJS.NodeJS" }
if (-not $esbuild) { throw "esbuild is missing: npm install -g esbuild" }

if (-not (Test-RustTarget)) {
   Invoke-Checked "Adding Rust's Android target" { rustup target add $Target --toolchain $Toolchain }
}
if (-not $ndk) {
   Confirm-Get "Google's Android NDK is missing. It is about 700 MB to download and 2 GB on disk, in $Sdk\ndk."
   $zip = Join-Path $env:TEMP "$NdkName-windows.zip"
   if (-not (Test-Path $zip)) { Get-File "$Google/$NdkName-windows.zip" $zip }
   $side = Join-Path $Sdk "ndk\27.2.12479018"
   New-Item -ItemType Directory -Force $side | Out-Null
   # Windows' own tar unpacks zips, much sooner than Expand-Archive.
   Invoke-Checked "Unpacking the NDK" { & "$env:SystemRoot\System32\tar.exe" -xf $zip -C $side --strip-components 1 }
   Remove-Item $zip
   $ndk = Find-Ndk
   if (-not $ndk) { throw "The NDK in $side has no compiler. Delete that folder and run this again." }
}
if (-not $libclang) { $libclang = Find-Libclang $ndk }
if (-not $libclang) { throw "libclang is missing. Run this, then start the script again: winget install LLVM.LLVM" }
if (-not $adb -and -not $NoInstall -and -not $LoaderOnly) {
   Confirm-Get "adb, Google's tool that installs apps over USB, is missing. It is about 7 MB."
   $zip = Join-Path $env:TEMP "platform-tools.zip"
   Get-File "$Google/platform-tools-latest-windows.zip" $zip
   Expand-Archive $zip $Sdk -Force
   Remove-Item $zip
   $adb = Find-Adb
}

Push-Location $RepoRoot
$oldPath = $env:PATH
try {
   $targetDir = [IO.Path]::GetFullPath((cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory)
   $phoneDir = Join-Path $targetDir "phone"
   $env:CARGO_TARGET_DIR = $targetDir
   $env:ESBUILD = $esbuild

   $names = if ($LoaderOnly) { @() } else { "base", "config.arm64_v8a", "config.xxhdpi", "config.en" }
   $splits = foreach ($name in $names) {
      $apk = Join-Path $phoneDir "$($discord.versionCode)\$name.apk"
      $want = $discord.splits.$name.sha256
      if (-not (Test-Path $apk)) {
         Write-Host "Getting Discord $($discord.versionName) ($name)..."
         Get-File "$($discord.url)$name" $apk
      }
      if ((Get-FileHash $apk -Algorithm SHA256).Hash -ne $want) {
         Remove-Item $apk
         throw "Discord's $name did not match its SHA-256, so it was deleted. Run this again."
      }
      $apk
   }

   # Git's MinGW dlltool writes import libraries rustc's linker cannot read, so
   # both come from Rust's own toolchain, as in scripts\dev.ps1.
   $tools = Join-Path (Split-Path $targetDir -Parent) "wintools"
   if (-not (Test-Path (Join-Path $tools "as.exe"))) {
      $as = Find-Program "as.exe" @("$env:ProgramFiles\Git\mingw64\bin\as.exe")
      if (-not $as) { throw "as.exe is missing, which comes with MinGW. Build the desktop version with scripts\dev.ps1 -Desktop first." }
      New-Item -ItemType Directory -Force $tools | Out-Null
      $sysroot = rustup run $Toolchain rustc --print sysroot
      Copy-Item (Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\dlltool.exe") $tools -Force
      Copy-Item $as $tools -Force
   }
   $env:PATH = "$tools;$oldPath"
   if (-not (Test-CargoNdk)) {
      Invoke-Checked "Installing cargo-ndk" { cargo "+$Toolchain" install cargo-ndk --locked --target-dir (Join-Path $phoneDir "cargo-ndk") }
   }

   if (-not $LoaderOnly) {
      Write-Host "Building the plugins..."
      Invoke-Checked "Building the plugins" { node web/tools/bundle-plugins.ts }
   }

   $profileName = if ($Release) { "release" } else { "dev-fast" }
   $ndkUnix = $ndk.Replace('\', '/')
   $prebuilt = "$ndkUnix/toolchains/llvm/prebuilt/windows-x86_64"
   $clang = (Get-ChildItem "$prebuilt/lib/clang" | Select-Object -First 1).Name
   $env:ANDROID_NDK_HOME = $ndkUnix
   $env:LIBCLANG_PATH = $libclang
   [Environment]::SetEnvironmentVariable(
      "BINDGEN_EXTRA_CLANG_ARGS_$Target",
      "--target=${Target}28 --sysroot=$prebuilt/sysroot -isystem $prebuilt/lib/clang/$clang/include",
      "Process"
   )
   $env:PATH = "$tools;$(($oldPath -split ';' | Where-Object { $_ -notmatch 'mingw' }) -join ';')"
   Write-Host "Building Sunbird for the phone. The first time takes a while..."
   Invoke-Checked "Building Sunbird" {
      cargo "+$Toolchain" ndk -t arm64-v8a -P 28 --link-builtins build -p phoenix-loader --profile $profileName
   }

   if ($LoaderOnly) { return }

   $disabled = if ($AllPlugins) { @() } else { @(Get-Disabled) }
   $listed = Get-Content "web\plugins\index.json" -Raw | ConvertFrom-Json
   $plugins = @($listed | Where-Object { $_.name -notin "example", "canary" -and (Test-ForPhone $_) } |
      Where-Object { $_.name -notin $disabled -or $_.name -in $Also })
   $pluginArgs = foreach ($plugin in $plugins) {
      $file = "wasm", "js" | ForEach-Object { Join-Path $RepoRoot "web\plugins\$($plugin.name).$_" } | Where-Object { Test-Path $_ } | Select-Object -First 1
      if ($file) { "--plugin"; $file }
   }

   $out = Join-Path $phoneDir "sunbird.apk"
   $built = Join-Path $targetDir "$Target\$profileName"
   Write-Host "Making the APK with $($plugins.Count) plugins..."
   Invoke-Checked "Making the APK" {
      cargo "+$Toolchain" run --release -p patcher -- --merge --package $Package --label $Label --out $out `
         --loader (Join-Path $built "libphoenix.so") --lib (Join-Path $built "libshadowhook_nothing.so") `
         @pluginArgs @splits
   }
   Write-Host "The APK is at $out"
   if ($NoInstall) { return }

   $phones = @(Get-Phones $adb)
   while (-not ($phones | Where-Object State -eq "device")) {
      $why = if ($phones | Where-Object State -eq "unauthorized") {
         "Tap Allow on the phone's USB debugging prompt"
      } else {
         "Plug the phone in and turn on USB debugging"
      }
      Read-Host "$why, then press Enter" | Out-Null
      $phones = @(Get-Phones $adb)
   }
   $ready = @($phones | Where-Object State -eq "device")
   if ($ready.Count -gt 1) {
      throw "More than one device is connected: $($ready.Id -join ', '). Leave only the phone plugged in, or copy the APK to it."
   }
   Write-Host "Installing on $($ready[0].Id)..."
   & $adb -s $ready[0].Id install -r $out
   if ($LASTEXITCODE -ne 0) {
      throw "The phone refused it. If it says the signatures don't match, another build of $Package is installed. " +
         "Uninstall that one from the phone, which signs it out, or run this again with -Package com.discord.sunbird."
   }
   Write-Host "Done. Open $Label on the phone."
} finally {
   $env:PATH = $oldPath
   Pop-Location
}
