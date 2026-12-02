pub mod button_report;
pub mod connect;
pub mod hid;

/// G9N9N（Google Chromecast 语音遥控器）VID/PID 硬件 token。
pub const G9N9N_VID: u16 = 0x18D1;
pub const G9N9N_PID: u16 = 0x9450;
/// DIS（设备信息服务）型号标识。
pub const G9N9N_DIS_MODEL: &str = "A0";

/// 广播名归一化：小写，`_` 和 `-` 换成空格。
pub fn normalize_broadcast_name(name: &str) -> String {
    name.to_lowercase().replace(['_', '-'], " ")
}

/// 识别信号：广播名 + VID/PID + DIS 型号。设备差异表达为数据，规则集中在此。
#[derive(Debug, Clone)]
pub struct G9N9NSignal {
    pub name: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub dis_model: Option<String>,
}

impl G9N9NSignal {
    pub fn from_name(name: &str) -> Self {
        G9N9NSignal {
            name: name.into(),
            vid: None,
            pid: None,
            dis_model: None,
        }
    }
}

/// G9N9N 候选识别（纯函数）：
/// - 归一化广播名包含 chromecast 或 g9n9n；
/// - 或 VID 18D1 且 PID 9450；
/// - 或 DIS 型号 A0。
pub fn is_g9n9n_candidate(signal: &G9N9NSignal) -> bool {
    let folded_name = normalize_broadcast_name(&signal.name);
    let name_match = folded_name.contains("chromecast") || folded_name.contains("g9n9n");
    let hardware_match = signal.vid == Some(G9N9N_VID) && signal.pid == Some(G9N9N_PID);
    let dis_match = signal
        .dis_model
        .as_deref()
        .map(|m| normalize_broadcast_name(m) == G9N9N_DIS_MODEL.to_lowercase())
        .unwrap_or(false);
    name_match || hardware_match || dis_match
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_replaces_separators() {
        assert_eq!(
            normalize_broadcast_name("Chromecast_Voice-Remote"),
            "chromecast voice remote"
        );
        assert_eq!(normalize_broadcast_name("  G9N9N  "), "  g9n9n  ");
    }

    #[test]
    fn name_match_positive() {
        assert!(is_g9n9n_candidate(&G9N9NSignal::from_name(
            "Google Chromecast Voice Remote"
        )));
        assert!(is_g9n9n_candidate(&G9N9NSignal::from_name(
            "CHROMECAST_G9N9N"
        )));
        assert!(is_g9n9n_candidate(&G9N9NSignal::from_name("g9n9n")));
    }

    #[test]
    fn name_match_negative() {
        assert!(!is_g9n9n_candidate(&G9N9NSignal::from_name("MI RC")));
        assert!(!is_g9n9n_candidate(&G9N9NSignal::from_name(
            "Xiaomi Bluetooth Remote"
        )));
        assert!(!is_g9n9n_candidate(&G9N9NSignal::from_name(
            "Living Room TV"
        )));
    }

    #[test]
    fn hardware_match_positive() {
        let mut signal = G9N9NSignal::from_name("Some Unknown Remote");
        signal.vid = Some(G9N9N_VID);
        signal.pid = Some(G9N9N_PID);
        assert!(is_g9n9n_candidate(&signal));
    }

    #[test]
    fn hardware_match_negative() {
        let mut signal = G9N9NSignal::from_name("Some Unknown Remote");
        signal.vid = Some(0x2717); // 小米 2 Pro 的 VID
        signal.pid = Some(0x32B8);
        assert!(!is_g9n9n_candidate(&signal));
        signal.vid = Some(G9N9N_VID);
        signal.pid = Some(0x1234);
        assert!(!is_g9n9n_candidate(&signal));
    }

    #[test]
    fn dis_model_match_positive() {
        let mut signal = G9N9NSignal::from_name("Some Unknown Remote");
        signal.dis_model = Some("A0".into());
        assert!(is_g9n9n_candidate(&signal));
    }

    #[test]
    fn dis_model_match_negative() {
        let mut signal = G9N9NSignal::from_name("Some Unknown Remote");
        signal.dis_model = Some("A1".into());
        assert!(!is_g9n9n_candidate(&signal));
        signal.dis_model = Some("A0X".into());
        assert!(!is_g9n9n_candidate(&signal));
    }

    #[test]
    fn empty_signal_is_not_candidate() {
        assert!(!is_g9n9n_candidate(&G9N9NSignal::from_name("")));
    }
}

pub mod voice;
