#!/usr/bin/env bash
# Runs a program in its own invisible desktop and takes pictures of it:
#   nested.sh <picture folder> "<seconds> <seconds>..." <command>...
# Own home, runtime folder and D-Bus: nothing reaches the real desktop or its sound.
# KG_STRICT=1 lets only programs with a menu file in ~/.local/share/applications/korogame*.desktop take pictures, as on a real desktop.
# Korogame leaves the player's real controllers alone here; KOROGAME_PADS=<begin of a name> lets it take those.
# KG_SOUND=1 adds a private sound system without speakers; what it plays is kept in <picture folder>/sound.wav.
set -u
OUT="$(realpath -m "$1")"; TIMES="$2"; shift 2
if [ -z "${KG_NESTED:-}" ]; then
    T="$(mktemp -d "${TMPDIR:-/tmp}/kg-nested.XXXXXX")"
    mkdir -p "$OUT" "$T/home" "$T/run"; chmod 700 "$T/run"
    ulimit -c 0
    # Desktop services that would start crash reporters or portals are switched off.
    mkdir -p "$T/home/.local/share/dbus-1/services"
    for s in org.freedesktop.portal.Desktop org.freedesktop.impl.portal.desktop.kde org.kde.drkonqi; do
        printf '[D-BUS Service]\nName=%s\nExec=/bin/false\n' $s >"$T/home/.local/share/dbus-1/services/$s.service"
    done
    [ -z "${KG_STRICT:-}" ] || install -Dm644 -t "$T/home/.local/share/applications" "$HOME"/.local/share/applications/korogame*.desktop
    env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u PULSE_SERVER -u XAUTHORITY KG_NESTED=1 HOME="$T/home" XDG_RUNTIME_DIR="$T/run" \
        XDG_DATA_HOME="$T/home/.local/share" XDG_CONFIG_HOME="$T/home/.config" XDG_CACHE_HOME="$T/home/.cache" \
        KDE_DEBUG=1 KOROGAME_PADS="${KOROGAME_PADS:-nothing}" KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=$([ -n "${KG_STRICT:-}" ] && echo 0 || echo 1) \
        dbus-run-session -- "$0" "$OUT" "$TIMES" "$@"
    rc=$?
    # Programs that left the group (Steam, games in their own group) still have this home.
    for p in /proc/[0-9]*; do
        [ "${p#/proc/}" != $$ ] && { tr '\0' '\n' <"$p/environ"; } 2>/dev/null | grep -qxF -e "HOME=$T/home" -e "XDG_RUNTIME_DIR=$T/run" && kill -KILL "${p#/proc/}" 2>/dev/null
    done
    case "$T" in */kg-nested.*) rm -rf "$T" ;; esac
    exit $rc
fi
printf '#!/bin/sh\necho "$DISPLAY $XAUTHORITY" >"%s.new"; mv "%s.new" "%s"\n' "$XDG_RUNTIME_DIR/x11" "$XDG_RUNTIME_DIR/x11" "$XDG_RUNTIME_DIR/x11" >"$XDG_RUNTIME_DIR/tell"
chmod +x "$XDG_RUNTIME_DIR/tell"
kwin_wayland --virtual --width "${KG_W:-1920}" --height "${KG_H:-1080}" --no-lockscreen --xwayland --socket kg-test "$XDG_RUNTIME_DIR/tell" >"$OUT/kwin.log" 2>&1 &
KWIN=$!
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/kg-test" ] && break; sleep 0.2; done
export WAYLAND_DISPLAY=kg-test
# The real Bluetooth and Wi-Fi are never touched: a search can already be too much for an adapter.
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus-nested"
dbus-daemon --session --nofork --address="$DBUS_SYSTEM_BUS_ADDRESS" >"$OUT/bus.log" 2>&1 & RADIO=($!)
for _ in $(seq 30); do [ -S "$XDG_RUNTIME_DIR/system-bus-nested" ] && break; sleep 0.1; done
python3 -I "$(dirname "$0")/radio.py" >"$OUT/radio.log" 2>&1 & RADIO+=($!)
# kwin starts its X11 server on demand and tells only its own programs where it is.
for _ in $(seq 50); do [ -f "$XDG_RUNTIME_DIR/x11" ] && break; sleep 0.1; done
read -r D X <"$XDG_RUNTIME_DIR/x11" && [ -n "$D" ] && export DISPLAY="$D" XAUTHORITY="$X"
AUDIO=()
if [ -n "${KG_SOUND:-}" ]; then
    mkdir -p "$HOME/.config/pipewire/pipewire.conf.d"
    cat >"$HOME/.config/pipewire/pipewire.conf.d/null.conf" <<'EOF'
context.objects = [ { factory = adapter args = { factory.name = support.null-audio-sink node.name = test-sink media.class = Audio/Sink
    audio.position = [ FL FR ] object.linger = true monitor.channel-volumes = true } } ]
EOF
    # No wireplumber hardware access: only the sink above exists here.
    pipewire >"$OUT/pipewire.log" 2>&1 & AUDIO+=($!)
    for _ in $(seq 30); do [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break; sleep 0.1; done
    mkdir -p "$HOME/.config/wireplumber/wireplumber.conf.d"
    printf 'wireplumber.profiles = { main = { hardware.audio = disabled hardware.bluetooth = disabled hardware.video-capture = disabled } }\n' >"$HOME/.config/wireplumber/wireplumber.conf.d/none.conf"
    wireplumber >>"$OUT/pipewire.log" 2>&1 & AUDIO+=($!)
    pipewire-pulse >>"$OUT/pipewire.log" 2>&1 & AUDIO+=($!)
    for _ in $(seq 30); do [ -S "$XDG_RUNTIME_DIR/pulse/native" ] && break; sleep 0.1; done
    sleep 1
    parec -d test-sink.monitor --file-format=wav "$OUT/sound.wav" >>"$OUT/pipewire.log" 2>&1 & AUDIO+=($!)
fi
setsid "$@" >"$OUT/app.log" 2>&1 &
APP=$!
BEGIN=$(date +%s%N)
for t in $TIMES; do
    at=$t; ms=$(awk "BEGIN{printf \"%d\", $t * 1000}")
    left=$((BEGIN / 1000000 + ms - $(date +%s%N) / 1000000))
    [ $left -gt 0 ] && sleep "$(printf %d.%03d $((left / 1000)) $((left % 1000)))"
    QT_QPA_PLATFORM=wayland timeout 15 spectacle -b -n -f -o "$OUT/$t.png" >/dev/null 2>&1
done
if kill -0 $APP 2>/dev/null; then echo "still running after ${at}s"; else wait $APP; echo "ended by itself, code $?"; fi
kill -TERM -- -$APP 2>/dev/null; sleep 2; kill -KILL -- -$APP 2>/dev/null
[ ${#AUDIO[@]} = 0 ] || kill -INT "${AUDIO[@]}" 2>/dev/null
kill "${RADIO[@]}" 2>/dev/null
kill $KWIN; wait $KWIN 2>/dev/null
exit 0
