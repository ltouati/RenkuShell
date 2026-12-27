// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

//! Safe media URI parsing, sibling cover-art loading, center-cropped square
//! BGRA thumbnailing, and GPUI `RenderImage` conversion for Now Playing.

#![forbid(unsafe_code)]

use crate::bridge;
use gpui::RenderImage;
use image::{Frame, ImageReader, Limits, RgbaImage};
use smallvec::smallvec;
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_ARTWORK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DECODE_DIM: u32 = 4096;
const MAX_DECODE_ALLOC: u64 = 32 * 1024 * 1024;
const FOLDER_ART_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.png",
    "album.jpg",
    "album.png",
];

/// Decodes a `file://...` URI (or raw absolute path) into a local `PathBuf`.
pub fn parse_file_uri(uri: &str) -> Option<PathBuf> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw_path = if let Some(rest) = trimmed.strip_prefix("file://") {
        // Strip optional localhost authority (`file://localhost/path`)
        rest.strip_prefix("localhost").unwrap_or(rest)
    } else if trimmed.starts_with('/') {
        trimmed
    } else {
        return None;
    };

    let decoded = percent_decode(raw_path);
    if !decoded.starts_with('/') {
        return None;
    }
    Some(PathBuf::from(decoded))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Returns true if `path` has a common video container extension.
pub fn is_video_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" | "ogv" | "mpg" | "mpeg" | "ts" | "flv"
    )
}

/// Center-crops an opaque/alpha BGRA source image to a square and downscales
/// smoothly to `target_dim × target_dim` BGRA.
pub fn center_crop_square_bgra(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    target_dim: u32,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || target_dim == 0 || target_dim > 256 {
        return None;
    }
    let expected = (src_w as usize)
        .checked_mul(src_h as usize)?
        .checked_mul(4)?;
    if src_bgra.len() < expected {
        return None;
    }

    let side = src_w.min(src_h);
    let crop_x = (src_w - side) / 2;
    let crop_y = (src_h - side) / 2;
    let out_len = (target_dim as usize)
        .checked_mul(target_dim as usize)?
        .checked_mul(4)?;
    let mut dst = vec![0u8; out_len];

    for dy in 0..target_dim {
        let sy0 = crop_y + ((dy as u64 * side as u64) / target_dim as u64) as u32;
        let sy1 = (crop_y + (((dy as u64 + 1) * side as u64) / target_dim as u64) as u32)
            .max(sy0 + 1)
            .min(crop_y + side);
        for dx in 0..target_dim {
            let sx0 = crop_x + ((dx as u64 * side as u64) / target_dim as u64) as u32;
            let sx1 = (crop_x + (((dx as u64 + 1) * side as u64) / target_dim as u64) as u32)
                .max(sx0 + 1)
                .min(crop_x + side);

            let mut sb = 0u64;
            let mut sg = 0u64;
            let mut sr = 0u64;
            let mut cnt = 0u64;
            for sy in sy0..sy1 {
                let row = (sy as usize) * (src_w as usize) * 4;
                for sx in sx0..sx1 {
                    let off = row + (sx as usize) * 4;
                    sb += src_bgra[off] as u64;
                    sg += src_bgra[off + 1] as u64;
                    sr += src_bgra[off + 2] as u64;
                    cnt += 1;
                }
            }
            let cnt = cnt.max(1);
            let out_off = ((dy as usize) * (target_dim as usize) + (dx as usize)) * 4;
            dst[out_off] = (sb / cnt) as u8;
            dst[out_off + 1] = (sg / cnt) as u8;
            dst[out_off + 2] = (sr / cnt) as u8;
            dst[out_off + 3] = 255;
        }
    }
    Some(dst)
}

/// Wraps a BGRA pixel buffer in a GPUI `RenderImage`.
pub fn bgra_to_render_image(bgra: Vec<u8>, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let img = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(img)])))
}

