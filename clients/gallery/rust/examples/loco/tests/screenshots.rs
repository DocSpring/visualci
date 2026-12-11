//! The guide's Loco app, booted the way `cargo loco start` boots it, offline: the contract's fleetlayer fixture stands
//! in for the manifest, served by a local HTTP server. The page holds exactly the crate's render of it, with the
//! stylesheet, the script and the hydrate call; and when the manifest can't be read, the app doesn't boot.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

use loco_rs::app::Hooks;
use loco_rs::boot::{BootResult, StartMode};
use loco_rs::environment::Environment;
use loco_screenshots::app::App;
use visualci_gallery::{Options, render};

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../contract/fixtures/fleetlayer/manifest.json")
}

/// A local HTTP server that answers every request with `status` and `body`; its URL.
fn serve(status: &'static str, body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/g/acme/web/gallery.json", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    url
}

/// The app booted with config/test.yaml and the `settings:` of config/development.yaml, the guide's, with only the
/// manifest's URL moved to `url`. A misspelt setting in development.yaml fails here.
async fn boot(url: &str) -> loco_rs::Result<BootResult> {
    let mut settings =
        App::load_config(&Environment::Development).await?.settings.expect("development.yaml's settings");
    assert_eq!(
        settings["gallery_manifest"], "https://app.visualci.com/g/acme/web/gallery.json",
        "development.yaml's settings"
    );
    settings["gallery_manifest"] = url.into();
    let mut config = App::load_config(&Environment::Test).await?;
    config.settings = Some(settings);
    App::boot(StartMode::ServerOnly, &Environment::Test, config).await
}

fn get(addr: SocketAddr, path: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().to_string(), body.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_the_screenshots_page() {
    let url = serve("200 OK", std::fs::read_to_string(manifest_path()).unwrap());
    let router = boot(&url).await.unwrap().router.expect("a server");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let (status, html) = tokio::task::spawn_blocking(move || get(addr, "/screenshots")).await.unwrap();
    assert_eq!(status, "HTTP/1.1 200 OK", "{html}");
    let manifest = serde_json::from_str(&std::fs::read_to_string(manifest_path()).unwrap()).unwrap();
    let gallery = render(&manifest, &Options::default().heading_level(1)).unwrap();
    let at = html.find(&gallery).unwrap_or_else(|| panic!("the gallery isn't in the page:\n{html}"));
    assert!(html[..at].contains(
        r#"<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.1/dist/gallery.css">"#
    ));
    assert!(html[at..].contains(concat!(
        r#"<script src="https://cdn.jsdelivr.net/npm/@visualci-com/gallery@0.11.1/dist/gallery.iife.js"></script>"#,
        "\n",
        r#"<script>document.querySelectorAll("[data-vg]").forEach(function (el) { VisualCIGallery.hydrate(el); });</script>"#,
    )));
}

#[tokio::test(flavor = "multi_thread")]
async fn doesnt_boot_when_the_manifest_cant_be_read() {
    let url = serve("500 Internal Server Error", String::new());
    let error = boot(&url).await.err().expect("the boot fails");
    assert!(error.to_string().contains(&format!("The screenshots gallery couldn't read {url}: HTTP 500")), "{error}");
}
