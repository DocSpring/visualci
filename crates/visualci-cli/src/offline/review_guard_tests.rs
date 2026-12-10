use axum::body::Body;
use axum::http::Request as HttpRequest;

use super::*;

const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn guard() -> Guard {
    Guard { port: 4417, token: TOKEN.into() }
}

fn request(method: &str, uri: &str, headers: &[(&str, &str)]) -> Request {
    let mut builder = HttpRequest::builder().method(method).uri(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    builder.body(Body::empty()).unwrap()
}

fn status(r: Option<Response>) -> Option<u16> {
    r.map(|r| r.status().as_u16())
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

#[test]
fn only_this_servers_host() {
    let g = guard();
    let auth = bearer();
    for host in ["127.0.0.1:4417", "localhost:4417"] {
        let r = g.refuse(&request("GET", "/api/ui/me", &[("host", host), ("authorization", &auth)]));
        assert_eq!(status(r), None);
    }
    for host in ["evil.example:4417", "127.0.0.1:4418", "127.0.0.1", "localhost.evil.example:4417", ""] {
        let r = g.refuse(&request("GET", "/api/ui/me", &[("host", host), ("authorization", &auth)]));
        assert_eq!(status(r), Some(421), "{host}");
        assert_eq!(status(g.refuse(&request("GET", "/", &[("host", host)]))), Some(421), "the page too: {host}");
    }
    assert_eq!(status(g.refuse(&request("GET", "/", &[]))), Some(421), "no Host at all");
}

#[test]
fn the_page_is_open_and_the_api_needs_the_token_in_a_header() {
    let g = guard();
    let host = ("host", "127.0.0.1:4417");
    for open in ["/", "/local/p/builds/1", "/assets/local-abc.js", "/favicon.svg"] {
        assert_eq!(status(g.refuse(&request("GET", open, &[host]))), None, "{open} holds no data");
    }
    assert_eq!(status(g.refuse(&request("GET", "/api/ui/me", &[host]))), Some(401));
    assert_eq!(status(g.refuse(&request("GET", "/api/local/info", &[host]))), Some(401));
    for wrong in ["Bearer nope", &format!("Bearer {}", &TOKEN[..63]), &format!("Basic {TOKEN}"), TOKEN] {
        let r = g.refuse(&request("GET", "/api/ui/me", &[host, ("authorization", wrong)]));
        assert_eq!(status(r), Some(401), "{wrong}");
    }
    // The token in a query or a cookie is no use: the link carries it in the fragment, which no browser sends.
    let r = g.refuse(&request("GET", &format!("/api/ui/me?t={TOKEN}"), &[host, ("cookie", &format!("t={TOKEN}"))]));
    assert_eq!(status(r), Some(401));
    assert_eq!(status(g.refuse(&request("GET", "/api/ui/me", &[host, ("authorization", &bearer())]))), None);
}

#[test]
fn an_image_needs_its_own_signature() {
    let g = guard();
    let host = ("host", "127.0.0.1:4417");
    let path = format!("{IMAGES}0123456789abcdef/0/head");
    let url = signed(TOKEN, &path);
    assert!(url.starts_with(&format!("{path}?s=")));
    assert_eq!(status(g.refuse(&request("GET", &url, &[host]))), None);
    assert_eq!(status(g.refuse(&request("GET", &path, &[host]))), Some(401), "unsigned");
    let other = format!("{IMAGES}0123456789abcdef/0/base");
    let borrowed = format!("{other}?s={}", sign(TOKEN, &path));
    assert_eq!(status(g.refuse(&request("GET", &borrowed, &[host]))), Some(401), "another image's signature");
    let forged = signed(&"b".repeat(64), &path);
    assert_eq!(status(g.refuse(&request("GET", &forged, &[host]))), Some(401), "another server's token");
    let elsewhere = format!("/api/ui/me?s={}", sign(TOKEN, "/api/ui/me"));
    assert_eq!(status(g.refuse(&request("GET", &elsewhere, &[host]))), Some(401), "only images take signatures");
    assert_eq!(status(g.refuse(&request("POST", &url, &[host]))), Some(401), "only to GET");
}

#[test]
fn changes_need_this_origin() {
    let g = guard();
    let (host, auth) = (("host", "127.0.0.1:4417"), bearer());
    let post = |extra: &[(&str, &str)]| {
        let mut h = vec![host, ("authorization", auth.as_str())];
        h.extend_from_slice(extra);
        status(g.refuse(&request("POST", "/api/ui/orgs/local/projects/p/builds/1/review", &h)))
    };
    assert_eq!(post(&[]), None);
    assert_eq!(post(&[("origin", "http://127.0.0.1:4417")]), None);
    assert_eq!(post(&[("origin", "http://localhost:4417")]), None);
    assert_eq!(post(&[("origin", "https://evil.example")]), Some(403));
    assert_eq!(post(&[("origin", "http://127.0.0.1:4418")]), Some(403));
    assert_eq!(post(&[("origin", "null")]), Some(403));
    let r = g.refuse(&request("POST", "/api/ui/orgs/local/projects/p/builds/1/review", &[host]));
    assert_eq!(status(r), Some(401), "and the token");
}

#[test]
fn tokens_are_random_and_compared_whole() {
    let (a, b) = (random_token().unwrap(), random_token().unwrap());
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert!(same(&a, &a.clone()));
    assert!(!same(&a, &b) && !same(&a, &a[..63]) && !same("", "x"));
    assert_eq!(sign(&a, "/x").len(), 32);
    assert_ne!(sign(&a, "/x"), sign(&b, "/x"));
}
