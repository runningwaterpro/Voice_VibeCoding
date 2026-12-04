//! G9N9N（Google TV 遥控器）按键报文解析器。
//!
//! 普通键走 HID over GATT（服务 0x1812），按批次有 4 种 ATT 载荷编码：
//!
//! | 载荷 | 长度 | 格式 |
//! | --- | --- | --- |
//! | 8 字节索引 | 8 | `[idx, 0, 0, 0, 0, 0, 0, 0]` |
//! | 1 字节索引 | 1 | `[idx]`，松开 `00` |
//! | 2 字节索引 | 2 | `[idx1, idx2]`（仅解码首键） |
//! | Consumer Usage | 2/3 字节 | 小端 16-bit `[lo, hi]`；3 字节带 Report ID 头（`0x01`=索引，`0x02`=Usage） |
//!
//! 松开报文为全零。纯函数，无 IO；button_id 与前端 KeyMappingStage 的键名对齐
//! （power/play_pause/up/down/left/right/ok/mute/menu/home/back/volume_up/
//! volume_down/youtube/netflix/custom/input）。

/// 按键事件：按下（`button_id` 为语义键名）或松开。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonEvent {
    Pressed(&'static str),
    Released,
}

/// 索引码表（Report 1，idx 1..=18）对应的 Consumer Usage，供一致性测试使用。
const INDEXED_USAGES: [u16; 18] = [
    0x019E, // 01 power
    0x00CD, // 02 play_pause
    0x0042, // 03 up
    0x0043, // 04 down
    0x0044, // 05 left
    0x0045, // 06 right
    0x0041, // 07 ok
    0x00E2, // 08 mute
    0x0221, // 09 menu
    0x0223, // 0A home
    0x0224, // 0B back
    0x00E9, // 0C volume_up
    0x00EA, // 0D volume_down
    0x0077, // 0E youtube
    0x0078, // 0F netflix
    0x0079, // 10 custom
    0x0089, // 11 input
    0x00C1, // 12 mic
];

/// 解析一条 G9N9N 按键 ATT 载荷。
///
/// 返回 `Some(Pressed)` / `Some(Released)`；无法识别（未知索引、未知 Usage、
/// 长度不符、尾字节非零等）返回 `None`。
pub fn parse_button_report(payload: &[u8]) -> Option<ButtonEvent> {
    if payload.is_empty() {
        return None;
    }
    match payload.len() {
        1 => parse_index_byte(payload[0]),
        2 => parse_two_bytes(payload),
        3 => parse_three_bytes(payload),
        8 => parse_eight_bytes(payload),
        _ => None,
    }
}

/// 索引载荷 `[idx]`：0 = 松开。
fn parse_index_byte(idx: u8) -> Option<ButtonEvent> {
    if idx == 0 {
        return Some(ButtonEvent::Released);
    }
    Some(ButtonEvent::Pressed(index_button(idx)?))
}

/// 2 字节载荷 `[a, b]`：全零松开；首字节 >= 1 时按索引解码首键，
/// 否则按小端 16-bit Consumer Usage 解码。
fn parse_two_bytes(payload: &[u8]) -> Option<ButtonEvent> {
    let (first, second) = (payload[0], payload[1]);
    if first == 0 && second == 0 {
        return Some(ButtonEvent::Released);
    }
    // 2 字节索引强制首字节 >= 1，避免把 ATVV AUDIO_STOP（00 02）误读为播放/暂停。
    if first >= 1 {
        if let Some(id) = index_button(first) {
            // 仅解码首键
            return Some(ButtonEvent::Pressed(id));
        }
    }
    // 索引值空间与 Consumer Usage 低字节（>= 0x21）不相交，首字节落在索引码表
    // 之外即可安全按 Usage 解码。
    usage_button(u16::from(first) | (u16::from(second) << 8)).map(ButtonEvent::Pressed)
}

