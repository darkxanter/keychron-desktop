#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -s) == Darwin ]] || { echo "Run this script on macOS." >&2; exit 1; }
export QT_ROOT_DIR="${QT_ROOT_DIR:-$(brew --prefix qtbase)}"
deploy="${MACDEPLOYQT:-$QT_ROOT_DIR/bin/macdeployqt}"
if [[ ! -x "$deploy" ]]; then
    deploy=$(command -v macdeployqt || true)
    [[ -x "$deploy" ]] || { echo "Set MACDEPLOYQT to the path of Qt 6 macdeployqt." >&2; exit 1; }
fi
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-$(sw_vers -productVersion | cut -d. -f1).0}"
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked
version=$(target/release/keychron-desktop --version | awk '{print $NF}')
work=$(mktemp -d "$PWD/target/mac.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
app="$work/Keychron Desktop.app"
exe="$app/Contents/MacOS/keychron-desktop"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/keychron-desktop "$exe"
sed "s/VERSION_NUMBER/$version/g" macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
mkdir "$work/Keychron.iconset"
QT_QPA_PLATFORM=offscreen KEYCHRON_ICONSET="$work/Keychron.iconset" "$exe" --smoke-test
iconutil -c icns "$work/Keychron.iconset" -o "$app/Contents/Resources/Keychron.icns"
# Only the Cocoa platform and the native style are needed. In particular,
# do not pick up unrelated image plugins from a split Homebrew Qt install.
plugins=$("$QT_ROOT_DIR/bin/qmake" -query QT_INSTALL_PLUGINS)
extra=()
for plugin in platforms/libqcocoa.dylib styles/libqmacstyle.dylib; do
    dest="$app/Contents/PlugIns/$plugin"
    mkdir -p "$(dirname "$dest")"
    cp "$plugins/$plugin" "$dest"
    extra+=("-executable=$dest")
done
"$deploy" "$app" -no-plugins -always-overwrite -no-strip -no-codesign "${extra[@]}"
printf '[Paths]\nPlugins = PlugIns\n' > "$app/Contents/Resources/qt.conf"
bash macos/check-bundle.sh "$app"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"
"$exe" --version
"$exe" --smoke-test
mkdir -p target/macos
out="$PWD/target/macos/Keychron Desktop.app"
rm -rf "$out"
mv "$app" "$out"
ditto -c -k --keepParent "$out" "target/macos/keychron-desktop-$version-$(uname -m).zip"
echo "$out"
