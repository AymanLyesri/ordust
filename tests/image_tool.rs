use crate::common;
use common::*;
use ordust::image::{base64_encode, detect, MAX_IMAGE_BYTES};
use std::sync::mpsc;

fn tiny_png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&(ihdr.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&ihdr);
    bytes.extend_from_slice(&[0; 4]);
    bytes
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
fn base64_encoder_matches_known_vectors_and_random_roundtrip() {
    for (input, expected) in [
        ("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64_encode(input.as_bytes()), expected, "{}", input);
    }
    let mut state = 0x1234_5678u64;
    for len in 0usize..257 {
        let bytes: Vec<u8> = (0..len).map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as u8
        }).collect();
        let encoded = base64_encode(&bytes);
        assert_eq!(encoded.len(), len.div_ceil(3) * 4);
        assert!(encoded.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='));
        if len % 3 != 0 {
            assert!(encoded.ends_with('='));
        }
        let decoded = decode_base64(&encoded);
        assert_eq!(decoded, bytes, "len {}", len);
    }
}

fn decode_base64(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        let mut pad = 0;
        for (i, &c) in chunk.iter().enumerate() {
            let v = match c {
                b'=' => { pad += 1; 0 }
                b'A'..=b'Z' => (c - b'A') as u32,
                b'a'..=b'z' => (c - b'a' + 26) as u32,
                b'0'..=b'9' => (c - b'0' + 52) as u32,
                b'+' => 62,
                b'/' => 63,
                _ => panic!("bad base64 char"),
            };
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if pad < 2 { out.push((n >> 8) as u8); }
        if pad < 1 { out.push(n as u8); }
    }
    out
}

#[test]
fn detect_magic_bytes_and_dimensions_for_all_supported_formats() {
    let png = tiny_png(1920, 1080);
    let info = detect(&png).unwrap();
    assert_eq!(info.mime, "image/png");
    assert_eq!(info.dimensions, Some((1920, 1080)));

    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&320u16.to_le_bytes());
    gif.extend_from_slice(&240u16.to_le_bytes());
    gif.extend_from_slice(&[0; 4]);
    let info = detect(&gif).unwrap();
    assert_eq!(info.mime, "image/gif");
    assert_eq!(info.dimensions, Some((320, 240)));

    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
    jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    jpeg.extend_from_slice(&480u16.to_be_bytes());
    jpeg.extend_from_slice(&640u16.to_be_bytes());
    jpeg.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 0xFF, 0xD9]);
    let info = detect(&jpeg).unwrap();
    assert_eq!(info.mime, "image/jpeg");
    assert_eq!(info.dimensions, Some((640, 480)));

    let mut vp8 = b"RIFF".to_vec();
    vp8.extend_from_slice(&20u32.to_le_bytes());
    vp8.extend_from_slice(b"WEBPVP8 ");
    vp8.extend_from_slice(&[0; 10]);
    vp8.extend_from_slice(&((800u16) & 0x3FFF).to_le_bytes());
    vp8.extend_from_slice(&((600u16) & 0x3FFF).to_le_bytes());
    let info = detect(&vp8).unwrap();
    assert_eq!(info.mime, "image/webp");
    assert_eq!(info.dimensions, Some((800, 600)));

    let mut vp8l = b"RIFF".to_vec();
    vp8l.extend_from_slice(&20u32.to_le_bytes());
    vp8l.extend_from_slice(b"WEBPVP8L");
    vp8l.extend_from_slice(&[0; 4]);
    vp8l.push(0x2F);
    let bits = ((127u32) | (63u32 << 14)) | (1 << 28);
    vp8l.extend_from_slice(&bits.to_le_bytes());
    let info = detect(&vp8l).unwrap();
    assert_eq!(info.mime, "image/webp");
    assert_eq!(info.dimensions, Some((128, 64)));

    let mut vp8x = b"RIFF".to_vec();
    vp8x.extend_from_slice(&20u32.to_le_bytes());
    vp8x.extend_from_slice(b"WEBPVP8X");
    vp8x.extend_from_slice(&[0; 8]);
    vp8x.extend_from_slice(&100u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&200u32.to_le_bytes()[..3]);
    let info = detect(&vp8x).unwrap();
    assert_eq!(info.mime, "image/webp");
    assert_eq!(info.dimensions, Some((101, 201)));

    assert!(detect(b"plain text\n").is_none());
    assert!(detect(b"\xFF\xD8\xFF\xE0\x00\x04\x00\x00").is_some());
    assert_eq!(detect(b"\xFF\xD8\xFF\xE0\x00\x04\x00\x00").unwrap().dimensions, None);
}

