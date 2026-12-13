# Office fixtures

Office documents for `scripts/ci/renderer-fixtures.sh` (sc-12360). Each was written by the renderer image's own
LibreOffice from the flat OpenDocument file of the same name in `sources/`:

```sh
soffice --headless --convert-to docx --outdir . sources/letter.fodt   # and odt; sheet.fods to xlsx and ods; deck.fodp to pptx and odp
```

- `letter`: two pages of text, with a page break.
- `sheet`: one sheet of a small table.
- `deck`: two slides.
- `links_to_local_files.odt`: two sections linked to local files (`/proc/1/environ`, which holds the renderer's
  token, and `/etc/hostname`), in a document that asks for its links to be updated. Its pages must show the
  placeholders, never the files.
- `external_image.docx` and `external_image.odt`: an image linked from `http://listener:47123/`, a server the
  fixture script starts. The script checks the server gets no request. Both were written from
  `sources/external_image.fodt` with no network, so nothing was fetched.
- `not_office.zip`: a ZIP archive with a text file in it, which no Office format is.
