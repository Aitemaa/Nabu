#!/usr/bin/env bash
# run.sh <result.json> [rounds] [nabu|inir|nautilus|coreutils]...
# Results of other programs that are in the file already stay there. Everything happens in a
# throwaway home folder and on an invisible display.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$here/../..
out=$(realpath "${1:?where to put the results}")
nabu=${NABU:-$repo/target/x86_64-unknown-linux-gnu/release/nabu}
inir=${INIR:-$HOME/.local/share/inir/files/current/libexec/inir-files-core}
if [ -x "$inir" ]; then inir=$(readlink -f "$inir"); else inir=; fi
[ -x "$nabu" ] || { echo "build nabu first, see docs/BENCHMARK.md" >&2; exit 1; }
mkdir -p "$repo/target"
work=$(mktemp -d "$(realpath "$repo/target")/bench.XXXX")
other=$(mktemp -d /tmp/nabu-bench.XXXX)
run=$(mktemp -d /tmp/nabu-run.XXXX)
trap 'kill $(jobs -p) 2>/dev/null || true; sleep 0.5; rm -rf "$work" "$other" "$run"' EXIT
export HOME=$work/home XDG_RUNTIME_DIR=$run GVFS_DISABLE_FUSE=1
export XDG_DATA_HOME=$HOME/data XDG_STATE_HOME=$HOME/state XDG_CONFIG_HOME=$HOME/config XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"
unset WAYLAND_DISPLAY DISPLAY NIRI_SOCKET
if command -v gtk4-broadwayd > /dev/null; then
    gtk4-broadwayd --address 127.0.0.1 :7 > "$run/display.log" 2>&1 &
    sleep 0.5
fi
export GDK_BACKEND=broadway BROADWAY_DISPLAY=:7
mkdir "$run/services"
for name in Daemon Metadata; do
    service=org.gtk.vfs.$name.service
    [ ! -f "/usr/share/dbus-1/services/$service" ] || grep -v Systemd "/usr/share/dbus-1/services/$service" > "$run/services/$service"
done
cat > "$run/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=$run</listen><auth>EXTERNAL</auth><servicedir>$run/services</servicedir>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-run-session --config-file="$run/bus.conf" -- python3 "$here/bench.py" "$nabu" "$inir" "$work" "$other" "$out" "${2:-5}" "${@:3}"
