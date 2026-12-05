// Preloaded with `node --import` by the examples' tests, so the examples run offline with their real manifest URLs:
// a fetch of https://app.visualci.com/g/… answers with the file named in GALLERY_STUB_MANIFEST, or with the status in
// GALLERY_STUB_STATUS (such as 503) when that is set. Any other URL goes to the real fetch.
import { readFileSync } from "node:fs";

const real = globalThis.fetch;
globalThis.fetch = async (input, init) => {
  const url = String(input instanceof Request ? input.url : input);
  if (!url.startsWith("https://app.visualci.com/g/")) return real(input, init);
  const status = Number(process.env.GALLERY_STUB_STATUS || 200);
  if (status !== 200) return new Response("unavailable", { status });
  return new Response(readFileSync(process.env.GALLERY_STUB_MANIFEST), {
    headers: { "content-type": "application/json" },
  });
};
