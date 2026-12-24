Splitwire for Linux
===================

Splitwire gets Cloudflare WARP working on networks that block it, like campus
or office Wi-Fi. It also has a "bypass" that opens websites a network blocks
by name.

Pictures: open "Start here.png" in this folder. It shows the same 6 steps.
In Splitwire, the Help button opens it too.


START HERE (6 STEPS)
--------------------

1. Install Splitwire
   Open Terminal, paste this line and press Enter:
     curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash
   It needs no password for Splitwire itself. It may offer to install a few
   system libraries Splitwire needs, and Cloudflare WARP: those ask for your
   password (sudo).
   Downloaded Splitwire-linux-x64.tar.gz instead? Unpack it, open a terminal
   in the new Splitwire folder and run:
     ./install.sh

2. Open Splitwire
   Find Splitwire in your apps (press the Super key and type Splitwire).
   Its window opens. Closing the window keeps Splitwire running; open it
   from your apps again to see it.
   If your desktop shows tray icons, there is a shield near the clock too.
   Its menu has the switches and "Open Splitwire".

3. Get Cloudflare WARP (free)
   Already have Cloudflare WARP (warp-cli), or the installer put it on?
   Go to step 4.
   In Splitwire, click "Get Cloudflare WARP" and type your password.
   Splitwire adds Cloudflare's own package repository and installs the
   cloudflare-warp package. This takes a minute or two.
   Cloudflare makes WARP for Ubuntu, Debian, Fedora and RHEL. On other Linux,
   see https://one.one.one.one (Arch Linux: cloudflare-warp-bin in the AUR).
   A new Fedora often comes out before Cloudflare builds WARP for it. Then
   Splitwire installs Cloudflare's WARP for the Fedora release before it.

4. Accept WARP's terms
   Click "Set up WARP" in Splitwire. A terminal opens and runs
     warp-cli registration new
   Read Cloudflare's terms, type y and press Enter. Then close the terminal.
   No terminal opened? Open one yourself and type that command.

5. Turn WARP on, and wait
   Click the WARP switch in Splitwire. Wait until it says "WARP is on".
   - At home or on mobile data, this takes a few seconds.
   - On a network that blocks WARP, it can take up to 5 minutes. Splitwire
     tries up to 16 addresses and shows how far it is, for example
     "Trying other addresses: 3 of 16".
   - The first time, it may also say "Finishing WARP's setup". This can
     take up to a minute, and WARP may turn off and on again. Keep waiting.
   - The switch is locked while Splitwire connects. To give up, click "Stop".
   - You can close the window. Splitwire keeps trying.

6. Only if needed: your phone's hotspot, once
   Do this only if step 3 or 4 doesn't work on this network, or if Splitwire
   says "One-time setup: use your phone's hotspot".
     a. Turn on your phone's hotspot and connect this computer to it.
     b. If step 3 or 4 didn't work, do it again. Then turn WARP on in
        Splitwire (step 5). Wait until Splitwire says "WARP is on" or
        "Done. WARP is set up."
     c. Go back to your usual Wi-Fi. WARP turns on by itself in a minute
        or two.
   You usually need this only once on this computer. While you're on the
   hotspot, WARP uses your phone's data, so go back to your Wi-Fi soon.
   Tip: if you do steps 3 to 5 at home the first time, you may never need
   step 6.


IF SOMETHING GOES WRONG
-----------------------

Splitwire's window tells you what to do in most cases. A few more:

- "WARP couldn't get through on this network"
  Click "Try again". On some networks it works on the 2nd or 3rd try.
  If it never works, this network blocks WARP completely. Turn on the bypass
  for websites, or use another network, like your phone's hotspot.

- "Cloudflare WARP needs an update"
  Your version of Cloudflare WARP keeps connecting in a way this network
  blocks, so other addresses won't help. Update it (sudo apt upgrade, or
  sudo dnf upgrade), then click "Try again".

- "WARP isn't responding"
  WARP's service isn't running. In a terminal:
    sudo systemctl enable --now warp-svc
  If that doesn't help, restart your computer.

- "Finish WARP's setup first"
  Do step 4. If it can't finish on this network, do it on your phone's
  hotspot (step 6).

- "WARP is on, but only partly"
  WARP is in a mode that doesn't carry all your internet. In a terminal:
    warp-cli mode warp

- Splitwire's window doesn't open, or is blank
  Splitwire needs WebKitGTK 4.1 and an AppIndicator library. The installer
  checks them. On Ubuntu and Debian:
    sudo apt install libwebkit2gtk-4.1-0 libayatana-appindicator3-1 curl
  On Fedora:
    sudo dnf install webkit2gtk4.1 libayatana-appindicator-gtk3 curl
  Then run Splitwire from a terminal (splitwire) to see its error.

- The bypass is on, but a browser doesn't use it
  The bypass points your desktop's proxy setting (GNOME's, or KDE's in a
  Plasma session) at Splitwire. Browsers that follow the system proxy use
  it: Chrome, Chromium, Edge, Brave, and Firefox with "Use system proxy
  settings" (Settings > Network Settings). Browsers installed as Flatpak or
  Snap, and apps with their own proxy settings, may ignore it. WARP covers
  everything.

- Websites stopped loading after Splitwire closed suddenly
  Your internet usually goes back to normal by itself. If it doesn't, open
  Splitwire again, then quit it (Quit in its window). That puts your
  settings back.


