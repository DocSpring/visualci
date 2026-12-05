import json
from pathlib import Path

import visualci_gallery
from django.conf import settings
from django.shortcuts import render
from django.utils.safestring import mark_safe

# region: options
GALLERY_OPTIONS = {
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


def screenshots(request):
    manifest = json.loads(Path(settings.VISUALCI_GALLERY_FILE).read_text(encoding="utf-8"))
    gallery = visualci_gallery.render(manifest, **GALLERY_OPTIONS)
    return render(request, "screenshots/index.html", {"gallery": mark_safe(gallery)})