fn open_regular_file_nofollow(path: &Path) -> Option<File> {
    let sym_meta = std::fs::symlink_metadata(path).ok()?;
    if !sym_meta.file_type().is_file() {
        return None;
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = opts.open(path).ok()?;
    if !f.metadata().ok()?.file_type().is_file() {
        return None;
    }
    Some(f)
}

fn decode_encoded_image_thumb(bytes: &[u8], target_dim: u32) -> Option<Arc<RenderImage>> {
    // Pre-decode header dimension & RGBA pixel-budget check before allocating decode buffers.
    let probe = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (hdr_w, hdr_h) = probe.into_dimensions().ok()?;
    let rgba_bytes = (hdr_w as u64).checked_mul(hdr_h as u64)?.checked_mul(4)?;
    if hdr_w == 0
        || hdr_h == 0
        || hdr_w > MAX_DECODE_DIM
        || hdr_h > MAX_DECODE_DIM
        || rgba_bytes > MAX_DECODE_ALLOC
    {
        return None;
    }

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIM);
    limits.max_image_height = Some(MAX_DECODE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    let rgba = dyn_img.into_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 || w > MAX_DECODE_DIM || h > MAX_DECODE_DIM {
        return None;
    }
    // Convert RGBA -> BGRA before square crop/downscale.
    let mut bgra = rgba.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let thumb = center_crop_square_bgra(&bgra, w, h, target_dim)?;
    bgra_to_render_image(thumb, target_dim, target_dim)
}

fn read_synchsafe_u32(b: &[u8]) -> Option<usize> {
    if b.len() < 4 || (b[0] | b[1] | b[2] | b[3]) & 0x80 != 0 {
        return None;
    }
    let val = ((b[0] as usize) << 21)
        | ((b[1] as usize) << 14)
        | ((b[2] as usize) << 7)
        | (b[3] as usize);
    Some(val)
}

/// Parsed ID3v2.3 / ID3v2.4 metadata and embedded artwork slice.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Id3v2Metadata<'a> {
    pub title: Option<String>,
    pub author: Option<String>,
    pub album: Option<String>,
    pub apic: Option<&'a [u8]>,
}

/// Decoded media preview returned from the background media loader.
#[derive(Default)]
pub struct MediaPreview {
    pub thumbnail: Option<Arc<RenderImage>>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub album: Option<String>,
}

fn decode_id3_text(payload: &[u8]) -> Option<String> {
    if payload.len() < 2 {
        return None;
    }
    let encoding = payload[0];
    let body = &payload[1..];
    let raw = match encoding {
        // ISO-8859-1
        0 => {
            let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
            body[..end].iter().map(|&b| b as char).collect::<String>()
        }
        // UTF-16 with BOM
        1 => {
            if body.len() < 2 {
                return None;
            }
            let (le, units_bytes) = match (body[0], body[1]) {
                (0xff, 0xfe) => (true, &body[2..]),
                (0xfe, 0xff) => (false, &body[2..]),
                _ => (true, body),
            };
            decode_utf16_units(units_bytes, le)
        }
        // UTF-16BE without BOM
        2 => decode_utf16_units(body, false),
        // UTF-8
        3 => {
            let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
            String::from_utf8_lossy(&body[..end]).into_owned()
        }
        _ => return None,
    };
    let clean: String = raw
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .take(128)
        .collect::<String>()
        .trim()
        .to_string();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn decode_utf16_units(bytes: &[u8], little_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        let u = if little_endian {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        };
        if u == 0 {
            break;
        }
        units.push(u);
        i += 2;
    }
    String::from_utf16_lossy(&units)
}

