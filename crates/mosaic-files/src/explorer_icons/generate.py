"""Rebuild Files' private, size-aware GTK icon resource from its original SVGs.

Maintainer-only: needs rsvg-convert and glib-compile-resources on PATH.
No SVG loader, external assets or generation tools are needed to run or build Files.
"""
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET

HERE = Path(__file__).resolve().parent
SIZES = (16, 22, 24, 32, 48, 64, 96, 128)
if __name__ == "__main__":
    with TemporaryDirectory() as work:
        root = Path(work)
        bundle = ET.Element("gresources")
        resources = ET.SubElement(bundle, "gresource", prefix="/org/mosaic/Files/artwork")
        for svg in sorted(HERE.glob("*.svg")):
            name = "mosaic-files-" + svg.stem + ".png"
            optical = HERE / "optical-22" / svg.name
            for logical in SIZES:
                for scale in (1, 2):
                    px = logical * scale
                    # At both scales, the row uses the same hinted 22px drawing.
                    hinted = logical == 22 and optical.is_file()
                    source = optical if hinted else svg
                    raster = f"{svg.stem}-{'row-' if hinted else ''}{px}.png"
                    if not (root / raster).exists():
                        run(["rsvg-convert", "-w", str(px), "-h", str(px),
                             "-o", str(root / raster), str(source)], check=True)
                    directory = f"{logical}x{logical}" + ("@2" if scale == 2 else "")
                    ET.SubElement(resources, "file", alias=f"{directory}/places/{name}").text = raster
            # GTK's unthemed fallback if the host lacks a hicolor index.
            ET.SubElement(resources, "file", alias=name).text = f"{svg.stem}-48.png"
        manifest = root / "artwork.xml"
        ET.ElementTree(bundle).write(manifest, encoding="utf-8")
        run(["glib-compile-resources", str(manifest), "--sourcedir", str(root),
             "--target", str(HERE / "artwork.gresource")], check=True)
