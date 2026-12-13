//! `visualci-renderer draw`: a local PDF (or Office document) drawn the way a render would draw it, with no API (CI's
//! renderer fixtures).

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::json;

use super::{Config, RENDER_TIMEOUT, draw, failure_body, is_permanent};

/// `visualci-renderer draw <pdf> [--engine E] [--dpi N] [--layout]`: draw a local PDF as a render would and print the outcome as
/// JSON: `{"pages": [{"width", "height", "layout", "text"}...], "warnings": [...]}` (with `"encrypted": true` and no pages for an encrypted
/// PDF it can't open, `"empty": true` and no pages for a PDF that has none), or `{"error", "permanent"}` (and exit 1).
pub(crate) async fn draw_local(args: &[String]) -> Result<()> {
    let (mut pdf, mut engine, mut dpi, mut text_layout) = (None, "pdfbox".to_string(), 72u32, false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--engine" => engine = it.next().context("--engine needs a value")?.clone(),
            "--dpi" => dpi = it.next().context("--dpi needs a value")?.parse()?,
            "--layout" => text_layout = true,
            other => pdf = Some(PathBuf::from(other)),
        }
    }
    let pdf = pdf.context("usage: visualci-renderer draw <pdf> [--engine pdfbox|mutool] [--dpi N] [--layout]")?;
    let config = Config {
        api_url: String::new(),
        token: String::new(),
        version: String::new(),
        pdfbox_cmd: std::env::var("PDFBOX_CMD")
            .unwrap_or_else(|_| "pdfbox-render".to_string())
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        heartbeat_file: None,
        once: true,
    };
    let bytes = tokio::fs::read(&pdf).await.with_context(|| format!("reading {}", pdf.display()))?;
    let dir = tempfile::tempdir()?;
    let started = std::time::Instant::now();
    let result =
        tokio::time::timeout(RENDER_TIMEOUT, draw(&config, &engine, dpi, text_layout, &bytes, dir.path())).await;
    let seconds = started.elapsed().as_secs_f64();
    let (body, ok) = match result {
        Ok(Ok(drawn)) => {
            let pages: Vec<_> = drawn
                .pages
                .iter()
                .map(|p| json!({ "width": p.width, "height": p.height, "layout": p.layout, "text": p.text }))
                .collect();
            let mut body = json!({ "pages": pages, "warnings": drawn.warnings, "seconds": seconds });
            if drawn.encrypted {
                body["encrypted"] = json!(true);
                body["structure"] = json!(drawn.structure);
            }
            if drawn.empty {
                body["empty"] = json!(true);
            }
            (body, true)
        }
        Ok(Err(e)) => {
            let mut body = failure_body(&e);
            body["permanent"] = json!(is_permanent(&e));
            body["seconds"] = json!(seconds);
            (body, false)
        }
        Err(_) => (json!({ "error": "timed out", "permanent": false, "seconds": seconds }), false),
    };
    println!("{}", serde_json::to_string(&body)?);
    if !ok {
        std::process::exit(1);
    }
    Ok(())
}
