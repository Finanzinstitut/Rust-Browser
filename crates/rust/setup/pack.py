"""Packt die Engine mit allen DLLs, die sie wirklich braucht: pack.py <release-ordner> <gstreamer> <ziel.tar.xz>"""
import lzma, os, re, sys, tarfile
from pathlib import Path
import pefile

release, gst, target = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
lists = next(Path.home().glob(".cargo/registry/src/*/servo-0.9.0/gstreamer_plugin_lists"))
names = [n for f in ("common", "windows") for n in re.findall(r'^"(\w+)"', (lists / f"{f}.rs.in").read_text(), re.M)]
# Laufzeit von Visual C++; auf einem frischen Windows fehlt sie.
redist = sorted(Path(os.environ["ProgramFiles"]).glob("Microsoft Visual Studio/*/*/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT"))
places = {}
for folder in [gst / "bin", *redist, release]:
    places |= {p.name.lower(): p for p in folder.glob("*.dll")}

todo = [release / "oxide-rust.exe", *release.glob("*.dll")]
for n in names:
    p = gst / "lib/gstreamer-1.0" / f"{n}.dll"
    todo.append(p) if p.exists() else print("fehlt:", n)
found = {}
while todo:
    p = todo.pop()
    if p.name.lower() in found:
        continue
    found[p.name.lower()] = p
    pe = pefile.PE(p, fast_load=True)
    pe.parse_data_directories([1, 13])
    for entry in getattr(pe, "DIRECTORY_ENTRY_IMPORT", []) + getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", []):
        if dll := places.get(entry.dll.decode().lower()):
            todo.append(dll)
    pe.close()

for p in sorted(found.values(), key=lambda p: -p.stat().st_size)[:25]:
    print(f"{p.stat().st_size / 1e6:8.1f} MB  {p.name}")
with lzma.open(target, "wb", preset=9) as xz, tarfile.open(fileobj=xz, mode="w") as tar:
    for name, p in sorted(found.items()):
        tar.add(p, p.name)
print(len(found), "Dateien", round(sum(p.stat().st_size for p in found.values()) / 1e6), "MB, gepackt", round(target.stat().st_size / 1e6), "MB")
