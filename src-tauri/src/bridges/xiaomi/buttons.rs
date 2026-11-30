//! RC003 按键 → button_id 映射。
//!
//! 只保留 HID usage 到 `button_bindings` 键名的转换。BLE 扫描/连接早已由
//! `connect.rs`（GATT 枚举）取代，原 `XiaomiBleBridge` 扫描器没有调用方，
//! 已删除。

/// 按键事件类型（从 BLE HID 报告解析）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XiaomiButton {
    Power,
    VolumeUp,
    VolumeDown,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    Ok,
    Back,
    Home,
    Menu,
    Voice,
    Mute,
    Tv,
    Unknown(u16),
}

impl XiaomiButton {
    /// 对齐 Python `USAGE_NAMES` / `DIRECT_USAGES`（含 Windows 会丢掉的 0xF1 返回键）
    pub fn from_hid_usage(usage_id: u16) -> Self {
        match usage_id {
            0x0028 => Self::Ok,
            0x0035 => Self::Tv, // TV / 输入切换
            0x004A => Self::Home,
            0x004F => Self::DpadRight,
            0x0050 => Self::DpadLeft,
            0x0051 => Self::DpadDown,
            0x0052 => Self::DpadUp,
            0x0065 => Self::Menu,
            0x0066 => Self::Power,
            0x007F => Self::Mute,
            0x0080 => Self::VolumeUp,
            0x0081 => Self::VolumeDown,
            0x00F1 => Self::Back, // KEY_BACK — Windows kbdhid 会丢弃
            _ => Self::Unknown(usage_id),
        }
    }

    /// button_id：与 Python `button_bindings` 键名对齐（up/left/…/tv/mic）
    /// 同时兼容旧版 dpad_* / voice 别名（见 key_mapping::resolve_button_id）
    pub fn to_button_id(&self) -> &str {
        match self {
            Self::Power => "power",
            Self::VolumeUp => "volume_up",
            Self::VolumeDown => "volume_down",
            Self::DpadUp => "up",
            Self::DpadDown => "down",
            Self::DpadLeft => "left",
            Self::DpadRight => "right",
            Self::Ok => "ok",
            Self::Back => "back",
            Self::Home => "home",
            Self::Menu => "menu",
            Self::Voice => "mic",
            Self::Mute => "volume_mute",
            Self::Tv => "tv",
            Self::Unknown(_) => "unknown",
        }
    }
}
