#!/bin/bash
# Reject unresolved libraries even if macdeployqt reports success.
set -euo pipefail
root="$1/Contents"
test -f "$root/PlugIns/platforms/libqcocoa.dylib"
test -f "$root/PlugIns/styles/libqmacstyle.dylib"
test -f "$root/Frameworks/QtWidgets.framework/QtWidgets"
while IFS= read -r -d '' binary; do
    kind=$(file -b "$binary")
    case "$kind" in
        *Mach-O*) ;;
        *) continue ;;
    esac
    libraries=$(otool -L "$binary" | sed -n 's/^[[:space:]]*\(.*\) (compatibility version .*/\1/p')
    # For dylibs the first entry is LC_ID_DYLIB, not a loaded dependency.
    if [[ "$kind" == *"dynamically linked shared library"* ]]; then
        libraries=$(printf '%s\n' "$libraries" | sed '1d')
    fi
    while IFS= read -r name; do
        case "$name" in
            /System/*|/usr/lib/*|"") continue ;;
            @executable_path/*) dependency="$root/MacOS/${name#@executable_path/}" ;;
            @loader_path/*) dependency="$(dirname "$binary")/${name#@loader_path/}" ;;
            @rpath/*) dependency="$root/Frameworks/${name#@rpath/}" ;;
            *) echo "External dependency in $binary: $name" >&2; exit 1 ;;
        esac
        if [[ ! -f "$dependency" ]]; then
            echo "Missing dependency in $binary: $name" >&2
            exit 1
        fi
    done <<< "$libraries"
done < <(find "$root/MacOS" "$root/Frameworks" "$root/PlugIns" -type f -print0)
