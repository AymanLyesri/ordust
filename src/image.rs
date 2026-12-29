use serde_json::{json, Value};
use std::fs;
use std::path::Path;

pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

pub struct ImageInfo {
    pub mime: &'static str,
    pub dimensions: Option<(u32, u32)>,
}

pub fn detect(bytes: &[u8]) -> Option<ImageInfo> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let dims = (bytes.len() >= 24 && &bytes[12..16] == b"IHDR")
            .then(|| (be_u32(bytes, 16), be_u32(bytes, 20)))
            .filter(|(w, h)| *w > 0 && *h > 0);
        return Some(ImageInfo { mime: "image/png", dimensions: dims });
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let dims = (bytes.len() >= 10).then(|| (le_u16(bytes, 6) as u32, le_u16(bytes, 8) as u32))
            .filter(|(w, h)| *w > 0 && *h > 0);
        return Some(ImageInfo { mime: "image/gif", dimensions: dims });
    }
    if bytes.starts_with(b"RIFF") && bytes.len() >= 16 && &bytes[8..12] == b"WEBP" {
        let dims = match &bytes[12..16] {
            b"VP8 " => (bytes.len() >= 30).then(|| {
                ((le_u16(bytes, 26) & 0x3FFF) as u32, (le_u16(bytes, 28) & 0x3FFF) as u32)
            }),
            b"VP8L" => (bytes.len() >= 25 && bytes[20] == 0x2F).then(|| {
                let b = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                (((b & 0x3FFF) + 1), (((b >> 14) & 0x3FFF) + 1))
            }),
            b"VP8X" => (bytes.len() >= 30).then(|| {
                (1 + bytes[24] as u32 + (bytes[25] as u32) * 256 + (bytes[26] as u32) * 65536,
                 1 + bytes[27] as u32 + (bytes[28] as u32) * 256 + (bytes[29] as u32) * 65536)
            }),
            _ => None,
        }
        .filter(|(w, h)| *w > 0 && *h > 0);
        return Some(ImageInfo { mime: "image/webp", dimensions: dims });
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageInfo { mime: "image/jpeg", dimensions: jpeg_dimensions(bytes) });
    }
    None
}

fn be_u32(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn le_u16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn be_u16(b: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([b[i], b[i + 1]])
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let len = be_u16(bytes, i) as usize;
        if len < 2 || i + len > bytes.len() {
            return None;
        }
        let is_sof = (0xC0..=0xCF).contains(&marker)
            && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            if len < 7 {
                return None;
            }
            let h = be_u16(bytes, i + 3) as u32;
            let w = be_u16(bytes, i + 5) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += len;
    }
    None
}

pub fn describe(bytes: &[u8], path: &Path) -> String {
    let Some(info) = detect(bytes) else {
        return format!("error: unsupported image format: {}", path.display());
    };
    let dims = info.dimensions
        .map(|(w, h)| format!(" {}x{}", w, h))
        .unwrap_or_default();
    format!("image {}{} {} (attached)", info.mime, dims, path.display())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (chunk.get(1).copied().unwrap_or(0) as u32) << 8
            | chunk.get(2).copied().unwrap_or(0) as u32;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    out
}

pub fn image_part(path: &str) -> Option<Value> {
    let path_buf = Path::new(path);
    let bytes = fs::read(path_buf).ok()?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let info = detect(&bytes)?;
    let url = format!("data:{};base64,{}", info.mime, base64_encode(&bytes));
    Some(json!({"type": "image_url", "image_url": {"url": url}}))
}
