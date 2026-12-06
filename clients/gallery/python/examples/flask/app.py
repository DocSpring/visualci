# region: setup
import json
from pathlib import Path

import click
import visualci_gallery
from flask import Blueprint, Flask, render_template
from markupsafe import Markup

app = Flask(__name__)

# The project's gallery manifest, and where `flask fetch-gallery` saves a copy of it.
app.config["VISUALCI_GALLERY_URL"] = "https://app.visualci.com/g/acme/web/gallery.json"
app.config["VISUALCI_GALLERY_FILE"] = Path(app.root_path) / "gallery.json"
# endregion: setup

# region: static
# The package's script and stylesheet, at /gallery/visualci_gallery/visualci_gallery.js and .css.
gallery_static = Blueprint(
    "visualci_gallery", __name__, static_folder=visualci_gallery.static_dir(), static_url_path="/gallery"
)
app.register_blueprint(gallery_static)
# endregion: static

# region: options
SCREENSHOTS = {
    "title": None,  # the page has its own <h1>
    "screens": {
        "overview": {"title": "Overview", "caption": "What needs you, every machine with its sessions, and the newest events."},
        "access": {"title": "Access", "caption": "Requests waiting for your approval."},
        "pages-edit-preview": {"title": "The preview"},
        "ios/sessions": {"title": "Sessions", "caption": "Every session on every machine."},
    },
    "order": ["overview", "access", "ios/sessions", "ios/approval"],
    "groups": {"Mac approver": {"size": "desktop", "fit": "contain"}},
}
# endregion: options

# region: band
# One row of screenshots on the homepage, linking to the full page.
BAND = {
    "layout": "strip",
    "title": None,
    "order": ["overview", "access"],
    "credit": False,
    "see_all": {"href": "/screenshots/"},
}
# endregion: band


# region: routes
def gallery(options):
    manifest = json.loads(Path(app.config["VISUALCI_GALLERY_FILE"]).read_text(encoding="utf-8"))
    return Markup(visualci_gallery.render(manifest, **options))


@app.route("/")
def home():
    return render_template("home.html", gallery=gallery(BAND))


@app.route("/screenshots/")
def screenshots():
    return render_template("screenshots.html", gallery=gallery(SCREENSHOTS))
# endregion: routes


# region: fetch
@app.cli.command("fetch-gallery")
def fetch_gallery():
    """Saves the VisualCI gallery manifest. Run it on every deploy."""
    try:
        manifest = visualci_gallery.fetch(app.config["VISUALCI_GALLERY_URL"])
        # Fails the deploy now, not a request later, when the manifest has nothing to show.
        for options in (SCREENSHOTS, BAND):
            visualci_gallery.render(manifest, **options)
    except visualci_gallery.GalleryError as e:
        raise click.ClickException(str(e)) from e
    Path(app.config["VISUALCI_GALLERY_FILE"]).write_text(json.dumps(manifest), encoding="utf-8")
# endregion: fetch
