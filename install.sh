#!/bin/bash
# Installs (or updates) Splitwire for macOS or Linux:
#
#   curl -fsSL https://raw.githubusercontent.com/arpanz/Splitwire/main/install.sh | bash
#
# Linux: see linux_install below. The rest is the Mac's.
#
# Downloads the latest release into ~/Applications and opens it. No password needed.
# Files fetched with curl aren't quarantined, so macOS opens the app without the
# "can't be opened" warning a browser download gets.
#
# If Cloudflare WARP isn't installed, offers to download its installer (signed by Cloudflare)
# and open it. That installer asks for the password; Splitwire itself never does. WARP's
# terms are accepted by the user in WARP's own app.
#
# For testing: SPLITWIRE_ZIP=<path or URL> uses that zip, SPLITWIRE_DIR=<folder> installs
# there, SPLITWIRE_NO_OPEN=1 doesn't open the app (and doesn't offer WARP),
# SPLITWIRE_NO_WARP=1 doesn't offer WARP.
set -euo pipefail

ZIP=${SPLITWIRE_ZIP:-https://github.com/arpanz/Splitwire/releases/latest/download/Splitwire-macos.zip}
DIR=${SPLITWIRE_DIR:-$HOME/Applications}
APP="$DIR/Splitwire.app"

say() { printf '\033[1m%s\033[0m\n' "$*"; }
have_warp() { [[ -x /usr/local/bin/warp-cli || -x /opt/homebrew/bin/warp-cli ]]; }

# What to do when this network keeps the download from working. Goes after the first line.
retry_steps() {
  echo "  1. If this Wi-Fi has a sign-in page, sign in in your browser first."
  echo "  2. Or connect this Mac to your phone's hotspot."
  echo "Then run the same command again."
}

# ---- Linux ------------------------------------------------------------------------------
#
# Installs into ~/.local/share/splitwire with a `splitwire` command in ~/.local/bin and an
# entry in the app menu. No password for Splitwire itself. It then offers, each with sudo:
# the system libraries Splitwire needs if any are missing, and Cloudflare WARP from
# Cloudflare's own package repository (linux/get-warp.sh, the same script Splitwire's "Get
# Cloudflare WARP" runs). WARP's terms are accepted by the user, in `warp-cli registration new`.
#
# Run from an unpacked Splitwire-linux-x64.tar.gz (./install.sh), it installs that folder.
#
# For testing: SPLITWIRE_TAR=<path or URL> uses that tarball, SPLITWIRE_DIR=<folder> installs
# there, SPLITWIRE_NO_OPEN=1 doesn't start Splitwire (nor offer WARP), SPLITWIRE_NO_WARP=1
# doesn't offer WARP, SPLITWIRE_NO_DEPS=1 doesn't offer the libraries.
linux_install() {
  local tar=${SPLITWIRE_TAR:-https://github.com/arpanz/Splitwire/releases/latest/download/Splitwire-linux-x64.tar.gz}
  local dir=${SPLITWIRE_DIR:-$HOME/.local/share/splitwire}
  local id=io.github.arpanz.splitwire
  local apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
  local icons=${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps
  local bin=$HOME/.local/bin
  local tty='' answer rc
  (: </dev/tty) 2>/dev/null && tty=1

  if [[ $(id -u) == 0 ]]; then
    echo "Run this without sudo: Splitwire installs for your own user, and asks for your password itself when it needs it." >&2
    exit 1
  fi

  case $(uname -m) in
    x86_64|amd64) ;;
    *) echo "Splitwire for Linux is only built for 64-bit Intel and AMD computers (x86_64). This one is $(uname -m)." >&2
       echo "For other computers, see https://github.com/arpanz/Splitwire#install" >&2
       exit 1 ;;
  esac

  # Where the files come from: this folder (./install.sh in an unpacked download), else the
  # latest release.
  local here='' src
  if [[ -n ${BASH_SOURCE[0]:-} && -f ${BASH_SOURCE[0]} ]]; then here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); fi
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  if [[ -z ${SPLITWIRE_TAR:-} && -n $here && -x $here/Splitwire && -f $here/ciadpi ]]; then
    src=$here
  else
    say "Downloading Splitwire…"
    if [[ -f $tar ]]; then cp "$tar" "$tmp/s.tar.gz"; else
      curl -fL --progress-bar -o "$tmp/s.tar.gz" "$tar" || {
        rc=$?
        { echo "Couldn't download Splitwire. This network may block GitHub."
          echo "  1. If this Wi-Fi has a sign-in page, sign in in your browser first."
          echo "  2. Or connect this computer to your phone's hotspot."
          echo "Then run the same command again."; } >&2
        exit $rc
      }
    fi
    mkdir "$tmp/x"
    tar -xzf "$tmp/s.tar.gz" -C "$tmp/x" 2>/dev/null || {
      echo "This network sent a sign-in or block page instead of Splitwire. Sign in to the Wi-Fi, or use your phone's hotspot, and run the same command again." >&2
      exit 1
    }
    src=$tmp/x/Splitwire
    [[ -x $src/Splitwire && -f $src/ciadpi ]] || { echo "The download didn't contain Splitwire. Wait a few minutes and run the same command again." >&2; exit 1; }
  fi

  # Quit the copy being replaced; quitting puts back the proxy settings it changed, which can
  # take a few seconds. It is found by its program file (/proc/<pid>/exe), however it was
  # started (the splitwire command, ./Splitwire, the login entry). --quit reaches it through
  # Splitwire's own single-instance handling; if it is still there after 15 s: SIGTERM (it
  # quits the same way), then SIGKILL.
  local target=$dir/Splitwire real
  real=$(readlink -f "$target" 2>/dev/null || printf '%s' "$target")
  splitwire_pids() {
    local p e
    for p in /proc/[0-9]*; do
      e=$(readlink "$p/exe" 2>/dev/null) || continue
      case $e in "$target"|"$target (deleted)"|"$real"|"$real (deleted)") printf '%s\n' "${p#/proc/}" ;; esac
    done
  }
  local pids
  pids=$(splitwire_pids)
  if [[ -n $pids ]]; then
    say "Closing the old Splitwire…"
    # A copy that is stuck wouldn't answer, and --quit would wait for it forever.
    if command -v timeout >/dev/null 2>&1; then
      timeout 10 "$target" --quit </dev/null >/dev/null 2>&1 || true
    else
      "$target" --quit </dev/null >/dev/null 2>&1 &
    fi
    for _ in $(seq 1 30); do [[ -z $(splitwire_pids) ]] && break; sleep 0.5; done
    pids=$(splitwire_pids)
    if [[ -n $pids ]]; then
      # Word splitting of the PID list is wanted.
      # shellcheck disable=SC2086
      kill -TERM $pids 2>/dev/null || true
      for _ in $(seq 1 10); do [[ -z $(splitwire_pids) ]] && break; sleep 0.5; done
      pids=$(splitwire_pids)
      # shellcheck disable=SC2086
      if [[ -n $pids ]]; then kill -KILL $pids 2>/dev/null || true; sleep 0.5; fi
    fi
  fi

  if [[ $src != "$dir" ]]; then
    mkdir -p "$(dirname "$dir")"
    rm -rf "$dir.new"
    cp -R "$src" "$dir.new"
    rm -rf "$dir"
    mv "$dir.new" "$dir"
  fi
  chmod +x "$dir/Splitwire" "$dir/ciadpi" "$dir/install.sh" "$dir/get-warp.sh" 2>/dev/null || true

  mkdir -p "$bin" "$apps" "$icons"
  ln -sf "$dir/Splitwire" "$bin/splitwire"
  if [[ -f $dir/icon.png ]]; then cp "$dir/icon.png" "$icons/$id.png"; fi
  # Exec quoting as the Desktop Entry spec wants: inside "", escape " ` $ and \ with a
  # backslash, then every backslash once more.
  local q=$dir
  q=${q//\\/\\\\}; q=${q//\"/\\\"}; q=${q//\`/\\\`}; q=${q//\$/\\\$}
  q=${q//\\/\\\\}
  {
    echo "[Desktop Entry]"
    echo "Type=Application"
    echo "Name=Splitwire"
    echo "GenericName=WARP and bypass"
    echo "Comment=Cloudflare WARP that connects on networks that block it"
    echo "Exec=\"$q/Splitwire\""
    echo "Icon=$id"
    echo "Terminal=false"
    echo "Categories=Network;"
    echo "Keywords=WARP;Cloudflare;VPN;proxy;DPI;"
  } > "$apps/$id.desktop"
  if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$apps" >/dev/null 2>&1 || true; fi
  say "Installed Splitwire in $dir."
  case ":$PATH:" in *":$bin:"*) ;; *) echo "(The splitwire command is in $bin, which isn't on your PATH yet. The app menu entry works anyway.)" ;; esac

  # System libraries: what the loader can't find, plus the tray library, which is loaded later.
  # (Read into variables first: with pipefail, grep -q closing the pipe early would fail it.)
  local missing=0 linked libs ldconfig
  ldconfig=$(command -v ldconfig || echo /sbin/ldconfig)
  linked=$(ldd "$dir/Splitwire" 2>/dev/null || true)
  libs=$("$ldconfig" -p 2>/dev/null || true)
  # "lib.so => not found". (Not just "not found": a too-old glibc says "version ... not found".)
  if [[ $linked == *"=> not found"* ]]; then missing=1; fi
  if ! grep -qE 'lib(ayatana-)?appindicator3\.so\.1' <<<"$libs"; then missing=1; fi
  command -v curl >/dev/null 2>&1 || missing=1
  if (( missing )); then
    local pm='' pkgs=''
    if command -v apt-get >/dev/null 2>&1; then pm='apt-get install -y'; pkgs='libwebkit2gtk-4.1-0 libayatana-appindicator3-1 curl'
    elif command -v dnf >/dev/null 2>&1; then pm='dnf install -y'; pkgs='webkit2gtk4.1 libayatana-appindicator-gtk3 curl'
    elif command -v pacman >/dev/null 2>&1; then pm='pacman -S --needed --noconfirm'; pkgs='webkit2gtk-4.1 libayatana-appindicator curl'
    elif command -v zypper >/dev/null 2>&1; then pm='zypper install -y'; pkgs='libwebkit2gtk-4_1-0 libayatana-appindicator3-1 curl'
    fi
    echo
    echo "Splitwire needs a few system libraries this computer doesn't have yet (WebKitGTK 4.1, an AppIndicator library, curl)."
    if [[ -n $pm && -n $tty && -z ${SPLITWIRE_NO_DEPS:-} ]]; then
      printf 'Install them now with: sudo %s %s\nPress Enter for yes, or type n and press Enter to skip: ' "$pm" "$pkgs"
      read -r answer </dev/tty || answer=n
      case $answer in
        [nN]*) echo "To install them later: sudo $pm $pkgs" ;;
        # Word splitting of $pm and $pkgs is wanted here.
        # shellcheck disable=SC2086
        *) if sudo $pm $pkgs </dev/tty; then missing=0; else echo "That didn't work. Try it yourself: sudo $pm $pkgs"; fi ;;
      esac
    elif [[ -n $pm ]]; then
      echo "Install them with: sudo $pm $pkgs"
    else
      echo "Install your distribution's WebKitGTK 4.1, libayatana-appindicator3 (or libappindicator3) and curl packages."
    fi
  fi

  if [[ -z ${SPLITWIRE_NO_OPEN:-} ]] && (( missing )); then
    echo "Once they're installed, open Splitwire from your apps menu (or run: splitwire)."
  elif [[ -z ${SPLITWIRE_NO_OPEN:-} && -n ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]]; then
    (cd "$HOME" && setsid "$dir/Splitwire" >/dev/null 2>&1 </dev/null &)
    say "Splitwire is running. Its window opens now; later, find Splitwire in your apps."
  elif [[ -z ${SPLITWIRE_NO_OPEN:-} ]]; then
    echo "Open Splitwire from your apps menu (or run: splitwire)."
  fi

  # Cloudflare WARP. Nothing here fails the install: the bypass works without WARP.
  if [[ -n ${SPLITWIRE_NO_WARP:-}${SPLITWIRE_NO_OPEN:-} || -z $tty ]]; then
    if ! command -v warp-cli >/dev/null 2>&1; then
      echo "Splitwire's WARP switch needs Cloudflare WARP. To get it later: click Get Cloudflare WARP in Splitwire."
    fi
    return 0
  fi
  if ! command -v warp-cli >/dev/null 2>&1; then
    echo
    echo "Splitwire's main switch needs Cloudflare WARP, free from Cloudflare. It isn't on this computer yet."
    echo "Install it now from Cloudflare's package repository? It asks for your password. (Without it, only the bypass for websites works.)"
    printf 'Press Enter for yes, or type n and press Enter to skip: '
    read -r answer </dev/tty || answer=n
    case $answer in
      [nN]*) echo "To get it later: click Get Cloudflare WARP in Splitwire."; return 0 ;;
    esac
    rc=0
    sudo sh "$dir/get-warp.sh" </dev/tty || rc=$?
    case $rc in
      0) ;;
      12) echo "Couldn't reach Cloudflare's package server. This network probably blocks it."
          echo "  1. Connect this computer to your phone's hotspot."
          echo "  2. Click Get Cloudflare WARP in Splitwire (or run this installer again)."
          echo "  3. Stay on the hotspot until WARP is set up and Splitwire says \"WARP is on\" or \"Done. WARP is set up.\""
          echo "  4. Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two."
          return 0 ;;
      10|11) echo "See https://one.one.one.one for other ways to get WARP on this Linux."; return 0 ;;
      *) echo "Cloudflare WARP didn't install (exit code $rc). To try again: click Get Cloudflare WARP in Splitwire."; return 0 ;;
    esac
  fi
  # WARP's terms: warp-cli asks for them until they're accepted once. A WARP service that has
  # only just started needs a few seconds before warp-cli can reach it.
  if command -v warp-cli >/dev/null 2>&1; then
    for _ in $(seq 1 20); do [[ -S /run/cloudflare-warp/warp_service ]] && break; sleep 0.5; done
  fi
  if command -v warp-cli >/dev/null 2>&1 && ! warp-cli registration show </dev/null >/dev/null 2>&1; then
    echo
    say "One more step: set up WARP and accept Cloudflare's terms."
    echo "Read them below, type y and press Enter. (If this fails on this network, do it later on your phone's hotspot: Set up WARP in Splitwire.)"
    warp-cli registration new </dev/tty || echo "Not done. Later: click Set up WARP in Splitwire."
  fi
  echo
  echo "Next: in Splitwire, turn WARP on and wait until it says \"WARP is on\". On a network that blocks WARP, this can take up to 5 minutes."
  echo "Help with pictures: the Help button in Splitwire."
}