You can stop reading here. The rest is for reference.


THE TWO SWITCHES
----------------

WARP     Sends all your internet through Cloudflare, so sites and apps this
         network blocks can open. Needs Cloudflare WARP (cloudflare-warp).
Bypass   Opens websites this network blocks by name. Works with or without
         WARP. It doesn't help apps or games, apps that ignore the desktop's
         proxy setting, or networks that block WARP completely. While WARP is
         on, you usually don't need it.
         (Technical: ByeDPI, ciadpi, as a proxy on 127.0.0.1 only. On Linux
         it can also send decoy packets.)

The test sites under the switches are checked every 90 seconds, only through
WARP or the bypass, never directly on the network: that can make the network
block them for a while.

If another VPN is on, it carries your internet instead. Turn it off to use
Splitwire.


QUITTING
--------

Click Quit in Splitwire's window, or Quit Splitwire in the tray menu.
- Quitting turns the bypass off and puts your proxy settings back. So does
  logging out, and `kill` (SIGTERM, SIGINT, SIGHUP).
- WARP stays as it is, on or off, because WARP is its own service. If you
  quit while Splitwire is still connecting WARP, WARP turns off.
- If Splitwire crashes, ciadpi stops with it and your browser goes direct.
  The next start tidies up. If logging out ends Splitwire before it can put
  your proxy settings back, it does so when you next log in, even with
  "Open at Login" off.


NEEDS
-----

64-bit (x86_64) Linux with glibc 2.35 or newer, WebKitGTK 4.1, an
AppIndicator library (libayatana-appindicator3 or libappindicator3), and
curl. For example Ubuntu 22.04 or newer, Debian 12 or newer, Fedora 39 or
newer, Linux Mint 21 or newer.
Splitwire itself needs no root. Only installing WARP (and the libraries)
asks for your password.
The bypass changes GNOME's proxy setting (also used by Cinnamon, MATE,
Budgie, XFCE and Pantheon) or, in a KDE Plasma session, KDE's and GNOME's.


PRIVACY
-------

Splitwire runs only on your computer. It has no account and sends nothing
about you anywhere. While WARP is on, your internet goes through Cloudflare,
under Cloudflare's own terms.


UNDO EVERYTHING
---------------

1. In Splitwire's Settings, turn off "Open at Login". Then quit Splitwire.
   If it won't quit:
     pkill -x Splitwire; pkill -x ciadpi
2. If websites don't load, turn the system proxy off. GNOME and most
   desktops:
     gsettings set org.gnome.system.proxy mode 'none'
   KDE Plasma: System Settings > Network > Proxy > No proxy.
   While the bypass is on, Splitwire sets the proxy to "Automatic" with an
   address that starts with http://127.0.0.1: . Your old values are in
   ~/.config/Splitwire/owned.json, if that file is still there.
3. Delete Splitwire's files:
     rm -rf ~/.local/share/splitwire ~/.config/Splitwire ~/.local/state/Splitwire
     rm -f ~/.local/bin/splitwire ~/.local/share/applications/io.github.arpanz.splitwire.desktop
     rm -f ~/.config/autostart/io.github.arpanz.splitwire*.desktop
     rm -f ~/.local/share/icons/hicolor/256x256/apps/io.github.arpanz.splitwire.png
4. Only if you want WARP's own settings back as Cloudflare ships them.
   To get past blocks, Splitwire may have changed two settings in Cloudflare
   WARP: a saved address, and the connection type (WireGuard instead of
   Cloudflare's usual MASQUE). They only affect WARP. To put them back:
     warp-cli tunnel endpoint reset
     warp-cli tunnel protocol reset
   After this, on a network that blocks WARP, you may need the one-time
   hotspot step (step 6) again.
5. To remove WARP itself: sudo apt remove cloudflare-warp (or
   sudo dnf remove cloudflare-warp).


WHERE THINGS ARE
----------------

Program          ~/.local/share/splitwire (or the folder you unpacked)
Command          ~/.local/bin/splitwire
App menu entry   ~/.local/share/applications/io.github.arpanz.splitwire.desktop
Settings         ~/.config/Splitwire/settings.json
Saved settings   ~/.config/Splitwire/owned.json  (your proxy settings from
                 before the bypass changed them; only there while the bypass
                 is on, or after a crash)
Log              ~/.local/state/Splitwire/Splitwire.log  (Splitwire's "Log"
                 button opens it)
Open at Login    ~/.config/autostart/io.github.arpanz.splitwire.desktop
Put back at      ~/.config/autostart/io.github.arpanz.splitwire-recover.desktop
login            (only while the bypass has changed your proxy settings)


CHECK THE DOWNLOAD (OPTIONAL)
-----------------------------

The release page lists each file's SHA256 in SHA256SUMS.txt. Run
   sha256sum Splitwire-linux-x64.tar.gz
The long code must be the same as the one in SHA256SUMS.txt.


LICENCES
--------

Splitwire: MIT (LICENSE.txt). ByeDPI (ciadpi) by hufrea: MIT
(LICENSE-ByeDPI.txt).
Getting past a network's blocks may break its rules. You are responsible for
how you use this.

More: https://github.com/arpanz/Splitwire (this site may be blocked on some
networks).
