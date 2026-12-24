Splitwire for Windows
=====================

Splitwire gets Cloudflare WARP working on networks that block it, like campus
or office Wi-Fi. It also has a "bypass" that opens websites a network blocks
by name.

Pictures: open "Start here.png" in this folder. It shows the same 7 steps.
In Splitwire, the Help button opens it too.


START HERE (7 STEPS)
--------------------

1. Unzip
   Right-click the zip file > Extract All > Extract. Open the new folder.
   Keep all the files together in this folder.
   Used the one-line installer? Skip to step 3. Splitwire is already running.

2. Open Splitwire.exe
   Double-click Splitwire.exe. Don't run it from inside the zip.
   The first time, Windows may say "Windows protected your PC".
   Windows doesn't know this app yet. Click "More info", then "Run anyway".

3. Click the shield
   Splitwire is a shield icon next to the clock, at the bottom right of the
   screen. Don't see it? Click the ^ arrow next to the clock.
   Click the shield to open Splitwire.

4. Get Cloudflare WARP (free, about 70 MB)
   Already have Cloudflare WARP, or the one-line installer started its
   installer? Finish that installer, then go to step 5.
   In Splitwire, click "Get Cloudflare WARP".
   Windows asks "Do you want to allow this app to make changes to your
   device?". Click Yes, and finish Cloudflare's installer.
   Can't see Cloudflare's installer? Click its icon on the taskbar.

5. Accept WARP's terms
   Open the Cloudflare WARP app (Start menu, or the cloud icon next to the
   clock). Accept its terms.

6. Turn WARP on, and wait
   Click the WARP switch in Splitwire. Wait until it says "WARP is on".
   - At home or on mobile data, this takes a few seconds.
   - On a network that blocks WARP, it can take up to 5 minutes. Splitwire
     tries up to 16 addresses and shows how far it is, for example
     "Trying other addresses: 3 of 16".
   - The first time, it may also say "Finishing WARP's setup". This can
     take up to a minute, and WARP may turn off and on again. Keep waiting.
   - The switch is locked while Splitwire connects. To give up, click "Stop".
   - You can close the panel. Splitwire keeps trying.

7. Only if needed: your phone's hotspot, once
   Do this only if step 4 or 5 doesn't work on this network, or if Splitwire
   says "One-time setup: use your phone's hotspot".
     a. Turn on your phone's hotspot and connect this PC to it.
     b. If step 4 or 5 didn't work, do it again. Then turn WARP on in
        Splitwire (step 6). Wait until Splitwire says "WARP is on" or
        "Done. WARP is set up."
     c. Go back to your usual Wi-Fi. WARP turns on by itself in a minute
        or two.
   You usually need this only once on this PC. While you're on the hotspot,
   WARP uses your phone's data, so go back to your Wi-Fi soon.
   Tip: if you do steps 4 to 6 at home the first time, you may never need
   step 7.


IF SOMETHING GOES WRONG
-----------------------

Splitwire's panel tells you what to do in most cases. A few more:

- "WARP couldn't get through on this network"
  Click "Try again". On some networks it works on the 2nd or 3rd try.
  If it never works, this network blocks WARP completely. Turn on the bypass
  for websites, or use another network, like your phone's hotspot.

- "Cloudflare WARP needs an update"
  Your version of Cloudflare WARP keeps connecting in a way this network
  blocks, so other addresses won't help. Update Cloudflare WARP to the
  newest version, then click "Try again".

- "WARP isn't responding"
  Open the Cloudflare WARP app from the Start menu. If that doesn't help,
  restart your PC.

- "Finish WARP's setup first"
  Open the Cloudflare WARP app and accept its terms (step 5). If it can't
  finish on this network, do it on your phone's hotspot (step 7).

- "WARP is on, but only partly"
  The Cloudflare WARP app is in a mode that doesn't carry all your internet.
  Open it, and in its settings choose the mode named WARP, not "1.1.1.1" only.

- Your antivirus blocks Splitwire
  Tools that get past network blocks are often flagged. Only allow Splitwire
  if you downloaded it from its GitHub release page.
    1. Open Windows Security > Virus & threat protection > Protection history.
    2. Click the item about Splitwire.exe or ciadpi.exe, then Actions > Allow.
    3. Unzip again, or run the one-line installer again.
  Without ciadpi.exe the bypass doesn't work. WARP still does.

- Websites stopped loading after Splitwire closed suddenly
  Your internet usually goes back to normal by itself. If it doesn't, open
  Splitwire again, then quit it (right-click the shield > Quit Splitwire).
  That puts your settings back.


You can stop reading here. The rest is for reference.


THE TWO SWITCHES
----------------

WARP     Sends all your internet through Cloudflare, so sites and apps this
         network blocks can open. Needs the free Cloudflare WARP app.