if [[ $(uname -s) == Linux ]]; then
  linux_install
  exit 0
fi

[[ $(uname -s) == Darwin ]] || { echo "This installer is for Mac and Linux. For Windows or Android, see https://github.com/arpanz/Splitwire#install" >&2; exit 1; }
major=$(sw_vers -productVersion | cut -d. -f1)
if (( major < 14 )); then
  echo "Splitwire needs macOS 14 (Sonoma) or newer. This Mac has macOS $(sw_vers -productVersion)." >&2
  # System Settings is macOS 13 and newer; older Macs have System Preferences.
  if (( major >= 13 )); then where='System Settings > General > Software Update'; else where='System Preferences > Software Update'; fi
  echo "Update it in $where, then run this command again." >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

say "Downloading Splitwire…"
# On failure, the tool's own exit code (as before), after its own error line and these.
if [[ -f $ZIP ]]; then cp "$ZIP" "$tmp/s.zip"; else
  curl -fL --progress-bar -o "$tmp/s.zip" "$ZIP" || {
    rc=$?
    { echo "Couldn't download Splitwire. This network may block GitHub."; retry_steps; } >&2
    exit $rc
  }
fi
ditto -x -k "$tmp/s.zip" "$tmp/x" || {
  rc=$?
  { echo "This network sent a sign-in or block page instead of Splitwire."; retry_steps; } >&2
  exit $rc
}
[[ -d $tmp/x/Splitwire.app ]] || { echo "The download didn't contain Splitwire. Wait a few minutes and run the same command again." >&2; exit 1; }

