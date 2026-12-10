//! Each PDF engine's command line: visualci-core's arguments ([`render_args`]), the ones `visualci render` uses too.

use std::path::Path;

use anyhow::{Result, anyhow, bail};
use visualci_core::render_args;

use crate::Config;

/// The engine's program and arguments, drawing `pdf` into `out` as `page-<n>.png`: visualci-core's, as `visualci render`
/// builds them.
pub(crate) fn engine_command(
    config: &Config,
    engine_name: &str,
    dpi: u32,
    out: &Path,
    pdf: &Path,
) -> Result<(String, Vec<String>)> {
    Ok(match engine_name {
        // VisualCI's PDFBox command with its failures classified and forms whose appearances can't be refreshed drawn
        // anyway; the arguments are visualci-core's, shared with `visualci render`.
        "pdfbox" => {
            let (program, rest) = config.pdfbox_cmd.split_first().ok_or_else(|| anyhow!("PDFBOX_CMD is empty"))?;
            let mut args = rest.to_vec();
            args.extend(render_args::pdfbox(dpi, out, pdf));
            (program.clone(), args)
        }
        "mutool" => ("mutool".to_string(), render_args::mutool(dpi, out, pdf)),
        // The server's or this image's configuration, not the PDF: another renderer may know it.
        other => bail!("unknown renderer engine {other}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(pdfbox_cmd: &[&str]) -> Config {
        Config {
            api_url: String::new(),
            token: String::new(),
            version: String::new(),
            pdfbox_cmd: pdfbox_cmd.iter().map(|s| (*s).to_string()).collect(),
            heartbeat_file: None,
            once: true,
        }
    }

    #[test]
    fn draws_with_the_arguments_visualci_render_uses() {
        // `visualci render` builds its command from the same visualci-core functions (its own test checks that side).
        let (out, pdf) = (Path::new("/w/pages"), Path::new("/w/source.pdf"));
        let (program, args) = engine_command(&config(&["pdfbox-render"]), "mutool", 140, out, pdf).unwrap();
        assert_eq!(
            (program.as_str(), args.join(" ")),
            ("mutool", "draw -q -r 140 -o /w/pages/page-%d.png /w/source.pdf".into())
        );
        assert_eq!(args, render_args::mutool(140, out, pdf));
        let (program, args) = engine_command(&config(&["java", "VisualciRender"]), "pdfbox", 140, out, pdf).unwrap();
        assert_eq!(program, "java");
        assert_eq!(args[0], "VisualciRender");
        assert_eq!(args[1..], render_args::pdfbox(140, out, pdf));
    }
}
