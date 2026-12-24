"""Rebuild Archive Manager's private GTK toolbar artwork from source SVGs.

Maintainer-only: rsvg-convert and glib-compile-resources must be on PATH.
Runtime/build consumers need neither tool nor an SVG loader. Every rendition
is rasterized from the source at its physical size, never from another PNG.
"""
from argparse import ArgumentParser
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET

HERE = Path(__file__).resolve().parent
SIZES = (32, 36, 40, 48)
NAMES = ("add", "comment", "extract", "find", "info", "preview", "remove",
         "repair", "sfx", "test", "wizard")


def generate(output: Path) -> None:
    with TemporaryDirectory() as work:
        root = Path(work)
        bundle = ET.Element("gresources")
        resources = ET.SubElement(
            bundle, "gresource", prefix="/org/mosaic/Archive/artwork"
        )
        for stem in NAMES:
            source = HERE / f"{stem}.svg"
            name = f"mosaic-archive-{stem}.png"
            for logical in SIZES:
                for scale in (1, 2):
                    px = logical * scale
                    raster = f"{stem}-{px}.png"
                    if not (root / raster).exists():
                        run(["rsvg-convert", "-w", str(px), "-h", str(px), "-o",
                             str(root / raster), str(source)], check=True)
                    directory = f"{logical}x{logical}" + ("@2" if scale == 2 else "")
                    ET.SubElement(
                        resources, "file", alias=f"{directory}/actions/{name}"
                    ).text = raster
            # Unthemed fallback when the host lacks a hicolor theme index.
            ET.SubElement(resources, "file", alias=name).text = f"{stem}-48.png"
        manifest = root / "artwork.xml"
        ET.ElementTree(bundle).write(manifest, encoding="utf-8")
        run(["glib-compile-resources", str(manifest), "--sourcedir", str(root),
             "--target", str(output)], check=True)


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=HERE / "artwork.gresource")
    generate(parser.parse_args().output.resolve())