Bypass   Opens websites this network blocks by name. Works with or without
         WARP. It doesn't help apps or games, apps that ignore Windows' proxy
         settings (some Microsoft Store apps), or networks that block WARP
         completely. While WARP is on, you usually don't need it.
         (Technical: ByeDPI, ciadpi.exe, as a proxy on 127.0.0.1 only.)

The test sites under the switches are checked every 90 seconds, only through
WARP or the bypass, never directly on the network: that can make the network
block them for a while.

If another VPN is on, it carries your internet instead. Turn it off to use
Splitwire.


QUITTING
--------

Right-click the shield > Quit Splitwire.
- Quitting turns the bypass off and puts your Windows proxy settings back.
- WARP stays as it is, on or off, because WARP is its own app. If you quit
  while Splitwire is still connecting WARP, WARP turns off.
- If Splitwire crashes, your internet goes back to normal by itself. The next
  start tidies up.


NEEDS
-----

Windows 10 (version 1803 or newer) or Windows 11, 64-bit, with Microsoft Edge
WebView2 (already part of Windows 11 and up-to-date Windows 10).
Splitwire itself needs no admin rights. Only Cloudflare's WARP installer asks
for them.


PRIVACY
-------

Splitwire runs only on your PC. It has no account and sends nothing about you
anywhere. While WARP is on, your internet goes through Cloudflare, under
Cloudflare's own terms.


UNDO EVERYTHING
---------------

1. In Splitwire's Settings, turn off "Open at Login". Then quit Splitwire.
   If it won't quit, open Task Manager (Ctrl+Shift+Esc) and end Splitwire
   and ciadpi. Or open Command Prompt (press the Windows key, type cmd, press
   Enter) and run:
     taskkill /im Splitwire.exe /f
     taskkill /im ciadpi.exe /f
2. If websites don't load: open Windows Settings > Network & internet > Proxy.
   Turn off "Use setup script" if its address starts with http://127.0.0.1: .
   While the bypass is on, Splitwire also turns off "Automatically detect
   settings" and any manual proxy. If you used them before, turn them back on.
   Your old values are in %APPDATA%\Splitwire\owned.json, if that file is
   still there.
   (Old Control Panel: press Windows key + R, type inetcpl.cpl, then
   Connections > LAN settings. A VPN or dial-up connection has its own
   Settings button there.)
3. If Splitwire still opens at login: Task Manager > Startup apps (Windows 10:
   Startup) > Splitwire > Disable. Or, in Command Prompt:
     reg delete HKCU\Software\Microsoft\Windows\CurrentVersion\Run /v Splitwire /f
4. Delete Splitwire's files. Paste each path into File Explorer's address bar:
     - the folder you unzipped, or, if you used the one-line installer,
       %LOCALAPPDATA%\Programs\Splitwire
     - %APPDATA%\Microsoft\Windows\Start Menu\Programs\Splitwire.lnk
     - %APPDATA%\Splitwire
     - %LOCALAPPDATA%\Splitwire
5. Only if you want WARP's own settings back as Cloudflare ships them.
   To get past blocks, Splitwire may have changed two settings inside the
   Cloudflare WARP app: a saved address, and the connection type (WireGuard
   instead of Cloudflare's usual MASQUE). They only affect WARP. To put them
   back, run in Command Prompt:
     "C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe" tunnel endpoint reset
     "C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe" tunnel protocol reset
   After this, on a network that blocks WARP, you may need the one-time
   hotspot step (step 7) again.
6. To remove WARP itself: Windows Settings > Apps > Installed apps
   (Windows 10: Apps & features) > Cloudflare WARP > Uninstall.


WHERE THINGS ARE
----------------

Program          the folder you unzipped, or %LOCALAPPDATA%\Programs\Splitwire
Start menu       %APPDATA%\Microsoft\Windows\Start Menu\Programs\Splitwire.lnk
Settings         %APPDATA%\Splitwire\settings.json
Saved settings   %APPDATA%\Splitwire\owned.json  (your proxy settings from
                 before the bypass changed them; only there while the bypass
                 is on, or after a crash)
Log              %LOCALAPPDATA%\Splitwire\Splitwire.log  (Splitwire's "Log"
                 button opens it)
Open at Login    HKCU\Software\Microsoft\Windows\CurrentVersion\Run,
                 value "Splitwire"


CHECK THE DOWNLOAD (OPTIONAL)
-----------------------------

The release page lists each file's SHA256 in SHA256SUMS.txt.
In PowerShell, run
   Get-FileHash Splitwire-windows-x64.zip
The long code must be the same as the one in SHA256SUMS.txt.


LICENCES
--------

Splitwire: MIT (LICENSE.txt). ByeDPI (ciadpi.exe) by hufrea: MIT
(LICENSE-ByeDPI.txt).
Getting past a network's blocks may break its rules. You are responsible for
how you use this.

More: https://github.com/arpanz/Splitwire (this site may be blocked on some
networks).
