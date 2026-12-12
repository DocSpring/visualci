//! The application's HTTP client drops an idle connection before a server commonly does (`forge::calls::POOL_IDLE`), so
//! a server closing one just as it's reused doesn't fail the call (12 Dec 2026, build 5678: "connection closed before
//! message completed" on a setup page's installation token).

use std::io::{Read, Write};

use laravel::http::client;
use laravel::testing::prelude::*;

/// A server that answers each connection's first request, then closes the connection without answering when a second
/// request arrives on it, as a server does when it drops an idle connection just as the client reuses it.
fn closes_reused_connections() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let url = format!("http://{}/", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                // A GET's head fits in one read; the next read on this connection is the reused request's, which gets
                // no answer: the connection closes when the thread ends
                let mut head = [0_u8; 4096];
                if stream.read(&mut head).unwrap_or(0) > 0 {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                    let _ = stream.read(&mut head);
                }
            });
        }
    });
    url
}

#[laravel::test]
async fn a_connection_left_idle_is_not_reused_after_the_pool_timeout(_app: Application) -> laravel::Result<()> {
    let url = closes_reused_connections();
    let first = client::get(url.as_str()).await.expect("the first call");
    assert_eq!(first.status().as_u16(), 200);
    tokio::time::sleep(app::forge::calls::POOL_IDLE + std::time::Duration::from_millis(500)).await;
    let second = client::get(url.as_str()).await.expect("a new connection, not the idle one the server closes");
    assert_eq!(second.status().as_u16(), 200);
    Ok(())
}
