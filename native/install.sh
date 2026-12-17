#!/bin/sh
# Installs Blockwright: the program, its menu entry, its icon and its description for
# software centres. Build it first:
#
#   cargo build --release        (in this folder; needs Rust and the development files of
#                                 GTK 4.14 and libadwaita 1.5 or newer)
#
# or take the package the ci workflow makes, which has the program beside this script.
#
#   ./install.sh                         for the current user, under ~/.local
#   ./install.sh --prefix /usr/local     for everybody (run as root)
#   ./install.sh --binary PATH           install another build than target/release/blockwright
#   ./install.sh --uninstall [--prefix …]
#
# DESTDIR is honoured, for packaging.
set -eu

id=io.github.sbrerup.Blockwright
here="$(cd "$(dirname "$0")" && pwd)"
prefix="$HOME/.local"
binary="$here/target/release/blockwright"
[ ! -f "$here/blockwright" ] || binary="$here/blockwright"
uninstall=no

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) [ $# -ge 2 ] || { echo "--prefix needs a folder" >&2; exit 2; }; prefix="$2"; shift 2 ;;
    --binary) [ $# -ge 2 ] || { echo "--binary needs a file" >&2; exit 2; }; binary="$2"; shift 2 ;;
    --uninstall) uninstall=yes; shift ;;
    -h|--help) sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

root="${DESTDIR:-}$prefix"
program="$root/bin/blockwright"
desktop="$root/share/applications/$id.desktop"
icon="$root/share/icons/hicolor/scalable/apps/$id.svg"
metainfo="$root/share/metainfo/$id.metainfo.xml"

refresh() {
  # Menus and icon themes pick new files up by themselves on most desktops; these help the rest.
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q "$root/share/applications" 2>/dev/null || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f "$root/share/icons/hicolor/index.theme" ]; then
    gtk-update-icon-cache -q -t -f "$root/share/icons/hicolor" 2>/dev/null || true
  fi
}

if [ "$uninstall" = yes ]; then
  rm -f "$program" "$desktop" "$icon" "$metainfo"
  refresh
  echo "Blockwright is removed from $prefix. Settings and saved builds stay in ~/.config/blockwright, ~/.local/share/blockwright and ~/.cache/blockwright."
  exit 0
fi

if [ ! -x "$binary" ]; then
  echo "$binary is not there. Build it first with: cargo build --release" >&2
  exit 1
fi

install -Dm755 "$binary" "$program"
install -Dm644 "$here/data/$id.desktop" "$desktop"
install -Dm644 "$here/data/$id.svg" "$icon"
install -Dm644 "$here/data/$id.metainfo.xml" "$metainfo"
refresh

echo "Blockwright is installed in $prefix."
case ":$PATH:" in
  *":$prefix/bin:"*) ;;
  *) echo "$prefix/bin is not on your PATH: start it from the applications menu, or add that folder to PATH." ;;
esac
