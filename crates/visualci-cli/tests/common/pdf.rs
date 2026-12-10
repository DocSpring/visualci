//! PDFs in the CLI's tests without MuPDF: a fake `mutool` on PATH draws a "PDF" whose lines name its pages' images.

use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// A fake `mutool`: `-v` prints a version; `draw` copies each image the "PDF" names on a `%page <path>` line to
/// `page-<n>.png` where `-o` says, and logs its arguments as a line to `$FAKE_LOG`.
pub fn fake_mutool(bin: &Path) {
    let script = r#"#!/bin/sh
if [ "$1" = "-v" ]; then echo "mutool version 9.9.9" >&2; exit 0; fi
prev=""; for a in "$@"; do [ "$prev" = "-o" ] && dir=$(dirname "$a"); prev="$a"; last="$a"; done
[ -n "$FAKE_LOG" ] && echo "$*" >> "$FAKE_LOG"
n=0; while IFS= read -r line; do case "$line" in "%page "*) n=$((n+1)); cp "${line#%page }" "$dir/page-$n.png";; esac; done < "$last"
"#;
    let mut file =
        std::fs::OpenOptions::new().create_new(true).write(true).mode(0o755).open(bin.join("mutool")).unwrap();
    std::io::Write::write_all(&mut file, script.as_bytes()).unwrap();
}

/// A PDF with a letter-size page for each of these images, which the fake mutool draws as those images: a real PDF
/// (PDF readers find its pages), naming each page's image on a `%page <path>` comment line.
pub fn pdf(path: &Path, pages: &[&Path]) {
    let mut out = String::from("%PDF-1.4\n");
    for p in pages {
        out.push_str(&format!("%page {}\n", p.display()));
    }
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", i + 3)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()),
    ];
    objects.extend(pages.iter().map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_string()));
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}
