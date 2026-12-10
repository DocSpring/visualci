//! Waiting for a build: its live stream, else polling, until it's decided or processed.

use super::*;

impl Client {
    /// Wait until the build passes or fails under its CI mode, or until the timeout, and answer it as it is then.
    /// Follows the build's live stream (`GET /api/v1/live/builds/{id}`, server-sent events), which starts with the
    /// build as it is now; polls instead when the server has no stream (an older server), refuses one (its limits), or
    /// a proxy holds it back (no first event within [`WaitTiming::first_event`]).
    pub fn wait(&self, id: &str, timeout: Duration) -> Result<Build> {
        self.wait_with(id, timeout, WaitTiming::default())
    }

    /// Wait until the build is processed (completed or failed), not until it's decided: `publish` reports a change
    /// waiting for review without waiting for the review, whatever the project's `ci_mode`.
    pub fn wait_processed(&self, id: &str, timeout: Duration) -> Result<Build> {
        self.wait_with(id, timeout, WaitTiming { until_processed: true, ..WaitTiming::default() })
    }

    fn wait_with(&self, id: &str, timeout: Duration, timing: WaitTiming) -> Result<Build> {
        let deadline = Instant::now() + timeout;
        // Streams that end without saying anything (the server going away mid-deploy): after three, poll
        let mut silent_ends = 0;
        while Instant::now() < deadline && silent_ends < 3 {
            match self.follow(id, deadline, timing) {
                Followed::Decided(build) => return Ok(*build),
                Followed::Ended { heard } => {
                    silent_ends = if heard { 0 } else { silent_ends + 1 };
                    if verbose() {
                        eprintln!("visualci: the live stream ended; connecting again");
                    }
                    std::thread::sleep(timing.reconnect.min(deadline.saturating_duration_since(Instant::now())));
                }
                Followed::Unavailable(why) => {
                    if verbose() {
                        eprintln!("visualci: no live updates ({why}); polling");
                    }
                    break;
                }
            }
        }
        // Polling, and a last read at the deadline
        loop {
            let build = self.build(id)?;
            let now = Instant::now();
            if timing.done(&build) || now >= deadline {
                return Ok(build);
            }
            std::thread::sleep(timing.poll_every.min(deadline - now));
        }
    }

    /// Follow the build's live stream until it's decided, the stream ends or stalls, or the deadline.
    fn follow(&self, id: &str, deadline: Instant, timing: WaitTiming) -> Followed {
        let path = format!("/api/v1/live/builds/{id}");
        let request = self
            .authed(self.http.get(format!("{}{path}", self.api_url)))
            .header("accept", "text/event-stream")
            .timeout(deadline.saturating_duration_since(Instant::now()) + Duration::from_secs(5));
        let events = live_events(request);
        let opened = Instant::now();
        let mut heard_from = opened;
        let mut heard = false;
        let mut read_at = opened;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Followed::Ended { heard };
            }
            // A stream that only sends comments may have stopped hearing about changes (the server's listener lost
            // its connection): read the build now and then too
            if heard && now >= read_at + timing.backstop {
                read_at = now;
                if let Ok(build) = self.build(id)
                    && timing.done(&build)
                {
                    return Followed::Decided(Box::new(build));
                }
            }
            // Before the first event: a proxy holding the stream back. After it: a stalled connection (the server
            // sends a comment every 15 seconds).
            let limit = if heard {
                (heard_from + timing.silence).min(read_at + timing.backstop)
            } else {
                opened + timing.first_event
            };
            match events.recv_timeout(limit.min(deadline).saturating_duration_since(now)) {
                Ok(LiveMessage::Refused(why)) => return Followed::Unavailable(why),
                Ok(LiveMessage::Comment) => heard_from = Instant::now(),
                Ok(LiveMessage::Event { name, data }) => {
                    heard_from = Instant::now();
                    if name != "snapshot" && name != "build" {
                        continue;
                    }
                    match serde_json::from_str::<Build>(&data) {
                        Ok(build) if timing.done(&build) => return Followed::Decided(Box::new(build)),
                        Ok(_) => heard = true,
                        Err(e) => return Followed::Unavailable(format!("an event it couldn't read: {e}")),
                    }
                }
                Ok(LiveMessage::End) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Followed::Ended { heard };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    return Followed::Ended { heard };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if heard => {
                    if Instant::now() >= heard_from + timing.silence {
                        return Followed::Ended { heard };
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Followed::Unavailable(format!(
                        "nothing within {} s: a proxy may be holding the stream back",
                        timing.first_event.as_secs()
                    ));
                }
            }
        }
    }
}

