# Office documents saved twice

For `office::fingerprint`'s tests (sc-12780). LibreOffice 26.8, as the renderer image pins it, exported
`crates/visualci-renderer/tests/fixtures/office/sources/deck.fodp` to PPTX and `letter.fodt` to ODT twice, a few
seconds apart:

```sh
soffice --headless --convert-to pptx --outdir once sources/deck.fodp     # then again into another folder; letter.fodt to odt
```

- `deck-saved-once.pptx` and `deck-saved-again.pptx` differ only in the `id` of the slide-number field
  (`<a:fld id="{…}" type="slidenum">`) in the slide master and both layouts.
- `letter-saved-once.odt` and `letter-saved-again.odt` differ only in `Rsid` and `RsidRoot` in `settings.xml`.
