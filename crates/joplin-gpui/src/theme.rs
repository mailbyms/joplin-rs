//! Palette and text helpers aligned with the original Tauri/WebView stylesheet.

pub const BG: u32 = 0xfdfeff;
pub const BG_SIDE: u32 = 0x1b202a;
pub const BG_LIST: u32 = 0xf7f9fd;
pub const BG_HOVER: u32 = 0xe9eff8;
pub const BG_ACTIVE: u32 = 0xdde8fa;
pub const BORDER: u32 = 0xdde4ee;
pub const BORDER_SOFT: u32 = 0xe9eef6;
pub const TEXT: u32 = 0x1f2733;
pub const TEXT_SOFT: u32 = 0x5b6675;
pub const TEXT_FAINT: u32 = 0x69717c;
pub const ACCENT: u32 = 0x1d4ed8;
pub const ACCENT_SOFT: u32 = 0xe3ecfb;
/// Border of the selected card in the note list.
pub const NOTE_CARD_BORDER: u32 = 0xc7d8f2;
pub const GREEN: u32 = 0x4c8b5a;
pub const DANGER: u32 = 0xc0392b;

// Sidebar (dark rail)
pub const SIDE_TEXT: u32 = 0xe7ecf4;
pub const SIDE_TEXT_SOFT: u32 = 0xc8d1de;
pub const SIDE_TEXT_FAINT: u32 = 0x7b8697;
pub const SIDE_HOVER: u32 = 0x2c313a;
pub const SIDE_ACTIVE: u32 = 0x2a3a57;
pub const SIDE_ACCENT: u32 = 0x7ea9ff;
pub const SIDE_BORDER: u32 = 0x0d1118;
/// Modal backdrop: hex `RRGGBBAA`, 40% dark navy over the app behind it.
pub const OVERLAY: u32 = 0x10182066;

/// Chinese-friendly UI stack: Latin UI face with CJK fallbacks.
pub const FONT_UI: &str = "Segoe UI";
pub const FONT_CJK: &str = "Microsoft YaHei";
pub const FONT_MONO: &str = "Cascadia Mono";
