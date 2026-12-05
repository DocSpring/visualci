import json
from pathlib import Path

import visualci_gallery
from django.conf import settings
from django.core.management.base import BaseCommand, CommandError

from screenshots.views import GALLERY_OPTIONS


class Command(BaseCommand):
    help = "Saves the VisualCI gallery manifest for the screenshots page. Run it on every deploy."

    def handle(self, *args, **options):
        try:
            manifest = visualci_gallery.fetch(settings.VISUALCI_GALLERY_URL)
            # Fails the deploy now, not a request later, when the manifest has nothing to show.
            visualci_gallery.render(manifest, **GALLERY_OPTIONS)
        except visualci_gallery.GalleryError as e:
            raise CommandError(str(e)) from e
        Path(settings.VISUALCI_GALLERY_FILE).write_text(json.dumps(manifest), encoding="utf-8")