/// 3 字节载荷：首字节为 Report ID 头，`0x01`=索引、`0x02`=Usage。
fn parse_three_bytes(payload: &[u8]) -> Option<ButtonEvent> {
    match payload[0] {
        0x01 => {
            // [0x01, idx, 0x00]：idx 0 为松开
            let idx = payload[1];
            if idx == 0 {
                return Some(ButtonEvent::Released);
            }
            Some(ButtonEvent::Pressed(index_button(idx)?))
        }
        0x02 => {
            // [0x02, lo, hi]：小端 16-bit Consumer Usage；全零为松开
            let usage = u16::from(payload[1]) | (u16::from(payload[2]) << 8);
            if usage == 0 {
                return Some(ButtonEvent::Released);
            }
            usage_button(usage).map(ButtonEvent::Pressed)
        }
        _ => None,
    }
}

/// 8 字节索引载荷 `[idx, 0, 0, 0, 0, 0, 0, 0]`：全零松开，尾字节非零视为不符。
fn parse_eight_bytes(payload: &[u8]) -> Option<ButtonEvent> {
    if payload.iter().all(|&b| b == 0) {
        return Some(ButtonEvent::Released);
    }
    if payload[1..].iter().any(|&b| b != 0) {
        return None;
    }
    Some(ButtonEvent::Pressed(index_button(payload[0])?))
}

/// 索引码表（idx → 语义 button_id）。
fn index_button(idx: u8) -> Option<&'static str> {
    match idx {
        0x01 => Some("power"),
        0x02 => Some("play_pause"),
        0x03 => Some("up"),
        0x04 => Some("down"),
        0x05 => Some("left"),
        0x06 => Some("right"),
        0x07 => Some("ok"),
        0x08 => Some("mute"),
        0x09 => Some("menu"),
        0x0A => Some("home"),
        0x0B => Some("back"),
        0x0C => Some("volume_up"),
        0x0D => Some("volume_down"),
        0x0E => Some("youtube"),
        0x0F => Some("netflix"),
        0x10 => Some("custom"),
        0x11 => Some("input"),
        0x12 => Some("mic"),
        _ => None,
    }
}

