// Two versions of a small invoice for the Compare two PDFs page's shots (pages.mjs `pdfs`), written here so the
// screenshots need no binary fixtures. The new version changes one line item and the total on page 1; page 2 (the
// terms) is the same in both, so the shot shows a changed page and an unchanged one.

const page = (lines) =>
  lines
    .map(([x, y, size, text, bold]) => `BT /${bold ? 'F2' : 'F1'} ${size} Tf ${x} ${y} Td (${text}) Tj ET`)
    .join('\n')

const header = '0.24 0.35 0.85 rg 0 742 612 50 re f 1 g BT /F2 20 Tf 72 760 Td (Northwind Supplies) Tj ET 0 g\n'

function invoice({ item, total, receipt = false, box = '612 792', note = '' }) {
  const first =
    header +
    page([
      [72, 700, 16, 'Invoice INV-1042', true],
      [72, 680, 11, 'Issued 3 December 2026. Due 2 January 2027.'],
      [72, 640, 11, 'Item', true],
      [440, 640, 11, 'Amount', true],
      [72, 616, 11, 'Paper, A4, 20 boxes'],
      [440, 616, 11, '$180.00'],
      [72, 596, 11, item[0]],
      [440, 596, 11, item[1]],
      [72, 576, 11, 'Delivery'],
      [440, 576, 11, '$25.00'],
      [72, 540, 12, 'Total', true],
      [440, 540, 12, total, true],
    ]) +
    '\n0.6 G 72 560 m 540 560 l S'
  const second =
    header +
    page([
      [72, 700, 14, 'Terms', true],
      [72, 676, 11, 'Payment is due within 30 days of the invoice date.'],
      [72, 658, 11, 'Goods remain ours until they are paid for in full.'],
      [72, 640, 11, 'Questions: accounts@northwind.example'],
    ])
  const third =
    header +
    page([
      [72, 700, 14, 'Receipt', true],
      [72, 676, 11, 'Paid in full on 4 December 2026. Thank you.'],
    ])
  return pdf(receipt ? [first, second, third] : [first, second], box, note)
}

/** A PDF of the given page contents (`box`, US Letter unless given; Helvetica and Helvetica-Bold), with a correct
 * cross-reference table. `note`, a comment after the header, changes the bytes and nothing on the pages. */
function pdf(contents, box, note) {
  const objects = []
  const kids = contents.map((_, i) => `${5 + i * 2} 0 R`).join(' ')
  objects.push('<< /Type /Catalog /Pages 2 0 R >>')
  objects.push(`<< /Type /Pages /Kids [${kids}] /Count ${contents.length} >>`)
  objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>')
  objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>')
  contents.forEach((stream, i) => {
    objects.push(
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${box}] /Contents ${6 + i * 2} 0 R /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>`,
    )
    objects.push(`<< /Length ${Buffer.byteLength(stream)} >>\nstream\n${stream}\nendstream`)
  })
  let out = `%PDF-1.7\n${note}`
  const offsets = objects.map((body, i) => {
    const at = Buffer.byteLength(out)
    out += `${i + 1} 0 obj\n${body}\nendobj\n`
    return at
  })
  const xref = Buffer.byteLength(out)
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`
  out += offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out)
}

/** The files a shot can choose, by name: the invoice's two versions, the first saved again (other bytes, the same
 * pages) and on A4, the second with a receipt page, and a text file named like a PDF (the error).
 * `pdf` says whether it is one, so a shot comparing two waits for results and fails on the error instead. */
const V1 = { item: ['Toner, black, 2 cartridges', '$96.00'], total: '$301.00' }
const V2 = { item: ['Toner, black, 3 cartridges', '$144.00'], total: '$349.00' }
export const SAMPLE_PDFS = {
  'invoice-v1.pdf': { pdf: true, bytes: () => invoice(V1) },
  'invoice-v2.pdf': { pdf: true, bytes: () => invoice(V2) },
  'invoice-v1-resaved.pdf': { pdf: true, bytes: () => invoice({ ...V1, note: '% saved again\n' }) },
  'invoice-v1-a4.pdf': { pdf: true, bytes: () => invoice({ ...V1, box: '595 842' }) },
  'invoice-v2-receipt.pdf': { pdf: true, bytes: () => invoice({ ...V2, receipt: true }) },
  'notes.pdf': { pdf: false, bytes: () => Buffer.from('Meeting notes, 3 December: send the revised invoice.\n') },
}
