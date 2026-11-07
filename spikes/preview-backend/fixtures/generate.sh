#!/usr/bin/env bash
# Erzeugt reproduzierbare Fixtures für den Preview-Backend-Spike.
# Nicht eingecheckt; siehe .gitignore. Voraussetzungen: ffmpeg, ImageMagick,
# Python 3 mit reportlab, 7z.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
dir="${1:-$here/generated}"
mkdir -p "$dir"

echo "Ziel: $dir"

# --- Bilder ---------------------------------------------------------------
if [ ! -f "$dir/image-6000x4000.jpg" ]; then
	ffmpeg -y -v error -f lavfi -i "testsrc2=size=6000x4000:rate=1" \
		-frames:v 1 -q:v 2 "$dir/image-6000x4000.jpg"
fi

if [ ! -f "$dir/image-8000x6000.png" ]; then
	convert -size 8000x6000 gradient:'#102030-#e0f0ff' \
		-fill '#ff8800' -draw 'circle 4000,3000 5500,3000' \
		"$dir/image-8000x6000.png"
fi

# --- PDF ------------------------------------------------------------------
if [ ! -f "$dir/document-120p.pdf" ]; then
	python3 - "$dir/document-120p.pdf" <<'PY'
import sys
from reportlab.lib.pagesizes import A4
from reportlab.pdfgen import canvas

path = sys.argv[1]
c = canvas.Canvas(path, pagesize=A4)
w, h = A4
for page in range(120):
    c.setFont("Helvetica-Bold", 22)
    c.drawString(48, h - 64, f"Yazi GTK preview fixture - page {page + 1}")
    c.setFont("Helvetica", 10)
    for line in range(38):
        c.drawString(48, h - 96 - line * 14,
                     f"{line:02d}  The quick brown fox jumps over the lazy dog. "
                     f"page={page + 1} line={line + 1}")
    # Ein paar Vektorelemente, damit Rendering mehr als Text kostet.
    for i in range(24):
        c.setStrokeColorRGB((i % 4) / 4, (i % 3) / 3, (i % 5) / 5)
        c.rect(48 + i * 20, 40, 14, 40 + (i % 7) * 18, stroke=1, fill=0)
    c.showPage()
c.save()
PY
fi

# --- Archive --------------------------------------------------------------
if [ ! -f "$dir/archive-20000.zip" ] || [ ! -f "$dir/archive-20000.tar.gz" ]; then
	python3 - "$dir" <<'PY'
import io, os, sys, tarfile, zipfile

out = sys.argv[1]
count = 20_000
payload = b"yazi gtk preview archive fixture\n" * 8

zip_path = os.path.join(out, "archive-20000.zip")
if not os.path.exists(zip_path):
    with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED, compresslevel=1) as zf:
        for i in range(count):
            name = f"dir{i % 200:03d}/file{i:05d}.txt"
            zf.writestr(name, payload)

tar_path = os.path.join(out, "archive-20000.tar.gz")
if not os.path.exists(tar_path):
    with tarfile.open(tar_path, "w:gz", compresslevel=1) as tf:
        for i in range(count):
            data = payload
            info = tarfile.TarInfo(f"dir{i % 200:03d}/file{i:05d}.txt")
            info.size = len(data)
            info.mtime = 1_700_000_000 + i
            tf.addfile(info, io.BytesIO(data))
PY
fi

if [ ! -f "$dir/archive-2000.7z" ]; then
	tmp="$(mktemp -d)"
	trap 'rm -rf "$tmp"' EXIT
	python3 - "$tmp" <<'PY'
import os, sys
root = sys.argv[1]
payload = b"yazi gtk preview archive fixture\n" * 8
for i in range(2_000):
    d = os.path.join(root, f"dir{i % 50:03d}")
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, f"file{i:05d}.txt"), "wb") as fh:
        fh.write(payload)
PY
	(cd "$tmp" && 7z a -t7z -bd -y "$dir/archive-2000.7z" . >/dev/null)
	trap - EXIT
	rm -rf "$tmp"
fi

# --- Video ----------------------------------------------------------------
if [ ! -f "$dir/video-1080p.mp4" ]; then
	ffmpeg -y -v error -f lavfi -i "testsrc2=size=1920x1080:rate=30" \
		-t 20 -c:v libx264 -preset veryfast -pix_fmt yuv420p \
		"$dir/video-1080p.mp4"
fi

echo "Fertig:"
ls -lh "$dir"
