#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
L="$PWD/.lab"
export TMPDIR="$L/tmp"
clang -fobjc-arc -framework Cocoa -framework Vision -framework ImageIO tests/media.m -o "$L/test-media"
"$L/test-media"
A="$L/Check.app"
mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
cp dist/PrintLocal.app/Contents/Resources/index.html "$A/Contents/Resources"
sed 's/local.printlocal.desktop/local.printlocal.check/' desktop/Info.plist > "$A/Contents/Info.plist"
clang -DCHECK_UI -fobjc-arc -framework Cocoa -framework Vision -framework WebKit -framework SystemConfiguration -framework Network -framework Security -framework ImageIO -framework UniformTypeIdentifiers desktop/host.m -o "$A/Contents/MacOS/PrintLocal"
codesign -fs - "$A"
"$A/Contents/MacOS/PrintLocal"
