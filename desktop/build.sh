#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
L="$PWD/.lab"
export TMPDIR="$L/tmp" CLANG_MODULE_CACHE_PATH="$L/modules"
# Macs Apple silicon et Intel (macOS 12 et suivants). UNIVERSAL=0 : tranche de la machine seulement.
UNIVERSAL="${UNIVERSAL:-1}"
export MACOSX_DEPLOYMENT_TARGET=12.0
mkdir -p "$TMPDIR"
A=dist/PrintLocal.app/Contents
mkdir -p "$A/MacOS" "$A/Resources"
compile(){
 "$L/rustc/bin/rustc" --sysroot "$L/rust-std" --remap-path-prefix "$PWD=." --edition 2021 -O -L "$L" --extern roxmltree="$L/libroxmltree.rlib" "$@"
}
"$L/rustc/bin/rustc" --sysroot "$L/rust-std" --remap-path-prefix "$PWD=." --edition 2021 -O --crate-type rlib --crate-name roxmltree --cfg 'feature="std"' "$L/roxmltree-0.20.0/src/lib.rs" -o "$L/libroxmltree.rlib"
compile --crate-type rlib --crate-name probe experiments/probe.rs -o "$L/libprobe.rlib"
compile -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort --extern probe="$L/libprobe.rlib" desktop/main.rs -o "$L/Reader-arm64"
compile --extern probe="$L/libprobe.rlib" --test desktop/main.rs -o "$L/test-ink"
"$L/test-ink"
ARCHS="-arch arm64"
if [ "$UNIVERSAL" = 1 ]; then
    X=x86_64-apple-darwin
    mkdir -p "$L/$X"
    intel(){ "$L/rustc/bin/rustc" --sysroot "$L/rust-std" --remap-path-prefix "$PWD=." --edition 2021 -O --target "$X" -L "$L/$X" "$@"; }
    intel --crate-type rlib --crate-name roxmltree --cfg 'feature="std"' "$L/roxmltree-0.20.0/src/lib.rs" -o "$L/$X/libroxmltree.rlib"
    intel --crate-type rlib --crate-name probe --extern roxmltree="$L/$X/libroxmltree.rlib" experiments/probe.rs -o "$L/$X/libprobe.rlib"
    intel -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort --extern roxmltree="$L/$X/libroxmltree.rlib" --extern probe="$L/$X/libprobe.rlib" desktop/main.rs -o "$L/Reader-x86_64"
    # Tests de la tranche Intel : exécutés sous Rosetta lorsqu'il est installé.
    if arch -x86_64 /usr/bin/true 2>/dev/null; then
        intel --extern roxmltree="$L/$X/libroxmltree.rlib" --extern probe="$L/$X/libprobe.rlib" --test desktop/main.rs -o "$L/test-ink-x86_64"
        arch -x86_64 "$L/test-ink-x86_64"
    fi
    lipo -create "$L/Reader-arm64" "$L/Reader-x86_64" -output "$A/MacOS/Reader"
    ARCHS="-arch arm64 -arch x86_64"
else
    cp "$L/Reader-arm64" "$A/MacOS/Reader"
fi
# PrintLocal Lite (ligne de commande, sans interface) : mêmes sources de moteur, un seul exécutable.
# Tranche arm64 : macOS 11 ; tranche Intel : macOS 10.13 (minimum annoncé par Rust, non testé sur ces versions).
mkdir -p dist/lite/macos
compile --extern probe="$L/libprobe.rlib" --test lite/main.rs -o "$L/test-lite"
"$L/test-lite"
(export MACOSX_DEPLOYMENT_TARGET=11.0; compile -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort --extern probe="$L/libprobe.rlib" lite/main.rs -o "$L/printlocal-arm64")
if [ "$UNIVERSAL" = 1 ]; then
    (export MACOSX_DEPLOYMENT_TARGET=10.13; intel -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort --extern roxmltree="$L/$X/libroxmltree.rlib" --extern probe="$L/$X/libprobe.rlib" lite/main.rs -o "$L/printlocal-x86_64")
    if arch -x86_64 /usr/bin/true 2>/dev/null; then
        intel --extern roxmltree="$L/$X/libroxmltree.rlib" --extern probe="$L/$X/libprobe.rlib" --test lite/main.rs -o "$L/test-lite-x86_64"
        arch -x86_64 "$L/test-lite-x86_64"
    fi
    lipo -create "$L/printlocal-arm64" "$L/printlocal-x86_64" -output dist/lite/macos/printlocal
else
    cp "$L/printlocal-arm64" dist/lite/macos/printlocal
fi
strip -x dist/lite/macos/printlocal
codesign --force --sign - dist/lite/macos/printlocal
[ -f desktop/host.m ] || exit 0
clang -Oz -mmacosx-version-min=12.0 $ARCHS -Wl,-dead_strip -fobjc-arc -framework Cocoa -framework Vision -framework WebKit -framework SystemConfiguration -framework Network -framework Security -framework ImageIO -framework UniformTypeIdentifiers desktop/host.m -o "$A/MacOS/PrintLocal"
if [ "${DIST:-0}" != 1 ] && [ -f "$L/deskjet.pin" ]; then
    cp "$L/deskjet.pin" "$A/Resources/DeskJet.pin"
else
    : > "$A/Resources/DeskJet.pin"
fi
cp desktop/Info.plist "$A/"
cp desktop/icons/LICENSE "$A/Resources/Lucide-LICENSE"
python3 -B desktop/pack.py
rm -rf "$L/Compact.iconset"
mkdir -p "$L/Compact.iconset"
clang -fobjc-arc -framework Cocoa desktop/icon.m -o "$L/icon"
"$L/icon"
iconutil -c icns "$L/Compact.iconset" -o "$A/Resources/App.icns"
cp "$L/roxmltree-0.20.0/LICENSE-MIT" "$A/Resources/roxmltree-LICENSE"
strip -x "$A/MacOS/Reader" "$A/MacOS/PrintLocal"
codesign -fs - "$A/MacOS/Reader"
codesign --force --sign - dist/PrintLocal.app
