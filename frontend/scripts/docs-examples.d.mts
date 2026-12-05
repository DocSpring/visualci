export interface DocsBlock {
  page: string
  line: number
  lang: string
  code: string
  example?: string
}
/** A file, or one region of it, without its region marker lines. */
export function exampleText(file: string, region?: string): string
/** Every fenced block of every docs page. */
export function docsBlocks(): DocsBlock[]