/// Parses an ID3v2.3 or ID3v2.4 header in a single pass, returning embedded
/// `TIT2` (title), `TPE1` (artist), `TALB` (album), and `APIC` artwork bytes.
pub fn extract_id3v2_metadata(bytes: &[u8]) -> Id3v2Metadata<'_> {
    let mut meta = Id3v2Metadata::default();
    if bytes.len() < 10 || &bytes[0..3] != b"ID3" {
        return meta;
    }
    let major = bytes[3];
    if major != 3 && major != 4 {
        return meta;
    }
    let flags = bytes[5];
    let Some(tag_size) = read_synchsafe_u32(&bytes[6..10]) else {
        return meta;
    };
    let Some(raw_end) = 10usize.checked_add(tag_size) else {
        return meta;
    };
    let tag_end = raw_end.min(bytes.len());

    let mut pos = 10usize;
    // Skip optional extended header (bit 6).
    if (flags & 0x40) != 0 {
        if pos + 4 > tag_end {
            return meta;
        }
        let Some(ext_len) = (if major == 4 {
            read_synchsafe_u32(&bytes[pos..pos + 4])
        } else {
            (u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize)
                .checked_add(4)
        }) else {
            return meta;
        };
        let Some(next) = pos.checked_add(ext_len) else {
            return meta;
        };
        pos = next;
    }

    while pos + 10 <= tag_end {
        let frame_id = &bytes[pos..pos + 4];
        if frame_id == [0, 0, 0, 0] {
            break;
        }
        let Some(frame_size) = (if major == 4 {
            read_synchsafe_u32(&bytes[pos + 4..pos + 8])
        } else {
            Some(u32::from_be_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ]) as usize)
        }) else {
            break;
        };
        let frame_start = pos + 10;
        let Some(frame_end) = frame_start.checked_add(frame_size) else {
            break;
        };
        if frame_size == 0 || frame_end > tag_end {
            break;
        }

        let payload = &bytes[frame_start..frame_end];
        match frame_id {
            b"TIT2" if meta.title.is_none() => meta.title = decode_id3_text(payload),
            b"TPE1" if meta.author.is_none() => meta.author = decode_id3_text(payload),
            b"TALB" if meta.album.is_none() => meta.album = decode_id3_text(payload),
            b"APIC" if meta.apic.is_none() => meta.apic = parse_apic_payload(payload),
            _ => {}
        }
        pos = frame_end;
    }
    meta
}

/// Extracts the first embedded `APIC` artwork payload (JPEG/PNG/WebP bytes)
/// from an ID3v2.3 or ID3v2.4 header without unsafe code or external crates.
pub fn extract_id3v2_apic(bytes: &[u8]) -> Option<&[u8]> {
    extract_id3v2_metadata(bytes).apic
}

fn parse_apic_payload(payload: &[u8]) -> Option<&[u8]> {
    if payload.len() < 4 {
        return None;
    }
    let encoding = payload[0];
    // MIME type: NUL-terminated ASCII string
    let mime_end = 1 + payload[1..].iter().position(|&b| b == 0)?;
    // Skip MIME NUL + 1-byte picture type
    let desc_start = mime_end.checked_add(2)?;
    if desc_start >= payload.len() {
        return None;
    }
    let img_start = match encoding {
        // UTF-16 (with or without BOM): double-NUL terminated on 2-byte code-unit boundaries
        1 | 2 => {
            let mut i = desc_start;
            let mut found = None;
            while i + 1 < payload.len() {
                if payload[i] == 0 && payload[i + 1] == 0 {
                    found = Some(i + 2);
                    break;
                }
                i += 2;
            }
            found?
        }
        // ISO-8859-1 or UTF-8: single-NUL terminated
        _ => desc_start + payload[desc_start..].iter().position(|&b| b == 0)? + 1,
    };
    if img_start >= payload.len() {
        return None;
    }
    Some(&payload[img_start..])
}

fn load_embedded_audio_preview(media_path: &Path, target_dim: u32) -> MediaPreview {
    let mut preview = MediaPreview::default();
    let Some(mut f) = open_regular_file_nofollow(media_path) else {
        return preview;
    };
    let file_len = f.metadata().ok().map(|m| m.len()).unwrap_or(0);
    let mut hdr = [0u8; 10];
    if f.read_exact(&mut hdr).is_err() || &hdr[0..3] != b"ID3" {
        return preview;
    }
    let Some(tag_size) = read_synchsafe_u32(&hdr[6..10]) else {
        return preview;
    };
    let available = file_len.saturating_sub(10);
    let to_read = (tag_size as u64).min(available).min(MAX_ARTWORK_BYTES) as usize;
    let mut buf = Vec::with_capacity(10usize.saturating_add(to_read));
    buf.extend_from_slice(&hdr);
    if f.take(to_read as u64).read_to_end(&mut buf).is_err() {
        return preview;
    }
    let meta = extract_id3v2_metadata(&buf);
    preview.title = meta.title;
    preview.author = meta.author;
    preview.album = meta.album;
    if let Some(img_bytes) = meta.apic {
        preview.thumbnail = decode_encoded_image_thumb(img_bytes, target_dim);
    }
    preview
}

