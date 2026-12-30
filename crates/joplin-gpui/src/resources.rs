//! `:/<32-hex-id>` resource images resolved from the app's own `resources/`
//! directory, decoded once and cached for both the editor and the preview.

use gpui_kit::*;
use joplin_core::state::AppState;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 1x1 transparent PNG used while a resource is missing or undecodable.
const PLACEHOLDER_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

#[derive(Clone)]
pub struct ResourceImages {
    state: Arc<AppState>,
    cache: Arc<Mutex<HashMap<String, Option<Arc<Image>>>>>,
}

pub fn resource_id(uri: &str) -> Option<String> {
    let raw = uri
        .strip_prefix(":/")
        .or_else(|| uri.strip_prefix("joplin-resource://"))?;
    let id = raw.split(['#', '?', '/']).next().unwrap_or("");
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_ascii_lowercase())
}

impl ResourceImages {
    pub fn new(state: Arc<AppState>) -> Self {
        Self {
            state,
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Resolve an image URI to a GPUI image source. `:/id` reads from the app
    /// data directory; anything else (http, data) is left to GPUI's loader.
    pub fn resolve(&self, uri: &str) -> ImageSource {
        let Some(id) = resource_id(uri) else {
            return ImageSource::Resource(Resource::Uri(uri.to_string().into()));
        };
        if let Some(hit) = self.cache.lock().unwrap().get(&id) {
            return match hit {
                Some(image) => ImageSource::Image(image.clone()),
                None => self.placeholder(),
            };
        }
        let decoded = match joplin_core::commands::read_resource(&self.state, &id) {
            Ok(res) => {
                let format = ImageFormat::from_mime_type(&res.mime).unwrap_or_else(|| sniff_format(&res.bytes));
                Some(Arc::new(Image::from_bytes(format, res.bytes)))
            }
            Err(e) => {
                joplin_core::startup_log(&format!("resource {id} unavailable: {e}"));
                None
            }
        };
        self.cache.lock().unwrap().insert(id, decoded.clone());
        match decoded {
            Some(image) => ImageSource::Image(image),
            None => self.placeholder(),
        }
    }

    fn placeholder(&self) -> ImageSource {
        static ONCE: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
        let image = ONCE.get_or_init(|| {
            Arc::new(Image::from_bytes(ImageFormat::Png, PLACEHOLDER_PNG.to_vec()))
        });
        ImageSource::Image(image.clone())
    }

    /// Raw bytes + mime for PDF export and other non-GPUI consumers.
    pub fn bytes(&self, id: &str) -> Option<(String, Vec<u8>)> {
        joplin_core::commands::read_resource(&self.state, id)
            .ok()
            .map(|r| (r.mime, r.bytes))
    }
}

fn sniff_format(bytes: &[u8]) -> ImageFormat {
    if bytes.starts_with(b"\x89PNG") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"GIF8") {
        ImageFormat::Gif
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else if bytes.starts_with(b"BM") {
        ImageFormat::Bmp
    } else if bytes.starts_with(b"<svg") || bytes.windows(4).any(|w| w == b"<svg") {
        ImageFormat::Svg
    } else {
        ImageFormat::Png
    }
}

/// Strip `data:image/...;base64,` inline images in Markdown bodies by turning
/// them into real Joplin resources (`:/<id>`), mirroring the old frontend
/// `normalizeInlineImages` safety net.
pub fn normalize_inline_images(state: &AppState, body: &str) -> String {
    if !body.contains("data:image") {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("![") {
        let after = &rest[start + 2..];
        let Some(alt_end) = after.find("](") else {
            break;
        };
        let alt = &after[..alt_end];
        let dest = &after[alt_end + 2..];
        if !dest.starts_with("data:image/") {
            out.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        }
        let Some(close) = dest.find(')') else {
            break;
        };
        let data_url = &dest[..close];
        let Some((meta, data)) = data_url.split_once(";base64,") else {
            out.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        };
        let mime = meta.trim_start_matches("data:");
        let cleaned: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        match base64_decode(&cleaned) {
            Some(bytes) if !bytes.is_empty() => {
                match joplin_core::commands::create_resource(state, &bytes, mime, "") {
                    Ok(res) => {
                        out.push_str(&rest[..start]);
                        out.push_str(&format!("![{alt}](:/{})", res.id));
                        rest = &dest[close + 1..];
                    }
                    Err(_) => {
                        out.push_str(&rest[..start + 2]);
                        rest = after;
                    }
                }
            }
            _ => {
                out.push_str(&rest[..start + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut vals = Vec::with_capacity(text.len());
    for b in text.bytes() {
        if b == b'=' || b == b'\r' || b == b'\n' {
            continue;
        }
        let v = TABLE.iter().position(|c| *c == b)? as u32;
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        match chunk.len() {
            4 => {
                out.push(((chunk[0] << 2) | (chunk[1] >> 4)) as u8);
                out.push(((chunk[1] << 4) | (chunk[2] >> 2)) as u8);
                out.push(((chunk[2] << 6) | chunk[3]) as u8);
            }
            3 => {
                out.push(((chunk[0] << 2) | (chunk[1] >> 4)) as u8);
                out.push(((chunk[1] << 4) | (chunk[2] >> 2)) as u8);
            }
            2 => {
                out.push(((chunk[0] << 2) | (chunk[1] >> 4)) as u8);
            }
            _ => return None,
        }
    }
    Some(out)
}
