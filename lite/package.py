"""Archives PrintLocal Lite : un exécutable par système et architecture, avec licences et notice."""
from pathlib import Path
import shutil, sys, zipfile

sys.path.insert(0, "portable")
from archive import architecture_ok

root = Path("dist")
# dossier de dist/lite, archive, système, exécutable, architecture attendue
VARIANTS = [
    ("macos", "macos", "macos", "printlocal", {"x86_64", "arm64"}),
    ("windows-x64", "windows-x64", "windows", "printlocal.exe", 0x8664),
    ("windows-x86", "windows-x86", "windows", "printlocal.exe", 0x14C),
    ("linux-x64", "linux-x64", "linux", "printlocal", (2, 62)),
    ("linux-x86", "linux-x86", "linux", "printlocal", (1, 3)),
    ("linux-armv7", "linux-armv7", "linux", "printlocal", (1, 40)),
]
LICENSES = [(".lab/roxmltree-0.20.0/LICENSE-MIT", "roxmltree.txt"), (".lab/rustc/share/doc/rust/COPYRIGHT-library.html", "Rust.txt"), ("LICENSE", "LICENSE.txt")]

for folder, name, system, binary, expected in VARIANTS:
    source = root / "lite" / folder
    if not (source / binary).exists():
        print("ignoré (non compilé) :", source / binary)
        continue
    files = [source / binary, Path(shutil.copy2("lite/README.txt", source))]
    extra = LICENSES + ([(".lab/zig/LICENSE", "Zig.txt")] if system != "macos" else [])
    for src, dest in extra:
        files.append(Path(shutil.copy2(src, source / dest)))
    archive = root / f"PrintLocal-Lite-0.7-{name}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for path in files:
            info = zipfile.ZipInfo.from_file(path, "PrintLocal-Lite/" + path.name)
            if path.name == binary:
                info.external_attr = 0o755 << 16  # exécutable après extraction sous Linux et macOS
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, path.read_bytes())
    with zipfile.ZipFile(archive) as z:
        assert z.testzip() is None
        assert architecture_ok(z.read("PrintLocal-Lite/" + binary), system, expected), (name,)
    print(archive, archive.stat().st_size)
