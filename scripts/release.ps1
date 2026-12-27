<#
.SYNOPSIS
Builds this fork's GitHub release: the files every install of it updates from.

.DESCRIPTION
Builds the release phoenix.dll and launcher (through scripts/pack-partner.ps1,
which also makes the zip someone without Sunbird can install), bundles every
plugin, and puts them in target\sunbird-release: "files" for the release people
see, "plugins" for the one named plugins, which installs download each plugin
from. With -Publish it uploads both to github.com/Lumince/sunbird with the
GitHub CLI.

Everything runs on this PC. The plugins release is a prerelease, so it never
becomes the latest one.

.EXAMPLE
.\scripts\release.ps1 -Publish            # build and publish
.\scripts\release.ps1                     # build only, to look at the files
.\scripts\release.ps1 -Linux -Publish     # with the Linux loader too
.\scripts\release.ps1 -SkipBuild          # use the last release build
#>
[CmdletBinding()]
param(
   [switch]$Publish,
   # Also builds the Linux loader (scripts/build-linux.ps1, which needs Zig).
   [switch]$Linux,
   [switch]$SkipBuild,
   [string]$Notes
)

$ErrorActionPreference = "Stop"
$Repo = "Lumince/sunbird"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TargetDir = [IO.Path]::GetFullPath((cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $RepoRoot "Cargo.toml") | ConvertFrom-Json).target_directory)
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

& (Join-Path $PSScriptRoot "pack-partner.ps1") -NoDiscord -SkipBuild:$SkipBuild
if ($LASTEXITCODE) { throw "The build failed." }
if ($Linux) { & (Join-Path $PSScriptRoot "build-linux.ps1") }

foreach ($dir in $Files, $Plugins) {
   if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
   New-Item -ItemType Directory -Force $dir | Out-Null
}
Copy-Item (Join-Path $TargetDir "release\phoenix.dll") $Dll
Copy-Item (Join-Path $TargetDir "release\phoenix-inject.exe") (Join-Path $Files "sunbird-windows-x86_64.exe")
if ($Linux) {
   Copy-Item (Join-Path $TargetDir "x86_64-unknown-linux-gnu\release\libphoenix.so") (Join-Path $Files "libphoenix-linux-x86_64.so")
   # The launcher checks the script it runs, so it goes up with Unix line ends.
   foreach ($name in "sunbird-linux.sh", "install-discord.sh") {
      $text = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $name)).Replace("`r`n", "`n")
      [IO.File]::WriteAllText((Join-Path $Files $name), $text, (New-Object Text.UTF8Encoding $false))
   }
}
Copy-Item (Join-Path $RepoRoot "web\discord.json") $Files

# pack-partner.ps1 left $env:ESBUILD set.
node (Join-Path $RepoRoot "web\tools\bundle-plugins.ts") --release ($Files -replace '\\', '/')
if ($LASTEXITCODE) { throw "Bundling the plugins failed." }
Get-ChildItem $Files -File | Where-Object { $_.Extension -in ".wasm", ".js" -or $_.Name -eq "index.json" } |
   Move-Item -Destination $Plugins
Copy-Item (Join-Path $TargetDir "sunbird-pack\Sunbird-pack.zip") (Join-Path $Files "Sunbird-pack.zip")

$version = (Get-Content (Join-Path $Files "version.json") -Raw | ConvertFrom-Json).loader
$short = $commit.Substring(0, 7)
if ($version -notmatch '-([0-9a-f]+)$' -or -not $commit.StartsWith($Matches[1])) {
   throw "phoenix.dll is version $version, not commit $short. Run this again without -SkipBuild."
}
$all = @(Get-ChildItem $Files -File | ForEach-Object { $_.FullName })
$pluginFiles = @(Get-ChildItem $Plugins -File | ForEach-Object { $_.FullName })
if (-not $Notes) {
   $Notes = "New here? Download Sunbird-pack.zip, unzip it and run Setup.cmd. The other files are what installs update from."
}
Write-Host ""
Write-Host "Release $version, $($all.Count) files and $($pluginFiles.Count) plugin files: $Work"
if ($Publish) {
   # The plugins go first: until the release below lists them, an install keeps
   # the ones it has, since their checksums don't match its version.json.
   $tags = @(& $gh.Source release list --repo $Repo --limit 1000 --json tagName --jq ".[].tagName")
   if ($LASTEXITCODE) { throw "Reading the releases on GitHub failed." }
   if ($tags -contains "plugins") {
      & $gh.Source release upload plugins --repo $Repo --clobber @pluginFiles
   } else {
      & $gh.Source release create plugins --repo $Repo --target $commit --title "Plugin files" --notes "Sunbird downloads its plugins from here. Nothing to install by hand: get Sunbird from the latest release." --prerelease --latest=false @pluginFiles
   }
   if ($LASTEXITCODE) { throw "Uploading the plugins failed. Run this again with -SkipBuild -Publish." }
   # gh uploads to a draft and publishes it last, so installs never see half.
   & $gh.Source release create $version --repo $Repo --target $commit --title "Sunbird $version" --notes $Notes --latest @all
   if ($LASTEXITCODE) { throw "Publishing failed. Delete the draft on GitHub, if one is left, then try again." }
   Write-Host "Published. Installs pick it up the next time they check."
} else {
   Write-Host "Nothing was uploaded. To publish it: .\scripts\release.ps1 -SkipBuild -Publish"
}
