pub mod g9n9n;
pub mod shared;
pub mod xiaomi;

use parking_lot::RwLock;

/// Represents the type of bridge device
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BridgeType {
    Xiaomi,
    G9N9N,
}

impl std::fmt::Display for BridgeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeType::Xiaomi => write!(f, "小米遥控器"),
            BridgeType::G9N9N => write!(f, "Google Chromecast 遥控器"),
        }
    }
}

impl BridgeType {
    /// 稳定机器名（用于持久化选择、配置文件名等，区别于展示用 Display）
    pub fn as_str(&self) -> &'static str {
        match self {
            BridgeType::Xiaomi => "xiaomi",
            BridgeType::G9N9N => "g9n9n",
        }
    }
}

/// Status of a bridge connection
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeStatus {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

impl serde::Serialize for BridgeStatus {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            BridgeStatus::Disconnected => serializer.serialize_str("Disconnected"),
            BridgeStatus::Connecting => serializer.serialize_str("Connecting"),
            BridgeStatus::Connected => serializer.serialize_str("Connected"),
            BridgeStatus::Error(msg) => serializer.serialize_str(&format!("Error|{}", msg)),
        }
    }
}

impl<'de> serde::Deserialize<'de> for BridgeStatus {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(match s.as_str() {
            "Disconnected" => BridgeStatus::Disconnected,
            "Connecting" => BridgeStatus::Connecting,
            "Connected" => BridgeStatus::Connected,
            _ if s.starts_with("Error|") => BridgeStatus::Error(s[6..].to_string()),
            _ => {
                log::warn!("Unknown BridgeStatus value: {s}, defaulting to Disconnected");
                BridgeStatus::Disconnected
            }
        })
    }
}

impl std::fmt::Display for BridgeStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeStatus::Disconnected => write!(f, "未连接"),
            BridgeStatus::Connecting => write!(f, "连接中..."),
            BridgeStatus::Connected => write!(f, "已连接"),
            BridgeStatus::Error(e) => write!(f, "错误: {}", e),
        }
    }
}

/// Device information returned to the frontend
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeviceInfo {
    pub bridge_type: BridgeType,
    pub status: BridgeStatus,
    pub device_name: Option<String>,
    pub device_address: Option<String>,
    pub battery_level: Option<u8>,
    /// 最后一次成功读到电量时的本机时间（epoch ms）。
    /// 界面据此标注读数年龄；None 表示从未读到过。
    #[serde(default)]
    pub battery_observed_at: Option<u64>,
}

/// Global bridge state shared across the application
pub struct BridgeState {
    pub xiaomi: RwLock<DeviceInfo>,
    pub g9n9n: RwLock<DeviceInfo>,
}

impl BridgeState {
    pub fn new() -> Self {
        Self {
            xiaomi: RwLock::new(DeviceInfo {
                bridge_type: BridgeType::Xiaomi,
                status: BridgeStatus::Disconnected,
                device_name: None,
                device_address: None,
                battery_level: None,
                battery_observed_at: None,
            }),
            g9n9n: RwLock::new(DeviceInfo {
                bridge_type: BridgeType::G9N9N,
                status: BridgeStatus::Disconnected,
                device_name: None,
                device_address: None,
                battery_level: None,
                battery_observed_at: None,
            }),
        }
    }

    pub fn update_status(&self, bridge_type: BridgeType, status: BridgeStatus) {
        let info = match bridge_type {
            BridgeType::Xiaomi => &self.xiaomi,
            BridgeType::G9N9N => &self.g9n9n,
        };
        let mut guard = info.write();
        let is_disconnected = status == BridgeStatus::Disconnected;
        guard.status = status;
        if is_disconnected {
            guard.device_name = None;
            guard.device_address = None;
            guard.battery_level = None;
            guard.battery_observed_at = None;
        }
    }

    /// Update device details without changing connection status. This keeps a
    /// late battery callback from resurrecting a disconnected device.
    pub fn update_device_info(
        &self,
        bridge_type: BridgeType,
        name: Option<String>,
        address: Option<String>,
        battery: Option<u8>,
    ) {
        let info = match bridge_type {
            BridgeType::Xiaomi => &self.xiaomi,
            BridgeType::G9N9N => &self.g9n9n,
        };
        let mut guard = info.write();
        if let Some(n) = name {
            guard.device_name = Some(n);
        }
        if let Some(a) = address {
            guard.device_address = Some(a);
        }
        if let Some(b) = battery {
            guard.battery_level = Some(b);
            guard.battery_observed_at = Some(now_ms());
        }
    }