# Quit the copy being replaced if it's running; quitting restores the proxy settings it changed.
if pgrep -qf "^$APP/Contents/MacOS/Splitwire"; then
  say "Closing the old Splitwire…"
  osascript -e 'tell application id "io.github.arpanz.splitwire" to quit' >/dev/null 2>&1 || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -qf "^$APP/Contents/MacOS/Splitwire" || break; sleep 0.5; done
fi

mkdir -p "$DIR"
rm -rf "$APP"
ditto "$tmp/x/Splitwire.app" "$APP"
xattr -dr com.apple.quarantine "$APP" 2>/dev/null || true
if [[ $DIR == "$HOME/Applications" ]]; then
  say "Installed Splitwire in your own Applications folder ($APP)."
else
  say "Installed to $APP"
fi

if [[ -z ${SPLITWIRE_NO_OPEN:-} ]]; then
  open "$APP"
  say "Splitwire is running. Click the shield in the menu bar, at the top right of the screen."
  if have_warp; then
    echo "Turn the WARP switch on and wait until it says \"WARP is on\". On a network that blocks WARP, this can take up to 5 minutes."
  fi
fi

# Cloudflare WARP. Nothing here fails the install: the bypass works without WARP.
WARP_PKG_URL=https://downloads.cloudflareclient.com/v1/download/macos/ga
WARP_SIGNER='Developer ID Installer: Cloudflare Inc. (68WVV388M8)'