#[test]
fn read_image_attaches_vision_part_and_session_keeps_only_path() {
    let sb = sandbox("image-read");
    let png = tiny_png(64, 32);
    let path = sb.root.join("shot.png");
    fs::write(&path, &png).unwrap();
    let path_str = path.display().to_string();
    let call = tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": path_str}).to_string()), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call, usage_frame(10, 10)]),
        Reply::sse(&[text_frame("I see a 64x32 PNG", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 4096), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "look at shot.png").unwrap());
    assert_eq!(wait_done(&rx), "I see a 64x32 PNG");
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let tool = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "tool").unwrap();
    let text = tool["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("image/png") && text.contains("64x32") && text.contains("(attached)"), "{}", text);
    assert_eq!(tool["content"][1]["type"], "image_url");
    assert_eq!(tool["content"][1]["image_url"]["url"],
        format!("data:image/png;base64,{}", base64_encode(&png)));
    assert!(tool.get("images").is_none());

    let raw = fs::read_to_string(sb.state.join("sessions/a1.jsonl")).unwrap();
    assert!(!raw.contains("base64"), "session must not store base64");
    assert!(raw.contains(&path_str), "session must store the path");
    assert!(raw.contains("\"images\":["), "session must store the image path field");
    let history = load_session_history(&sb.state, "a1");
    let saved = history.iter().find(|m| m.role == "tool").unwrap();
    assert_eq!(saved.images.as_deref(), Some(&[path_str.clone()][..]));
    assert_eq!(saved.for_provider()["content"][1]["image_url"]["url"],
        format!("data:image/png;base64,{}", base64_encode(&png)));
}

#[test]
fn read_image_over_cap_is_rejected_with_clear_error() {
    let sb = sandbox("image-cap");
    let mut bytes = tiny_png(1, 1);
    bytes.extend(std::iter::repeat(0u8).take(MAX_IMAGE_BYTES + 1));
    let path = sb.root.join("huge.png");
    fs::write(&path, &bytes).unwrap();
    let path_str = path.display().to_string();
    let call = tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": path_str}).to_string()), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call, usage_frame(10, 10)]),
        Reply::sse(&[text_frame("got the error", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 4096), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "read huge.png").unwrap());
    assert_eq!(wait_done(&rx), "got the error");
    let reqs = server.stream_requests();
    let tool = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "tool").unwrap();
    let text = tool["content"].as_str().unwrap();
    assert!(text.contains("error:") && text.contains(&bytes.len().to_string())
        && text.contains(&MAX_IMAGE_BYTES.to_string()), "{}", text);
    let history = load_session_history(&sb.state, "a1");
    assert!(history.iter().find(|m| m.role == "tool").unwrap().images.is_none());
}

#[test]
fn missing_image_path_at_request_time_drops_part_without_failing_turn() {
    let sb = sandbox("image-missing");
    let path = sb.root.join("gone.png");
    let call = tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": path.display().to_string()}).to_string()), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call, usage_frame(10, 10)]),
        Reply::sse(&[text_frame("continues", Some("stop"))]),
    ]);
    let initial = state_with(&sb.root, &sb.state);
    let sid = &initial.agents[0].session_file;
    fs::write(sid, "").unwrap();
    let (engine, rx) = Engine::new(config(&server.url, 4096), initial, sb.state.clone());
    assert!(engine.submit("a1", "read gone.png").unwrap());
    assert_eq!(wait_done(&rx), "continues");
    let history = load_session_history(&sb.state, "a1");
    let mut msg = history.iter().find(|m| m.role == "tool").unwrap().clone();
    msg.images = Some(vec![path.display().to_string()]);
    let provider = msg.for_provider();
    assert_eq!(provider["content"][0]["text"], msg.content.clone().unwrap());
    assert_eq!(provider["content"].as_array().unwrap().len(), 1);
    let reqs = server.stream_requests();
    assert_eq!(reqs.len(), 2);
    let tool = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "tool").unwrap();
    assert!(tool["content"].is_string());
}

#[test]
fn read_image_via_engine_attaches_part_after_file_deleted() {
    let sb = sandbox("image-deleted");
    let png = tiny_png(16, 8);
    let path = sb.root.join("temp.png");
    fs::write(&path, &png).unwrap();
    let path_str = path.display().to_string();
    let call = tool_frame(0, Some("c1"), Some("read"), Some(&json!({"path": path_str}).to_string()), Some("tool_calls"));
    let server = FakeServer::start(vec![
        Reply::sse(&[call, usage_frame(10, 10)]),
        Reply::sse(&[text_frame("continues after delete", Some("stop"))]),
    ]);
    let (engine, rx) = Engine::new(config(&server.url, 4096), state_with(&sb.root, &sb.state), sb.state.clone());
    assert!(engine.submit("a1", "read temp.png").unwrap());
    assert_eq!(wait_done(&rx), "continues after delete");
    fs::remove_file(&path).unwrap();
    let history = load_session_history(&sb.state, "a1");
    let msg = history.iter().find(|m| m.role == "tool").unwrap();
    let provider = msg.for_provider();
    assert_eq!(provider["content"][0]["text"], msg.content.clone().unwrap());
    assert_eq!(provider["content"].as_array().unwrap().len(), 1);
}
