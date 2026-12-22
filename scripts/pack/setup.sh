#!/bin/sh
# Installs a Sunbird pack made by scripts/pack-linux.ps1:
#
#   sh setup.sh                       install or update
#   sh setup.sh --discord <program>   use this Discord Phoenix program
#   sh setup.sh --uninstall           remove what this script added
#
# Everything goes in the home folder, so it needs no root. Sunbird, and Discord
# Phoenix when the pack has it, go in ~/.local/share/sunbird-pack, the plugins
# in Sunbird's own folder, and "Discord (Sunbird)" in the app menu. The official
# Sunbird and other Discord installs are left alone.
set -eu

pack=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
share=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$share/sunbird-pack
data=${LIBDISCORD_DATA_DIR:-$share/discord-phoenix}/sunbird
conf=$data/launcher.conf
entry=$share/applications/sunbird-pack.desktop
# Left here when automatic updates were off before the first install, so
# removing the pack doesn't turn them on.
was_off=$dest/auto-update-was-off

die() {
   echo "$*" >&2
   exit 1
}

# Discord Phoenix's program in the folder $1.
program() {
   for exe in bin/discord-phoenix bin/DiscordDevelopment; do
      if [ -f "$1/$exe" ]; then
         printf '%s\n' "$1/$exe"
         return 0
      fi
   done
   return 1
}

# Stops the Discord whose program is $1 and waits for it.
close() {
   [ -n "$1" ] || return 0
   target=$(realpath "$1" 2>/dev/null) || return 0
   pids=
   for exe in /proc/[0-9]*/exe; do
      if [ "$(readlink "$exe" 2>/dev/null)" = "$target" ]; then
         pid=${exe#/proc/}
         pids="$pids ${pid%/exe}"
      fi
   done
   [ -n "$pids" ] || return 0
   echo "Closing Discord..."
   # shellcheck disable=SC2086
   kill $pids 2>/dev/null || true
   for _ in 1 2 3 4 5 6 7 8 9 10; do
      alive=
      for pid in $pids; do
         if kill -0 "$pid" 2>/dev/null; then alive=1; fi
      done
      [ -n "$alive" ] || return 0
      sleep 0.5
   done
   # shellcheck disable=SC2086
   kill -9 $pids 2>/dev/null || true
}

updates_off() {
   grep -Eq '^ *auto_update *= *false *$' "$conf" 2>/dev/null
}

# Writes auto_update=$1, and keeps every other setting.
set_updates() {
   mkdir -p "$data"
   {
      if [ -f "$conf" ]; then grep -Ev '^ *auto_update *=' "$conf" || true; fi
      echo "auto_update=$1"
   } >"$conf.new"
   mv -f "$conf.new" "$conf"
}

discord=
uninstall=
while [ $# -gt 0 ]; do
   case $1 in
      --uninstall) uninstall=1 ;;
      --discord)
         [ $# -gt 1 ] || die "--discord needs the path of Discord Phoenix's program."
         discord=$2
         shift
         ;;
      -h | --help)
         sed -n '2,/^set -eu/{/^set -eu/d;s/^# \{0,1\}//;p;}' "$0"
         exit 0
         ;;
      *) die "Unknown option $1. Run: sh setup.sh --help" ;;
   esac
   shift
done

if [ -n "$uninstall" ]; then
   close "$(cat "$dest/discord-program" 2>/dev/null || true)"
   if [ -d "$dest" ] && [ ! -e "$was_off" ] && updates_off; then
      set_updates true
      echo "Turned Sunbird's automatic updates back on."
   fi
   rm -rf "$dest" "$entry"
   if command -v update-desktop-database >/dev/null 2>&1; then
      update-desktop-database "$share/applications" 2>/dev/null || true
   fi
   echo "Removed $dest and its app menu entry."
   echo "The plugins, your login and your Discord data are still there."
   exit 0
fi

[ "$(uname -s)" = Linux ] || die "This pack is for Linux."
case $(uname -m) in
   x86_64 | amd64) ;;
   *) die "This pack is for x86-64 PCs, and this one is $(uname -m)." ;;
esac
# Linux splits the list of libraries to preload at both.
case $dest in
   *[\ :]*) die "Sunbird can't be loaded from $dest, because its path has a space or a colon. Set XDG_DATA_HOME to a folder without one." ;;
esac
[ -f "$pack/libphoenix.so" ] ||
   die "libphoenix.so is missing. Unpack the whole archive, then run setup.sh from the unpacked folder."

first=
[ -f "$dest/libphoenix.so" ] || first=1
mkdir -p "$dest"

