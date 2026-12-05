/** @type {import("next").NextConfig} */
export default {
  // The example's tests build a second copy (with the manifest unreadable) beside the first.
  distDir: process.env.NEXT_DIST_DIR || ".next",
};
