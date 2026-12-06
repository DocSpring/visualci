"""Builds the static site into site/: python build.py. Exits non-zero, writing nothing, when the gallery's manifest
can't be read or has nothing to show."""

import argparse
import shutil
import sys
from pathlib import Path

import visualci_gallery
from jinja2 import Environment, FileSystemLoader, select_autoescape
from markupsafe import Markup

HERE = Path(__file__).resolve().parent
MANIFEST = "https://app.visualci.com/g/acme/web/gallery.json"

# region: options
# No heading (the page has one), and no Light and Dark buttons: the gallery follows <html data-theme>.
GALLERY_OPTIONS = {"title": None, "theme_switch": False}
# endregion: options


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", default=MANIFEST)
    parser.add_argument("--out", type=Path, default=HERE / "site")
    args = parser.parse_args()

    # region: gallery
    try:
        gallery = visualci_gallery.render(visualci_gallery.fetch(args.manifest), **GALLERY_OPTIONS)
    except visualci_gallery.GalleryError as e:
        sys.exit(f"build failed: {e}")
    # endregion: gallery

    env = Environment(loader=FileSystemLoader(HERE / "templates"), autoescape=select_autoescape())
    page = env.get_template("index.html").render(gallery=Markup(gallery))

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "index.html").write_text(page, encoding="utf-8")
    # region: static
    # The package's script and stylesheet, next to the page.
    shutil.copytree(visualci_gallery.static_dir(), args.out, dirs_exist_ok=True)
    # endregion: static


if __name__ == "__main__":
    main()
