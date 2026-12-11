//! The guide's examples (examples/, shown in https://visualci.com/docs/gallery/rust/), run offline: the contract's
//! fleetlayer fixture stands in for the manifest, read from a file or served by a local HTTP server. Each page holds
//! exactly the crate's render of that manifest with the example's options, the stylesheet and script, and the hydrate
//! call; and a manifest that can't be read is an error.
#![cfg(all(feature = "askama", feature = "fetch"))]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

use visualci_gallery::{Error, Options, render};

#[allow(dead_code)]
#[path = "../examples/plain.rs"]
mod plain;

#[allow(dead_code)]
#[path = "../examples/askama_template.rs"]
mod askama_template;

#[allow(dead_code)]
#[path = "../examples/axum_app.rs"]
mod axum_app;

const CSS: &str =
    r#"<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.0/dist/gallery.css">"#;
const JS: &str =
    r#"<script src="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.0/dist/gallery.iife.js"></script>"#;
const HYDRATE: &str = r#"<script>document.querySelectorAll("[data-vg]").forEach(function (el) { VisualCIGallery.hydrate(el); });</script>"#;

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contract/fixtures/fleetlayer/manifest.json")
}

fn manifest() -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(manifest_path()).unwrap()).unwrap()
}

/// A local HTTP server that answers every request with `status` and `body`; its URL.
fn serve(status: &'static str, body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/g/acme/web/gallery.json", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            read_head(&mut stream);
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    url
}

fn read_head(stream: &mut TcpStream) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
        head.push(byte[0]);
    }
}

fn serve_manifest() -> String {
    serve("200 OK", std::fs::read_to_string(manifest_path()).unwrap())
}

/// The page holds the gallery for `options` exactly, with the stylesheet, the script and the hydrate call after it.
fn assert_page(html: &str, options: &Options) {
    let gallery = render(&manifest(), options).unwrap();
    let at = html.find(&gallery).unwrap_or_else(|| panic!("the gallery isn't in the page:\n{html}"));
    assert!(html[..at].contains(CSS), "no stylesheet before the gallery:\n{html}");
    let script = html[at..].find(JS).expect("the script after the gallery");
    assert!(html[at + script..].contains(HYDRATE), "no hydrate call after the script:\n{html}");
}

/// The text of each element whose opening tag has `marker`, in order (the markup is the contract's, one element per
/// match, with no tags inside the text).
fn texts<'a>(html: &'a str, marker: &str) -> Vec<&'a str> {
    html.match_indices(marker)
        .map(|(at, _)| {
            let text = &html[at + html[at..].find('>').unwrap() + 1..];
            &text[..text.find('<').unwrap()]
        })
        .collect()
}

/// The value of each `name="…"` attribute, in order.
fn attrs<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let marker = format!(r#" {name}=""#);
    html.match_indices(&marker)
        .map(|(at, _)| {
            let value = &html[at + marker.len()..];
            &value[..value.find('"').unwrap()]
        })
        .collect()
}

#[test]
fn plain_renders_the_page() {
    let html = plain::page(&serve_manifest()).unwrap();
    assert_page(&html, &Options::default());
}

#[test]
fn plain_fails_when_the_manifest_cant_be_read() {
    let url = serve("503 Service Unavailable", String::new());
    match plain::page(&url) {
        Err(Error::Fetch(m)) => assert_eq!(m, format!("The screenshots gallery couldn't read {url}: HTTP 503")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn askama_renders_the_page() {
    let html = askama_template::render_page(manifest_path().to_str().unwrap()).unwrap();
    assert_page(&html, &Options::default());
    assert!(html.contains("--vg-accent: #2563eb;"), "{html}");
}

#[test]
fn askama_fails_when_the_manifest_cant_be_read() {
    let e = askama_template::render_page("no-such-screenshots.json").unwrap_err();
    assert!(e.to_string().starts_with("couldn't read no-such-screenshots.json: "), "{e}");
}

/// GET `path` from the server at `addr`: its status line and body.
fn get(addr: std::net::SocketAddr, path: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().to_string(), body.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn axum_serves_the_pages_from_the_manifest_it_read_at_startup() {
    let url = serve_manifest();
    let galleries = tokio::task::spawn_blocking(move || axum_app::load(&url)).await.unwrap().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, axum_app::app(galleries)).await.unwrap() });

    let (status, page) = tokio::task::spawn_blocking(move || get(addr, "/screenshots/")).await.unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_page(&page, &axum_app::options());
    // What the example's options ask for, spelled out, so a misspelt key or group name fails here.
    assert!(page.contains(r#"<h1 class="vg-title">Screenshots</h1>"#), "heading_level(1)");
    assert_eq!(texts(&page, r#"role="tab""#), ["Web", "iPhone", "Mac approver"], "group_order");
    assert_eq!(texts(&page, r#"class="vg-group-title""#), ["In the browser", "The iPhone app", "The Mac approver"]);
    let web = &page[page.find(r#"id="vg-panel-web""#).unwrap()..page.find(r#"id="vg-panel-iphone""#).unwrap()];
    assert_eq!(attrs(web, "data-vg-screen")[..2], ["overview", "access"], "order");
    assert_eq!(texts(web, r#"class="vg-card-title""#)[0], "Overview");
    assert_eq!(texts(web, r#"class="vg-caption""#)[0], "Everything at a glance.");
    let mac = &page[page.find(r#"id="vg-panel-mac-approver""#).unwrap()..];
    let cards = attrs(mac, "data-vg-screen").len();
    assert!(cards > 0 && mac.matches(r#"data-vg-fit="contain""#).count() == cards, "Mac approver's fit");
    assert!(page.contains(r#"data-vg-theme-source="page""#), "theme_switch(false) follows the page");

    let (status, home) = tokio::task::spawn_blocking(move || get(addr, "/")).await.unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_page(&home, &axum_app::band_options());
    assert!(home.contains(r#"data-vg-layout="strip""#));
    assert!(home.contains(r#"<p class="vg-see-all"><a href="/screenshots/">See all screenshots</a></p>"#));
}

#[test]
fn axum_fails_to_start_when_the_manifest_cant_be_read() {
    let url = serve("404 Not Found", String::new());
    match axum_app::load(&url) {
        Err(Error::Fetch(m)) => assert_eq!(m, format!("The screenshots gallery couldn't read {url}: HTTP 404")),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("loaded"),
    }
}
