use crate::common;
use common::*;
use ordust::EngineEvent;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;

fn wait_until<F: Fn() -> bool>(cond: F) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for condition");
}

fn wait_done(rx: &mpsc::Receiver<(String, EngineEvent)>) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((_, EngineEvent::Done(text))) => return text,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(e) => panic!("event channel closed: {}", e),
        }
    }
    panic!("timed out waiting for Done");
}

#[test]
fn large_request_is_gzipped_and_decoded_by_server() {
    let sb = sandbox("gzip-large");
    let server = FakeServer::start(vec![Reply::sse(&[text_frame("GZIP_OK", Some("stop"))])]);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), state_with(&sb.root, &sb.state), sb.state.clone());
    let prompt = format!("hello {}", "x".repeat(4000));
    assert!(engine.submit("a1", &prompt).unwrap());
    assert_eq!(wait_done(&rx), "GZIP_OK");
    wait_until(|| server.headers().len() == 1);
    let headers = server.headers();
    assert_eq!(headers[0].get("content-encoding").map(String::as_str), Some("gzip"));
    assert_eq!(headers[0].get("content-type").map(String::as_str), Some("application/json"));
    assert_eq!(headers[0].get("authorization").map(String::as_str), Some("Bearer test-key"));
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["model"], "deepseek-v4.1-flash");
    assert_eq!(reqs[0]["messages"][1]["content"], prompt);
    assert!(reqs[0]["tools"].as_array().unwrap().len() >= 8);
}

#[test]
fn gzip_rejection_falls_back_once_per_base_url() {
    let sb = sandbox("gzip-fallback");
    let server = FakeServer::start(vec![
        Reply::sse(&[text_frame("AFTER_FALLBACK", Some("stop"))]),
        Reply::sse(&[text_frame("SECOND", Some("stop"))]),
    ]);
    server.reject_gzip.store(true, Ordering::SeqCst);
    let (engine, rx) = Engine::new(config(&server.url, 1_000_000), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "first").unwrap());
    assert_eq!(wait_done(&rx), "AFTER_FALLBACK");
    wait_until(|| server.headers().len() == 2);
    let headers = server.headers();
    assert_eq!(headers[0].get("content-encoding").map(String::as_str), Some("gzip"));
    assert_eq!(headers[1].get("content-encoding"), None);
    assert_eq!(headers[1].get("content-type").map(String::as_str), Some("application/json"));
    assert_eq!(headers[1].get("authorization").map(String::as_str), Some("Bearer test-key"));
    assert_eq!(server.stream_requests().len(), 1);
    assert_eq!(server.stream_requests()[0]["messages"][1]["content"], "first");
    assert!(engine.submit("a1", "second").unwrap());
    assert_eq!(wait_done(&rx), "SECOND");
    wait_until(|| server.headers().len() == 3);
    assert_eq!(server.headers()[2].get("content-encoding"), None);
    let other = FakeServer::start(vec![Reply::sse(&[text_frame("OTHER", Some("stop"))])]);
    let sb2 = sandbox("gzip-other-url");
    let (engine2, rx2) = Engine::new(config(&other.url, 1_000_000), state_with(&sb2.root, &sb2.state), sb2.state.clone());
    assert!(engine2.submit("a1", "other").unwrap());
    assert_eq!(wait_done(&rx2), "OTHER");
    wait_until(|| other.headers().len() == 1);
    assert_eq!(other.headers()[0].get("content-encoding").map(String::as_str), Some("gzip"));
}