/// How `wait` follows a build.
#[derive(Clone, Copy, Debug)]
struct WaitTiming {
    /// How long a new stream may take to send its first event before `wait` polls instead.
    first_event: Duration,
    /// How long an open stream may stay silent (it sends a comment every 15 s) before `wait` connects again.
    silence: Duration,
    /// How long `wait` waits before connecting again after a stream ended.
    reconnect: Duration,
    /// How often `wait` also reads the build while it follows the stream, in case the stream stopped hearing.
    backstop: Duration,
    /// How often `wait` reads the build when it polls.
    poll_every: Duration,
    /// Stop once the build is processed (completed or failed) instead of once it's decided.
    until_processed: bool,
}

impl WaitTiming {
    /// Whether `wait` is done with this build.
    fn done(&self, build: &Build) -> bool {
        if self.until_processed {
            matches!(build.state.as_str(), "completed" | "failed")
        } else {
            build.passed.is_some()
        }
    }
}

impl Default for WaitTiming {
    fn default() -> Self {
        Self {
            first_event: Duration::from_secs(10),
            silence: Duration::from_secs(45),
            reconnect: Duration::from_secs(1),
            backstop: Duration::from_secs(60),
            poll_every: Duration::from_secs(2),
            until_processed: false,
        }
    }
}

/// How following a stream went.
enum Followed {
    /// The build passed or failed.
    Decided(Box<Build>),
    /// The stream ended or stalled; `heard` when it sent the build first.
    Ended { heard: bool },
    /// No stream to follow: poll instead.
    Unavailable(String),
}

/// What the thread reading a live stream passes on.
enum LiveMessage {
    /// The server answered something other than an event stream.
    Refused(String),
    Event {
        name: String,
        data: String,
    },
    /// A keep-alive comment.
    Comment,
    End,
}

/// Send `request` and read its server-sent events on a thread of their own, so the caller can give up on a stream that
/// says nothing. The thread ends with the stream, or at its next line once the receiver is gone.
fn live_events(request: reqwest::blocking::RequestBuilder) -> std::sync::mpsc::Receiver<LiveMessage> {
    use std::io::BufRead;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let response = match request.send() {
            Ok(response) => response,
            Err(e) => {
                let _ = tx.send(LiveMessage::Refused(e.to_string()));
                return;
            }
        };
        let status = response.status();
        let content_type =
            response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        if !status.is_success() || !content_type.starts_with("text/event-stream") {
            let _ = tx.send(LiveMessage::Refused(format!("HTTP {status}, {content_type}")));
            return;
        }
        let (mut name, mut data) = (String::new(), Vec::<String>::new());
        for line in std::io::BufReader::new(response).lines() {
            let Ok(line) = line else { break };
            let message = if line.is_empty() {
                if data.is_empty() {
                    name.clear();
                    continue;
                }
                let event = if name.is_empty() { "message".to_string() } else { std::mem::take(&mut name) };
                LiveMessage::Event { name: event, data: std::mem::take(&mut data).join("\n") }
            } else if line.starts_with(':') {
                LiveMessage::Comment
            } else {
                let (field, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" => name = value.to_string(),
                    "data" => data.push(value.to_string()),
                    _ => {}
                }
                continue;
            };
            if tx.send(message).is_err() {
                return;
            }
        }
        let _ = tx.send(LiveMessage::End);
    });
    rx
}

#[cfg(test)]
#[path = "client_wait_tests.rs"]
mod tests;
