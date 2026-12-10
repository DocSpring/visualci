//! `visualci review`'s server in the CLI's tests: started in a repository, signed in with its link, stopped as Ctrl-C
//! stops it.
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use reqwest::blocking::{Client, RequestBuilder};
use serde_json::Value;

/// The server, stopped when dropped: by SIGINT, as Ctrl-C stops it, so it exits normally (and a coverage build
/// writes what it ran).
pub struct Server {
    pub child: Child,
    pub out: BufReader<std::process::ChildStdout>,
    pub base: String,
    pub token: String,
}

impl Server {
    /// Stops it as Ctrl-C does: its exit status and what it printed after the link.
    pub fn stop(&mut self) -> (Option<i32>, String) {
        let stopped = Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        if !stopped.is_ok_and(|s| s.success()) {
            self.child.kill().ok();
        }
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.out, &mut rest).ok();
        (self.child.wait().ok().and_then(|s| s.code()), rest)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.stop();
        }
    }
}

/// `visualci review` in `root` with these arguments and environment variables too (which win over the defaults),
/// once it has printed its link.
pub fn serve_with(root: &Path, args: &[&str], envs: &[(&str, &str)]) -> Server {
    serve_opening(root, &[&["--no-open"], args].concat(), envs)
}

/// `visualci review` as [`serve_with`] starts it, but opening the link as a person's run does.
pub fn serve_opening(root: &Path, args: &[&str], envs: &[(&str, &str)]) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_visualci"))
        .args(["review", "--port", "0"])
        .args(args)
        .current_dir(root)
        .env("VISUALCI_CACHE_DIR", root.join("../cache"))
        .envs(envs.iter().copied())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let link = line.trim().rsplit(' ').next().unwrap().to_string();
    let (base, token) = link.split_once("/#t=").unwrap_or_else(|| panic!("no link in {line:?}"));
    Server { child, out, base: base.into(), token: token.into() }
}

/// What the page does with the link: keeps the token and sends it in a header.
pub struct Session<'a> {
    pub server: &'a Server,
    pub client: Client,
}

pub fn sign_in(server: &Server) -> Session<'_> {
    Session { server, client: Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap() }
}

impl Session<'_> {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base)
    }
    pub fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(self.url(path)).bearer_auth(&self.server.token)
    }
    pub fn json(&self, path: &str) -> Value {
        let r = self.get(path).send().unwrap();
        assert_eq!(r.status().as_u16(), 200, "{path}");
        r.json().unwrap()
    }
    pub fn change(&self, method: reqwest::Method, path: &str, body: Value) -> reqwest::blocking::Response {
        self.client.request(method, self.url(path)).bearer_auth(&self.server.token).json(&body).send().unwrap()
    }
}

/// The one build `visualci review` serves.
pub const BUILD_PATH: &str = "/api/ui/orgs/local/projects/my-app/builds/1";

/// The build's rows, as the build page reads them.
pub fn snapshots(s: &Session<'_>) -> Vec<Value> {
    s.json(BUILD_PATH)["snapshots"].as_array().unwrap().clone()
}
