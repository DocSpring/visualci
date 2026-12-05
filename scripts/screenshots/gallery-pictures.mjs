// The made-up screenshots the gallery's own shots show (gallery.mjs, gallery-frameworks.mjs), served for every
// https://app.visualci.com/g/… image URL, so the shots need no network and come out the same every run.

/** A made-up screenshot for a gallery URL, at the size its fixture's manifest gives: dark or light from the name, the
 * screen's name written on it. */
export function picture(url, sizes) {
  const name = decodeURIComponent(new URL(url).pathname.split('/').slice(4).join('/')).replace(/\.[a-z]+$/, '')
  const dark = /-dark(-|$)|\/\d+-dark/.test(name)
  const [w, h] = sizes.get(url) ?? [1440, 900]
  const bg = dark ? '#16181d' : '#f6f7f9'
  const panel = dark ? '#23262d' : '#ffffff'
  const ink = dark ? '#e6e8ec' : '#1d2129'
  const accent = dark ? '#7aa2ff' : '#2f5bd3'
  const s = w / 390
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<rect width="${w}" height="${h}" fill="${bg}"/>
<rect x="0" y="0" width="${w}" height="${16 * s}" fill="${panel}"/>
<rect x="${12 * s}" y="${5 * s}" width="${40 * s}" height="${6 * s}" rx="${3 * s}" fill="${accent}"/>
<rect x="${12 * s}" y="${28 * s}" width="${w - 24 * s}" height="${h * 0.4}" rx="${6 * s}" fill="${panel}"/>
<rect x="${24 * s}" y="${44 * s}" width="${w * 0.4}" height="${8 * s}" rx="${4 * s}" fill="${accent}"/>
<text x="${24 * s}" y="${80 * s}" font-family="DejaVu Sans, sans-serif" font-size="${14 * s}" fill="${ink}">${name}</text>
</svg>`
}

/** Serves picture() for every gallery image URL in a Playwright browser context. */
export function routePictures(ctx, sizes) {
  return ctx.route('https://app.visualci.com/g/**', (route) =>
    route.fulfill({ status: 200, contentType: 'image/svg+xml', body: picture(route.request().url(), sizes) }),
  )
}
