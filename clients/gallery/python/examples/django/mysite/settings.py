from pathlib import Path

BASE_DIR = Path(__file__).resolve().parent.parent

SECRET_KEY = "an example, not a secret"
DEBUG = True
ALLOWED_HOSTS = []
ROOT_URLCONF = "mysite.urls"

# region: installed-apps
INSTALLED_APPS = [
    "django.contrib.staticfiles",
    "visualci_gallery",  # its static/ folder holds the gallery's script and stylesheet
    "screenshots",
]
# endregion: installed-apps

TEMPLATES = [{"BACKEND": "django.template.backends.django.DjangoTemplates", "APP_DIRS": True}]
STATIC_URL = "static/"
STATIC_ROOT = BASE_DIR / "staticfiles"

# region: gallery-settings
# The project's gallery manifest, and where `manage.py fetch_gallery` saves a copy of it.
VISUALCI_GALLERY_URL = "https://app.visualci.com/g/acme/web/gallery.json"
VISUALCI_GALLERY_FILE = BASE_DIR / "gallery.json"
# endregion: gallery-settings
