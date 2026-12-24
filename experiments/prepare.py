"""Préparation facultative et explicite du laboratoire macOS arm64."""
import hashlib
import platform
import subprocess
from pathlib import Path

if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
    raise SystemExit("Ces outils sont réservés à macOS arm64.")
lab = Path(__file__).resolve().parents[1]/".lab"
lab.mkdir(exist_ok=True)
for name,url,digest in [
    ("net","https://builds.dotnet.microsoft.com/dotnet/Sdk/10.0.405/dotnet-sdk-10.0.405-osx-arm64.tar.gz",
     "4930fde3d05c805ea811953d18fdad639dc5b06d865a24a5cbfa19552ec136b5cd30795d73c9cac5df4ec7e3f8c9236df154d2edb3ee3adbee0156f674cf4543"),
    ("rustc","https://static.rust-lang.org/dist/2026-11-27/rustc-1.100.1-aarch64-apple-darwin.tar.xz",
     "48a4996564c1abca4cc127fb6c4a074fa3f30a5a4e28541352410507dd994201"),
    ("rust-std","https://static.rust-lang.org/dist/2026-11-27/rust-std-1.100.1-aarch64-apple-darwin.tar.xz",
     "8095a1b29a4ea8cc9233515a47aacc7708c2ff79a5b9b914242ce4dff1627b84"),
    ("roxmltree-0.20.0","https://static.crates.io/crates/roxmltree/roxmltree-0.20.0.crate",
     "6c20b6793b5c2fa6553b250154b78d6d0db37e72700ae35fad9387a46f487c97")
]:
    archive = lab/("xml.tar" if name.startswith("roxml") else name+".archive")
    if not archive.exists():
        subprocess.run(["curl","-fsSL","--proto","=https",url,"-o",archive],check=True)
    with archive.open("rb") as f:
        if hashlib.file_digest(f,"sha512" if name=="net" else "sha256").hexdigest()!=digest:
            raise SystemExit("Empreinte invalide pour "+name)
    target=lab/name
    if not target.exists():
        temp=lab/(name+".extract")
        temp.mkdir()
        count=2 if name.startswith("rust") else int(name.startswith("roxml"))
        subprocess.run(["tar","xf",archive,"-C",temp,"--strip-components",str(count)],check=True)
        temp.rename(target)
    print(name, "archive vérifiée")
