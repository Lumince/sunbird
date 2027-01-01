<#
.SYNOPSIS
Installs a Sunbird pack made by scripts/pack-partner.ps1. Run it through
Setup.cmd beside it, which needs no PowerShell settings changed.

.DESCRIPTION
Copies the launcher and phoenix.dll to %LOCALAPPDATA%\Sunbird, the packed
Discord Phoenix (if the pack has one) to %LOCALAPPDATA%\DiscordPhoenix\app,
the plugins to Sunbird's plugins folder, and makes "Discord (Sunbird)"
shortcuts on the Desktop and in the Start Menu. The launcher updates this
install from the fork's GitHub releases, never from Sunbird's site. Discord's
own data and login stay where they are.

.EXAMPLE
Setup.cmd               # install or update
Setup.cmd -Uninstall    # remove the shortcuts and %LOCALAPPDATA%\Sunbird
#>
[CmdletBinding()]
param(
   [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
$Pack = $PSScriptRoot
$Local = $env:LOCALAPPDATA
$Dest = Join-Path $Local "Sunbird"
# Where packs went while they had no updates.
$OldDest = Join-Path $Local "SunbirdPack"
$Name = "Discord (Sunbird)"
# What Sunbird stamps on Discord's windows, so these shortcuts and a pinned
# window share one taskbar icon (crates/runtime-desktop/src/taskbar_id.rs).
$AppId = "Sunbird.DiscordPhoenix"

function Say([string]$text) { Write-Host $text }

function Shortcut-Paths {
   $desktop = [Environment]::GetFolderPath("Desktop")
   $programs = [Environment]::GetFolderPath("Programs")
   @((Join-Path $desktop "$Name.lnk"), (Join-Path $programs "$Name.lnk"))
}

# Whether $dir holds Discord Phoenix (the same test scripts/dev.ps1 uses).
function Test-Phoenix([string]$dir) {
   ((Test-Path (Join-Path $dir "discord_media.exe")) -or (Test-Path (Join-Path $dir "discord-packaging.json"))) -and
      -not (Test-Path (Join-Path $dir "Update.exe"))
}

function Phoenix-Exe([string]$app) {
   $packaging = Join-Path $app "discord-packaging.json"
   if (Test-Path $packaging) {
      $named = (Get-Content $packaging -Raw | ConvertFrom-Json).runtime_executable
      if ($named -and (Test-Path (Join-Path $app $named))) { return Join-Path $app $named }
   }
   Get-Item (Join-Path $app "*") -Include Discord.exe, DiscordDevelopment.exe, DiscordCanary.exe, DiscordPTB.exe |
      Select-Object -Last 1 -ExpandProperty FullName
}

function Phoenix-Version([string]$app) {
   $exe = Phoenix-Exe $app
   if (-not $exe) { return $null }
   "$((Get-Item $exe).VersionInfo.FileVersion)".Trim() -split '\s+' | Select-Object -First 1
}

# An existing Phoenix install when the pack has none: the official folder,
# else the newest phoenix-<version> build of a Discord channel install. Its
# Sunbird home is where the loader reads plugins from (crates/loader/src/lib.rs).
function Find-Phoenix {
   $official = Join-Path $Local "DiscordPhoenix\app"
   if (Test-Phoenix $official) {
      return [pscustomobject]@{ App = $official; Discord = $official; Home = Join-Path $Local "DiscordPhoenix\sunbird" }
   }
   foreach ($channel in "Discord", "DiscordPTB", "DiscordCanary", "DiscordDevelopment") {
      $root = Join-Path $Local $channel
      if (-not (Test-Path (Join-Path $root "Update.exe"))) { continue }
      $build = Get-ChildItem $root -Directory -Filter "phoenix-*" -ErrorAction SilentlyContinue |
         Where-Object { $_.Name -match '^phoenix-\d+(\.\d+){1,3}$' -and (Test-Phoenix $_.FullName) } |
         Sort-Object { [version]$_.Name.Substring(8) } |
         Select-Object -Last 1 -ExpandProperty FullName
      if ($build) {
         return [pscustomobject]@{ App = $build; Discord = $root; Home = Join-Path $root "phoenix\sunbird" }
      }
   }
   $null
}

# Discord Phoenix processes running from $dir, which hold its files open.
function Running-From([string]$dir) {
   Get-Process -ErrorAction SilentlyContinue |
      Where-Object { $_.Path -and $_.Path.StartsWith("$dir\", [StringComparison]::OrdinalIgnoreCase) }
}

function Close-Running([string[]]$dirs) {
   $open = $dirs | Where-Object { $_ } | ForEach-Object { Running-From $_ }
   if (-not $open) { return }
   Read-Host "Discord is open. Press Enter to close it and keep going (a call you are in will end)" | Out-Null
   $open | Stop-Process -Force -ErrorAction SilentlyContinue
   Start-Sleep -Seconds 2
}

# Copies $from's contents into $to. A DLL that Windows still has mapped can't
# be overwritten but can be renamed, so an old one is moved aside first.
function Copy-Into([string]$from, [string]$to) {
   New-Item -ItemType Directory -Force $to | Out-Null
   Get-ChildItem $from -Recurse -File | ForEach-Object {
      $target = Join-Path $to $_.FullName.Substring($from.Length).TrimStart('\')
      New-Item -ItemType Directory -Force (Split-Path $target -Parent) | Out-Null
      if ((Test-Path $target) -and $target -like "*.dll") {
         Remove-Item "$target.old" -Force -ErrorAction SilentlyContinue
         Move-Item $target "$target.old" -Force -ErrorAction SilentlyContinue
      }
      Copy-Item $_.FullName $target -Force
   }
}

# A file downloaded through a browser or Discord carries "from the internet",
# and Windows asks about every exe and DLL that does.
function Unblock-All([string]$dir) {
   Get-ChildItem $dir -Recurse -File | Unblock-File -ErrorAction SilentlyContinue
}

# Writes UTF-8 without a byte-order mark, which launcher.conf's first key
# would otherwise start with.
function Write-Text([string]$path, [string]$text) {
   [IO.File]::WriteAllText($path, $text, (New-Object Text.UTF8Encoding $false))
}

# launcher.conf in Sunbird's home $sunbird without its auto_update line, and
# that line's value.
function Read-Conf([string]$sunbird) {
   $conf = Join-Path $sunbird "launcher.conf"
   $lines = @(if (Test-Path $conf) { Get-Content $conf | Where-Object { $_ -ne "" } })
   $isAuto = { ($_ -split '=', 2)[0].Trim() -eq "auto_update" }
   [pscustomobject]@{
      Path  = $conf
      Lines = @($lines | Where-Object { -not (& $isAuto) })
      Off   = [bool]($lines | Where-Object { & $isAuto } | Where-Object { ($_ -split '=', 2)[1].Trim() -eq "false" })
   }
}

# The names of the login entries that start a Discord channel install other than
# $discord, without the ones switched off in Task Manager.
function Other-Startups([string]$discord) {
   $run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
   $approved = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
   $entries = Get-ItemProperty $run -ErrorAction SilentlyContinue
   $states = Get-ItemProperty $approved -ErrorAction SilentlyContinue
   foreach ($channel in "Discord", "DiscordPTB", "DiscordCanary", "DiscordDevelopment") {
      $root = Join-Path $Local $channel
      if ($root -eq $discord) { continue }
      foreach ($entry in @($entries.PSObject.Properties)) {
         if ("$($entry.Value)".IndexOf("$root\", [StringComparison]::OrdinalIgnoreCase) -lt 0) { continue }
         # Task Manager marks a switched-off entry with an odd first byte.
         $state = @($states.($entry.Name))
         if ($state[0] -is [byte] -and ($state[0] -band 1)) { continue }
         $entry.Name
      }
   }
}

# Left by an older pack when automatic updates were off before it.
$WasOff = Join-Path $OldDest "auto-update-was-off"

if ($Uninstall) {
   $phoenix = Find-Phoenix
   # Discord holds phoenix.dll open, so it closes before anything is removed.
   Close-Running @($Dest, $OldDest, $(if ($phoenix) { $phoenix.App }))
   foreach ($dir in $Dest, $OldDest) {
      if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
   }
   Shortcut-Paths | Where-Object { Test-Path $_ } | ForEach-Object { Remove-Item $_ -Force }
   Say "Removed the Sunbird shortcuts and $Dest."
   Say "Discord Phoenix and its data are still there."
   exit 0
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;

namespace SunbirdPack {
   [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
   interface IShellLinkW {
      void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int size, IntPtr data, uint flags);
      void GetIDList(out IntPtr list);
      void SetIDList(IntPtr list);
      void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder name, int size);
      void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string name);
      void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder dir, int size);
      void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string dir);
      void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int size);
      void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
      void GetHotkey(out short key);
      void SetHotkey(short key);
      void GetShowCmd(out int show);
      void SetShowCmd(int show);
      void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int size, out int index);
      void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int index);
      void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, uint reserved);
      void Resolve(IntPtr window, uint flags);
      void SetPath([MarshalAs(UnmanagedType.LPWStr)] string file);
   }

   [StructLayout(LayoutKind.Sequential, Pack = 4)]
   struct PropertyKey {
      public Guid Format;
      public uint Id;
   }

   // PROPVARIANT holding a VT_LPWSTR; 24 bytes covers x64's layout.
   [StructLayout(LayoutKind.Sequential)]
   struct PropVariant {
      public ushort Type;
      public ushort Reserved1, Reserved2, Reserved3;
      public IntPtr Value;
      public IntPtr Rest;
   }

   [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
   interface IPropertyStore {
      void GetCount(out uint count);
      void GetAt(uint index, out PropertyKey key);
      void GetValue(ref PropertyKey key, out PropVariant value);
      void SetValue(ref PropertyKey key, ref PropVariant value);
      void Commit();
   }

   [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
   class ShellLink {}

   public static class Shortcut {
      public static void Save(string lnk, string target, string args, string dir, string icon, string description, string appId) {
         var link = (IShellLinkW)new ShellLink();
         link.SetPath(target);
         link.SetArguments(args);
         link.SetWorkingDirectory(dir);
         link.SetIconLocation(icon, 0);
         link.SetDescription(description);
         // PKEY_AppUserModel_ID
         var key = new PropertyKey { Format = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), Id = 5 };
         var value = new PropVariant { Type = 31, Value = Marshal.StringToCoTaskMemUni(appId) };
         try {
            var store = (IPropertyStore)link;
            store.SetValue(ref key, ref value);
            store.Commit();
         } finally {
            Marshal.FreeCoTaskMem(value.Value);
         }
         ((IPersistFile)link).Save(lnk, true);
         Marshal.ReleaseComObject(link);
      }
   }
}
'@

$launcher = Join-Path $Pack "sunbird.exe"
$dll = Join-Path $Pack "phoenix.dll"
if (-not (Test-Path $launcher) -or -not (Test-Path $dll)) {
   throw "sunbird.exe or phoenix.dll is missing. Unzip the whole pack, then run Setup.cmd from the unzipped folder."
}
$packedApp = Join-Path $Pack "discord"

# Where Discord Phoenix goes: the packed one replaces the official install's
# app folder (its data and login sit beside it and stay), otherwise an install
# already on this PC is used.
if (Test-Phoenix $packedApp) {
   $app = Join-Path $Local "DiscordPhoenix\app"
   $phoenix = [pscustomobject]@{ App = $app; Discord = $app; Home = Join-Path $Local "DiscordPhoenix\sunbird" }
   Close-Running @($Dest, $OldDest, $app)
   $have = if (Test-Phoenix $app) { Phoenix-Version $app }
   $want = Phoenix-Version $packedApp
   if ($have -and $have -eq $want) {
      Say "Discord Phoenix $want is already installed."
   } else {
      if ($have) {
         $answer = Read-Host "Replace Discord Phoenix $have with $want? Your login and settings stay. [Y/n]"
         $copy = $answer -notmatch '^\s*n'
      } else {
         $copy = $true
      }
      if ($copy) {
         Say "Installing Discord Phoenix $want..."
         # The app folder holds only Discord's program files; its data and
         # login are in the folder above, which stays.
         # The copy goes beside it and is swapped in whole, so one that is cut
         # short never passes for an installed Discord.
         $new = "$app.new"
         $old = "$app.old"
         foreach ($left in $new, $old) {
            if (Test-Path $left) { Remove-Item $left -Recurse -Force }
         }
         Copy-Into $packedApp $new
         Unblock-All $new
         if (Test-Path $app) { Move-Item $app $old -Force }
         try {
            Move-Item $new $app -Force
         } catch {
            if ((Test-Path $old) -and -not (Test-Path $app)) { Move-Item $old $app -Force }
            throw
         }
         Remove-Item $old -Recurse -Force -ErrorAction SilentlyContinue
      }
   }
} else {
   $phoenix = Find-Phoenix
   if ($phoenix) {
      Close-Running @($Dest, $OldDest, $phoenix.App)
      Say "Using the Discord Phoenix in $($phoenix.App)."
   } else {
      Close-Running @($Dest, $OldDest)
      Say "No Discord Phoenix found. Sunbird will offer to install it the first time it starts."
      $phoenix = [pscustomobject]@{ App = $null; Discord = $null; Home = Join-Path $Local "DiscordPhoenix\sunbird" }
   }
}

Say "Copying Sunbird to $Dest..."
$conf = Read-Conf $phoenix.Home
New-Item -ItemType Directory -Force $Dest | Out-Null
# version.txt goes last: beside a phoenix.dll it was not written for, it would
# pass for that one's version.
foreach ($file in "sunbird.exe", "phoenix.dll", "source.txt", "version.txt", "pack-info.txt") {
   $from = Join-Path $Pack $file
   if (-not (Test-Path $from)) { continue }
   $to = Join-Path $Dest $file
   if ((Test-Path $to) -and $file -match '\.(dll|exe)$') {
      Remove-Item "$to.old" -Force -ErrorAction SilentlyContinue
      Move-Item $to "$to.old" -Force -ErrorAction SilentlyContinue
   }
   Copy-Item $from $to -Force
}
Unblock-All $Dest
# Starting with Windows runs sunbird.exe alone, which then opens the Discord saved
# here. Another one on this PC has a plugins folder of its own.
if ($phoenix.Discord) { Write-Text (Join-Path $Dest "discord.txt") $phoenix.Discord }

# Plugins: the loader reads them from its home's plugins folder. Ones added
# by hand stay.
$plugins = Join-Path $phoenix.Home "plugins"
New-Item -ItemType Directory -Force $plugins | Out-Null
$count = 0
Get-ChildItem (Join-Path $Pack "plugins") -File -ErrorAction SilentlyContinue |
   Where-Object { $_.Extension -in ".js", ".wasm" } |
   ForEach-Object { Copy-Item $_.FullName $plugins -Force; $count++ }
Say "Copied $count plugins to $plugins."

# An older pack turned automatic updates off, since they came from Sunbird's
# site then. Someone who had turned them off before it keeps them off.
if ($conf.Off -and (Test-Path $OldDest) -and -not (Test-Path $WasOff)) {
   Write-Text $conf.Path "$((@($conf.Lines) + "auto_update=true") -join "`n")`n"
}
if (Test-Path $OldDest) { Remove-Item $OldDest -Recurse -Force -ErrorAction SilentlyContinue }

$exe = Join-Path $Dest "sunbird.exe"
$launchArgs = if ($phoenix.Discord) { "--discord `"$($phoenix.Discord)`"" } else { "" }
foreach ($lnk in Shortcut-Paths) {
   [SunbirdPack.Shortcut]::Save($lnk, $exe, $launchArgs, $Dest, $exe, "Discord with Sunbird", $AppId)
}

# Discord's own startup entry opens its other copy beside this one, without the
# plugins.
if ($phoenix.Discord) {
   $others = @(Other-Startups $phoenix.Discord)
   if ($others) {
      Say ""
      Say "Another Discord on this PC also opens when Windows starts, without these plugins."
      $answer = Read-Host "Stop that one from opening at startup? It stays installed. [Y/n]"
      if ($answer -notmatch '^\s*n') {
         $run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
         foreach ($other in $others) { Remove-ItemProperty $run -Name $other -ErrorAction SilentlyContinue }
         Say "Only '$Name' opens at startup now, unless you turned that off in its settings."
      }
   }
}

Say ""
Say "Done. Open '$Name' from the Desktop or the Start Menu."
Say "To pin it to the taskbar, start it, then right-click its taskbar icon and pick 'Pin to taskbar'."