fn load_folder_artwork(media_path: &Path, target_dim: u32) -> Option<Arc<RenderImage>> {
    let parent = media_path.parent()?;
    let parent_meta = std::fs::symlink_metadata(parent).ok()?;
    if parent_meta.file_type().is_symlink() || !parent_meta.is_dir() {
        return None;
    }
    for name in FOLDER_ART_NAMES {
        let cand = parent.join(name);
        let Some(mut f) = open_regular_file_nofollow(&cand) else {
            continue;
        };
        let mut bytes = Vec::new();
        if f.by_ref()
            .take(MAX_ARTWORK_BYTES)
            .read_to_end(&mut bytes)
            .is_err()
        {
            continue;
        }
        if let Some(img) = decode_encoded_image_thumb(&bytes, target_dim) {
            return Some(img);
        }
    }
    None
}

/// Loads a `target_dim × target_dim` thumbnail snapshot and any embedded
/// ID3v2 title/artist/album tags for the active media URI.
pub fn load_media_preview(uri: &str, position_us: i64, target_dim: u32) -> MediaPreview {
    let mut preview = MediaPreview::default();
    let dim = target_dim.clamp(24, 128);
    let Some(path) = parse_file_uri(uri) else {
        return preview;
    };
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return preview;
    };
    if !meta.file_type().is_file() {
        return preview;
    }
    let Some(path_str) = path.to_str() else {
        return preview;
    };

    if !is_video_path(&path) {
        preview = load_embedded_audio_preview(&path, dim);
    }

    if preview.thumbnail.is_none()
        && let Some(bgra) = bridge::decode_media_thumbnail(path_str, position_us, dim)
    {
        preview.thumbnail = bgra_to_render_image(bgra, dim, dim);
    }

    if preview.thumbnail.is_none() {
        preview.thumbnail = load_folder_artwork(&path, dim);
    }
    preview
}

