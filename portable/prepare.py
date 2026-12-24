"""Compléments de compilation macOS arm64 (cibles Windows, Linux, 32 bits et macOS Intel), après experiments/prepare.py."""
from pathlib import Path
import hashlib,subprocess
from urllib.request import urlretrieve

def extract(url,expected,folder,strip):
    dest=Path('.lab')/folder
    dest.mkdir(exist_ok=True)
    file=Path('.lab')/url.split('/')[-1]
    if not file.exists():
        urlretrieve(url,file)
    if hashlib.file_digest(file.open('rb'),'sha256').hexdigest()!=expected:
        raise ValueError('Archive invalide')
    subprocess.run(['tar','xf',file,'-C',dest,'--strip-components',str(strip)],check=True)
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-x86_64-pc-windows-gnu.tar.xz','3a0f58898d137dd68c8cfc3533989914420d7f4135cde62fbefec2d9a83058d6','rust-std',2)
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-x86_64-unknown-linux-musl.tar.xz','077a34ee391534782ff4b33e7d47f9517f694b92ae7c60e2a8526cce043da8ad','rust-std',2)
# Cibles 32 bits et Intel (empreintes publiées avec les archives par static.rust-lang.org).
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-i686-unknown-linux-musl.tar.xz','441c229b2c47e2dfdc2559474e675f313e5813b1606d37278266e9cd45d0cbce','rust-std',2)
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-armv7-unknown-linux-musleabihf.tar.xz','98c1d4a30cbb764d30b1448b91eb2238d66cbecf2574a5674af749212f8972f9','rust-std',2)
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-i686-pc-windows-gnu.tar.xz','3f2dfd29040247f15a9028b9309bb12a132b624a2ece1f39c8d456ab6ad866b4','rust-std',2)
extract('https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-x86_64-apple-darwin.tar.xz','c3e882195d02fc6af0444a67e2929431f041d867ca1018a853acb61052108c4c','rust-std',2)
extract('https://ziglang.org/download/0.14.1/zig-aarch64-macos-0.14.1.tar.xz','39f3dc5e79c22088ce878edc821dedb4ca5a1cd9f5ef915e9b3cc3053e8faefa','zig',1)
