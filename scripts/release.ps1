<#
.SYNOPSIS
Builds this fork's GitHub release: the files every install of it updates from.

.DESCRIPTION
Builds the release phoenix.dll and launcher (through scripts/pack-partner.ps1,
which also makes the zip someone without Sunbird can install), the loaders for
Linux (scripts/build-linux.ps1) and arm64 phones (scripts/phone.ps1), bundles
every
plugin into plugins.zip, and puts it all in target\sunbird-release\files. With
-Publish it uploads them to github.com/Lumince/sunbird with the GitHub CLI, as
v and the version in Cargo.toml. Where that release is out already its files
are replaced, and installs still see the new build: they compare the date built
into it, not the number. -Number starts another release.

Everything runs on this PC.

.EXAMPLE
.\scripts\release.ps1 -Publish            # build and publish
.\scripts\release.ps1                     # build only, to look at the files
.\scripts\release.ps1 -WindowsOnly -Publish   # leave out Linux and Android
.\scripts\release.ps1 -SkipBuild          # use the last release build
.\scripts\release.ps1 -Number 0.8.9 -Publish   # a release of its own
#>
[CmdletBinding()]
param(
   [switch]$Publish,
   # Installs on Linux and Android then stay on the version they have.
   [switch]$WindowsOnly,
   [switch]$SkipBuild,
   # The version in Cargo.toml by default.
   [string]$Number,
   [string]$Notes
)

$ErrorActionPreference = "Stop"
$Repo = "Lumince/sunbird"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$meta = cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $RepoRoot "Cargo.toml") | ConvertFrom-Json
$TargetDir = [IO.Path]::GetFullPath($meta.target_directory)
# The launcher has a number of its own, which most releases leave alone.
if (-not $Number) { $Number = ($meta.packages | Where-Object { $_.name -eq "phoenix-loader" }).version }
$Work = Join-Path $TargetDir "sunbird-release"
$Files = Join-Path $Work "files"
$Plugins = Join-Path $Work "plugins"
$Dll = Join-Path $Files "phoenix-windows-x86_64.dll"

$gh = Get-Command gh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if ($Publish -and -not $gh) {
   throw "-Publish needs the GitHub CLI. Run: winget install GitHub.cli, open a new PowerShell window, then: gh auth login"
}
# The version is the commit's date and hash, so an install could never tell a
# build with other changes apart from it.
if (git -C $RepoRoot status --porcelain --untracked-files=no) {
   throw "There are uncommitted changes. Commit them first, so the release matches what is on GitHub."
}
$commit = (git -C $RepoRoot rev-parse HEAD).Trim()
git -C $RepoRoot fetch --quiet origin
if (-not (git -C $RepoRoot branch -r --contains $commit)) {
   throw "This commit isn't on GitHub yet. Push it first."
}

$tag = "v$Number"
# The number is built into Sunbird, so it can show it.
$Numbered = Join-Path $Work "number.txt"
if ($SkipBuild) {
   if (-not (Test-Path $Numbered) -or (Get-Content $Numbered -Raw).Trim() -ne $tag) {
      throw "The last build isn't $tag. Run this again without -SkipBuild."
   }
}
$env:SUNBIRD_RELEASE = $tag.Substring(1)
try {

& (Join-Path $PSScriptRoot "pack-partner.ps1") -NoDiscord -SkipBuild:$SkipBuild
if ($LASTEXITCODE) { throw "The build failed." }
if (-not $WindowsOnly -and -not $SkipBuild) {
   Write-Host "Building for Linux..."
   & (Join-Path $PSScriptRoot "build-linux.ps1")
   Write-Host "Building for Android..."
   & (Join-Path $PSScriptRoot "phone.ps1") -LoaderOnly -Release
}

if (-not $SkipBuild) {
   New-Item -ItemType Directory -Force $Work | Out-Null
   Set-Content $Numbered $tag -Encoding ASCII
}

foreach ($dir in $Files, $Plugins) {
   if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
   New-Item -ItemType Directory -Force $dir | Out-Null
}
Copy-Item (Join-Path $TargetDir "release\phoenix.dll") $Dll
Copy-Item (Join-Path $TargetDir "release\phoenix-inject.exe") (Join-Path $Files "sunbird-windows-x86_64.exe")
if (-not $WindowsOnly) {
   # Never the patched APK: Discord's own app is inside it.
   Copy-Item (Join-Path $TargetDir "aarch64-linux-android\release\libphoenix.so") (Join-Path $Files "libphoenix-android-arm64.so")
   Copy-Item (Join-Path $TargetDir "x86_64-unknown-linux-gnu\release\libphoenix.so") (Join-Path $Files "libphoenix-linux-x86_64.so")
   # The launcher checks the script it runs, so it goes up with Unix line ends.
   foreach ($name in "sunbird-linux.sh", "install-discord.sh") {
      $text = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $name)).Replace("`r`n", "`n")
      [IO.File]::WriteAllText((Join-Path $Files $name), $text, (New-Object Text.UTF8Encoding $false))
   }
}
# Discord's manifests list no size, so a pin without one gets it here from
# Discord's server. Sunbird checks each download against it.
$pins = [IO.File]::ReadAllText((Join-Path $RepoRoot "web\discord.json"))
foreach ($distro in ($pins | ConvertFrom-Json).distros.PSObject.Properties.Value) {
   if ($distro.size) { continue }
   $head = Invoke-WebRequest -Uri $distro.url -Method Head -UseBasicParsing
   $size = [long]($head.Headers["Content-Length"] | Select-Object -First 1)
   if ($size -le 0) { throw "Discord's server gave no size for $($distro.url)." }
   $hash = '"sha256": "' + $distro.sha256 + '"'
   $pins = $pins.Replace($hash, "$hash,`n      ""size"": $size")
}
[IO.File]::WriteAllText((Join-Path $Files "discord.json"), $pins, (New-Object Text.UTF8Encoding $false))

