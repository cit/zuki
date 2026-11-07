#!/usr/bin/env python3
"""Misst den Preview-Spike unter Wayland und Xvfb/X11.

Erzeugt eine Markdown-Tabelle auf stdout und die Rohdaten als JSON.
Voraussetzung: `./fixtures/generate.sh` wurde ausgeführt und der Release-Build
existiert (`cargo build --release`).
"""

import argparse
import json
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BIN = HERE / "target/release/preview-spike"
G = HERE / "fixtures/generated"

CASES = [
    ("empty", ["--kind", "empty"]),
    ("text-1m", ["--kind", "text", "--size-mb", "1", "--no-highlight"]),
    ("text-10m", ["--kind", "text", "--size-mb", "10", "--no-highlight"]),
    ("text-50m", ["--kind", "text", "--size-mb", "50", "--no-highlight"]),
    ("text-100m", ["--kind", "text", "--size-mb", "100", "--no-highlight"]),
    ("text-10m-hl", ["--kind", "text", "--size-mb", "10"]),
    ("text-50m-hl", ["--kind", "text", "--size-mb", "50"]),
    ("image-jpg", ["--kind", "image", "--file", str(G / "image-6000x4000.jpg")]),
    ("image-png", ["--kind", "image", "--file", str(G / "image-8000x6000.png")]),
    (
        "image-jpg-1920",
        ["--kind", "image", "--file", str(G / "image-6000x4000.jpg"), "--max-dim", "1920"],
    ),
    (
        "image-jpg-3840",
        ["--kind", "image", "--file", str(G / "image-6000x4000.jpg"), "--max-dim", "3840"],
    ),
    (
        "image-png-1920",
        ["--kind", "image", "--file", str(G / "image-8000x6000.png"), "--max-dim", "1920"],
    ),
    (
        "image-png-3840",
        ["--kind", "image", "--file", str(G / "image-8000x6000.png"), "--max-dim", "3840"],
    ),
    ("pdf-p1", ["--kind", "pdf", "--file", str(G / "document-120p.pdf")]),
    (
        "pdf-p60",
        ["--kind", "pdf", "--file", str(G / "document-120p.pdf"), "--page", "60"],
    ),
    (
        "pdf-p1-s3",
        ["--kind", "pdf", "--file", str(G / "document-120p.pdf"), "--scale", "3.0"],
    ),
    ("archive-zip", ["--kind", "archive", "--file", str(G / "archive-20000.zip")]),
    (
        "archive-targz",
        ["--kind", "archive", "--file", str(G / "archive-20000.tar.gz")],
    ),
    ("archive-7z", ["--kind", "archive", "--file", str(G / "archive-2000.7z")]),
    ("video", ["--kind", "video", "--file", str(G / "video-1080p.mp4")]),
]

SESSIONS = {
    "wayland": ["env", "GDK_BACKEND=wayland", str(BIN)],
    "x11": ["xvfb-run", "-a", "env", "GDK_BACKEND=x11", str(BIN)],
}

# Spalten, die in der Übersicht nicht als Zusatzspalte erscheinen.
BASE_KEYS = {
    "kind",
    "file",
    "load_ms",
    "first_tick_ms",
    "rss_mib",
    "gtk_version",
    "highlight",
    "language",
    "size_mib",
}


def run(cmd, timeout):
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    metrics = {}
    for line in proc.stdout.splitlines():
        if ": " in line:
            key, value = line.split(": ", 1)
            metrics[key.strip()] = value.strip()
    return proc.returncode, metrics, proc.stderr.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--only", help="nur Fälle mit diesem Präfix messen")
    parser.add_argument(
        "--json", type=Path, default=Path("/tmp/opencode/preview-metrics.json")
    )
    args = parser.parse_args()

    if not BIN.exists():
        sys.exit(f"{BIN} fehlt – bitte `cargo build --release` ausführen")

    cases = [c for c in CASES if not args.only or c[0].startswith(args.only)]
    results = {}

    for session, prefix in SESSIONS.items():
        results[session] = {}
        for label, case_args in cases:
            runs = []
            for _ in range(args.repeats):
                code, metrics, stderr = run(prefix + case_args, args.timeout)
                if code != 0 or "load_ms" not in metrics:
                    print(
                        f"FAIL {session}/{label}: exit={code} {stderr[:300]}",
                        file=sys.stderr,
                    )
                    metrics = {"error": stderr[:300] or f"exit {code}"}
                runs.append(metrics)
            results[session][label] = runs
            print(f"done {session}/{label}", file=sys.stderr)

    args.json.parent.mkdir(parents=True, exist_ok=True)
    args.json.write_text(json.dumps(results, indent=1))

    def med(runs, key):
        values = []
        for metrics in runs:
            try:
                values.append(float(metrics[key]))
            except (KeyError, ValueError):
                pass
        return statistics.median(values) if values else None

    def fmt(value):
        return f"{value:.1f}" if value is not None else "–"

    print("\n| Fall | load_ms | first_tick_ms | rss_mib | Zusatz |")
    print("|---|---:|---:|---:|---|")
    for label, _ in cases:
        for session in SESSIONS:
            runs = results[session][label]
            extra_keys = [key for key in runs[0] if key not in BASE_KEYS]
            extra = ", ".join(
                f"{key}={fmt(med(runs, key))}"
                if med(runs, key) is not None
                else f"{key}={runs[0].get(key)}"
                for key in extra_keys
            )
            print(
                f"| {session}/{label} | {fmt(med(runs, 'load_ms'))} "
                f"| {fmt(med(runs, 'first_tick_ms'))} "
                f"| {fmt(med(runs, 'rss_mib'))} | {extra} |"
            )

    print(f"\nRohdaten: {args.json}", file=sys.stderr)


if __name__ == "__main__":
    main()
