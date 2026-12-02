//! G9N9N（Google Chromecast 语音遥控器）GATT 连接骨架。
//!
//! T1 只建连接/断开/重试骨架；按键（HID 消费页）与语音订阅留给 T3/T4。
//! 小米链路零改动，本模块独立。

use crate::bridges::g9n9n::{is_g9n9n_candidate, G9N9NSignal};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 运行时停止标志（点击「断开」时置位）
#[derive(Default)]
pub struct G9N9NRuntime {
    stop: AtomicBool,
    running: AtomicBool,
    /// 串行化 start/stop 迁移；重复 start 幂等。
    lifecycle: Mutex<()>,
}

impl G9N9NRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn clear_stop(&self) {
        self.stop.store(false, Ordering::SeqCst);
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn set_running(&self, value: bool) {
        self.running.store(value, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct G9N9NCandidate {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
}

#[derive(Debug, Clone)]
pub struct G9N9NConnection {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
}

/// 枚举已配对的 G9N9N 候选设备（非 Windows 返回空表）
pub fn discover_g9n9n_candidates() -> Vec<G9N9NCandidate> {
    #[cfg(target_os = "windows")]
    {
        windows_discover_g9n9n_candidates().unwrap_or_default()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// 发现 + 连接（阻塞，应在专用线程中调用）
pub fn discover_and_connect(configured_address: Option<&str>) -> Result<G9N9NConnection, String> {
    #[cfg(target_os = "windows")]
    {
        windows_discover_and_connect(configured_address)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = configured_address;
        Err("G9N9N 遥控器连接仅支持 Windows".into())
    }
}

/// 保持连接监控，直到 stop 置位或设备断开
pub fn monitor_connection(conn: &G9N9NConnection, runtime: Arc<G9N9NRuntime>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_monitor_connection(conn, runtime)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (conn, runtime);
        Err("G9N9N 遥控器连接仅支持 Windows".into())
    }
}

#[cfg(target_os = "windows")]
fn windows_discover_g9n9n_candidates() -> Result<Vec<G9N9NCandidate>, String> {
    use windows::core::HSTRING;
    use windows::Devices::Enumeration::DeviceInformation;

    // 仅枚举已配对的 BLE 设备（AEP 协议选择器 + IsPaired）
    let selector = HSTRING::from(
        "System.Devices.Aep.ProtocolId:={bb7bb05e-5972-42b5-94a5-3cc8dab9c8a7} AND System.Devices.Aep.IsPaired:=True",
    );
    let collection = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .map_err(|e| format!("FindAllAsyncAqsFilter 失败: {e}"))?
        .get()
        .map_err(|e| format!("枚举 BLE 设备失败: {e}"))?;

    let size = collection.Size().map_err(|e| format!("Size 失败: {e}"))?;
    let mut candidates: Vec<G9N9NCandidate> = Vec::new();

    for i in 0..size {
        let info = collection
            .GetAt(i)
            .map_err(|e| format!("GetAt({i}) 失败: {e}"))?;
        let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
        let id = info.Id().map(|n| n.to_string()).unwrap_or_default();
        let signal = g9n9n_signal_from_interface(&name, &id);
        if !is_g9n9n_candidate(&signal) {
            continue;
        }
        if let Some(mac) = crate::bridges::xiaomi::connect::regex_lite_find_mac(&id.to_lowercase()) {
            if let Ok(address) = crate::bridges::xiaomi::connect::normalize_bluetooth_address(&mac) {
                if let Ok(address_u64) =
                    crate::bridges::xiaomi::connect::address_to_u64(&address)
                {
                    // 同一设备可能枚举出多条 AEP 记录，按地址去重
                    if !candidates.iter().any(|c| c.address == address) {
                        candidates.push(G9N9NCandidate {
                            name: name.trim().to_string(),
                            address,
                            address_u64,
                        });
                    }
                }
            }
        }
    }
    candidates.sort_by(|a, b| a.address.cmp(&b.address));
    Ok(candidates)
}

/// 从 AQS 接口 Id 提取 VID/PID（形如 `&vid_18d1&pid_9450`），构造识别信号。
/// DIS 型号需要连接后读 GATT，枚举阶段为 None。
fn g9n9n_signal_from_interface(name: &str, interface_id: &str) -> G9N9NSignal {
    let folded = interface_id.to_lowercase();
    let mut signal = G9N9NSignal::from_name(name);
    if let Some(vid) = find_id_segment(&folded, "vid_") {
        signal.vid = u16::from_str_radix(&vid, 16).ok();
    }
    if let Some(pid) = find_id_segment(&folded, "pid_") {
        signal.pid = u16::from_str_radix(&pid, 16).ok();
    }
    signal
}

/// 接口 Id 中查找 `key_hexhex` 段（4 位十六进制）
fn find_id_segment(folded_id: &str, key: &str) -> Option<String> {
    let bytes = folded_id.as_bytes();
    let mut i = 0;
    while i + key.len() + 4 <= bytes.len() {
        if folded_id[i..].starts_with(key) {
            let slice = &folded_id[i + key.len()..i + key.len() + 4];
            if slice.chars().all(|c| c.is_ascii_hexdigit()) {
                return Some(slice.to_string());
            }
        }
        i += 1;
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_discover_and_connect(
    configured_address: Option<&str>,
) -> Result<G9N9NConnection, String> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    let candidates = windows_discover_g9n9n_candidates()?;
    log::info!("G9N9N discovery found {} candidate(s)", candidates.len());
    for c in &candidates {
        log::info!("  candidate name={} address={}", c.name, c.address);
    }

    let candidate = if let Some(addr) = configured_address.filter(|s| !s.trim().is_empty()) {
        let address = crate::bridges::xiaomi::connect::normalize_bluetooth_address(addr).ok()?;
        let address_u64 =
            crate::bridges::xiaomi::connect::address_to_u64(&address).ok()?;
        candidates
            .iter()
            .find(|c| c.address == address)
            .cloned()
            .or_else(|| {
                Some(G9N9NCandidate {
                    name: "G9N9N".into(),
                    address,
                    address_u64,
                })
            })
    } else if candidates.len() == 1 {
        Some(candidates[0].clone())
    } else {
        None
    };

    let Some(candidate) = candidate else {
        return Err(
            "未找到已配对的 G9N9N 遥控器。请先在 Windows 蓝牙设置中配对 Chromecast 语音遥控器"
                .into(),
        );
    };

    windows_open(&candidate)
}

#[cfg(target_os = "windows")]
fn windows_open(candidate: &G9N9NCandidate) -> Result<G9N9NConnection, String> {
    use windows::Devices::Bluetooth::BluetoothLEDevice;

    log::info!(
        "CONNECTING G9N9N remote={} address={}",
        candidate.name,
        candidate.address
    );

    let device = BluetoothLEDevice::FromBluetoothAddressAsync(candidate.address_u64)
        .map_err(|e| format!("FromBluetoothAddressAsync 失败: {e}"))?
        .get()
        .map_err(|e| {
            format!(
                "打开 BLE 设备失败: {}（请确认 Windows 已配对，且遥控器在范围内并已唤醒）",
                candidate.address
            )
        })?;

    let name = device
        .Name()
        .map(|n| n.to_string())
        .unwrap_or_else(|_| candidate.name.clone());

    // T3/T4：在这里发现 GATT 服务、订阅按键与语音通道。
    log::info!("G9N9N connected remote={name} (GATT 订阅待 T3/T4）");

    Ok(G9N9NConnection {
        name: if name.is_empty() {
            candidate.name.clone()
        } else {
            name
        },
        address: candidate.address.clone(),
        address_u64: candidate.address_u64,
    })
}

#[cfg(target_os = "windows")]
fn windows_monitor_connection(
    conn: &G9N9NConnection,
    runtime: Arc<G9N9NRuntime>,
) -> Result<(), String> {
    // 骨架：等用户停止。真正的断连监听由 T3 接入后补齐。
    while runtime.is_running() && !runtime.should_stop() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if runtime.should_stop() {
        Ok(())
    } else {
        Err("G9N9N 遥控器已断开连接".into())
    }
}

/// 可中断等待（与 xiaomi 同语义，供重连循环复用）
pub fn wait_interruptible(runtime: &G9N9NRuntime, total: std::time::Duration) -> bool {
    let slice = std::time::Duration::from_millis(200);
    let mut left = total;
    while left > std::time::Duration::ZERO {
        if runtime.should_stop() {
            return true;
        }
        let step = left.min(slice);
        std::thread::sleep(step);
        left = left.saturating_sub(step);
    }
    runtime.should_stop()
}
