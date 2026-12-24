#!/bin/sh
# A stand-in for Cloudflare's warp-cli, for tests/warp_flow.rs: the commands Splitwire uses, with
# the output shapes of the real one (2026.9.3927). Its state is files in the folder $FAKE_WARP:
#   open      addresses this "network" lets through, one per line ("own": WARP's own ones)
#   connect   ms until an open address reads Connected
#   answer    ms until an open address answers (then the reason moves past Happy Eyeballs)
#   hang      if there, every command hangs
#   down      if there, every command fails: WARP's service isn't running (yet)
#   ignore    if there, `disconnect` says Success but nothing happens
#   account   the account type (Free)
#   refuse    if there, `connect` fails with this text
#   noreason  if there, `status` gives no reason, as older versions
D=${FAKE_WARP:?}
now() { date +%s%3N; }
get() { cat "$D/$1" 2>/dev/null || printf '%s' "$2"; }
say() { printf '%s %s\n' "$(now)" "$*" >>"$D/calls"; }

[ -e "$D/hang" ] && exec sleep 600
[ -e "$D/down" ] && { echo "Error: Unable to connect to the CloudflareWARP daemon" >&2; exit 1; }
sleep 0.02 # what starting the real one and asking its service takes, at least
say "$@"

case "$*" in
"-j status")
  since=$(get since)
  if [ -z "$since" ]; then echo '{"status":"Disconnected","reason":"Manual"}'; exit 0; fi
  ep=$(get endpoint own)
  took=$(($(now) - since))
  reason=PerformingHappyEyeballs
  if grep -qxF "$ep" "$D/open" 2>/dev/null; then
    if [ "$took" -ge "$(get connect 300)" ]; then echo '{"status":"Connected"}'; exit 0; fi
    [ "$took" -ge "$(get answer 150)" ] && reason=EstablishingConnection
  fi
  if [ -e "$D/noreason" ]; then echo '{"status":"Connecting"}'; else echo "{\"status\":\"Connecting\",\"reason\":\"$reason\"}"; fi ;;
"connect")
  if [ -e "$D/refuse" ]; then echo "Error: $(get refuse)" >&2; exit 1; fi
  now >"$D/since"; echo Success ;;
"disconnect") [ -e "$D/ignore" ] || rm -f "$D/since"; echo Success ;;
"settings")
  echo "Merged settings:"
  ep=$(get endpoint); [ -n "$ep" ] && printf '(user set)\tOverride WARP endpoint: %s\n' "$ep"
  printf '(user set)\tMode: Warp\n(user set)\tWARP tunnel protocol: %s\n' "$(get protocol MASQUE)" ;;
"registration show")
  printf 'Account type: %s\nDevice ID: 11111111-2222-3333-4444-555555555555\nPublic key: ' "$(get account Free)"
  printf '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n' ;;
"tunnel protocol set "*) printf '%s' "$4" >"$D/protocol"; echo Success ;;
"tunnel endpoint set "*) printf '%s' "$4" >"$D/endpoint"; echo Success ;;
"tunnel endpoint reset") rm -f "$D/endpoint"; echo Success ;;
"tunnel protocol reset") rm -f "$D/protocol"; echo Success ;;
"--version") echo "warp-cli 2026.9.3927.0" ;;
*) echo "error: unrecognized $*" >&2; exit 2 ;;
esac
