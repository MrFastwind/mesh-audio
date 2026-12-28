#!/usr/bin/env python3
import shutil
import sys
import tarfile
from pathlib import Path

root = Path(sys.argv[1]).resolve()
stage = Path(sys.argv[2]).resolve()
out = Path(sys.argv[3]).resolve()
bin_dir = root / "target" / "release"
if stage.exists():
    shutil.rmtree(stage)
stage.mkdir(parents=True, exist_ok=True)
for name in ("mesh-audio-linux", "mesh-audio-ui"):
    src = bin_dir / name
    if not src.exists():
        raise SystemExit(f"missing {src}; run make build-linux")
    shutil.copy2(src, stage / name)
for src, dst in [
    (root / "assets/branding/meshaudio-icon.svg", "meshaudio-icon.svg"),
    (root / "assets/branding/meshaudio-icon.png", "meshaudio-icon.png"),
    (root / "LICENSE", "LICENSE"),
    (root / "README.md", "README.md"),
    (root / "DISCLAIMER.md", "DISCLAIMER.md"),
    (root / "packaging/linux/mesh-audio.env", "mesh-audio.env"),
    (root / "packaging/linux/mesh-audio.service.in", "mesh-audio.service.in"),
    (root / "packaging/linux/io.github.mrfastwind.meshaudio.desktop.in", "io.github.mrfastwind.meshaudio.desktop.in"),
    (root / "packaging/linux/release-install.sh", "install.sh"),
]:
    if not src.exists():
        raise SystemExit(f"missing {src}")
    shutil.copy2(src, stage / dst)
(stage / "install.sh").chmod(0o755)
out.parent.mkdir(parents=True, exist_ok=True)
with tarfile.open(out, "w:gz") as tf:
    for p in sorted(stage.iterdir()):
        tf.add(p, arcname=f"MeshAudio-linux-x86_64/{p.name}")
print(f"packaged {out}")
