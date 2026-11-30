pub mod shared;
pub mod xiaomi;

use parking_lot::RwLock;

/// Represents the type of bridge device
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BridgeType {
    Xiaomi,
}

impl std::fmt::Display for BridgeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeType::Xiaomi => write!(f, "小米遥控器"),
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
        }
    }

    pub fn update_status(&self, bridge_type: BridgeType, status: BridgeStatus) {
        let info = match bridge_type {
            BridgeType::Xiaomi => &self.xiaomi,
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
        }
    }
}

/// 本机时间 → epoch 毫秒。读不到系统时间时返回 0（界面会显示为久远值）。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
