//! G9N9N（Google Chromecast 语音遥控器）GATT 连接 + 按键捕获。
//!
//! T1 建连接/断开/重试骨架；T3 在 monitor 会话里订阅 HID over GATT
//! 服务 0x1812 notify，按键报文经 hid 模块复用小米发射管道；语音留给 T4。
//! 小米链路零改动（本模块复用其纯函数与发射管道，不改其行为）。

use crate::bridges::g9n9n::{is_g9n9n_candidate, G9N9NSignal};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::AppHandle;

/// 运行时停止标志（点击「断开」时置位）
#[derive(Default)]
pub struct G9N9NRuntime {
    stop: AtomicBool,
    running: AtomicBool,
    /// 串行化 start/stop 迁移；重复 start 幂等。
    pub(crate) lifecycle: Mutex<()>,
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

/// 电池服务 UUID（0x180F，T6 电量显示；同样走 FromIdAsync 打开）。
const BATTERY_SERVICE_UUID: u128 = 0x0000180f_0000_1000_8000_00805f9b34fb;

#[derive(Debug, Clone)]
pub struct G9N9NCandidate {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
    /// ATVV 服务 AQS 接口 Id（FromIdAsync 打开语音服务的依据）
    pub atvv_interface_id: String,
    /// HID 服务 AQS 接口 Id（FromIdAsync 打开按键服务的依据）
    pub hid_interface_id: String,
    /// 电池服务 AQS 接口 Id（FromIdAsync 打开电量服务的依据）
    pub battery_interface_id: String,
}

#[derive(Debug, Clone)]
pub struct G9N9NConnection {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
    /// ATVV 服务 AQS 接口 Id（供 monitor 会话 FromIdAsync 打开）
    pub atvv_interface_id: String,
    /// HID 服务 AQS 接口 Id（供 monitor 会话 FromIdAsync 打开）
    pub hid_interface_id: String,
    /// 电池服务 AQS 接口 Id（供 monitor 会话 FromIdAsync 打开）
    pub battery_interface_id: String,
}

/// 枚举已配对的 G9N9N 候选设备（非 Windows 返回空表）
pub fn discover_g9n9n_candidates() -> Vec<G9N9NCandidate> {
    #[cfg(target_os = "windows")]
    {
        windows_discover_g9n9n_candidates().unwrap_or_else(|e| {
            log::warn!("G9N9N 设备枚举失败: {e}");
            Vec::new()
        })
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

/// 保持连接监控 + HID notify 按键订阅，直到 stop 置位或设备断开
pub fn monitor_connection(
    conn: &G9N9NConnection,
    runtime: Arc<G9N9NRuntime>,
) -> Result<(), String> {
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

/// 按服务 UUID 枚举已配对 BLE 设备的 AQS 接口 Id 行（名称, 接口 Id）。
///
/// FromIdAsync 打开服务的依据：与小米 input_session 同款选择器路径
/// （真机验证：GATT 服务选择器在此机有效）。
#[cfg(target_os = "windows")]
fn enumerate_service_interfaces(service_uuid: u128) -> Result<Vec<(String, String)>, String> {
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService;
    use windows::Devices::Enumeration::DeviceInformation;

    let selector = GattDeviceService::GetDeviceSelectorFromUuid(GUID::from_u128(service_uuid))
        .map_err(|e| format!("GetDeviceSelectorFromUuid({service_uuid:032x}) 失败: {e}"))?;
    let collection = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .map_err(|e| format!("FindAllAsyncAqsFilter 失败: {e}"))?
        .get()
        .map_err(|e| format!("枚举 GATT 接口失败: {e}"))?;
    let size = collection.Size().map_err(|e| format!("Size 失败: {e}"))?;
    let mut rows = Vec::with_capacity(size as usize);
    for i in 0..size {
        let info = collection
            .GetAt(i)
            .map_err(|e| format!("GetAt({i}) 失败: {e}"))?;
        let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
        let id = info.Id().map(|n| n.to_string()).unwrap_or_default();
        rows.push((name, id));
    }
    Ok(rows)
}

/// 一行枚举结果 → (归一化地址, address_u64)。
/// 识别不通过或 MAC 提取失败返回 None（调用方留痕）。
#[cfg(target_os = "windows")]
fn validated_row(
    name: &str,
    id: &str,
    unmatched: &mut Vec<String>,
    mac_failed: &mut Vec<String>,
) -> Option<(String, u64)> {
    let signal = g9n9n_signal_from_interface(name, id);
    if !is_g9n9n_candidate(&signal) {
        unmatched.push(format!("{name} [{id}]"));
        return None;
    }
    let mac = match crate::bridges::xiaomi::connect::regex_lite_find_mac(&id.to_lowercase()) {
        Some(mac) => mac,
        None => {
            mac_failed.push(format!("{name} [{id}]"));
            return None;
        }
    };
    let address = match crate::bridges::xiaomi::connect::normalize_bluetooth_address(&mac) {
        Ok(address) => address,
        Err(e) => {
            mac_failed.push(format!("{name} [{id}] 归一化失败: {e}"));
            return None;
        }
    };
    let address_u64 = match crate::bridges::xiaomi::connect::address_to_u64(&address) {
        Ok(v) => v,
        Err(e) => {
            mac_failed.push(format!("{name} [{id}] 地址转换失败: {e}"));
            return None;
        }
    };
    Some((address, address_u64))
}

#[cfg(target_os = "windows")]
fn windows_discover_g9n9n_candidates() -> Result<Vec<G9N9NCandidate>, String> {
    // WinRT 异步枚举要求调用线程初始化 COM（设备选择 IPC 跑在 tokio
    // spawn_blocking 线程上，默认未初始化）。缺这一步会静默返回空表。
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    // 双选择器枚举：ATVV（语音）+ HID 0x1812（按键）+ 电池 0x180F（电量）
    // 各取 AQS 接口 Id，monitor 会话用 FromIdAsync 打开服务（走配对设备接口 Id，
    // 避开系统 HID 客户端占用——真机 2026-12-04 实证：设备对象服务发现路径对
    // HID/ATVV 特征发现返回 AccessDenied，小米 FromIdAsync 路径同机有效）。
    // 设备对象在 monitor 里仅保留 BLE 连接状态监听用途（票 T10 方案 4）。
    let atvv_rows = enumerate_service_interfaces(crate::bridges::g9n9n::voice::ATVV_SERVICE_UUID)?;
    let hid_rows = enumerate_service_interfaces(crate::bridges::g9n9n::hid::HID_SERVICE)?;
    let battery_rows = enumerate_service_interfaces(BATTERY_SERVICE_UUID)?;

    let mut unmatched: Vec<String> = Vec::new();
    let mut mac_failed: Vec<String> = Vec::new();
    // key = 归一化 MAC 地址；同一设备两个选择器各产出一条记录，按地址合并
    let mut by_address: std::collections::HashMap<String, G9N9NCandidate> =
        std::collections::HashMap::new();

    for (name, id) in &atvv_rows {
        if let Some((address, address_u64)) =
            validated_row(name, id, &mut unmatched, &mut mac_failed)
        {
            by_address
                .entry(address.clone())
                .and_modify(|c| c.atvv_interface_id = id.clone())
                .or_insert_with(move || G9N9NCandidate {
                    name: name.trim().to_string(),
                    address,
                    address_u64,
                    atvv_interface_id: id.clone(),
                    hid_interface_id: String::new(),
                    battery_interface_id: String::new(),
                });
        }
    }
    for (name, id) in &hid_rows {
        if let Some((address, address_u64)) =
            validated_row(name, id, &mut unmatched, &mut mac_failed)
        {
            by_address
                .entry(address.clone())
                .and_modify(|c| c.hid_interface_id = id.clone())
                .or_insert_with(move || G9N9NCandidate {
                    name: name.trim().to_string(),
                    address,
                    address_u64,
                    atvv_interface_id: String::new(),
                    hid_interface_id: id.clone(),
                    battery_interface_id: String::new(),
                });
        }
    }
    for (name, id) in &battery_rows {
        if let Some((address, address_u64)) =
            validated_row(name, id, &mut unmatched, &mut mac_failed)
        {
            by_address
                .entry(address.clone())
                .and_modify(|c| c.battery_interface_id = id.clone())
                .or_insert_with(move || G9N9NCandidate {
                    name: name.trim().to_string(),
                    address,
                    address_u64,
                    atvv_interface_id: String::new(),
                    hid_interface_id: String::new(),
                    battery_interface_id: id.clone(),
                });
        }
    }

    let mut candidates: Vec<G9N9NCandidate> = by_address.into_values().collect();
    candidates.sort_by(|a, b| a.address.cmp(&b.address));
    if candidates.is_empty() && !unmatched.is_empty() {
        log::warn!(
            "G9N9N 识别规则未匹配任何候选；暴露 ATVV/HID 服务的设备清单（名称 [接口 Id]）：{}",
            unmatched.join(" ; ")
        );
    }
    if !mac_failed.is_empty() {
        log::warn!(
            "G9N9N 识别命中但 MAC 提取失败（已忽略）：{}",
            mac_failed.join(" ; ")
        );
    }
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
        let address = crate::bridges::xiaomi::connect::normalize_bluetooth_address(addr)?;
        let address_u64 = crate::bridges::xiaomi::connect::address_to_u64(&address)?;
        candidates
            .iter()
            .find(|c| c.address == address)
            .cloned()
            .or_else(|| {
                Some(G9N9NCandidate {
                    name: "G9N9N".into(),
                    address,
                    address_u64,
                    atvv_interface_id: String::new(),
                    hid_interface_id: String::new(),
                    battery_interface_id: String::new(),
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

    // T3：按键订阅在 monitor 会话里建立（事件驱动 notify，见
    // windows_monitor_connection）；语音通道留给 T4。
    log::info!("G9N9N connected remote={name} (HID notify 订阅在 monitor 会话)");

    Ok(G9N9NConnection {
        name: if name.is_empty() {
            candidate.name.clone()
        } else {
            name
        },
        address: candidate.address.clone(),
        address_u64: candidate.address_u64,
        atvv_interface_id: candidate.atvv_interface_id.clone(),
        hid_interface_id: candidate.hid_interface_id.clone(),
        battery_interface_id: candidate.battery_interface_id.clone(),
    })
}

/// FromIdAsync 打开 GATT 服务（SharedReadOnly 优先，失败放宽 SharedReadAndWrite）。
/// hid.rs / voice.rs 共用，避免两处打开形状漂移（对齐小米
/// subscribe_atvv_from_interface 的 SharedReadOnly→SharedReadAndWrite 顺序）。
#[cfg(target_os = "windows")]
pub(crate) fn open_gatt_service_from_id(
    interface_id: &str,
    label: &str,
) -> Result<
    windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    String,
> {
    use windows::core::HSTRING;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{GattDeviceService, GattSharingMode};

    let id = HSTRING::from(interface_id);
    let service = GattDeviceService::FromIdAsync(&id)
        .map_err(|e| format!("{label} FromIdAsync 失败: {e}"))?
        .get()
        .map_err(|e| format!("{label} FromId get 失败: {e}"))?;

    if let Err(e) = service
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
    {
        log::warn!("{label} SharedReadOnly 打开失败: {e}，尝试 SharedReadAndWrite");
        service
            .OpenAsync(GattSharingMode::SharedReadAndWrite)
            .and_then(|op| op.get())
            .map_err(|e| format!("{label} 服务打开失败: {e}"))?;
    }
    Ok(service)
}

/// HID 按键订阅结果：订阅失败不拆会话（保留连接等待），UI 明示原因。
#[cfg(target_os = "windows")]
enum SubscribeOutcome {
    Subscribed,
    ServiceMissing,
    Failed(String),
}

#[cfg(target_os = "windows")]
fn windows_monitor_connection(
    conn: &G9N9NConnection,
    runtime: Arc<G9N9NRuntime>,
) -> Result<(), String> {
    use crate::bridges::g9n9n::hid;
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothLEDevice};
    use windows::Foundation::TypedEventHandler;

    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    // AppHandle 静态槽（bind_app 由 lib.rs setup 绑定，小米
    // voice_meter/conflict_guard 同款先例）；未绑定时按键只解析不发射。
    let app = hid::bound_app();
    if app.is_none() {
        log::warn!("G9N9N AppHandle 未绑定（bind_app 待接入），按键报文只解析不发射");
    }

    let device = BluetoothLEDevice::FromBluetoothAddressAsync(conn.address_u64)
        .map_err(|e| format!("FromBluetoothAddressAsync 失败: {e}"))?
        .get()
        .map_err(|e| format!("打开 BLE 设备失败: {e}（请确认遥控器在范围内并已唤醒）"))?;

    // 遥控器休眠时 BLE 链路未建立：与小米 input_session 同语义，
    // 短暂复查后仍非连接即判定「等遥控器」。
    const CONNECT_STATE_WAIT: usize = 4;
    let mut connected = false;
    for _ in 0..CONNECT_STATE_WAIT {
        match device.ConnectionStatus() {
            Ok(BluetoothConnectionStatus::Connected) => {
                connected = true;
                break;
            }
            Ok(_) => {}
            Err(e) => return Err(format!("读取连接状态失败: {e}")),
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    if !connected {
        return Err("G9N9N 遥控器未连接（等待按键唤醒）".into());
    }

    // 断连监听：设备侧断开时唤醒等待循环（对齐小米 ConnectionStatusChanged 先例）
    let disconnect = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let disconnect_w = std::sync::Arc::clone(&disconnect);
    let conn_token = device
        .ConnectionStatusChanged(&TypedEventHandler::new(
            move |sender: &Option<BluetoothLEDevice>, _args| {
                if let Some(dev) = sender {
                    if let Ok(status) = dev.ConnectionStatus() {
                        if status == BluetoothConnectionStatus::Disconnected {
                            log::warn!("G9N9N remote disconnected (monitor)");
                            disconnect_w.store(true, Ordering::SeqCst);
                        }
                    }
                }
                Ok(())
            },
        ))
        .map_err(|e| format!("ConnectionStatusChanged: {e}"))?;

    // T3：HID over GATT notify 按键订阅（事件驱动，无轮询）。
    // FromIdAsync 打开服务（走配对设备接口 Id，避开系统 HID 客户端占用）；
    // 接口 Id 缺失（配置地址直连兜底）时退回设备服务发现路径。
    // 订阅失败不拆会话：保留连接等待，只提示用户；GATT 服务发现失败才视为链路问题返回 Err 触发重连。
    let session = std::sync::Arc::new(hid::ButtonSession::new());
    let mut tokens = Vec::new();
    let hid_outcome = if conn.hid_interface_id.is_empty() {
        match hid::find_hid_service(&device) {
            Ok(Some(service)) => match hid::subscribe_hid_over_gatt(&app, &service, &session) {
                Ok(t) => {
                    tokens = t;
                    SubscribeOutcome::Subscribed
                }
                Err(e) => SubscribeOutcome::Failed(e),
            },
            Ok(None) => SubscribeOutcome::ServiceMissing,
            Err(e) => {
                let _ = device.RemoveConnectionStatusChanged(conn_token);
                return Err(format!("G9N9N GATT 服务发现失败: {e}"));
            }
        }
    } else {
        match hid::subscribe_hid_over_gatt_from_id(&app, &conn.hid_interface_id, &session) {
            Ok(t) => {
                tokens = t;
                SubscribeOutcome::Subscribed
            }
            Err(e) => SubscribeOutcome::Failed(e),
        }
    };
    match hid_outcome {
        SubscribeOutcome::Subscribed => {
            if let Some(a) = app.as_ref() {
                crate::bridges::xiaomi::key_log::emit_message(
                    a,
                    "G9N9N HID 按键已订阅（notify）",
                );
            }
        }
        SubscribeOutcome::ServiceMissing => {
            log::warn!("G9N9N HID service 0x1812 not found");
            if let Some(a) = app.as_ref() {
                crate::bridges::xiaomi::key_log::emit_message(
                    a,
                    "未找到 HID 服务 0x1812（按键不可用）",
                );
            }
        }
        SubscribeOutcome::Failed(e) => {
            log::warn!("G9N9N HID subscribe failed: {e}");
            if let Some(a) = app.as_ref() {
                crate::bridges::xiaomi::key_log::emit_message(
                    a,
                    &format!("G9N9N HID 按键订阅失败: {e}"),
                );
            }
        }
    }

    // T4 接线：ATVV 语音会话（FromIdAsync 打开服务 + Control/Audio notify
    // 事件驱动状态机）。失败不拆会话：按键与电量仍可用，仅语音不可用。
    if let Some(a) = app.as_ref() {
        match crate::bridges::g9n9n::voice::start_voice_session(a, &device, &conn.atvv_interface_id) {
            Ok(()) => {
                crate::bridges::xiaomi::key_log::emit_message(a, "G9N9N ATVV 语音通道已订阅");
            }
            Err(e) => log::warn!("G9N9N ATVV 订阅失败: {e}"),
        }
    }

    // T6：电池服务 0x180F / 特征 0x2A19 notify 订阅，电量复用小米显示管道。
    // FromIdAsync 打开（接口 Id 缺失时退回设备服务发现）。
    if app.is_some() {
        if conn.battery_interface_id.is_empty() {
            subscribe_battery_from_device(app.clone(), &device, &mut tokens);
        } else if let Err(e) =
            subscribe_battery_from_id(app.clone(), &conn.battery_interface_id, &mut tokens)
        {
            log::warn!("G9N9N BATTERY FromIdAsync 失败: {e}，退回设备服务发现");
            subscribe_battery_from_device(app.clone(), &device, &mut tokens);
        }
    }

    while runtime.is_running() && !runtime.should_stop() && !disconnect.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }

    let _ = device.RemoveConnectionStatusChanged(conn_token);
    for (ch, token) in tokens {
        let _ = ch.RemoveValueChanged(token);
    }

    // 会话结束（stop 或断连）：停掉 ATVV 语音会话与保活线程。
    crate::bridges::g9n9n::voice::stop_voice_session();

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

/// T6：电池服务 0x180F / Battery Level 0x2A19 notify 订阅。
/// FromIdAsync 主路径（走配对设备接口 Id，与 HID/ATVV 同款理由）。
/// 仅在 monitor 会话内调用（Windows）。
#[cfg(target_os = "windows")]
fn subscribe_battery_from_id(
    app: Option<AppHandle>,
    interface_id: &str,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
) -> Result<(), String> {
    let service = open_gatt_service_from_id(interface_id, "BATTERY")?;
    subscribe_battery_core(app, service, tokens);
    Ok(())
}

/// 设备服务发现兜底（接口 Id 缺失时）：发现电池服务后委托核心。
#[cfg(target_os = "windows")]
fn subscribe_battery_from_device(
    app: Option<AppHandle>,
    device: &windows::Devices::Bluetooth::BluetoothLEDevice,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
) {
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService;

    const BATTERY_SERVICE: u128 = 0x0000180f_0000_1000_8000_00805f9b34fb;

    // Uncached 失败回退 Cached（与小米 input_session 同款 GATT 发现写法）
    let services_result = load_gatt_services(device);
    let Ok(services_result) = services_result else {
        log::warn!("G9N9N BATTERY 服务发现失败");
        return;
    };
    let services = match services_result.Services() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("G9N9N BATTERY Services: {e}");
            return;
        }
    };
    let count = match services.Size() {
        Ok(n) => n,
        Err(e) => {
            log::warn!("G9N9N BATTERY Size: {e}");
            return;
        }
    };
    let battery_guid = GUID::from_u128(BATTERY_SERVICE);
    let mut battery_service: Option<GattDeviceService> = None;
    for i in 0..count {
        let svc = match services.GetAt(i) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("G9N9N BATTERY GetAt({i}): {e}");
                return;
            }
        };
        if let Ok(uuid) = svc.Uuid() {
            if uuid == battery_guid {
                battery_service = Some(svc);
                break;
            }
        }
    }
    let Some(service) = battery_service else {
        log::info!("G9N9N BATTERY service 0x180F not found on device");
        return;
    };
    subscribe_battery_core(app, service, tokens);
}

/// 电池订阅核心：发现 Battery Level 0x2A19 + CCCD notify。
#[cfg(target_os = "windows")]
fn subscribe_battery_core(
    app: Option<AppHandle>,
    service: windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
) {
    use crate::bridges::{BridgeState, BridgeType};
    use tauri::Manager;
    use windows::core::GUID;
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
        GattCommunicationStatus, GattSharingMode,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::DataReader;

    const BATTERY_LEVEL: u128 = 0x00002a19_0000_1000_8000_00805f9b34fb;

    if let Err(e) = service.OpenAsync(GattSharingMode::SharedReadOnly) {
        log::warn!("G9N9N BATTERY OpenAsync: {e}");
    }

    let level_guid = GUID::from_u128(BATTERY_LEVEL);
    let result = service
        .GetCharacteristicsForUuidWithCacheModeAsync(level_guid, BluetoothCacheMode::Uncached)
        .map_err(|e| format!("BATTERY GetCharacteristics: {e}"))
        .and_then(|r| {
            r.get()
                .map_err(|e| format!("BATTERY GetCharacteristics get: {e}"))
        });
    let Ok(result) = result else {
        log::warn!("G9N9N BATTERY 特征值发现失败");
        return;
    };
    if result.Status().ok() != Some(GattCommunicationStatus::Success) {
        log::warn!(
            "G9N9N BATTERY characteristics status={:?}",
            result.Status().ok()
        );
        return;
    }
    let chars = match result.Characteristics() {
        Ok(c) => c,
        Err(e) => {
            log::warn!("G9N9N BATTERY Characteristics: {e}");
            return;
        }
    };
    if chars.Size().unwrap_or(0) == 0 {
        log::warn!("G9N9N BATTERY Level characteristic missing");
        return;
    }
    let ch = match chars.GetAt(0) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("G9N9N BATTERY GetAt: {e}");
            return;
        }
    };

    // BLE Battery Level (0x2A19) 把 0xFF 当作「未知」，其余按百分比截断
    // （与小米 input_session::battery_level_byte 同语义）。
    fn battery_level_byte(raw: u8) -> Option<u8> {
        if raw == 0xFF {
            None
        } else {
            Some(raw.min(100))
        }
    }

    // 通知：电量变化时刷新 UI（可选，失败不阻塞会话）
    let app2 = app.clone();
    let handler = TypedEventHandler::new(
        move |_sender: &Option<GattCharacteristic>,
              args: &Option<
            windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
        >| {
            if let Some(args) = args {
                if let Ok(buf) = args.CharacteristicValue() {
                    if let Ok(reader) = DataReader::FromBuffer(&buf) {
                        let len = reader.UnconsumedBufferLength().unwrap_or(0);
                        if len > 0 {
                            let mut data = [0u8; 1];
                            if reader.ReadBytes(&mut data).is_ok() {
                                let Some(level) = battery_level_byte(data[0]) else {
                                    return Ok(());
                                };
                                let changed = app2
                                    .as_ref()
                                    .and_then(|a| a.try_state::<BridgeState>())
                                    .map(|s| {
                                        s.get_info(BridgeType::G9N9N).battery_level != Some(level)
                                    })
                                    .unwrap_or(true);
                                if let Some(a) = app2.as_ref() {
                                    if let Some(state) = a.try_state::<BridgeState>() {
                                        state.update_device_info(
                                            BridgeType::G9N9N,
                                            None,
                                            None,
                                            Some(level),
                                        );
                                    }
                                    if changed {
                                        crate::bridges::xiaomi::key_log::emit_message(
                                            a,
                                            &format!("电量 {level}%"),
                                        );
                                    }
                                    log::info!(
                                        "G9N9N BATTERY notify level={level}% changed={changed}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        },
    );
    if let Ok(token) = ch.ValueChanged(&handler) {
        let cccd_ok = ch
            .WriteClientCharacteristicConfigurationDescriptorAsync(
                GattClientCharacteristicConfigurationDescriptorValue::Notify,
            )
            .and_then(|op| op.get())
            .map(|s| s == GattCommunicationStatus::Success)
            .unwrap_or(false);
        if cccd_ok {
            tokens.push((ch.clone(), token));
            log::info!("G9N9N BATTERY notify subscribed");
        } else {
            let _ = ch.RemoveValueChanged(token);
            log::info!("G9N9N BATTERY notify unsupported");
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn subscribe_battery_from_id(
    _app: Option<AppHandle>,
    _interface_id: &str,
    _tokens: &mut Vec<()>,
) {
}

/// GATT 服务发现（Uncached 失败回退 Cached），返回首个成功结果。
/// 与小米 input_session 的 GetGattServicesWithCacheModeAsync 用法同款。
#[cfg(target_os = "windows")]
fn load_gatt_services(
    device: &windows::Devices::Bluetooth::BluetoothLEDevice,
) -> Result<windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceServicesResult, String>
{
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;

    let op = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| format!("BATTERY GetGattServices: {e}"))?;
    let result = op
        .get()
        .map_err(|e| format!("BATTERY GetGattServices get: {e}"))?;
    if result.Status().ok() == Some(GattCommunicationStatus::Success) {
        return Ok(result);
    }

    let op = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Cached)
        .map_err(|e| format!("BATTERY GetGattServices(cached): {e}"))?;
    op.get()
        .map_err(|e| format!("BATTERY GetGattServices(cached) get: {e}"))
}