if [ -z "$discord" ] && program "$pack/discord" >/dev/null; then
   close "$(program "$dest/discord" || true)"
   echo "Installing Discord Phoenix..."
   # Copied beside the old one and swapped in whole, so a copy that is cut
   # short never passes for an installed Discord.
   rm -rf "$dest/discord.new"
   cp -R "$pack/discord" "$dest/discord.new"
   # An archive packed on Windows can't say which files are programs.
   find "$dest/discord.new" -type f | while IFS= read -r file; do
      case $(head -c 4 "$file" | od -An -tx1 | tr -d ' \n') in
         7f454c46 | 2321*) chmod 755 "$file" ;;
      esac
   done
   rm -rf "$dest/discord.old"
   if [ -d "$dest/discord" ]; then mv "$dest/discord" "$dest/discord.old"; fi
   if ! mv "$dest/discord.new" "$dest/discord"; then
      if [ -d "$dest/discord.old" ]; then mv "$dest/discord.old" "$dest/discord"; fi
      die "Couldn't put Discord Phoenix in $dest."
   fi
   rm -rf "$dest/discord.old"
   discord=$(program "$dest/discord")
fi
if [ -z "$discord" ]; then
   discord=$(program "$dest/discord" ||
      program "$HOME/.local/opt/discord-phoenix" ||
      command -v discord-phoenix ||
      command -v DiscordDevelopment || true)
fi
[ -n "$discord" ] || die "No Discord Phoenix found, and this pack doesn't include it.
Install Discord Phoenix first, or say where its program is:
  sh setup.sh --discord /path/to/bin/discord-phoenix"
[ -f "$discord" ] || die "No file at $discord."
discord=$(realpath "$discord")
[ -x "$discord" ] || chmod +x "$discord"
close "$discord"
echo "Using Discord Phoenix at $discord"

# A running Discord has the library mapped, so it is replaced, not rewritten.
cp "$pack/libphoenix.so" "$dest/libphoenix.so.new"
mv -f "$dest/libphoenix.so.new" "$dest/libphoenix.so"
if [ -f "$pack/pack-info.txt" ]; then cp "$pack/pack-info.txt" "$dest/"; fi
printf '%s\n' "$discord" >"$dest/discord-program"

cat >"$dest/sunbird.new" <<'EOF'
#!/bin/sh
# Starts Discord Phoenix with this pack's Sunbird. Written by setup.sh.
# --no-runtime starts it past the access gate without plugins.
here=$(CDPATH='' cd -- "$(dirname -- "$(realpath "$0")")" && pwd)
discord=$(cat "$here/discord-program")
say() {
   if command -v notify-send >/dev/null 2>&1; then notify-send -a Sunbird Sunbird "$1"; fi
   echo "$1" >&2
}
if [ ! -x "$discord" ]; then
   say "Discord Phoenix is no longer at $discord. Run the pack's setup.sh again."
   exit 1
fi
while [ "${1:-}" = --no-runtime ]; do
   export SUNBIRD_GATE_ONLY=1
   shift
done
# A second Discord hands off to the running one and exits, so one running
# without Sunbird would swallow this start.
for exe in /proc/[0-9]*/exe; do
   [ "$(readlink "$exe" 2>/dev/null)" = "$discord" ] || continue
   pid=${exe#/proc/}
   pid=${pid%/exe}
   grep -q libphoenix "/proc/$pid/maps" 2>/dev/null && continue
   kill "$pid" 2>/dev/null
   for _ in 1 2 3 4 5 6 7 8 9 10; do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.5
   done
done
export LD_PRELOAD="$here/libphoenix.so${LD_PRELOAD:+:$LD_PRELOAD}"
exec "$discord" "$@"
EOF
chmod +x "$dest/sunbird.new"
mv -f "$dest/sunbird.new" "$dest/sunbird"

# Sunbird reads plugins from its own folder. Ones added by hand stay.
count=0
mkdir -p "$data/plugins"
for plugin in "$pack"/plugins/*.js "$pack"/plugins/*.wasm; do
   [ -f "$plugin" ] || continue
   cp "$plugin" "$data/plugins/"
   count=$((count + 1))
done
echo "Copied $count plugins to $data/plugins."

# Automatic updates would swap these plugins for the official ones.
if updates_off; then
   if [ -n "$first" ]; then : >"$was_off"; fi
else
   set_updates false
   echo "Turned off Sunbird's automatic updates, so it keeps this build."
fi

cat >"$dest/icon.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120">
  <rect x="4" y="4" width="112" height="112" rx="26" fill="#2b2d31"/>
  <circle cx="74" cy="36" r="17" fill="#f2b04e"/>
  <path d="M16 82 C 35 56, 52 56, 63 74 C 74 56, 91 54, 105 66" fill="none" stroke="#f2f2f0" stroke-width="9" stroke-linecap="round" stroke-linejoin="round"/>
</svg>
EOF
mkdir -p "$share/applications"
cat >"$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Discord (Sunbird)
Comment=Discord with Sunbird
Exec="$dest/sunbird" %U
Icon=$dest/icon.svg
StartupWMClass=com.discord.libdiscord
Terminal=false
Categories=Network;InstantMessaging;
EOF
if command -v update-desktop-database >/dev/null 2>&1; then
   update-desktop-database "$share/applications" 2>/dev/null || true
fi

echo
echo "Done. Open \"Discord (Sunbird)\" from your app menu, or run:"
echo "  $dest/sunbird"
