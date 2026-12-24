"""Archives Windows et Linux : un Reader par architecture, le pilote Python et les licences."""
from pathlib import Path
import zipfile, shutil
from archive import architecture_ok

root = Path("dist")
# système, architecture, exécutable, installateur, (classe ELF ou machine PE)
VARIANTS = [
    ("windows", "x64", "Reader.exe", "Installer.cmd", 0x8664),
    ("windows", "x86", "Reader.exe", "Installer.cmd", 0x14C),
    ("linux", "x64", "Reader", "install.sh", (2, 62)),
    ("linux", "x86", "Reader", "install.sh", (1, 3)),
    ("linux", "armv7", "Reader", "install.sh", (1, 40)),
]


for system, arch, binary, install, expected in VARIANTS:
    folder = root / f"{system}-{arch}"
    files = [folder / binary]
    for name in ("PrintLocal.pyw", install, "README.txt"):
        files.append(Path(shutil.copy2(Path("portable") / name, folder)))
    for src, dest in [(".lab/roxmltree-0.20.0/LICENSE-MIT", "roxmltree.txt"), (".lab/rustc/share/doc/rust/COPYRIGHT-library.html", "Rust.txt"), (".lab/zig/LICENSE", "Zig.txt")]:
        files.append(Path(shutil.copy2(src, folder / dest)))
    archive = root / f"PrintLocal-0.7-{system}-{arch}.zip"
    with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as z:
        for path in files:
            z.write(path, "PrintLocal/" + path.name)
    with zipfile.ZipFile(archive) as z:
        assert z.testzip() is None
        assert architecture_ok(z.read("PrintLocal/" + binary), system, expected), (system, arch)
    print(archive, archive.stat().st_size)