warp_hint() {
  echo "Splitwire's WARP switch needs Cloudflare WARP, a free app from Cloudflare."
  echo "To get it later: click Splitwire's shield, then Get Cloudflare WARP."
  echo "If the download or WARP's setup doesn't work on this network, do it once on your phone's hotspot."
}

# Downloads Cloudflare's installer and opens it. Kept in Splitwire's caches folder, not
# Downloads (which would make macOS ask Terminal for access). Called after ||, so set -e is off
# in here: every step returns on failure itself. Returns 2 when the network sent something else
# (it then says so itself), 1 on any other failure.
get_warp() {
  local dir="$HOME/Library/Caches/io.github.arpanz.splitwire" pkg sig
  pkg="$dir/Cloudflare_WARP.pkg"
  mkdir -p "$dir" || return 1
  say "Downloading Cloudflare WARP (about 180 MB). This can take a few minutes…"
  # Gives up on a stall (under 1 KB/s for a minute), not on a slow but working link.
  curl -fL --progress-bar --connect-timeout 20 --speed-limit 1024 --speed-time 60 -o "$pkg.part" "$WARP_PKG_URL" \
    || { rm -f "$pkg.part"; return 1; }
  # A network's block page or captive portal also downloads fine: only open what Cloudflare signed.
  sig=$(pkgutil --check-signature "$pkg.part" 2>/dev/null) || sig=''
  if [[ $sig != *"Status: signed by a developer certificate issued by Apple"* || $sig != *"$WARP_SIGNER"* ]]; then
    rm -f "$pkg.part"
    echo "This network sent a sign-in or block page instead of WARP." >&2
    return 2
  fi
  mv -f "$pkg.part" "$pkg" || return 1
  open "$pkg" || return 1
  say "Cloudflare's installer is open. Next:"
  echo "  1. Finish the installer. It asks for your Mac's password."
  echo "  2. Open the Cloudflare WARP app (the cloud icon in the menu bar) and accept its terms."
  echo "  3. Click Splitwire's shield and turn WARP on. Wait until it says \"WARP is on\" or \"Done. WARP is set up.\""
  echo "If step 2 or 3 doesn't work on this network, do them once on your phone's hotspot."
  echo "Then go back to your usual Wi-Fi. WARP turns on by itself in a minute or two."
}