# pack-partner.ps1 left $env:ESBUILD set.
node (Join-Path $RepoRoot "web\tools\bundle-plugins.ts") --release ($Files -replace '\\', '/')
if ($LASTEXITCODE) { throw "Bundling the plugins failed." }
Get-ChildItem $Files -File | Where-Object { $_.Extension -in ".wasm", ".js" -or $_.Name -eq "index.json" } |
   Move-Item -Destination $Plugins
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($Plugins, (Join-Path $Files "plugins.zip"), [IO.Compression.CompressionLevel]::Optimal, $false)
Copy-Item (Join-Path $TargetDir "sunbird-pack\Sunbird-pack.zip") (Join-Path $Files "Sunbird-pack.zip")

$version = (Get-Content (Join-Path $Files "version.json") -Raw | ConvertFrom-Json).loader
$short = $commit.Substring(0, 7)
if ($version -notmatch '-([0-9a-f]+)$' -or -not $commit.StartsWith($Matches[1])) {
   throw "phoenix.dll is version $version, not commit $short. Run this again without -SkipBuild."
}
foreach ($file in Get-ChildItem $Files -File | Where-Object { $_.Name -like "*phoenix-*" }) {
   if (-not [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($file.FullName)).Contains("phoenix-version:$version;")) {
      throw "$($file.Name) is from another commit. Run this again without -SkipBuild."
   }
}
$all = @(Get-ChildItem $Files -File | ForEach-Object { $_.FullName })
if (-not $Notes) {
   $lines = @("**Windows:** download Sunbird-pack.zip, unzip it and run Setup.cmd.")
   if (-not $WindowsOnly) {
      $lines += "**Linux (x86-64), needs testers:** run ``curl -fsSL https://github.com/$Repo/releases/latest/download/install-discord.sh | sh``"
   }
   $lines += "The other files are what installs update from. Build $version."
   $Notes = $lines -join "`n`n"
}
Write-Host ""
Write-Host "Release $tag (build $version), $($all.Count) files: $Files"
if ($Publish) {
   $out = @(& $gh.Source release list --repo $Repo --limit 1000 --json tagName --jq ".[].tagName")
   if ($LASTEXITCODE) { throw "Reading the releases on GitHub failed." }
   if ($out -contains $tag) {
      # version.json goes last. Until then the other files don't match the
      # checksums in the old one, so an install keeps what it has.
      $retry = "Run this again with -SkipBuild -Publish."
      $list = Join-Path $Files "version.json"
      $rest = @($all | Where-Object { $_ -ne $list })
      & $gh.Source release upload $tag --repo $Repo --clobber @rest
      if ($LASTEXITCODE) { throw "Uploading failed. $retry" }
      & $gh.Source release upload $tag --repo $Repo --clobber $list
      if ($LASTEXITCODE) { throw "Uploading version.json failed. $retry" }
      git -C $RepoRoot push --force origin "${commit}:refs/tags/$tag"
      if ($LASTEXITCODE) { throw "Moving the tag failed. $retry" }
      & $gh.Source release edit $tag --repo $Repo --title $tag --notes $Notes --latest
      if ($LASTEXITCODE) { throw "Updating the release's text failed. $retry" }
   } else {
      # gh uploads to a draft and publishes it last, so installs never see half.
      & $gh.Source release create $tag --repo $Repo --target $commit --title $tag --notes $Notes --latest @all
      if ($LASTEXITCODE) { throw "Publishing failed. Delete the draft on GitHub, if one is left, then try again." }
   }
   Write-Host "Published $tag. Installs pick it up the next time they check."
} else {
   Write-Host "Nothing was uploaded. To publish it: .\scripts\release.ps1 -SkipBuild -Publish"
}

} finally {
   # Development builds from this window go by Cargo.toml again.
   Remove-Item Env:SUNBIRD_RELEASE -ErrorAction SilentlyContinue
}
