<p align="center"><img src="brand/icon.png" width="128" alt="Splitwire icon"></p>

<h1 align="center">Splitwire</h1>

<p align="center"><b>Cloudflare WARP that connects on networks that block it.</b><br>
For macOS, Windows, Linux and Android.</p>

<p align="center"><a href="https://arpanz.github.io/Splitwire/"><b>Website and live demo</b></a> ·
<a href="https://github.com/arpanz/Splitwire/releases/latest"><b>Download</b></a></p>

Many campus, office and some ISP networks block Cloudflare WARP: the WARP app sits at
*Connecting…* forever. Splitwire gets it connected. It finds a WARP address and port the network
doesn't block, connects through it, and checks every 90 seconds that your test sites actually
open. (See [why it connects when the WARP app doesn't](#why-it-connects-when-the-warp-app-doesnt).)

On **macOS**, **Windows** and **Linux**, Splitwire drives the official WARP client, and adds a second option
for when WARP isn't an option: a local [ByeDPI](https://github.com/hufrea/byedpi) bypass for
sites blocked by **site name (SNI)**. On **Android**, WARP is built in: no WARP app, no account.

No servers of its own, no accounts, no telemetry. Turning it off leaves your network settings as
they were.

<p align="center">
  <img src="docs/screenshots/mac-warp-dark.png" width="300" alt="Splitwire for macOS: WARP on, test sites open">
  &nbsp;
  <img src="docs/screenshots/android-sites-dark.png" width="250" alt="Splitwire for Android: WARP on, test sites expanded">
  &nbsp;
  <img src="docs/screenshots/android-on-light.png" width="250" alt="Splitwire for Android, light theme">
</p>

<p align="center"><b><a href="https://github.com/arpanz/Splitwire/releases/latest">Download</a></b>:
macOS app, Android APK, Windows zip, Linux tarball.</p>

---

## Contents

- [Why it connects when the WARP app doesn't](#why-it-connects-when-the-warp-app-doesnt)
- [If setup is blocked: use a hotspot or mobile data once](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once)
- [Is this for you?](#is-this-for-you)
- [Features](#features)
- [Screenshots](#screenshots)
- [Install](#install)
- [Windows](#windows)
- [Linux](#linux)
- [Android](#android)
- [Using it](#using-it)
- [Cloudflare WARP](#cloudflare-warp)
- [The bypass (macOS, Windows, Linux)](#the-bypass-macos-windows-linux)
- [Sites](#sites)
- [Flags](#flags)
- [What to expect](#what-to-expect)
- [Limitations](#limitations)
- [Troubleshooting](#troubleshooting)
- [Privacy and safety](#privacy-and-safety)
- [Uninstall](#uninstall)
- [Project layout](#project-layout)
- [Credits and license](#credits-and-license)

---

## Why it connects when the WARP app doesn't

The WARP app always connects to the same few places: Cloudflare's default WARP endpoints,
`engage.cloudflareclient.com` and addresses in `162.159.192.0/24` and its neighbours, on a
handful of ports. Those addresses are only used by WARP, so a network that wants to stop WARP
just blocks them by IP, over UDP and TCP. The app keeps retrying them and stays at
*Connecting…*. It has no setting to try anywhere else.

Cloudflare's servers answer WARP on many more addresses and ports than the app uses, including
addresses in `188.114.96.0/22`. Those ranges carry ordinary Cloudflare traffic too, so a network
can't block them without breaking a large part of the web. Splitwire uses that:

1. **It tries other endpoints.** It works through a list of candidate `IP:port` pairs
   (`188.114.97.1:854` and `188.114.98.1:500` first) and keeps the first one that completes a
   WireGuard handshake.
2. **It uses WireGuard, not MASQUE, and gets WARP a WireGuard key.** Newer WARP versions prefer
   MASQUE, which did not connect on the network this was built on, so Splitwire switches the
   tunnel to WireGuard. On macOS, Windows and Linux that isn't always enough: a WARP registered since
   MASQUE became the default holds a P-256 key that only MASQUE uses, and with it WARP dials
   MASQUE whatever the protocol setting says. Splitwire gets it a WireGuard key
   (`warp-cli tunnel rotate-keys` with the protocol on WireGuard). That needs Cloudflare's API,
   which such networks often block too, so Splitwire does it the first time WARP connects on a
   network that reaches Cloudflare. If that never happened, it's a one-time trip to a phone's
   hotspot (see [below](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once)).
3. **It saves what worked.** The endpoint is stored (on macOS, Windows and Linux, in WARP's own settings
   via `warp-cli tunnel endpoint set`), so next time WARP connects straight away.
4. **On Android it also registers itself**, and works around a blocked registration API (see
   [below](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once)). It also adds the 3 "reserved" bytes
   Cloudflare expects in every WireGuard packet, which stock WireGuard apps leave out (see
   [Android](#android)).

Once connected, the firewall sees only encrypted WireGuard packets to a Cloudflare address: no
site names, no destinations. Sites blocked by name *or* by IP open.

This is not a guaranteed way around every filter. A network that blocks all of Cloudflare's WARP
addresses, or all UDP, will still stop it. The candidate list is what worked on one campus
network, and the health check shows you whether it works on yours.

---

## If setup is blocked: use a hotspot or mobile data once

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/mobile-data-dark.png">
    <img src="brand/mobile-data-light.png" width="520" alt="Wi-Fi can't reach Cloudflare, but mobile data can">
  </picture>
</p>

WARP needs a **one-time setup** that has to reach Cloudflare: a free WARP device is registered
with Cloudflare's API, and on macOS, Windows and Linux WARP also needs a WireGuard key (see
[above](#why-it-connects-when-the-warp-app-doesnt)). Some networks block that too. **The setup
only has to get through once.** After that, WARP works on the blocked Wi-Fi as well, because the
tunnel uses other addresses (see above).

- **Android:** Splitwire tries hard on its own first. It tries every address of Cloudflare's
  registration API plus other Cloudflare addresses that also serve it, and sends its TLS hello
  in two pieces so a filter can't read the name. If setup still fails, the app shows
  **Set up over mobile data**: one tap does the setup over mobile data while Wi-Fi stays on. No
  mobile data? Connect to a phone's hotspot or any other Wi-Fi for a moment and tap **Try again**.

  <p>
    <img src="docs/screenshots/android-blocked-light.png" width="230" alt="Android: One-time setup: use mobile data, with a Set up over mobile data button">
    <img src="docs/screenshots/android-blocked-dark.png" width="230" alt="The same screen in dark mode">
  </p>

- **Mac, Windows and Linux:** the WARP app registers itself when you first open it and accept its
  terms (on Linux: **Set up WARP** in Splitwire, which runs `warp-cli registration new`).
  Splitwire then gets it a WireGuard key by itself the first time WARP connects on a network that
  reaches Cloudflare: the panel shows *Finishing WARP's setup…* for up to a minute, and WARP may
  turn off and on. Usually that's all. If the key is still missing on a network that blocks this
  step, the panel shows **One-time setup: use your phone's hotspot**:

  1. Turn on your phone's hotspot and connect the computer to it.
  2. Click **Turn WARP on** and wait for **Done. WARP is set up.** (a few seconds).
  3. Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two: Splitwire searches
     for an address that gets through, as described in [Cloudflare WARP](#cloudflare-warp).

  If Cloudflare's download or WARP's own setup is blocked too, do those on the hotspot as well:
  install WARP, accept its terms and turn WARP on in Splitwire before going back.

  <p>
    <img src="docs/screenshots/mac-hotspot-light.png" width="230" alt="macOS: One-time setup: use your phone's hotspot, with three numbered steps and a Turn WARP on button">
  </p>

---

## Is this for you?

Yes, if **the WARP app gets stuck at *Connecting…*** on your network, or sites are blocked and you
want them open. To see what kind of block you have, run this on the network that blocks things:

```sh
curl -v https://store.steampowered.com -o /dev/null 2>&1 | grep -Ei 'connected|reset|ssl|timed? ?out|failed to connect'
```

| What you see | Meaning | What helps |
|---|---|---|
| `Connected to …` then `Connection reset by peer` right after the TLS hello | Blocked by site name (SNI) | WARP, or the bypass (macOS, Windows, Linux) |
| `Failed to connect` or `Timeout was reached`, and no `Connected to …` line | Blocked by IP address | WARP only |
| The page loads | Not blocked | Not needed |

To confirm it's the name and not the server, send a harmless name to the same IP. If this answers
(any HTTP status, even 400), the block is by name:

```sh
IP=$(dig +short store.steampowered.com | tail -1)
curl -sk -o /dev/null -w '%{http_code}\n' --resolve www.example.com:443:$IP https://www.example.com
```

---

## Features

- **WARP first.** One switch connects Cloudflare WARP. If its address doesn't answer, Splitwire
  searches for one that does, and the panel shows how far it is ("Trying other addresses: 3 of
  16"). It remembers the addresses that worked. The first time on a network that blocks almost
  everything, the search can take up to about 5 minutes.
- **It repairs itself.** If WARP gets stuck because the network changed, or began to block its
  address, Splitwire looks for another address by itself.
- **Plain words when something needs doing.** The WARP card says what's wrong and what to do, in
  numbered steps and a button to act. The technical detail is under *What does this mean?*.
- **The bypass second** (macOS, Windows, Linux). ByeDPI reshapes the first packet of each HTTPS
  connection so the firewall can't read the site name. It has its own switch and works without
  WARP installed.
- **A panel, not a menu.** Click the icon for WARP's state, the bypass, and every test site's
  result. It updates live, and nothing in it waits on a slow command. Right-click for a short
  menu.
- **The icon shows the state at a glance:** filled when WARP (or the bypass) is on and sites open,
  an outline when off or connecting, a dot when sites are blocked or something failed.
- **Health check every 90 s** (and after wake), only through whatever is on. Each test site is
  marked Open or Blocked; hover over a site for the reason (connection cut, no answer, name not
  found, couldn't connect). It never probes blocked sites directly: on a real filtered network,
  that made the filter block those servers for a while.
- **No residue.** Turning off or quitting puts your network settings back exactly as they were.
  The bypass's proxy setting **fails open**: if ByeDPI or the app dies, your computer goes direct.
  After a crash, settings are restored at the next launch.
- **Bypass all websites, or only your chosen sites.** 45 game, mod and chat domains are included.
- **Safe flag editing.** New ByeDPI flags are test-run first. Flags that would expose the proxy to
  the network (`-i`, `-p`, `-D`…) are refused.
- **Picture guides.** **Help** (in the panel and the right-click menu) opens a one-page guide to
  every step, in pictures. It ships with the app, so it works offline.
- **Says when there's a new version.** Once a day it asks GitHub for the newest release, and a card
  at the top of the panel shows the one line to update with. It never downloads or installs
  anything itself; Settings → **Check for updates** turns it off.
- **Open at Login**, single instance, and a plain-text log.
- macOS: universal app (Apple Silicon and Intel), about a 2 MB download, macOS 14 or later.
- Linux: 64-bit (x86_64), GNOME, KDE Plasma and the desktops that use GNOME's proxy setting
  (Cinnamon, MATE, Budgie, XFCE, Pantheon). See [Linux](#linux).

---

## Screenshots

**macOS** (menu bar panel). WARP is the main switch; the bypass is its own card; test sites
collapse to a summary.

<p>
  <img src="docs/screenshots/mac-off-light.png" width="260" alt="macOS, everything off, light">
  <img src="docs/screenshots/mac-both-dark.png" width="260" alt="macOS, bypass on with mixed results, dark">
  <img src="docs/screenshots/mac-bypass-light.png" width="260" alt="macOS, WARP not installed, bypass on, light">
</p>

**Windows** (tray panel).

<p>
  <img src="docs/screenshots/windows-panel-light.png" width="300" alt="Windows tray panel: WARP off, bypass on, 3 of 6 test sites open">
</p>

**Linux** (the same panel as a small window; captured by CI on Ubuntu).

<p>
  <img src="docs/screenshots/linux-panel-light.png" width="300" alt="Linux panel window: WARP off, bypass on, 3 of 6 test sites open">
</p>

**Android.** One tap to set up, then one switch. Settings has the Quick Settings tile, a home-screen
shortcut and excluded apps.

<p>
  <img src="docs/screenshots/android-setup-light.png" width="200" alt="Android, accepting Cloudflare's terms">
  <img src="docs/screenshots/android-on-dark.png" width="200" alt="Android, WARP on, dark">
  <img src="docs/screenshots/android-settings-light.png" width="200" alt="Android settings, light">
  <img src="docs/screenshots/android-settings-dark.png" width="200" alt="Android settings, dark">
</p>

---

## Install

### On a Mac

1. Open **Terminal**, paste this and press Return:

   ```bash
   curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash
   ```

2. If you don't have Cloudflare's free WARP app yet, the installer offers to get it: press
   Return, and it downloads Cloudflare's own installer and opens it. That installer asks for your
   Mac's password (Splitwire itself never does). Then open WARP once and accept its terms.
   Skipped it? Click **Get Cloudflare WARP** in Splitwire's panel later, or get it from
   [one.one.one.one](https://one.one.one.one/). (Skip WARP if you only want the bypass. If the
   download or WARP's setup is blocked on your network, do this step on your phone's hotspot:
   [why](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once).)
3. Click the shield in the menu bar, turn **WARP** on and wait for **WARP is on**. On a network
   that blocks WARP this can take up to about 5 minutes the first time; the panel shows how far it
   is, and you can close it meanwhile.
4. Only if Splitwire says **One-time setup: use your phone's hotspot**: connect to the hotspot,
   click **Turn WARP on**, wait for **Done. WARP is set up.**, then go back to your usual Wi-Fi.
   WARP turns on by itself.

Lost? **Help** in the panel opens a picture guide to every step (`Start here (Mac).png`, inside
the app).

### On Windows

1. Open **PowerShell** (Start menu → type `PowerShell`), paste this and press Enter:

   ```powershell
   irm https://raw.githubusercontent.com/arpanz/Splitwire/main/install.ps1 | iex
   ```

2. If you don't have Cloudflare's free WARP app yet, the installer offers to get it: press
   Enter, and it downloads Cloudflare's own installer and starts it. Windows asks for admin
   permission for that installer (Splitwire itself never needs it). Then open WARP once and
   accept its terms. Skipped it? Click **Get Cloudflare WARP** in Splitwire's panel later, or get
   it from [one.one.one.one](https://one.one.one.one/). (Skip WARP if you only want the bypass.
   If the download or WARP's setup is blocked on your network, do this step on your phone's
   hotspot: [why](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once).)
3. Click the shield in the taskbar tray (under **^** if hidden), turn **WARP** on and wait for
   **WARP is on**. On a network that blocks WARP this can take up to about 5 minutes the first
   time; the panel shows how far it is, and **Stop** gives up.
4. Only if Splitwire says **One-time setup: use your phone's hotspot**: connect to the hotspot,
   click **Turn WARP on**, wait for **Done. WARP is set up.**, then go back to your usual Wi-Fi.
   WARP turns on by itself.

Lost? `Start here.png` in the install folder shows every step in pictures; **Help** in the panel
opens it.

### On Linux

1. Open **Terminal**, paste this and press Enter:

   ```bash
   curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash
   ```

   It installs Splitwire in your home folder and your apps menu, with no password. If libraries
   Splitwire needs are missing (WebKitGTK 4.1, an AppIndicator library, curl), it offers to
   install them with `sudo`.
2. If you don't have Cloudflare WARP yet, the installer offers to get it: press Enter, type your
   password, and it installs Cloudflare's `cloudflare-warp` package from Cloudflare's own package
   repository. Then it runs `warp-cli registration new`, where you read Cloudflare's terms and
   type `y`. Skipped it? Click **Get Cloudflare WARP**, then **Set up WARP**, in Splitwire's
   window later. (If the network blocks Cloudflare, do this step on your phone's hotspot:
   [why](#if-setup-is-blocked-use-a-hotspot-or-mobile-data-once).)
3. Splitwire's window opens (later, find **Splitwire** in your apps). Turn **WARP** on and wait for
   **WARP is on**. On a network that blocks WARP this can take up to about 5 minutes the first
   time; the window shows how far it is, and **Stop** gives up.
4. Only if Splitwire says **One-time setup: use your phone's hotspot**: connect to the hotspot,
   click **Turn WARP on**, wait for **Done. WARP is set up.**, then go back to your usual Wi-Fi.
   WARP turns on by itself.

Lost? `Start here.png` in the install folder shows every step in pictures; **Help** in the window
opens it.

### On Android

1. On your phone, download
   **[Splitwire-android.apk](https://github.com/arpanz/Splitwire/releases/latest/download/Splitwire-android.apk)**
   and open it. If asked, allow your browser to install apps.
2. Open Splitwire, tap **Agree and turn on**, then **OK**. If it says the network blocks the
   setup, tap **Set up over mobile data**.

That's it. No WARP app needed on Android.

Running the installer again updates Splitwire. To remove it, see [Uninstall](#uninstall).

<details>
<summary><b>Other ways to install</b> (zip download, or build it yourself)</summary>

**Download the zip instead.** All files are on the
[latest release](https://github.com/arpanz/Splitwire/releases/latest). The apps aren't signed
with a paid Apple or Microsoft certificate, so a downloaded copy gets a warning the first time:

- **macOS** (`Splitwire-macos.zip`): unzip, move **Splitwire.app** to Applications and open it.
  When macOS says it can't be opened, click **Done**, then go to *System Settings → Privacy &
  Security*, scroll down and click **Open Anyway**. `Start here (Mac).png` next to the app shows
  these steps in pictures.
- **Windows** (`Splitwire-windows-x64.zip`): extract the whole zip to a folder and run
  `Splitwire.exe`. If SmartScreen says "Windows protected your PC", click **More info → Run
  anyway**. `Start here.png` in the zip shows every step in pictures.
- **Linux** (`Splitwire-linux-x64.tar.gz`): unpack it and run `./install.sh` in the `Splitwire`
  folder (it installs that folder, as the one-line installer would). Or just run `./Splitwire`
  from there; keep `ciadpi` next to it.

The installers above avoid these warnings: files they download aren't marked as coming from the
internet. `SHA256SUMS.txt` in the release lists each file's checksum.

**Build it yourself (macOS).** Needs macOS 14+ and Xcode or the Command Line Tools
(`xcode-select --install`):

```sh
git clone --recursive https://github.com/arpanz/Splitwire.git
cd Splitwire
./build.sh install
open ~/Applications/Splitwire.app
```

`./build.sh` alone builds `Splitwire.app` in the repo folder without installing it. For
Windows, Linux and Android, see their sections below.

> Used the earlier build called **ByeDPI Bar**? Quit it and delete it first, so two apps don't
> manage the proxy settings at once. Splitwire recognises and cleans up the settings it left.

</details>

---

## Windows

A Windows port lives in [`windows/`](windows): the same design, with a tray icon, a panel and
a Settings window. CI builds it and runs a self-test on a Windows machine on every change. It has
connected WARP through Splitwire on a real filtered network (a campus Wi-Fi), but it has had less
testing than the macOS app.

**Install:** see [Install](#on-windows) (one PowerShell line, no admin rights). It installs to
`%LOCALAPPDATA%\Programs\Splitwire` and adds Splitwire to the Start menu. Needs Windows 10 (1803
or later) or 11, x64, with the WebView2 runtime (built into Windows 11 and current Windows 10).

The release zip holds `Splitwire.exe`, `ciadpi.exe` (keep them together), both licences,
`README-Windows.txt` and `Start here.png` (the picture guide that **Help** opens).
Newer builds are on the latest run of the
[Windows workflow](https://github.com/arpanz/Splitwire/actions/workflows/windows.yml) (artifact
`Splitwire-windows-x64`, needs a GitHub sign-in). Builds from `main` carry a provenance
attestation:

```sh
gh attestation verify Splitwire-windows-x64.zip -R arpanz/Splitwire
```

**What's different from macOS:**

| | macOS | Windows |
|---|---|---|
| Decoy packets | Not available | **Available.** The default flags add a fake-packet group (below) |
| Setting it changes | Auto-proxy URL of each hardware network service | Your per-user (WinINet) proxy settings: "Use setup script" on; "Automatically detect settings" and a manual proxy off while on. No admin |
| Restoring | Saved before any change; put back on Turn Off, Quit, ByeDPI exiting, logout, next launch after a crash | Same, including sign-out and shutdown. ciadpi dies with the app (Job Object) |
| Open at Login | Login Items | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `Splitwire` |
| Cloudflare WARP | `warp-cli` | Same, `warp-cli.exe` from the WARP client |
| While Splitwire connects WARP | The switch is locked; **Stop** (or *Stop connecting* in the menu bar menu) gives up | The switch is locked; **Stop** (or *Stop connecting* in the tray menu) gives up |
| Picture guide (**Help**) | `Start here (Mac).png` inside the app | `Start here.png` next to `Splitwire.exe` |
| Settings | `defaults` domain `io.github.arpanz.splitwire` | `%APPDATA%\Splitwire\` (`settings.json`, and `owned.json` while your old settings are saved) |
| Log | `~/Library/Logs/Splitwire.log` | `%LOCALAPPDATA%\Splitwire\Splitwire.log` |

Default flags on Windows:

```
--tlsrec 1+s -A torst,ssl_err --tlsrec 1:30:1+s -A torst,ssl_err --tlsrec 1+s --split 1+s --disorder 3+s -A torst,ssl_err --disorder 1 --fake -1
```

The first two groups match macOS. The third splits before sending out of order, because a bare
`--disorder` misbehaves on Windows. The last is upstream ByeDPI's Windows decoy recipe. It comes
last because decoys are the least stable option on Windows, so it only runs for IPs where the
others failed.

**Known limits:**

- **SmartScreen and antivirus.** The app isn't code-signed. On "Windows protected your PC", click
  **More info → Run anyway**. Defender may flag a tool that gets around network filters: if you
  trust the build (check the SHA256), allow it in *Windows Security → Virus & threat protection →
  Protection history*, then extract the zip again.
- **Apps that ignore the Windows proxy settings** don't use it. Browsers do. Some apps use
  WinHTTP or their own settings, and Microsoft Store apps may not reach a proxy on `127.0.0.1`.
  WARP covers everything.
- **VPN and dial-up connections** have their own proxy settings in Windows, and a VPN that carries
  all traffic takes precedence. The panel says when a VPN is active.
- **Less tested than macOS** on real filtered networks.

To undo everything by hand, see `README-Windows.txt` in the zip.

**Build from source.** `ciadpi.exe` is cross-compiled with mingw-w64, on Linux or macOS (or WSL):

```sh
git clone --recursive https://github.com/arpanz/Splitwire.git
cd Splitwire
windows/build-ciadpi.sh    # needs: apt install gcc-mingw-w64-x86-64, or brew install mingw-w64
```

The app is built on Windows with stable Rust (MSVC toolchain):

```bat
cd windows
cargo build --release
copy dist\ciadpi.exe target\release\
target\release\Splitwire.exe
```

`target\release\splitwire-selftest.exe dist\ciadpi.exe` runs the same end-to-end check as CI. It
changes your proxy settings and puts them back.

---

## Linux

The Linux port is the Windows port's code ([`windows/`](windows), Rust and Tauri) with a Linux
system layer, and packaging in [`linux/`](linux). The same window, Settings and WARP logic. CI
builds it on Ubuntu 22.04 and runs the same end-to-end self-test there (real GNOME proxy
settings in a D-Bus session, ciadpi, the PAC, a crash and the next start), installs
Cloudflare's WARP package with the app's own script, and runs the installer against the
tarball. It has **not yet been tried on a real filtered network**, so expect rough edges.

**Install:** see [Install](#on-linux) (one Terminal line, no password for Splitwire). It installs
to `~/.local/share/splitwire`, with a `splitwire` command in `~/.local/bin` and an entry in your
apps menu. Needs 64-bit (x86_64) Linux with glibc 2.35 or newer, WebKitGTK 4.1, an AppIndicator
library and curl: Ubuntu 22.04+, Debian 12+, Fedora 39+, Linux Mint 21+ and similar.

The tarball holds `Splitwire`, `ciadpi` (keep them together), both licences, `README-Linux.txt`,
`Start here.png` (the picture guide that **Help** opens), `get-warp.sh`, `install.sh` and the
icon. Newer builds are on the latest run of the
[Linux workflow](https://github.com/arpanz/Splitwire/actions/workflows/linux.yml) (artifact
`Splitwire-linux-x64`). Builds from `main` carry a provenance attestation
(`gh attestation verify Splitwire-linux-x64.tar.gz -R arpanz/Splitwire`).

**What's different:**

| | Windows | Linux |
|---|---|---|
| The panel | A frameless panel above the tray icon | An ordinary small window (in the taskbar; closing it hides it). Tray icons on Linux only have a menu, and stock GNOME has none at all, so Splitwire opens its window whenever you start it from the apps menu. Where there is a tray (KDE, Cinnamon, XFCE, Ubuntu's GNOME), its menu shows the state and has **Open Splitwire** and the switches |
| Decoy packets | Available | **Available.** The default flags end with upstream ByeDPI's Linux decoy recipe (below) |
| Setting it changes | Per-user WinINet proxy settings | GNOME's proxy setting (`gsettings org.gnome.system.proxy`: `mode` and `autoconfig-url` only), which GNOME, Cinnamon, MATE, Budgie, XFCE and Pantheon use, and Chrome and Firefox read. In a KDE Plasma session, KDE's (`kioslaverc`: `ProxyType` and `Proxy Config Script`) and GNOME's. No root |
| Restoring | Saved before any change; put back on Turn Off, Quit, ciadpi exiting, sign-out, next launch | Same, and on SIGTERM, SIGINT and SIGHUP. ciadpi dies with the app (`PR_SET_PDEATHSIG`). A logout can end Splitwire before it puts things back, so while your old settings are saved and Open at Login is off, a login entry (`io.github.arpanz.splitwire-recover.desktop`, `Splitwire --recover`) puts them back at the next login and removes itself |
| Open at Login | `HKCU\…\Run` | `~/.config/autostart/io.github.arpanz.splitwire.desktop` |
| Getting WARP | Downloads Cloudflare's signed installer and starts it | Installs the `cloudflare-warp` package from Cloudflare's repository (`pkg.cloudflareclient.com`) with [`linux/get-warp.sh`](linux/get-warp.sh), run as root through `pkexec`, which shows your desktop's password dialog. apt (Ubuntu, Debian and derivatives) and dnf (Fedora, RHEL). Elsewhere the card points to [one.one.one.one](https://one.one.one.one/) |
| WARP's terms | Accepted in the WARP app | **Set up WARP** opens a terminal running `warp-cli registration new`; you read the terms and type `y`. Splitwire never accepts them for you |
| Picture guide | `Start here.png` next to `Splitwire.exe` | `Start here.png` next to `Splitwire` |
| Settings | `%APPDATA%\Splitwire\` | `~/.config/Splitwire/` (`settings.json`, and `owned.json` while your old settings are saved) |
| Log | `%LOCALAPPDATA%\Splitwire\Splitwire.log` | `~/.local/state/Splitwire/Splitwire.log` |

Default flags on Linux:

```
--tlsrec 1+s -A torst,ssl_err --tlsrec 1:30:1+s -A torst,ssl_err --tlsrec 1+s -d 1+s -A torst,ssl_err --fake -1 --md5sig
```

The first three groups match macOS (a bare `--disorder` works as intended on Linux). The last is
upstream ByeDPI's Linux decoy recipe: a fake ClientHello carrying a TCP MD5 signature option,
which servers drop but many filters read. It comes last, so it only runs for IPs where the others
failed.

**Known limits:**

- **Browsers that ignore the desktop's proxy setting** don't use the bypass: Flatpak and Snap
  browsers may not see it, and Firefox only does with *Use system proxy settings* (its default).
  Apps with their own proxy settings ignore it too. WARP covers everything.
- **Desktops without GNOME's or KDE's proxy setting** (a bare window manager without
  `gsettings-desktop-schemas`): the bypass can't turn on there; it stops with "this desktop has
  no system proxy setting Splitwire can change". Installing `gsettings-desktop-schemas` gives it
  GNOME's setting, which Chrome and Firefox follow. WARP works either way.
- **Get Cloudflare WARP needs a polkit agent** for its password dialog (every full desktop has
  one). Without it the card shows the command to type instead.
- **x86_64 only** for now, and only glibc distributions.
- **Not yet tested on a real filtered network.**

To undo everything by hand, see `README-Linux.txt` in the tarball.

**Build from source.** On Ubuntu or Debian:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev
git clone --recursive https://github.com/arpanz/Splitwire.git
cd Splitwire
make -C vendor/byedpi                       # ciadpi, with Linux's decoys
cd windows
cargo build --release
cp ../vendor/byedpi/ciadpi target/release/
target/release/Splitwire
```

`target/release/splitwire-selftest ../vendor/byedpi/ciadpi` runs the same end-to-end check as CI.
It changes your proxy settings and puts them back. `brand/make_guide.sh linux` renders
`linux/Start here.png`.

---

## Android

An Android app lives in [`android/`](android). It does one thing: **Cloudflare WARP**, built
in, on networks that block WARP's usual addresses. There's no ByeDPI bypass on Android. Needs
Android 10 or later.

- **One tap to start.** *Agree and turn on* registers a free WARP device with Cloudflare's
  client API (no account, no WARP app), then turns WARP on. Android asks once whether Splitwire
  may run a VPN.
- **Registration that's hard to block.** It tries every address the API resolves to, then other
  Cloudflare addresses that serve the API too (useful when DNS is blocked or faked). A new
  connection starts every 0.3 s while the earlier ones go on, so a blocked address costs little
  time; the registration itself is sent once, on the first that works. The TLS
  hello goes out as two records cut inside the server name, so a name filter can't read it; a
  plain hello is only tried after that. The certificate is always checked against the real
  name. If all of that fails, **Set up over mobile data** registers over the phone's mobile data
  while Wi-Fi stays connected.
- **One switch** after that, plus the shortcuts below.
- **Turning on** connects through the address that worked last time. If Cloudflare doesn't reply
  within 4 s, or the first time, Splitwire searches by itself.
- **The search** (also **Try other addresses**) pings up to 88 WARP endpoints (addresses and
  ports) with WireGuard handshakes, one every 40 ms, and stops 0.2 s after the first answer. Then it
  connects through the fastest. If none answers, it tries 4 of them one by one (8 s each).
  **Test addresses** only pings 32 of them: it lists the addresses that answer, fastest first; tap
  one to use it.
- **It repairs itself.** When packets go out and nothing comes back, or the phone changes networks,
  Splitwire asks a server through WARP. With no answer, it pings the endpoints around the VPN and
  moves WARP to one that answers. The VPN stays up all the time, so nothing goes out unprotected.
- **Test sites** are checked through WARP every 90 seconds while it's on.
- **Excluded apps** (Settings) skip the VPN, for example banking apps.
- **Shortcuts:** a Quick Settings tile (Settings → Shortcuts → Add, Android 13+), a pinned
  home-screen switch, and *Turn on* / *Turn off* when you long-press the app icon.

**How it connects.** The tunnel is WireGuard ([wireguard-android](https://git.zx2c4.com/wireguard-android)'s
GoBackend). Cloudflare only answers WireGuard packets whose three "reserved" header bytes hold
the device's `client_id` from registration, and sets those bytes in its replies too. Stock
WireGuard sends zeros and drops such replies. So WireGuard sends to a small relay inside the app
on `127.0.0.1`. The relay writes the client id into each outgoing packet, zeroes it in each
reply, and talks to Cloudflare over a socket that bypasses the VPN. It can also switch to another
of Cloudflare's addresses while the tunnel is up. If the app dies, Android
takes the VPN down and the phone goes direct.

**Build from source.** Android Studio, or with the Android SDK installed:

```sh
cd android
./gradlew :app:assembleDebug    # app/build/outputs/apk/debug/app-debug.apk
./gradlew :app:testDebugUnitTest
```

---

## Using it

Click the shield in the menu bar to open the panel. **WARP comes first; the bypass is the
backup:**

| Part | What it does |
|---|---|
| **WARP** (top card, ⌘T) | Cloudflare WARP's state and the main switch: on connects WARP (with the saved endpoint, or searching for one), off disconnects it. While Splitwire works on WARP the switch is locked and the card shows what it's doing ("Trying other addresses: 3 of 16. Up to 3 minutes left."); **Stop** gives up. If WARP sits at *Connecting* on its own, Splitwire looks for another address after 25 seconds; **Try other addresses** starts that at once. Without the WARP client, **Get Cloudflare WARP** downloads Cloudflare's installer, checks it is signed by Cloudflare, and opens it (if the download fails, it says to try on a phone's hotspot). See [Cloudflare WARP](#cloudflare-warp) |
| **Bypass** (⌘B) | The ByeDPI bypass and its own switch: starts ByeDPI and points macOS at it, or puts everything back |
| **Test sites** | Collapsed to a summary ("5 of 6 open"); click to see each site, Open or Blocked (hover over it for the reason), and when they were last checked. They're checked through the bypass when it's on, otherwise through WARP. ↻ (⌘R) checks now |
| **Help** | Opens the picture guide, `Start here (Mac).png` from inside the app, in your image viewer |
| **Settings…** (⌘,) | Opens the Settings window (below) |
| **Log** | Opens `~/Library/Logs/Splitwire.log` |
| **Quit** (⌘Q) | Quits and restores your proxy settings |

If something goes wrong, the card says what in plain words, with numbered steps and a button
(**Try again**, **Open WARP**, **Turn WARP on**…). The technical detail, such as `warp-cli`'s own
message, is under *What does this mean?*. Right-click the shield for a short menu: Turn WARP
on/off, Turn the bypass on/off, Check test sites now, Help, Settings… and Quit Splitwire. The menu
bar shield shows WARP's state first, then the bypass's.

Checking (↻ or "Check test sites now") never probes sites directly as well. On a real filtered
network, sending a blocked site's name in the clear made the filter block that server for a
while, which broke the bypass for it too.

**Settings** has three tabs:

| Tab | What's there |
|---|---|
| **General** | **Open at Login** (if the bypass was on when you quit, it turns back on; WARP keeps its own on/off state). **Check for updates** (once a day; on by default). **Bypass for**: All websites (default) or Only your chosen sites. Under **Advanced**: **ByeDPI flags** (empty = default; new flags are test-run and rejected with ByeDPI's own error if they don't work), and the **Saved WARP address**, the endpoint Splitwire saved in WARP's settings, if any |
| **Test Sites** | The sites checked every 90 s. Use ones that are blocked on your network |
| **Sites for the bypass** | The list used by "Only your chosen sites". Subdomains included |

The text boxes don't do smart dashes or quotes, so `--tlsrec` stays `--tlsrec`.

---

## Cloudflare WARP

On macOS, Windows and Linux, Splitwire drives the official [WARP client](https://one.one.one.one/)
through `warp-cli`. If it isn't installed, the installers and the panel's **Get Cloudflare WARP**
button download Cloudflare's own installer, check it is signed by Cloudflare, and open it. It asks for your password or admin permission, because WARP runs as a system service; then
accept Cloudflare's terms once in WARP's own app. On Linux it installs Cloudflare's
`cloudflare-warp` package from Cloudflare's repository instead (your password, through `pkexec`),
and **Set up WARP** opens a terminal for `warp-cli registration new`, where you accept the terms
(see [Linux](#linux)). (Android
has WARP built in; see [Android](#android).) WARP is the panel's main switch. Splitwire checks its state every 10 seconds (every 2 while the panel is open or WARP is connecting), so the menu
bar shield is right even when you change WARP elsewhere.

**Why it helps:** WARP tunnels everything to Cloudflare, so the firewall sees neither names nor
destinations. Sites that ByeDPI alone can't open, open with WARP on.

**The catch** (the short version is [above](#why-it-connects-when-the-warp-app-doesnt)): some networks block WARP's default addresses (`162.159.192.0/24` and neighbours,
`engage.cloudflareclient.com`) by IP, over both UDP and TCP. WARP then sits at *Connecting*
forever. On the network this was built on, some addresses in `188.114.96.0/22` were **not**
blocked, and WARP connected over WireGuard when forced to `188.114.97.1:854` or
`188.114.98.1:500`. MASQUE did not connect there.

- **Turning WARP on** connects at once, as WARP is set up (the saved endpoint override, or WARP's
  own addresses). WARP's settings and the network's speed are read meanwhile. If the address
  doesn't answer, it searches. On an open network WARP never gets an endpoint override. If `warp-cli` refuses to connect (for example WARP's terms were never
  accepted), the panel says so (**Finish WARP's setup first**, or **WARP didn't turn on**) instead
  of searching, with WARP's own words under *What does this mean?*.
- **How long an address gets.** An open address answers in one round trip, so Splitwire measures
  the network's round trip (a few TCP connects to Cloudflare) and gives a silent address between
  5 s (a fast network) and 18 s (a very slow one). The first address gets at least 7 s: WireGuard
  asks again after 5 s when its first packet got lost. Once WARP reports that the address has
  answered, it always gets the full 18 s to finish.
- **The search** sets WireGuard and tries up to 16 candidate `IP:port` pairs with
  `warp-cli tunnel endpoint set`, and keeps the first that connects. Addresses that worked before
  come first. Then each try changes both the address and the port, so the 16 tries cover 16 ports;
  an address that a TCP connect can't reach either goes to the end. If all are silent, the most
  likely ones get a second, longer try. The panel shows "Trying other addresses: *i* of *n*. Up to
  *N* minutes left." With the first try, that's up to about 5 minutes. The
  override lives in WARP's own settings, so the WARP app's switch works too afterwards. If none
  connects, or you click **Stop** (in the panel or the menu), it puts back the override
  it started with (an address that worked before may just have been slow this time), or removes
  it if there was none, and tells you. Each try's time is in the log. On Windows
  the search also stops early if WARP's own log shows it dialing MASQUE on two tries in a row
  although it's set to WireGuard; the panel then says **Cloudflare WARP needs an update**.
- **When WARP gets stuck.** WARP by itself dials one address for good. If a WARP that Splitwire
  turned on (or gave its address) sits at *Connecting* for 25 s, for example on another network,
  Splitwire runs the search by itself. If nothing works, it puts WARP back as it was and looks
  again after 2, 5 and then every 15 minutes. It does nothing when WARP is off, when the network
  reaches nothing at all, for a WARP that isn't Splitwire's, or for one that an organization
  manages (Zero Trust). If you turn WARP off during this search, with **Stop** or in Cloudflare's
  app, it stays off. **Try other addresses** on the card runs the search at once.
- **The route.** Some networks spread traffic over more than one upstream link, chosen from
  each connection's addresses and ports, so WARP can land in a different Cloudflare city
  depending on its local port. On the network this was built on, it was Singapore (about 85 ms
  round trips) or Marseille (about 140 ms, and much further from Asian game and web servers).
  WARP keeps its port when it reconnects to the same endpoint, so turning it off and on lands on
  the same route; changing the endpoint setting gets it a new port. So once WARP is on with an
  endpoint override (from the search), Splitwire times a few TCP connects through it to
  Cloudflare's edge and reads which city answered. WARP is already on and in use meanwhile. Unless
  the route is under 50 ms or a good one, it gets WARP
  a new port (the endpoint set to another address and straight back, so your endpoint stays) and
  reconnects, to see other routes (*Finding a faster route…*). One timing can be
  noisy, so each city counts with its fastest timing seen. Splitwire keeps a route whose city is
  as good as the best seen, once it knows two cities (so this is the faster one) or after three
  connects. It remembers the cities and the connects for a day, so next time a draw on the fast
  city is kept at once, a draw on the slow one is rerolled straight away, and a network with only
  one route isn't tested again. A remembered city that 5 or more
  draws never reach (another network, say) is forgotten. That's at most 8 connects and
  30 s, usually none. It can still end on the slow route when
  the draws go against it: turn WARP off and on with Splitwire's switch to try again. On WARP's
  own addresses (no override, an open network) the route is left as it is. The log shows each
  route, for example `WARP route: 84 ms via SIN`.
- **Turning WARP off** disconnects it. The endpoint override stays in WARP's settings (it only
  affects WARP itself, never your normal connection).

**The WireGuard key.** A WARP registered since MASQUE became Cloudflare's default (late 2025)
holds an ECDSA P-256 key, which only MASQUE uses: set to WireGuard, it still dials MASQUE, so on
a network that only lets WireGuard through no endpoint helps. Splitwire reads the key from
`warp-cli registration show`. Where it's a P-256 key, before a search, when turning WARP on while
it's already set to WireGuard, and at setup (below), it sets the protocol to WireGuard and runs
`warp-cli tunnel rotate-keys`. A WARP still on MASQUE is otherwise left as it is. Re-keying needs
Cloudflare's API.

- **At setup, by itself.** The first time Splitwire sees WARP connected (by its switch or WARP's
  own) on a free account still on Cloudflare's default protocol, Cloudflare is reachable, so it
  gets the key then (*Finishing WARP's setup…*) and reconnects. At most 3 tries per registration.
  MASQUE you chose yourself with `warp-cli`, or a profile that refuses WireGuard (Zero Trust), is
  left alone.
  The protocol stays WireGuard afterwards: back on MASQUE, WARP swaps in a P-256 key by itself.
- **If WireGuard doesn't connect there** where MASQUE did, Splitwire puts WARP back as it was
  (`tunnel protocol reset`, `tunnel endpoint reset`, and a new key for MASQUE) and reconnects. It
  doesn't search, since you didn't ask for anything. The exception is the hotspot step below:
  then the key is kept and WARP is turned off, ready for the usual Wi-Fi.
- **If the network blocks the API** and WARP still has a P-256 key, every endpoint would fail the
  same way, so Splitwire doesn't search. It shows **One-time setup: use your phone's hotspot**
  instead (and keeps showing it across restarts, until WARP has a WireGuard key, a new
  registration, or a protocol other than WireGuard). On the hotspot, **Turn WARP on** gets the key
  and the card says **Done. WARP is set up.**
- **Back on the usual Wi-Fi**, WARP has no address that gets through saved yet, so Splitwire turns
  it on by itself: once WARP has been not connected for 30 s (and the network has an IPv4 route),
  it runs the search, up to 2 times. It stops when you start a WARP action yourself, when WARP
  stays off because you turned it off elsewhere, an hour after the hotspot step, or when
  Splitwire quits (this is kept in memory only).

To undo the override, or go back to Cloudflare's default protocol (on a network that blocks
MASQUE, WARP then won't connect there):

```sh
warp-cli tunnel endpoint reset
warp-cli tunnel protocol reset
```

You can leave the Splitwire bypass on while WARP is connected. It just adds nothing.

Splitwire never accepts Cloudflare's terms for you. Set WARP up once in its own app first (on
Linux: `warp-cli registration new`, which **Set up WARP** opens in a terminal).

---

## The bypass (macOS, Windows, Linux)

The second option, for sites blocked by name, when WARP isn't installed or isn't wanted.
The macOS details are below; [Windows](#windows) and [Linux](#linux) differ where noted there.

### The block

When you open an HTTPS site, the first packet (the TLS *ClientHello*) carries the site's name in
plain text: the SNI. A DPI firewall reads that name and, if it's on its list, sends a TCP reset.
The browser shows *connection reset*.

### Splitting the name

[ByeDPI](https://github.com/hufrea/byedpi) (`ciadpi`) runs as a local SOCKS5 proxy on
`127.0.0.1:1080`. For each new connection it reshapes the ClientHello so the firewall can't read
the name in one piece. The default splits the TLS record right at the site name (`--tlsrec 1+s`).
The server joins the pieces back together as TLS allows, so nothing breaks on its side.

> On Linux and Windows, ByeDPI can also send **decoy** packets with a short TTL, which is what
> GoodbyeDPI-based tools rely on. ByeDPI compiles decoys **out** on macOS, so on a Mac only
> splitting is available. That is why some names stay blocked on some networks (see
> [What to expect](#what-to-expect)).

### Pointing macOS at it, safely

Splitwire doesn't set a plain SOCKS proxy. It serves a **proxy auto-config (PAC)** file from
`http://127.0.0.1:19590/splitwire.pac` and sets that on every hardware network service (Wi-Fi,
Ethernet…). The PAC says:

```js
// local and private addresses always go direct
return "SOCKS5 127.0.0.1:1080; SOCKS 127.0.0.1:1080; DIRECT";
```

This matters because a PAC **fails open**:

| Situation | What macOS does |
|---|---|
| Everything running | Through ByeDPI |
| ByeDPI died | `DIRECT` fallback: normal internet, blocked sites blocked again |
| Splitwire crashed or was force-quit | The PAC URL stops answering: macOS goes direct |

A `file://` PAC would be simpler, but macOS ignores it, hence the tiny built-in HTTP server.
The URL carries a version (`?v=N`) that changes whenever the PAC changes, so browsers can't keep a
stale copy.

### Never leaving a mess

- Before touching any setting, Splitwire writes what it is about to change (and what was there
  before) to its preferences.
- Turn Off, Quit, ByeDPI exiting unexpectedly, logout, and `kill` (SIGTERM, SIGHUP or SIGINT) all
  restore the saved settings.
- On launch it kills any ciadpi left by a crash and restores settings left by an earlier run.
  Services that fail to restore are kept on the list and retried.
- ciadpi ignores SIGTERM on macOS, so Splitwire stops it with SIGKILL.

### Health check

Every 90 s (and 8 s after wake), each test site is opened with `curl` through the bypass, and the
app confirms the PAC is still being served:

| Result | Shown as | Meaning |
|---|---|---|
| Any HTTP answer (only the headers are asked for) | Open | Got through |
| Reset or timeout after the hello | Blocked (tooltip: connection cut, no answer) | Still blocked by name |
| DNS or TCP failure | Blocked (tooltip: couldn't connect, name not found) | IP block or no network; splitting can't fix it |

Sites are only ever checked through the bypass (or through WARP when only WARP is on), never
directly. Sending a blocked site's name in the clear can make the filter block that server for a
while.

---

## Sites

**Test sites** (checked every 90 s, editable):
`store.steampowered.com`, `steamcommunity.com`, `epicgames.com`, `gog.com`, `discord.com`,
`www.reddit.com`.

**Sites for the bypass** (used only when **Bypass for** is set to *Only your chosen sites*, editable in Settings; subdomains included):

| Group | Domains |
|---|---|
| Steam | steampowered.com, steamcommunity.com, steamstatic.com, steamserver.net, steamcontent.com, steamusercontent.com, valvesoftware.com, steam-chat.com |
| Epic | epicgames.com, epicgames.dev, epicgamescdn.com, unrealengine.com, fortnite.com |
| GOG | gog.com, gogalaxy.com, gog-statics.com |
| Other stores | ea.com, origin.com, ubisoft.com, ubi.com, battle.net, blizzard.com, riotgames.com, leagueoflegends.com, rockstargames.com, itch.io, itch.zone, humblebundle.com, xbox.com, playstation.com |
| Mods | nexusmods.com, moddb.com |
| Chat and communities | discord.com, discord.gg, discordapp.com, discordapp.net, discord.media, reddit.com, redd.it, redditmedia.com, redditstatic.com, telegram.org, t.me, twitch.tv, ttvnw.net |

With **Bypass for** set to *All websites* (the default), **all** web traffic goes through ByeDPI,
so unlisted blocked sites work too. Choose *Only your chosen sites* if you'd rather leave
everything else untouched.

---

## Flags

Default:

```
--tlsrec 1+s -A torst,ssl_err --tlsrec 1:30:1+s -A torst,ssl_err --tlsrec 1+s -d 1+s
```

| Part | Meaning |
|---|---|
| `--tlsrec 1+s` | Split the TLS record at the start of the site name |
| `-A torst,ssl_err` | If the server resets, times out or gives a bad TLS reply, retry with the next group and remember it for that IP |
| `--tlsrec 1:30:1+s` | Split into many small records around the name |
| `--tlsrec 1+s -d 1+s` | Split the record, then send the TCP pieces out of order |

Other things worth trying (**Settings → General → ByeDPI flags**):

```
--tlsrec 1+s
--tlsrec 1+s -m 1
--tlsrec 1+s -d 1:20:1+s
```

The full list is in the bundled binary's help, `~/Applications/Splitwire.app/Contents/Resources/ciadpi --help`,
which is the authority. ByeDPI's README describes some options that the macOS build doesn't have
(`-f`, `-t`, `-T`).

Splitwire always adds `-i 127.0.0.1 -p <port>` itself and refuses `-i`, `-p`, `-D` and `-w`.
ByeDPI's own default is to listen on `0.0.0.0`, which would be an open proxy for everyone on the
network.

---

## What to expect

Measured on one SNI-filtering campus network (macOS 26, Apple Silicon), WARP off, repeated
requests with flag sets interleaved:

| Site | Through Splitwire |
|---|---|
| epicgames.com, gog.com | open nearly every time |
| store.steampowered.com, steamcommunity.com | open about 2 times in 3; varied from minute to minute |
| store.epicgames.com, discord.com | never with ByeDPI alone; **open with WARP** |

All five flag sets tried scored within a couple of points of each other. The firewall's behaviour
drifting over time mattered more than the flags. Your network will differ. The health check tells
you what works on yours.

---

## Limitations

- **macOS ByeDPI has no decoys.** Splitting alone doesn't fool every firewall for every name.
  Splitwire on Windows and Linux adds decoys, and other tools on Windows
  ([Sidestep](https://github.com/Cosmic-Infinity/Sidestep), GoodbyeDPI) and Android
  ([ByeDPIAndroid](https://github.com/dovecoteescapee/ByeDPIAndroid)) can do more.
- **IP blocks can't be fixed** by reshaping the hello. Use WARP, or another network.
- **Only apps that follow macOS proxy settings** use it: Safari, Chrome, Brave, Edge, Firefox (with
  its default "use system proxy settings"), and most apps built on Apple's networking. Game
  launchers (Steam, Epic) and their downloads may ignore it. WARP covers everything.
- **A VPN that carries all traffic** (for example a full-tunnel corporate VPN) takes precedence; the
  panel says so.
- Chrome may keep going direct for a few minutes after the proxy was briefly unavailable.
- Tested on macOS 26 on Apple Silicon. The Intel build compiles but hasn't been run on an Intel Mac.

---

## Troubleshooting

**A site still won't load.** Open the panel and hover over its line. "Connection cut" or "no
answer" means splitting didn't fool the firewall this time: check again (↻, ⌘R) in a minute, try
other [flags](#flags), or connect [WARP](#cloudflare-warp). "Couldn't connect" or "name not found"
means an IP or DNS block.

**Nothing loads at all.** This shouldn't happen, but to reset everything by hand:

```sh
osascript -e 'tell application id "io.github.arpanz.splitwire" to quit'   # restores settings
scutil --proxy | grep -i autoconfig                                       # should show Enable : 0
networksetup -setautoproxystate "Wi-Fi" off                               # if it doesn't
pkill -9 -x ciadpi
```

**The icon says on, but a browser doesn't use it.** Check `scutil --proxy` shows
`ProxyAutoConfigEnable : 1`. In Firefox, set *Settings → Network Settings → Use system proxy
settings*.

**WARP takes minutes to connect.** Normal the first time on a network that blocks WARP: the
search tries up to 16 addresses, 5 to 18 s each depending on how slow the network is, and the most
likely ones once more, up to about 5 minutes in all. The panel shows
"Trying other addresses: *i* of *n*" and the time left; you can close it meanwhile. Once an
address works it's saved, and next time WARP connects straight away. A fresh WARP may also show
*Finishing WARP's setup…* for up to a minute the first time it connects (see
[Cloudflare WARP](#cloudflare-warp)).

**WARP: "One-time setup: use your phone's hotspot".** WARP still has a key only MASQUE can use,
and this network blocks the Cloudflare API call that gets it a WireGuard one. Connect to your
phone's hotspot, click **Turn WARP on**, wait for **Done. WARP is set up.**, then go back to the
usual Wi-Fi; WARP turns on by itself in a minute or two. Already on the hotspot and it keeps
failing? Some mobile networks block this step too (the card says so from the third failed try): use
another network for it, like a friend's hotspot or home Wi-Fi. *What does this mean?* on the card
shows `warp-cli`'s own reason.

**WARP: "WARP couldn't get through on this network".** None of the candidate endpoints connected.
On some networks it works on the 2nd or 3rd try, so click **Try again**; after three in a row the
card suggests the bypass or another network first. The log lists each address tried and how long
each try took. You can try others by hand: `warp-cli tunnel endpoint set IP:PORT`.

**WARP (Windows): "Cloudflare WARP needs an update".** WARP keeps connecting over MASQUE whatever
Splitwire sets, so other addresses won't help. Update WARP, then click **Try again**; turning WARP
on once on a phone's hotspot may also help.

**WARP reconnects by itself, or sits at *Connecting* after you change networks.** Splitwire looks
for another address after 25 s, then after 2, 5 and every 15 minutes. **Try other addresses** starts
it at once. If a `warp-cli` command hangs, Splitwire ends it after 10 s and goes on.

**Not sure what to do next?** **Help** in the panel opens the picture guide.

**Open at Login asks for approval.** Allow Splitwire in *System Settings → General → Login
Items*. After rebuilding, check the tick again: the new build has a new signature.

**Logs:** panel → *Log*, or `~/Library/Logs/Splitwire.log`.

---

## Privacy and safety

- ciadpi and the PAC server listen on `127.0.0.1` only.
- The only network requests Splitwire makes itself are the HTTPS health checks to your test sites
  (every 90 s, through the bypass or WARP, never directly), `warp-cli` calls for WARP, a few empty
  TCP connects to Cloudflare while WARP is turned on or repaired (to `188.114.96.1`–`188.114.99.1`
  and `1.1.1.1`, port 443, to measure the network; nothing is sent), WARP's route check
  (Cloudflare's edge, through WARP), and the
  download of Cloudflare's WARP installer when you click **Get Cloudflare WARP** (or say yes in the
  installer script). It also asks GitHub once a day for the newest release, and only says when one
  is out (it never downloads or installs it). Settings → **Check for updates** turns that off. On
  Android it also registers a device with Cloudflare's client API, and connects to `1.1.1.1` through
  WARP when WARP seems to have gone silent.
- It changes one system setting, the auto-proxy URL of your hardware network services, and puts
  it back. (Windows: the per-user proxy settings. Linux: GNOME's proxy mode and auto-config URL,
  and KDE's in a Plasma session.)
- **WARP** sends your traffic through Cloudflare, under
  [Cloudflare's terms and privacy policy](https://www.cloudflare.com/application/privacypolicy/).
  Your network sees only an encrypted tunnel to Cloudflare.
- **The bypass** is not a VPN. Your network still sees which IP addresses you connect to, and
  traffic is not re-encrypted.
- Bypassing a network's filtering may break its rules. Check your campus or employer's
  acceptable-use policy. You are responsible for how you use this.

---

## Uninstall

**Mac:** Settings → General → turn off **Open at Login**, then **Quit** from the panel (this
restores your proxy settings). Then in Terminal:

```sh
rm -rf ~/Applications/Splitwire.app
defaults delete io.github.arpanz.splitwire
rm -f ~/Library/Logs/Splitwire.log
warp-cli tunnel endpoint reset   # only if Splitwire saved a WARP address
warp-cli tunnel protocol reset   # optional: Cloudflare's default protocol again
```

**Windows:** Settings → turn off **Open at Login**, then **Quit Splitwire** from the tray menu.
Then in PowerShell:

```powershell
Remove-Item -Recurse "$env:LOCALAPPDATA\Programs\Splitwire", "$env:APPDATA\Splitwire", "$env:LOCALAPPDATA\Splitwire"
Remove-Item "$([Environment]::GetFolderPath('Programs'))\Splitwire.lnk"
```

WARP's own settings are undone the same way as on the Mac (`warp-cli tunnel endpoint reset`, and
optionally `warp-cli tunnel protocol reset`); `README-Windows.txt` has the full paths.

**Linux:** Settings → turn off **Open at Login**, then **Quit** in the window. Then in a terminal:

```sh
rm -rf ~/.local/share/splitwire ~/.config/Splitwire ~/.local/state/Splitwire
rm -f ~/.local/bin/splitwire ~/.local/share/applications/io.github.arpanz.splitwire.desktop
rm -f ~/.config/autostart/io.github.arpanz.splitwire*.desktop
rm -f ~/.local/share/icons/hicolor/256x256/apps/io.github.arpanz.splitwire.png
```

WARP's own settings are undone as on the Mac; to remove WARP itself, `sudo apt remove
cloudflare-warp` (or `sudo dnf remove cloudflare-warp`). `README-Linux.txt` has the details.

**Android:** uninstall it like any app (long-press the icon → App info → Uninstall).

---

## Project layout

```
Sources/
  main.swift      app delegate: status item, panel (popover), Settings window, signals
  Model.swift     settings (UserDefaults) and the observable UI state
  Controller.swift  on/off, restore, health check, WARP jobs; slow work on a serial queue
  Views.swift     SwiftUI panel and Settings panes
  WarpCard.swift  what the WARP card says in each situation, and its time estimates
  Brand.swift     the Splitwire mark, for the menu bar and the panel
  Snapshot.swift  `Splitwire --snapshot <dir>` renders the UI to PNGs, for development
  Proxy.swift     PAC server (Network framework) and networksetup wrapper
  Support.swift   ciadpi process (SIGKILL, orphan cleanup), probes, log, helpers
  Warp.swift      warp-cli wrapper, WireGuard key, endpoint search, route check
  WarpNetwork.swift  which addresses to try and in what order, and how slow the network is
vendor/byedpi     ByeDPI, as a git submodule (pinned)
build.sh          builds the universal, ad-hoc-signed Splitwire.app
install.sh        the one-line macOS and Linux installer (downloads the latest release)
install.ps1       the one-line Windows installer (CI runs it against each build)
Info.plist        menu-bar-only app (LSUIElement)
brand/            the icon: make_icons.py draws the macOS, Windows and README icons from one mark
  hotspot-once-*.png  the drawing on the one-time hotspot card (light and dark)
  guide/          the picture guides as HTML, and the rendered Start here (Mac).png
  make_guide.sh   renders them to brand/guide/Start here (Mac).png, windows/ and linux/Start here.png
windows/          the Windows and Linux app, a Cargo workspace
  core/           splitwire-core: proxy settings, ciadpi, PAC server, checks, WARP, controller
                  (WinINet on Windows; GNOME and KDE proxy settings on Linux)
  core/tests/     connects, searches and repairs against a stand-in for warp-cli (Linux)
  core/src/bin/selftest.rs  splitwire-selftest, the end-to-end check CI runs on Windows and Linux
  app/            Splitwire(.exe): the Tauri 2 shell (tray icon, panel, Settings window)
  build-ciadpi.sh cross-compiles ciadpi.exe with mingw-w64 into windows/dist/
  README-Windows.txt  the read-me shipped in the zip
  Start here.png  the picture guide shipped in the zip
.github/workflows/windows.yml  builds ciadpi.exe, tests, self-tests and packages the zip
linux/            Linux packaging
  get-warp.sh     installs Cloudflare's cloudflare-warp package (the app and install.sh run it)
  README-Linux.txt  the read-me shipped in the tarball
  Start here.png  the picture guide shipped in the tarball
.github/workflows/linux.yml  builds ciadpi, tests, self-tests, installs WARP, packages the tarball
android/          the Android app (Kotlin, Jetpack Compose), WARP only
  app/src/main/java/io/github/arpanz/splitwire/
    Controller.kt   on/off and WARP jobs, one at a time; the UI state
    warp/           registration (split TLS hello, fallback addresses, mobile data), WireGuard
                    tunnel, endpoint search, the reserved-bytes relay, noticing a silent tunnel
    check/          site checks and host-list parsing
    vpn/ToggleTile.kt  the Quick Settings tile
    ui/             Compose screens, theme, shortcuts
```

No Xcode project: `build.sh` calls `swiftc` and `make` directly.

---

## Credits and license

- [ByeDPI](https://github.com/hufrea/byedpi) by hufrea (MIT) does the actual bypass. It is bundled
  in the app as `ciadpi`, with its licence in `Contents/Resources/LICENSE-ByeDPI.txt`.
- The Android app's tunnel is [wireguard-android](https://git.zx2c4.com/wireguard-android)'s
  `tunnel` library (Apache 2.0), which bundles [wireguard-go](https://git.zx2c4.com/wireguard-go) (MIT).
- Inspired by [Sidestep](https://github.com/Cosmic-Infinity/Sidestep) (Windows, GoodbyeDPI-based),
  whose idea of checking that the bypass actually works carried over here.
- Splitwire is released under the [MIT License](LICENSE).
