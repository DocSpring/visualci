//! The command-line arguments that draw a PDF's pages as PNGs, shared by the renderer (crates/visualci-renderer) and
//! `visualci render`, so a page drawn on a laptop with the same engine, version and dpi matches the server's pixel for
//! pixel. Both engines write `page-<n>.png` (from 1) into the output folder.

use std::path::Path;

/// MuPDF's `mutool draw` arguments (the program is `mutool`).
pub fn mutool(dpi: u32, out_dir: &Path, pdf: &Path) -> Vec<String> {
    vec![
        "draw".into(),
        "-q".into(),
        "-r".into(),
        dpi.to_string(),
        "-o".into(),
        out_dir.join("page-%d.png").display().to_string(),
        pdf.display().to_string(),
    ]
}

/// The arguments after VisualCI's PDFBox command (`pdfbox-render`, the renderer image's `VisualciRender`): `pdfbox
/// render`'s, the command DocSpring's acceptance tests have always used, so baselines carry over.
pub fn pdfbox(dpi: u32, out_dir: &Path, pdf: &Path) -> Vec<String> {
    let mut args: Vec<String> =
        ["-format", "png", "-dpi", &dpi.to_string(), "-quality", "0.9", "-outputPrefix"].map(str::to_string).to_vec();
    args.push(out_dir.join("page").display().to_string());
    args.push("--input".into());
    args.push(pdf.display().to_string());
    args
}

/// The page number of an engine's output file (`page-3.png` is 3), or `None` for any other file.
pub fn page_number(file: &Path) -> Option<u32> {
    file.file_stem()?.to_str()?.strip_prefix("page-")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments are part of every render's pixels: a change here is a change to the server's renders too.
    #[test]
    fn each_engine_draws_page_n_png_into_the_folder() {
        let (out, pdf) = (Path::new("/w/pages"), Path::new("/w/source.pdf"));
        assert_eq!(mutool(140, out, pdf).join(" "), "draw -q -r 140 -o /w/pages/page-%d.png /w/source.pdf");
        assert_eq!(
            pdfbox(72, out, pdf).join(" "),
            "-format png -dpi 72 -quality 0.9 -outputPrefix /w/pages/page --input /w/source.pdf"
        );
        assert_eq!(page_number(Path::new("/w/pages/page-12.png")), Some(12));
        assert_eq!(page_number(Path::new("/w/pages/cover.png")), None);
    }
}
