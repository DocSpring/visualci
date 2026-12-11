declare module "virtual:visualci-gallery" {
  import type { Manifest } from "@visualci-com/gallery/render";
  const data: { manifests: Record<string, Manifest> };
  export default data;
}