/// Consumer Usage 码表（16-bit → 语义 button_id）。
fn usage_button(usage: u16) -> Option<&'static str> {
    match usage {
        0x019E => Some("power"),
        0x00CD => Some("play_pause"),
        0x0042 => Some("up"),
        0x0043 => Some("down"),
        0x0044 => Some("left"),
        0x0045 => Some("right"),
        0x0041 => Some("ok"),
        0x00E2 => Some("mute"),
        0x0221 => Some("menu"),
        0x0223 => Some("home"),
        0x0224 => Some("back"),
        0x00E9 => Some("volume_up"),
        0x00EA => Some("volume_down"),
        0x0077 => Some("youtube"),
        0x0078 => Some("netflix"),
        0x0079 => Some("custom"),
        0x0089 | 0x0189 => Some("input"),
        0x00C1 => Some("mic"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 8 字节索引 ----

    #[test]
    fn eight_byte_index_power() {
        assert_eq!(
            parse_button_report(&[0x01, 0, 0, 0, 0, 0, 0, 0]),
            Some(ButtonEvent::Pressed("power"))
        );
    }

    #[test]
    fn eight_byte_all_zero_is_release() {
        assert_eq!(
            parse_button_report(&[0, 0, 0, 0, 0, 0, 0, 0]),
            Some(ButtonEvent::Released)
        );
    }

    #[test]
    fn eight_byte_nonzero_tail_is_rejected() {
        assert_eq!(parse_button_report(&[0x01, 0x01, 0, 0, 0, 0, 0, 0]), None);
    }

    // ---- 1 字节索引 ----

    #[test]
    fn one_byte_index_ok() {
        assert_eq!(
            parse_button_report(&[0x07]),
            Some(ButtonEvent::Pressed("ok"))
        );
    }

    #[test]
    fn one_byte_zero_is_release() {
        assert_eq!(parse_button_report(&[0x00]), Some(ButtonEvent::Released));
    }

    #[test]
    fn one_byte_unknown_index_is_none() {
        assert_eq!(parse_button_report(&[0x13]), None);
        assert_eq!(parse_button_report(&[0x7F]), None);
    }

    // ---- 2 字节载荷 ----

    #[test]
    fn two_byte_index_decodes_first_key_only() {
        assert_eq!(
            parse_button_report(&[0x03, 0x04]),
            Some(ButtonEvent::Pressed("up"))
        );
    }

    #[test]
    fn two_byte_all_zero_is_release() {
        assert_eq!(
            parse_button_report(&[0x00, 0x00]),
            Some(ButtonEvent::Released)
        );
    }

    #[test]
    fn two_byte_consumer_usage_play_pause() {
        // 9E 01 = 0x019E 电源；CD 00 = 0x00CD 播放/暂停
        assert_eq!(
            parse_button_report(&[0xCD, 0x00]),
            Some(ButtonEvent::Pressed("play_pause"))
        );
    }

    #[test]
    fn two_byte_consumer_usage_power() {
        assert_eq!(
            parse_button_report(&[0x9E, 0x01]),
            Some(ButtonEvent::Pressed("power"))
        );
    }

    #[test]
    fn two_byte_consumer_usage_input_alt() {
        // 0x0189 也接受为 input
        assert_eq!(
            parse_button_report(&[0x89, 0x01]),
            Some(ButtonEvent::Pressed("input"))
        );
    }

    #[test]
    fn atvv_audio_stop_is_not_play_pause() {
        // ATVV AUDIO_STOP（00 02）不得被 2 字节索引误读为播放/暂停
        assert_eq!(parse_button_report(&[0x00, 0x02]), None);
    }

    // ---- 3 字节带 Report ID 头 ----

    #[test]
    fn three_byte_report_id_index() {
        assert_eq!(
            parse_button_report(&[0x01, 0x0C, 0x00]),
            Some(ButtonEvent::Pressed("volume_up"))
        );
    }

    #[test]
    fn three_byte_report_id_index_zero_is_release() {
        assert_eq!(
            parse_button_report(&[0x01, 0x00, 0x00]),
            Some(ButtonEvent::Released)
        );
    }

    #[test]
    fn three_byte_report_id_usage_power() {
        assert_eq!(
            parse_button_report(&[0x02, 0x9E, 0x01]),
            Some(ButtonEvent::Pressed("power"))
        );
    }

    #[test]
    fn three_byte_report_id_usage_input() {
        assert_eq!(
            parse_button_report(&[0x02, 0x89, 0x01]),
            Some(ButtonEvent::Pressed("input"))
        );
    }

    #[test]
    fn three_byte_unknown_report_id_is_none() {
        assert_eq!(parse_button_report(&[0x03, 0x01, 0x00]), None);
    }

    // ---- 长度与未知码 ----

    #[test]
    fn empty_payload_is_none() {
        assert_eq!(parse_button_report(&[]), None);
    }

    #[test]
    fn unsupported_lengths_are_none() {
        assert_eq!(parse_button_report(&[0x01, 0x00, 0x00, 0x00]), None);
        assert_eq!(parse_button_report(&[0x01, 0x00, 0x00, 0x00, 0x00]), None);
        assert_eq!(parse_button_report(&[0x01, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn unknown_consumer_usage_is_none() {
        assert_eq!(parse_button_report(&[0x02, 0xFF, 0xFF]), None);
    }

    // ---- 码表一致性 ----

    #[test]
    fn index_table_and_usage_table_agree() {
        for (i, &usage) in INDEXED_USAGES.iter().enumerate() {
            let idx = (i + 1) as u8;
            assert_eq!(
                index_button(idx),
                usage_button(usage),
                "idx {:#04X} 与 usage {:#06X} 语义不一致",
                idx,
                usage
            );
        }
    }

    #[test]
    fn every_index_decodes_to_expected_id() {
        let cases: &[(u8, &str); 18] = &[
            (0x01, "power"),
            (0x02, "play_pause"),
            (0x03, "up"),
            (0x04, "down"),
            (0x05, "left"),
            (0x06, "right"),
            (0x07, "ok"),
            (0x08, "mute"),
            (0x09, "menu"),
            (0x0A, "home"),
            (0x0B, "back"),
            (0x0C, "volume_up"),
            (0x0D, "volume_down"),
            (0x0E, "youtube"),
            (0x0F, "netflix"),
            (0x10, "custom"),
            (0x11, "input"),
            (0x12, "mic"),
        ];
        for &(idx, id) in cases {
            assert_eq!(
                parse_button_report(&[idx]),
                Some(ButtonEvent::Pressed(id)),
                "idx {:#04X} 应解析为 {id}",
                idx
            );
        }
    }
}
