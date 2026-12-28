#!/usr/bin/env python3
# Turns the macOS app's engine icons into vector drawables. The Windows script reads the same files, so its reader is
# used here: every shape becomes absolute commands in one square box.

import importlib.util
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "android" / "app" / "src" / "main" / "res" / "drawable"
SIZE = 24


def reader():
    path = ROOT / "windows" / "scripts" / "engine-glyphs.py"
    spec = importlib.util.spec_from_file_location("engine_glyphs", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    module.BOX = float(SIZE)
    return module


def compact(data):
    """Two decimals are finer than a pixel at any size the app draws."""
    rounded = re.sub(r"-?\d+\.\d+", lambda number: f"{float(number[0]):.2f}".rstrip("0").rstrip("."), data)
    return re.sub(r"\s*([A-Z])\s*", r"\1", rounded)


def main():
    glyphs = reader()
    for engine, asset in glyphs.ENGINES.items():
        svg = glyphs.ASSETS / f"{asset}-icon.imageset" / f"{asset}.svg"
        data = glyphs.glyph(svg).removeprefix("F1 ")
        (OUT / f"ic_engine_{engine}.xml").write_text(
            "<!-- Written by android/scripts/engine-icons.py. Do not edit. -->\n"
            '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
            '    xmlns:tools="http://schemas.android.com/tools"\n'
            f'    android:width="{SIZE}dp"\n'
            f'    android:height="{SIZE}dp"\n'
            f'    android:viewportWidth="{SIZE}"\n'
            f'    android:viewportHeight="{SIZE}">\n'
            "  <path\n"
            '      android:fillColor="@android:color/white"\n'
            f'      android:pathData="{compact(data)}"\n'
            # The engines' own logos are this detailed. Android draws each once and keeps the bitmap.
            '      tools:ignore="VectorPath"/>\n'
            "</vector>\n",
            encoding="utf-8",
        )
    print(f"wrote {len(glyphs.ENGINES)} icons to {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    sys.exit(main())