    pub fn get_info(&self, bridge_type: BridgeType) -> DeviceInfo {
        match bridge_type {
            BridgeType::Xiaomi => self.xiaomi.read().clone(),
            BridgeType::G9N9N => self.g9n9n.read().clone(),
        }
    }
}

/// 设备枚举候选（前端设备选择用）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeviceCandidate {
    pub bridge_type: BridgeType,
    pub name: String,
    pub address: String,
}

/// 手动选择持久化格式：`"{bridge_type}:{address}"`
pub fn format_device_selection(bridge_type: BridgeType, address: &str) -> String {
    format!("{}:{}", bridge_type.as_str(), address)
}

/// 活跃设备解析：手动选择优先且不被扫描覆盖；无手动选择时恰好一个候选自动选中；
/// 多个候选或零候选 → None（等用户手动选）。
pub fn resolve_active_device(
    candidates: &[DeviceCandidate],
    manual_selection: Option<&str>,
) -> Option<DeviceCandidate> {
    if let Some(manual) = manual_selection {
        if let Some(c) = candidates
            .iter()
            .find(|c| format_device_selection(c.bridge_type, &c.address) == manual)
        {
            return Some(c.clone());
        }
    }
    if candidates.len() == 1 {
        return Some(candidates[0].clone());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(bridge_type: BridgeType, name: &str, address: &str) -> DeviceCandidate {
        DeviceCandidate {
            bridge_type,
            name: name.into(),
            address: address.into(),
        }
    }

    #[test]
    fn single_candidate_auto_selected() {
        let candidates = vec![candidate(
            BridgeType::G9N9N,
            "Google Chromecast Voice Remote",
            "AA:BB:CC:DD:EE:FF",
        )];
        let active = resolve_active_device(&candidates, None);
        assert_eq!(active.map(|c| c.address), Some("AA:BB:CC:DD:EE:FF".into()));
    }

    #[test]
    fn multiple_candidates_require_manual_selection() {
        let candidates = vec![
            candidate(BridgeType::Xiaomi, "MI RC", "11:22:33:44:55:66"),
            candidate(
                BridgeType::G9N9N,
                "Google Chromecast Voice Remote",
                "AA:BB:CC:DD:EE:FF",
            ),
        ];
        assert!(resolve_active_device(&candidates, None).is_none());
    }

    #[test]
    fn manual_selection_survives_next_scan() {
        let candidates = vec![
            candidate(BridgeType::Xiaomi, "MI RC", "11:22:33:44:55:66"),
            candidate(
                BridgeType::G9N9N,
                "Google Chromecast Voice Remote",
                "AA:BB:CC:DD:EE:FF",
            ),
        ];
        let manual = format_device_selection(BridgeType::G9N9N, "AA:BB:CC:DD:EE:FF");
        let active = resolve_active_device(&candidates, Some(&manual));
        assert_eq!(active.map(|c| c.bridge_type), Some(BridgeType::G9N9N));
    }

    #[test]
    fn stale_manual_selection_falls_back_to_single_candidate() {
        // 手动选的设备已不在候选里，且只剩一个候选 → 自动选中剩下的
        let candidates = vec![candidate(BridgeType::Xiaomi, "MI RC", "11:22:33:44:55:66")];
        let manual = format_device_selection(BridgeType::G9N9N, "AA:BB:CC:DD:EE:FF");
        let active = resolve_active_device(&candidates, Some(&manual));
        assert_eq!(active.map(|c| c.bridge_type), Some(BridgeType::Xiaomi));
    }

    #[test]
    fn no_candidates_no_active() {
        assert!(resolve_active_device(&[], None).is_none());
        assert!(resolve_active_device(&[], Some("xiaomi:11:22:33:44:55:66")).is_none());
    }

    #[test]
    fn bridge_type_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&BridgeType::G9N9N).unwrap(),
            "\"g9n9n\""
        );
        assert_eq!(
            serde_json::to_string(&BridgeType::Xiaomi).unwrap(),
            "\"xiaomi\""
        );
    }
}

/// 本机时间 → epoch 毫秒。读不到系统时间时返回 0（界面会显示为久远值）。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
