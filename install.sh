#!/bin/sh
set -eu
if [ "$(uname -s)" = Darwin ]; then echo "Use macos/build.sh on macOS." >&2; exit 1; fi
cd "$(dirname "$0")"
id=io.github.darkxanter.KeychronDesktop
bin="$HOME/.local/bin/keychron-desktop"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$data/applications/$id.desktop"
icon="$data/icons/hicolor/scalable/apps/$id.svg"
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/$id.desktop"
case "${1:-}" in
    --uninstall)
        rm -f -- "$bin" "$entry" "$icon" "$autostart"
        exit 0 ;;
    ""|--autostart) ;;
    *) echo "Usage: sh install.sh [--autostart | --uninstall]" >&2; exit 2 ;;
esac
if [ -f Cargo.toml ]; then
    cargo build --release --locked
    source_bin=target/release/keychron-desktop
else
    source_bin=./keychron-desktop
fi
install -Dm755 "$source_bin" "$bin"
install -Dm644 "packaging/$id.svg" "$icon"
desktop_entry() {
    # Use an absolute path even if the desktop's PATH omits ~/.local/bin.
    awk -v exe="$bin" -v args="$1" '
        /^Exec=/ {gsub(/%/, "%%", exe); print "Exec=\"" exe "\"" args; next}
        {print}
    ' "packaging/$id.desktop"
}
mkdir -p "$(dirname "$entry")"
desktop_entry "" > "$entry"
if [ "${1:-}" = --autostart ]; then
    mkdir -p "$(dirname "$autostart")"
    desktop_entry " --tray" > "$autostart"
fi
printf 'Installed %s\n' "$bin"