/// Convenience wrapper returning only the decoded thumbnail `RenderImage`.
pub fn load_media_thumbnail(
    uri: &str,
    position_us: i64,
    target_dim: u32,
) -> Option<Arc<RenderImage>> {
    load_media_preview(uri, position_us, target_dim).thumbnail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_uris_with_spaces_and_percent_encoding() {
        assert_eq!(
            parse_file_uri("file:///boot/home/Desktop/QuickLook%20Test/32_audio_pcm.wav"),
            Some(PathBuf::from("/boot/home/Desktop/QuickLook Test/32_audio_pcm.wav"))
        );
        assert_eq!(
            parse_file_uri("file:///boot/home/Desktop/QuickLook Test/30_video_cockatoo.mp4"),
            Some(PathBuf::from("/boot/home/Desktop/QuickLook Test/30_video_cockatoo.mp4"))
        );
        assert_eq!(parse_file_uri("https://example.com/stream.mp3"), None);
        assert_eq!(parse_file_uri(""), None);
    }

    #[test]
    fn identifies_video_extensions_and_center_crops_bgra_cleanly() {
        assert!(is_video_path(Path::new("/tmp/Big_Buck_Bunny_1080p.mp4")));
        assert!(is_video_path(Path::new("/tmp/clip.WEBM")));
        assert!(!is_video_path(Path::new("/tmp/track.wav")));

        // 4x2 BGRA image: left/right border cols are red, center 2x2 square is blue
        let mut src = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let off = (y * 4 + x) * 4;
                if x == 1 || x == 2 {
                    src[off..off + 4].copy_from_slice(&[255, 0, 0, 255]); // blue in BGRA
                } else {
                    src[off..off + 4].copy_from_slice(&[0, 0, 255, 255]); // red in BGRA
                }
            }
        }
        let thumb = center_crop_square_bgra(&src, 4, 2, 2).expect("crop should succeed");
        assert_eq!(thumb.len(), 2 * 2 * 4);
        // Center crop must contain only the center blue pixels (BGRA = [255, 0, 0, 255])
        assert_eq!(&thumb[0..4], &[255, 0, 0, 255]);
    }

    fn make_synchsafe(n: u32) -> [u8; 4] {
        [
            ((n >> 21) & 0x7f) as u8,
            ((n >> 14) & 0x7f) as u8,
            ((n >> 7) & 0x7f) as u8,
            (n & 0x7f) as u8,
        ]
    }

    #[test]
    fn extracts_id3v23_and_id3v24_apic_artwork_safely() {
        // Synthetic ID3v2.3 with TIT2 frame followed by APIC (UTF-8/Latin-1 desc)
        let fake_jpeg = b"\xff\xd8\xff\xe0FAKEJPEGDATA\xff\xd9";
        let mut apic_payload = Vec::new();
        apic_payload.push(0x00); // ISO-8859-1 encoding
        apic_payload.extend_from_slice(b"image/jpeg\0");
        apic_payload.push(0x03); // front cover
        apic_payload.extend_from_slice(b"Cover\0");
        apic_payload.extend_from_slice(fake_jpeg);

        let mut body = Vec::new();
        // Preceding TIT2 frame
        body.extend_from_slice(b"TIT2");
        body.extend_from_slice(&5u32.to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(b"\x00Song");
        // APIC frame
        body.extend_from_slice(b"APIC");
        body.extend_from_slice(&(apic_payload.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(&apic_payload);

        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3\x03\x00\x00");
        tag.extend_from_slice(&make_synchsafe(body.len() as u32));
        tag.extend_from_slice(&body);
        assert_eq!(extract_id3v2_apic(&tag), Some(fake_jpeg.as_slice()));

        // Synthetic ID3v2.4 with UTF-16 BOM description ("\xff\xfeA\x00\x00\x00")
        let fake_png = b"\x89PNG\r\n\x1a\nFAKEPNG";
        let mut apic24 = Vec::new();
        apic24.push(0x01); // UTF-16 with BOM
        apic24.extend_from_slice(b"image/png\0");
        apic24.push(0x03);
        apic24.extend_from_slice(&[0xff, 0xfe, b'A', 0x00, 0x00, 0x00]);
        apic24.extend_from_slice(fake_png);

        let mut body24 = Vec::new();
        body24.extend_from_slice(b"APIC");
        body24.extend_from_slice(&make_synchsafe(apic24.len() as u32));
        body24.extend_from_slice(&[0, 0]);
        body24.extend_from_slice(&apic24);

        let mut tag24 = Vec::new();
        tag24.extend_from_slice(b"ID3\x04\x00\x00");
        tag24.extend_from_slice(&make_synchsafe(body24.len() as u32));
        tag24.extend_from_slice(&body24);
        assert_eq!(extract_id3v2_apic(&tag24), Some(fake_png.as_slice()));

        // Malformed / truncated inputs never panic
        assert_eq!(extract_id3v2_apic(b""), None);
        assert_eq!(extract_id3v2_apic(b"ID3\x03\x00"), None);
        assert_eq!(extract_id3v2_apic(b"ID3\x03\x00\x00\x00\x00\x00\x7fAPIC"), None);
    }

    #[test]
    fn extracts_id3v2_text_tags_across_encodings() {
        let mut body = Vec::new();
        // TIT2 (ISO-8859-1): "Blizzard (PON I)"
        let tit2 = b"\x00Blizzard (PON I)\0";
        body.extend_from_slice(b"TIT2");
        body.extend_from_slice(&(tit2.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(tit2);

        // TPE1 (UTF-8): "Kai Engel"
        let tpe1 = b"\x03Kai Engel";
        body.extend_from_slice(b"TPE1");
        body.extend_from_slice(&(tpe1.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(tpe1);

        // TALB (UTF-16LE with BOM): "Cold"
        let talb: &[u8] = &[0x01, 0xff, 0xfe, b'C', 0, b'o', 0, b'l', 0, b'd', 0, 0, 0];
        body.extend_from_slice(b"TALB");
        body.extend_from_slice(&(talb.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(talb);

        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3\x03\x00\x00");
        tag.extend_from_slice(&make_synchsafe(body.len() as u32));
        tag.extend_from_slice(&body);

        let meta = extract_id3v2_metadata(&tag);
        assert_eq!(meta.title.as_deref(), Some("Blizzard (PON I)"));
        assert_eq!(meta.author.as_deref(), Some("Kai Engel"));
        assert_eq!(meta.album.as_deref(), Some("Cold"));
        assert_eq!(meta.apic, None);
    }

    #[test]
    fn rejects_symlink_audio_and_huge_dimension_png_bomb() {
        // Real valid-CRC PNG exceeding MAX_DECODE_DIM (4097x1) must be rejected by image::Limits.
        let mut oversized_png = Vec::new();
        let wide_img = RgbaImage::new(MAX_DECODE_DIM + 1, 1);
        wide_img
            .write_to(&mut Cursor::new(&mut oversized_png), image::ImageFormat::Png)
            .unwrap();
        assert!(decode_encoded_image_thumb(&oversized_png, 64).is_none());

        // Valid small PNG still decodes cleanly
        let mut ok_png = Vec::new();
        let small_img = RgbaImage::new(16, 16);
        small_img
            .write_to(&mut Cursor::new(&mut ok_png), image::ImageFormat::Png)
            .unwrap();
        assert!(decode_encoded_image_thumb(&ok_png, 64).is_some());

        // Symlink to a real ID3v2 audio file must be rejected by O_NOFOLLOW + symlink_metadata
        let dir = std::env::temp_dir().join(format!(
            "renku-shell-media-symlink-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut body = Vec::new();
        let tit2 = b"\x00Secret Track\0";
        body.extend_from_slice(b"TIT2");
        body.extend_from_slice(&(tit2.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(tit2);
        let mut real_mp3 = Vec::new();
        real_mp3.extend_from_slice(b"ID3\x03\x00\x00");
        real_mp3.extend_from_slice(&make_synchsafe(body.len() as u32));
        real_mp3.extend_from_slice(&body);
        let target_path = dir.join("real.mp3");
        std::fs::write(&target_path, &real_mp3).unwrap();

        // Direct regular file reads metadata cleanly
        assert_eq!(
            load_embedded_audio_preview(&target_path, 64).title.as_deref(),
            Some("Secret Track")
        );

        #[cfg(unix)]
        {
            let link = dir.join("fake.mp3");
            std::os::unix::fs::symlink(&target_path, &link).unwrap();
            let prev = load_embedded_audio_preview(&link, 64);
            assert!(prev.thumbnail.is_none());
            assert!(prev.title.is_none());
            // /dev/zero directly (non-regular char device) must be rejected immediately
            let dev_prev = load_embedded_audio_preview(Path::new("/dev/zero"), 64);
            assert!(dev_prev.thumbnail.is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitizes_bidi_id3_text_and_rejects_oversized_rgba_and_ext_hdr_overflow() {
        // 3000x3000 PNG fits MAX_DECODE_DIM (4096) individually, yet 3000*3000*4 = 36 MiB > MAX_DECODE_ALLOC (32 MiB)!
        let mut bomb_png = Vec::new();
        RgbaImage::new(3000, 3000)
            .write_to(&mut Cursor::new(&mut bomb_png), image::ImageFormat::Png)
            .unwrap();
        assert!(
            decode_encoded_image_thumb(&bomb_png, 64).is_none(),
            "36 MiB RGBA PNG must be rejected before decode by pre-decode pixel budget"
        );

        // ID3v2.3 extended header with u32::MAX must not overflow
        let mut overflow_tag = Vec::new();
        overflow_tag.extend_from_slice(b"ID3\x03\x00\x40");
        overflow_tag.extend_from_slice(&make_synchsafe(16));
        overflow_tag.extend_from_slice(&u32::MAX.to_be_bytes());
        overflow_tag.extend_from_slice(&[0u8; 12]);
        assert_eq!(extract_id3v2_metadata(&overflow_tag), Id3v2Metadata::default());

        // Control and BiDi chars (including Arabic Letter Mark U+061C) stripped from ID3 text frames
        let tit2 = format!("\x03Track\u{202E}\u{061C}\x07Name\n{}", "a".repeat(200));
        let mut body = Vec::new();
        body.extend_from_slice(b"TIT2");
        body.extend_from_slice(&(tit2.len() as u32).to_be_bytes());
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(tit2.as_bytes());
        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3\x03\x00\x00");
        tag.extend_from_slice(&make_synchsafe(body.len() as u32));
        tag.extend_from_slice(&body);
        let parsed = extract_id3v2_metadata(&tag);
        let title = parsed.title.expect("sanitized title");
        assert!(!title.contains('\u{202E}'));
        assert!(!title.contains('\u{061C}'));
        assert!(!title.contains('\x07'));
        assert!(!title.contains('\n'));
        assert!(title.chars().count() <= 128);
    }
}
