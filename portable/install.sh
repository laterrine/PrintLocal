#!/bin/sh
set -eu
cd "$(dirname "$0")"
python3 -c 'import tkinter' || { echo "Python 3 et Tk sont requis."; exit 1; }
dest="$HOME/.local/share/PrintLocal-0.7"
apps="$HOME/.local/share/applications"
mkdir -p "$apps"
mkdir "$dest" || { echo "Installation déjà présente ou emplacement indisponible."; exit 1; }
cp Reader PrintLocal.pyw *.txt "$dest/"
chmod 755 "$dest/Reader"
printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=PrintLocal' "Exec=python3 \"$dest/PrintLocal.pyw\"" 'Terminal=false' 'Categories=Utility;' > "$apps/PrintLocal-0.7.desktop"
echo "PrintLocal est prêt."
