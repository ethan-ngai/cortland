#!/usr/bin/env python3
"""Export Cortland's native icons from the canonical SVG on macOS."""

import struct
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "apps/cortland-desktop"
MARK = ROOT / "crates/cortland-ui/assets/brand/cortland-mark.svg"
ICONSET_SIZES = (16, 32, 128, 256, 512)
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)


def render_icons(directory):
    source = MARK.read_text()
    sizes = sorted(set(ICO_SIZES) | set(ICONSET_SIZES) | {2 * s for s in ICONSET_SIZES})
    for size in sizes:
        svg = directory / "mark.svg"
        svg.write_text(
            source.replace("<svg ", f'<svg width="{size}" height="{size}" ', 1)
        )
        subprocess.run(
            ["sips", "-s", "format", "png", svg, "--out", directory / f"{size}.png"],
            check=True,
            stdout=subprocess.DEVNULL,
        )


def write_ico(directory):
    # A zero width or height byte encodes 256 pixels in an ICO directory entry.
    header = bytearray(struct.pack("<HHH", 0, 1, len(ICO_SIZES)))
    images = bytearray()
    offset = len(header) + 16 * len(ICO_SIZES)
    for size in ICO_SIZES:
        png = (directory / f"{size}.png").read_bytes()
        header.extend(
            struct.pack(
                "<BBBBHHII", size % 256, size % 256, 0, 0,
                1, 32, len(png), offset + len(images),
            )
        )
        images.extend(png)
    (APP / "windows/Cortland.ico").write_bytes(header + images)


def compile_glass_icon(directory):
    metadata = APP / "macos"
    icon = metadata / "Cortland.icon"
    (icon / "Assets/Ribbon.png").write_bytes((directory / "1024.png").read_bytes())
    compiled = directory / "compiled"
    compiled.mkdir()
    subprocess.run(
        [
            "xcrun", "actool", icon,
            "--compile", compiled,
            "--app-icon", icon.stem,
            "--platform", "macosx",
            "--minimum-deployment-target", "12.0",
            "--output-partial-info-plist", compiled / "partial.plist",
        ],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    # Keep the transparent ICNS for systems without the glass rendition.
    (metadata / "Assets.car").write_bytes((compiled / "Assets.car").read_bytes())


def main():
    with tempfile.TemporaryDirectory() as temporary:
        directory = Path(temporary)
        render_icons(directory)
        iconset = directory / "Cortland.iconset"
        iconset.mkdir()
        for size in ICONSET_SIZES:
            for scale, suffix in ((1, ""), (2, "@2x")):
                (iconset / f"icon_{size}x{size}{suffix}.png").write_bytes(
                    (directory / f"{size * scale}.png").read_bytes()
                )
        subprocess.run(
            ["iconutil", "-c", "icns", iconset, "-o", APP / "macos/Cortland.icns"],
            check=True,
        )
        write_ico(directory)
        (APP / "linux/cortland.png").write_bytes((directory / "128.png").read_bytes())
        compile_glass_icon(directory)


if __name__ == "__main__":
    main()
