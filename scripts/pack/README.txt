Sunbird for Discord
===================

This folder installs Discord with Sunbird and its plugins. Nothing else needs
to be installed first.

Install or update
-----------------
1. Unzip the whole zip somewhere, for example your Downloads folder.
2. Open the Sunbird folder and double-click Setup.cmd.
   If Windows says "Windows protected your PC", click "More info", then
   "Run anyway".
3. When it says Done, press a key to close the window.
4. Open "Discord (Sunbird)" from your Desktop or the Start Menu, and sign in
   to Discord the first time.

To keep it on the taskbar, open it, right-click its taskbar icon and pick
"Pin to taskbar".

A newer zip installs the same way: run its Setup.cmd. Your login, settings and
any plugins you added stay.

What it puts where
------------------
- Sunbird itself: %LOCALAPPDATA%\SunbirdPack
- Discord Phoenix (if the zip has it): %LOCALAPPDATA%\DiscordPhoenix\app
- Plugins: %LOCALAPPDATA%\DiscordPhoenix\sunbird\plugins
- Shortcuts named "Discord (Sunbird)" on the Desktop and in the Start Menu

Automatic updates are turned off, so Sunbird keeps these plugins and this
Discord version until a new zip comes.

Remove it
---------
Open a Command Prompt in this folder and run:  Setup.cmd -Uninstall
That closes Discord, removes the shortcuts and %LOCALAPPDATA%\SunbirdPack, and
turns automatic updates back on if this pack turned them off. Discord Phoenix,
the plugins and your Discord data stay.

pack-info.txt says which build this is.
