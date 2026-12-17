#!/bin/sh
# Runs a program on a virtual display with software OpenGL, for looking at Blockwright on a
# machine without a screen. Meant for the blockwright-native container, from native/:
#
#   docker run --rm -v "$PWD/..:/src" -w /src/native blockwright-native \
#     scripts/run-headless.sh target/app/debug/blockwright --screenshot target/shots/a.png
#
# With --screenshot the program draws its own window into the file and quits. That picture
# has everything inside the window, including the 3D view, but not menus and other pop-ups.
#
# To use the program with mouse and keyboard and take pictures of the whole screen, give a
# shell script instead of a program, with -c:
#
#   scripts/run-headless.sh -c '
#     target/app/debug/blockwright --size 1600x1000 &
#     wait_for_window
#     xdotool mousemove 800 500 click 1        # the window is at the top left of the screen
#     xdotool key b
#     sleep 1
#     shot target/shots/b.png'
#
# In such a script `wait_for_window [seconds]` waits until a Blockwright window is up and
# puts the pointer over it, and `shot FILE` saves the screen as a PNG. There is no window
# manager: a window sits at the top left corner at the size it asks for (--size), and the
# keyboard goes to the window under the pointer, so keep the pointer over it before `xdotool key`.
#
# Settings, all optional:
#   SCREEN            size of the virtual screen (default 1600x1000)
#   XDG_CACHE_HOME    default target/headless/cache, kept between runs so the game's
#                     textures are downloaded once
#   XDG_CONFIG_HOME, XDG_DATA_HOME
#                     default: fresh empty folders for every run, so a run starts without
#                     saved settings and without a build to restore
set -eu

SCREEN="${SCREEN:-1600x1000}"
here="$(cd "$(dirname "$0")/.." && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

export XDG_CACHE_HOME="${XDG_CACHE_HOME:-$here/target/headless/cache}"
export XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$scratch/config}"
export XDG_DATA_HOME="${XDG_DATA_HOME:-$scratch/data}"
export XDG_RUNTIME_DIR="$scratch/runtime"
mkdir -p "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

# The display is X11 without a graphics card: Mesa draws in software (llvmpipe).
export GDK_BACKEND=x11
export LIBGL_ALWAYS_SOFTWARE=1
# No settings service, no screen reader bridge: neither exists here, and both only warn.
export GSETTINGS_BACKEND=memory
export GTK_A11Y=none
export NO_AT_BRIDGE=1

if [ "${1:-}" = "-c" ]; then
  [ $# -ge 2 ] || { echo "run-headless.sh -c needs a script" >&2; exit 2; }
  helpers='
wait_for_window() {
  _n=0
  until xdotool search --onlyvisible --class blockwright >/dev/null 2>&1; do
    _n=$((_n + 1))
    [ "$_n" -le $(( ${1:-20} * 5 )) ] || { echo "no Blockwright window appeared" >&2; return 1; }
    sleep 0.2
  done
  sleep 1
  xdotool mousemove 400 300
}
shot() {
  mkdir -p "$(dirname "$1")"
  import -window root "$1"
}
'
  set -- sh -c "$helpers
$2"
fi

exec dbus-run-session -- xvfb-run -a -s "-screen 0 ${SCREEN}x24 +extension GLX +render -noreset" "$@"
