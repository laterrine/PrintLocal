#!/bin/sh
# Lecteur réseau (Reader) pour Windows et Linux, en 64 bits, 32 bits et ARMv7, compilé depuis macOS arm64.
# Prérequis : python3 -B portable/prepare.py (bibliothèques standard Rust et Zig).
set -eu
cd "$(dirname "$0")/.."
L="$PWD/.lab"
export ZIG_GLOBAL_CACHE_DIR="$L/zig-global" ZIG_LOCAL_CACHE_DIR="$L/zig-local" TMPDIR="$L/tmp"
export PATH="$L:$PATH" DYLD_LIBRARY_PATH="$L/rustc/lib"
MINGW="$L/zig/lib/libc/mingw"
"$L/zig/zig" dlltool -m i386:x86-64 -d "$MINGW/lib-common/api-ms-win-core-synch-l1-2-0.def" -l "$L/sync.lib"
"$L/zig/zig" dlltool -m i386 -d "$MINGW/lib32/api-ms-win-core-synch-l1-2-0.def" -l "$L/sync32.lib"
printf '%s\n' '#!/bin/sh' 'exec "$PWD/.lab/zig/zig" dlltool "$@"' > "$L/x86_64-w64-mingw32-dlltool"
cp "$L/x86_64-w64-mingw32-dlltool" "$L/i686-w64-mingw32-dlltool"
chmod +x "$L/x86_64-w64-mingw32-dlltool" "$L/i686-w64-mingw32-dlltool"
# cible Rust : dossier de sortie : exécutable : cible Zig (Windows) : bibliothèque d'import : source C complémentaire : options rustc
for spec in \
  x86_64-unknown-linux-musl:linux-x64:Reader:::: \
  i686-unknown-linux-musl:linux-x86:Reader:::: \
  armv7-unknown-linux-musleabihf:linux-armv7:Reader:::: \
  x86_64-pc-windows-gnu:windows-x64:Reader.exe:x86_64-windows-gnu:sync.lib:: \
  i686-pc-windows-gnu:windows-x86:Reader.exe:x86-windows-gnu:sync32.lib:portable/eh-stub.c:-Cpanic=abort
do
  IFS=: read -r target folder exe zigtarget syncimp cstub rflags <<SPEC
$spec
SPEC
  output="dist/$folder"
  linker="$L/rustc/lib/rustlib/aarch64-apple-darwin/bin/rust-lld"
  if [ -n "$zigtarget" ]; then
    linker="$L/zig-cc-$target"
    cat > "$linker" <<LINK
#!/bin/bash
args=()
for a in "\$@"; do
 case "\$a" in -lsynchronization|-lgcc_eh|-l:libpthread.a|-lmsvcrt|-lmingwex|-lmingw32|-lgcc|-nodefaultlibs|-Wl,--disable-auto-image-base|-Wl,--large-address-aware|-fno-use-linker-plugin) continue;; esac
 args+=("\$a")
done
exec "\$PWD/.lab/zig/zig" cc -target $zigtarget "\${args[@]}" -lunwind "\$PWD/.lab/$syncimp" ${cstub:+"\$PWD/$cstub"}
LINK
    chmod +x "$linker"
  fi
  mkdir -p "$output" "$L/$target"
  build(){
    "$L/rustc/bin/rustc" --edition 2021 --sysroot "$L/rust-std" --remap-path-prefix "$PWD=." --target "$target" -C linker="$linker" $rflags -L "$L/$target" "$@"
  }
  build -C opt-level=s --crate-type lib --crate-name roxmltree --cfg 'feature="std"' "$L/roxmltree-0.20.0/src/lib.rs" -o "$L/$target/libroxmltree.rlib"
  build -C opt-level=s --crate-type lib --crate-name probe --extern roxmltree="$L/$target/libroxmltree.rlib" experiments/probe.rs -o "$L/$target/libprobe.rlib"
  # Même profil que le Reader macOS : petit, sans symboles, sans déroulement de pile.
  build -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort -C strip=symbols --extern roxmltree="$L/$target/libroxmltree.rlib" --extern probe="$L/$target/libprobe.rlib" desktop/main.rs -o "$output/$exe"
  file "$output/$exe"
  # PrintLocal Lite : même moteur, interface en ligne de commande.
  lite=printlocal
  case "$exe" in *.exe) lite=printlocal.exe;; esac
  mkdir -p "dist/lite/$folder"
  build -C opt-level=z -C codegen-units=1 -C lto=fat -C panic=abort -C strip=symbols --extern roxmltree="$L/$target/libroxmltree.rlib" --extern probe="$L/$target/libprobe.rlib" lite/main.rs -o "dist/lite/$folder/$lite"
  file "dist/lite/$folder/$lite"
done
python3 -B portable/package.py
python3 -B lite/package.py
