Sunbird for Discord (Linux)
===========================

This folder installs Discord with Sunbird and its plugins on an x86-64 Linux
PC. It needs no root.

Install or update
-----------------
1. Unpack the whole archive, for example in your Downloads folder.
2. Open a terminal in the Sunbird folder and run:  sh setup.sh
3. Open "Discord (Sunbird)" from your app menu, and sign in to Discord the
   first time.

If this pack doesn't include Discord Phoenix, install that first. setup.sh uses
the one in ~/.local/opt/discord-phoenix or on your PATH, or the one you name:
  sh setup.sh --discord /path/to/bin/discord-phoenix

A newer pack installs the same way. Your login, settings and any plugins you
added stay.

What it puts where
------------------
- Sunbird, and Discord Phoenix if the pack has it: ~/.local/share/sunbird-pack
- Plugins: ~/.local/share/discord-phoenix/sunbird/plugins
- "Discord (Sunbird)" in the app menu

Automatic updates are turned off, so Sunbird keeps these plugins until a new
pack comes.

Remove it
---------
In the Sunbird folder, run:  sh setup.sh --uninstall
The plugins and your Discord data stay.

If Discord won't start with plugins, this starts it without them:
  ~/.local/share/sunbird-pack/sunbird --no-runtime

pack-info.txt says which build this is.