if ! have_warp; then
  echo
  # Under `curl | bash` the script itself is stdin, so ask on the terminal; no terminal, no question.
  if [[ -z ${SPLITWIRE_NO_WARP:-}${SPLITWIRE_NO_OPEN:-} ]] && (: </dev/tty) 2>/dev/null; then
    printf "Splitwire's main switch needs Cloudflare WARP, a free app from Cloudflare. It isn't on this Mac yet.\n"
    printf 'Download it now? About 180 MB. (Without it, only the bypass for websites works.)\n'
    printf 'Press Return for yes, or type n and press Return to skip: '
    read -r answer </dev/tty || answer=n
    case $answer in
      [nN]*) warp_hint ;;
      *) get_warp || {
           # 2: get_warp already said what the network sent instead.
           (( $? == 2 )) || echo "Couldn't download Cloudflare WARP. This network probably blocks Cloudflare."
           echo "  1. Connect this Mac to your phone's hotspot."
           echo "  2. Click Splitwire's shield, then Get Cloudflare WARP."
           echo "  3. Stay on the hotspot until WARP is installed, its terms are accepted, and Splitwire says \"WARP is on\" or \"Done. WARP is set up.\""
           echo "  4. Go back to your usual Wi-Fi. WARP turns on by itself in a minute or two."
         } ;;
    esac
  else
    warp_hint
  fi
fi

# The picture guide ships inside the app; the Help button opens it.
if [[ -f "$APP/Contents/Resources/Start here (Mac).png" ]]; then
  echo
  echo "Help with pictures: click Splitwire's shield, then Help."
fi
