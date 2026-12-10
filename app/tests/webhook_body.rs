//! A webhook delivery's body: read within the process's budget, each sender's share of it and a deadline.

use laravel::testing::prelude::*;

/// A body that arrives slowly holds only the budget for what it has sent: many of them at once don't stop a normal
/// delivery being read.
#[laravel::test]
async fn slow_bodies_do_not_starve_a_normal_delivery(_app: Application) -> laravel::Result<()> {
    use app::forge::webhook_body::read_delivery_body;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    /// A body that sends one small chunk, then nothing.
    struct Dribble(bool);
    impl laravel::stream::Stream for Dribble {
        type Item = Result<axum::body::Bytes, std::io::Error>;
        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            if self.0 {
                Poll::Pending
            } else {
                self.0 = true;
                Poll::Ready(Some(Ok(axum::body::Bytes::from_static(b"{\"a\":"))))
            }
        }
    }
    let declared = Some(25 * 1024 * 1024);
    let slow: Vec<_> = (0..40)
        .map(|_| {
            let body = axum::body::Body::from_stream(Dribble(false));
            tokio::spawn(read_delivery_body(body, declared, None))
        })
        .collect();
    tokio::task::yield_now().await;
    let normal = vec![b'x'; 2 * 1024 * 1024];
    let started = std::time::Instant::now();
    let read = read_delivery_body(axum::body::Body::from(normal), Some(2 * 1024 * 1024), None).await;
    assert_eq!(read, Ok(2 * 1024 * 1024));
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    for s in slow {
        s.abort();
    }
    Ok(())
}

/// A body that stops arriving is cut off with "too slow" inside the 30-second request limit, whatever length it declared
/// or when it declared none (Sentry VISUALCI-PROD-SERVER-7: such deliveries ran into the request limit and logged
/// nothing).
#[tokio::test(start_paused = true)]
async fn a_stalled_body_is_cut_off_inside_the_request_limit() {
    use app::forge::webhook_body::{MAX_BODY_SECONDS, read_delivery_body};
    /// One small chunk, then nothing.
    fn stalled() -> axum::body::Body {
        use futures_util::stream::{StreamExt, once, pending};
        let first = once(async { Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{\"a\":")) });
        axum::body::Body::from_stream(first.chain(pending()))
    }
    const { assert!(MAX_BODY_SECONDS < 30, "inside the 30-second request limit") };
    for declared in [None, Some(25 * 1024 * 1024), Some(1024)] {
        let started = tokio::time::Instant::now();
        assert_eq!(read_delivery_body(stalled(), declared, None).await, Err("too slow"), "{declared:?}");
        let took = started.elapsed();
        assert!(took <= std::time::Duration::from_secs(MAX_BODY_SECONDS), "{declared:?}: {took:?}");
    }
}

/// One sender's stalled requests from outside GitHub's addresses hold at most its share of the outside budget: its next
/// one is refused at once, another sender's delivery is still read, and once they end the sender is read again. IPv6
/// senders count by their /64, and an IPv4 address written as IPv6 is the same sender.
#[tokio::test]
async fn one_sender_cannot_take_the_whole_outside_budget() {
    use app::forge::webhook_body::{OUTSIDE_GITHUB_BODY_MB, OUTSIDE_PER_SENDER_MB, read_delivery_body};
    use std::time::Duration;
    /// One small chunk, then nothing.
    fn stalled() -> axum::body::Body {
        use futures_util::stream::{StreamExt, once, pending};
        let first = once(async { Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{\"a\":")) });
        axum::body::Body::from_stream(first.chain(pending()))
    }
    const { assert!(OUTSIDE_PER_SENDER_MB < OUTSIDE_GITHUB_BODY_MB) };
    let ip = |s: &str| Some(s.parse::<std::net::IpAddr>().unwrap());
    let declared = Some(25 * 1024 * 1024);
    for (sender, same_sender, other) in
        [("192.0.2.1", "192.0.2.1", "192.0.2.2"), ("2001:db8::1", "2001:db8::2", "2001:db8:0:1::1")]
    {
        let holding: Vec<_> = (0..OUTSIDE_PER_SENDER_MB)
            .map(|_| tokio::spawn(read_delivery_body(stalled(), declared, ip(sender))))
            .collect();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let started = std::time::Instant::now();
        assert_eq!(read_delivery_body(stalled(), declared, ip(same_sender)).await, Err("busy"), "{same_sender}");
        assert!(started.elapsed() < Duration::from_secs(1), "refused at once: {:?}", started.elapsed());
        let body = vec![b'x'; 1024 * 1024];
        let read = read_delivery_body(axum::body::Body::from(body), Some(1024 * 1024), ip(other)).await;
        assert_eq!(read, Ok(1024 * 1024), "{other}");
        for h in holding {
            h.abort();
        }
        // Their share comes back: the same sender is read again
        tokio::task::yield_now().await;
        let body = vec![b'x'; 1024 * 1024];
        let again = read_delivery_body(axum::body::Body::from(body), Some(1024 * 1024), ip(same_sender)).await;
        assert_eq!(again, Ok(1024 * 1024), "{same_sender} again");
    }
    // An IPv4 address written as IPv6 (`::ffff:a.b.c.d`) is the same sender
    let holding: Vec<_> = (0..OUTSIDE_PER_SENDER_MB)
        .map(|_| tokio::spawn(read_delivery_body(stalled(), declared, ip("192.0.2.7"))))
        .collect();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(read_delivery_body(stalled(), declared, ip("::ffff:192.0.2.7")).await, Err("busy"));
    for h in holding {
        h.abort();
    }
}
