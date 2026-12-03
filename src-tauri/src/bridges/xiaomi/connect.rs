//! 小米遥控器 2 Pro 连接 — 对齐 Python `atvv_live_bridge.py` 的发现/连接逻辑
//!
//! Python 不做 BLE 广播扫描，而是：
//! 1. 用 ATVV GATT UUID 的 AQS 选择器枚举 **已配对** 的 Windows 设备接口
//! 2. 按 VID/PID token / 设备名筛选小米 2 Pro
//! 3. `BluetoothLEDevice::FromBluetoothAddressAsync` 打开设备并校验 ATVV 服务

use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static ATVV_SUBSCRIBED: AtomicBool = AtomicBool::new(false);
static ATVV_AUDIO_SUBSCRIBED: AtomicBool = AtomicBool::new(false);

pub fn reset_atvv_subscribed() {
    ATVV_SUBSCRIBED.store(false, Ordering::SeqCst);
    ATVV_AUDIO_SUBSCRIBED.store(false, Ordering::SeqCst);
}

pub fn mark_atvv_subscribed(ok: bool) {
    ATVV_SUBSCRIBED.store(ok, Ordering::SeqCst);
    if !ok {
        ATVV_AUDIO_SUBSCRIBED.store(false, Ordering::SeqCst);
    }
    crate::bridges::xiaomi::voice_meter::force_emit_atvv_change();
}

pub fn mark_atvv_audio_subscribed(ok: bool) {
    ATVV_AUDIO_SUBSCRIBED.store(ok, Ordering::SeqCst);
}

pub fn atvv_audio_subscribed() -> bool {
    ATVV_AUDIO_SUBSCRIBED.load(Ordering::SeqCst)
}

pub fn wait_atvv_subscribed(timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if ATVV_SUBSCRIBED.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ATVV_SUBSCRIBED.load(Ordering::SeqCst)
}

pub fn atvv_subscribed() -> bool {
    ATVV_SUBSCRIBED.load(Ordering::SeqCst)
}

/// 语音链路分层诊断（只读）。code 供 UI/修复共用，禁止再靠文案正则反推。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDiag {
    /// ok | bridge_down | pair_missing | atvv_not_subscribed | discover_error
    pub code: &'static str,
    pub layer: &'static str,
    pub message: String,
}

pub fn diagnose_voice(bridge_alive: bool) -> VoiceDiag {
    if atvv_subscribed() && atvv_audio_subscribed() {
        return VoiceDiag {
            code: "ok",
            layer: "atvv",
            message: String::new(),
        };
    }
    if !bridge_alive {
        return VoiceDiag {
            code: "bridge_down",
            layer: "bridge",
            message: "桥接未运行。点「一键修复」或「启动」恢复监听。".into(),
        };
    }
    #[cfg(target_os = "windows")]
    {
        match windows_discover_candidates() {
            Ok(list) if list.is_empty() => VoiceDiag {
                code: "pair_missing",
                layer: "pair",
                message: "未在系统中找到已配对的小米遥控器。请打开 Windows 蓝牙设置，配对「MI RC」后重试。".into(),
            },
            Ok(_) => VoiceDiag {
                // 已能枚举到配对设备，但未订阅 → 闲置后通道掉线或遥控器休眠，不是没配对。
                // 实测遥控器静置后必须按一下才会重新建链，先让用户按，别让点修复。
                code: "atvv_not_subscribed",
                layer: "atvv",
                message: "遥控器在休眠或不在范围内。按一下遥控器任意键即可唤醒；仍未连上就把遥控器拿近电脑。".into(),
            },
            Err(e) => VoiceDiag {
                code: "discover_error",
                layer: "pair",
                message: format!("枚举蓝牙设备失败：{e}"),
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        VoiceDiag {
            code: "atvv_not_subscribed",
            layer: "atvv",
            message: "语音通道未就绪（仅 Windows 支持详细诊断）。".into(),
        }
    }
}

/// Android TV Voice-over-BLE 服务 UUID（与 Python `atvv_record.VOICE_SERVICE_UUID` 一致）
pub const VOICE_SERVICE_UUID: &str = "ab5e0001-5a21-4f05-bc7d-af01f617b664";

/// 小米遥控器 2 Pro 硬件 token（Windows 接口 ID 中的 VID/PID）
pub const XIAOMI_2_PRO_HARDWARE_TOKEN: &str = "dev_vid&012717_pid&32b8";

// 遥控器在不同固件/配对下会暴露不同名字。除硬件 token 匹配外，
// 名字匹配是第二道兜底，漏一个名字就可能选不到设备。
const XIAOMI_2_PRO_NAMES: &[&str] = &[
    "mi rc",
    "xiaomi bluetooth remote 2 pro",
    "小米蓝牙语音遥控器",
    "小米蓝牙遥控器 2 pro",
];

/// 运行时停止标志（点击「断开」时置位）
#[derive(Default)]
pub struct XiaomiRuntime {
    pub stop: AtomicBool,
    pub running: AtomicBool,
    /// Monotonic generation for GATT callbacks. A callback from an older
    /// generation must not mutate the current session.
    pub generation: AtomicU64,
    /// Set by the current GATT session when the device disconnects. This is
    /// separate from `running` so cleanup can finish before a new start.
    pub session_cancelled: AtomicBool,
    /// True only while the current GATT input session is being torn down.
    pub session_active: AtomicBool,
    /// Serializes start/stop transitions; repeated start is idempotent.
    pub lifecycle: Mutex<()>,
    /// 蓝牙异常断开标志（非用户主动断开时置位，用于托盘图标区分）
    pub abnormal_disconnect: AtomicBool,
    /// 需要重建连接会话的标志。
    ///
    /// 独立于 `running`：`running` 表示「桥接在跑」，会被前端读成 bridge_alive
    /// 去驱动托盘图标和修复弹窗。语音会话结束不代表桥接死了，所以不能动
    /// `running`（那会让托盘闪红、让「遥控器不在身边」判定失效）。
    /// 这个标志只唤醒重连循环：会话一结束就置位，让 monitor 返回、
    /// 循环进入下一轮重建会话。没人置位的话自动重连从未发生过。
    pub reconnect_pending: AtomicBool,
    /// 后端正在自动恢复中（会话已坏，正在重建）。
    ///
    /// 与 `reconnect_pending` 区别：后者在每轮尝试开始时清零，只用来唤醒
    /// monitor；这个标志一直为真直到真的恢复成功或彻底放弃，用来告诉前端
    /// 「不要弹一键修复，也不要提示用户处理」。
    pub auto_recovering: AtomicBool,
    /// 连续语音会话失败次数。用于给自动重连设上限，避免真故障时无限重启。
    pub atvv_fail_count: AtomicU32,
}

impl XiaomiRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.session_cancelled.store(true, Ordering::SeqCst);
    }

    pub fn cancel_session(&self) {
        self.session_cancelled.store(true, Ordering::SeqCst);
    }

    pub fn session_is_cancelled(&self) -> bool {
        self.session_cancelled.load(Ordering::SeqCst)
    }

    pub fn session_is_active(&self) -> bool {
        self.session_active.load(Ordering::SeqCst)
    }

    pub fn clear_stop(&self) {
        self.stop.store(false, Ordering::SeqCst);
        self.session_cancelled.store(false, Ordering::SeqCst);
        self.session_active.store(false, Ordering::SeqCst);
        self.abnormal_disconnect.store(false, Ordering::SeqCst);
        self.reconnect_pending.store(false, Ordering::SeqCst);
        self.auto_recovering.store(false, Ordering::SeqCst);
        self.atvv_fail_count.store(0, Ordering::SeqCst);
    }

    /// 语音会话结束（远端断开 / 遥控器休眠）：请求重连循环重建会话。
    ///
    /// 不置 `auto_recovering`：这不是软件故障，是「等遥控器」，
    /// 前端按 device_connected 显示等待状态即可。
    pub fn request_reconnect(&self) {
        self.reconnect_pending.store(true, Ordering::SeqCst);
    }

    /// 语音会话建立失败：请求重连并累加失败次数。
    /// 返回累计失败次数，供调用方判断是否已超过自动重连上限。
    pub fn report_session_failure(&self) -> u32 {
        self.reconnect_pending.store(true, Ordering::SeqCst);
        self.auto_recovering.store(true, Ordering::SeqCst);
        self.atvv_fail_count.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// 会话成功建立：失败计数清零，恢复标志解除，重新开始计算。
    pub fn clear_fail_count(&self) {
        self.atvv_fail_count.store(0, Ordering::SeqCst);
        self.auto_recovering.store(false, Ordering::SeqCst);
    }

    /// 放弃自动重连：解除恢复标志，让前端重新提示用户处理。
    pub fn give_up_auto_recover(&self) {
        self.auto_recovering.store(false, Ordering::SeqCst);
    }

    /// 新一轮尝试开始：清重连请求，让 monitor 继续等待。
    /// 注意不要在这里清失败计数和恢复标志——它们只在真的成功或放弃时归零。
    pub fn clear_reconnect_pending(&self) {
        self.reconnect_pending.store(false, Ordering::SeqCst);
    }

    pub fn reconnect_pending(&self) -> bool {
        self.reconnect_pending.load(Ordering::SeqCst)
    }

    pub fn is_auto_recovering(&self) -> bool {
        self.auto_recovering.load(Ordering::SeqCst)
    }

    pub fn atvv_fail_count(&self) -> u32 {
        self.atvv_fail_count.load(Ordering::SeqCst)
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn is_abnormal_disconnect(&self) -> bool {
        self.abnormal_disconnect.load(Ordering::SeqCst)
    }

    pub fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn is_current_generation(&self, generation: u64) -> bool {
        self.current_generation() == generation
    }
}

#[derive(Debug, Clone)]
pub struct XiaomiCandidate {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
    pub device_token: String,
    pub hardware_match: bool,
    /// DeviceInformation.Id —— GATT 服务接口路径，优先用于 FromIdAsync
    pub interface_id: String,
}

#[derive(Debug, Clone)]
pub struct XiaomiConnection {
    pub name: String,
    pub address: String,
    pub address_u64: u64,
    /// ATVV GATT 服务接口 Id（用于 FromId 订阅语音键）
    pub atvv_interface_id: String,
}

/// 规范化蓝牙地址为 `AA:BB:CC:DD:EE:FF`
pub fn normalize_bluetooth_address(value: &str) -> Result<String, String> {
    let compact: String = value
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_uppercase();
    if compact.len() != 12 {
        return Err(format!("蓝牙地址格式无效：{value}"));
    }
    Ok(compact
        .as_bytes()
        .chunks(2)
        .map(|c| std::str::from_utf8(c).unwrap_or("00"))
        .collect::<Vec<_>>()
        .join(":"))
}

pub fn device_token_from_address(value: &str) -> Result<String, String> {
    Ok(normalize_bluetooth_address(value)?
        .replace(':', "")
        .to_lowercase())
}

pub fn address_to_u64(address: &str) -> Result<u64, String> {
    let compact: String = address.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    u64::from_str_radix(&compact, 16).map_err(|e| format!("无效蓝牙地址 {address}: {e}"))
}

pub fn format_address(addr: u64) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        (addr >> 40) & 0xFF,
        (addr >> 32) & 0xFF,
        (addr >> 24) & 0xFF,
        (addr >> 16) & 0xFF,
        (addr >> 8) & 0xFF,
        addr & 0xFF,
    )
}

fn xiaomi_candidate_from_interface(name: &str, interface_id: &str) -> Option<XiaomiCandidate> {
    let folded_id = interface_id.to_lowercase();
    let folded_name = name.trim().to_lowercase();
    let hardware_match = folded_id.contains(XIAOMI_2_PRO_HARDWARE_TOKEN);
    let name_match = XIAOMI_2_PRO_NAMES.iter().any(|n| folded_name == *n);
    if !hardware_match && !name_match {
        return None;
    }

    // 接口 ID 中提取 12 位十六进制 MAC：..._a1b2c3d4e5f6#... 或 -a1b2c3d4e5f6\
    let re = regex_lite_find_mac(&folded_id)?;
    let token = re.to_lowercase();
    let address = normalize_bluetooth_address(&token).ok()?;
    let address_u64 = address_to_u64(&address).ok()?;
    Some(XiaomiCandidate {
        name: {
            let n = name.trim();
            if n.is_empty() {
                "MI RC".into()
            } else {
                n.to_string()
            }
        },
        address,
        address_u64,
        device_token: token,
        hardware_match,
        interface_id: interface_id.to_string(),
    })
}

/// 对齐 Python: `[_-]([0-9a-f]{12})(?:[#\\]|$)`
pub(crate) fn regex_lite_find_mac(folded_id: &str) -> Option<String> {
    let bytes = folded_id.as_bytes();
    let mut i = 0;
    while i + 13 <= bytes.len() {
        let c0 = bytes[i];
        if c0 == b'_' || c0 == b'-' {
            let slice = &folded_id[i + 1..i + 13];
            if slice.chars().all(|c| c.is_ascii_hexdigit()) {
                let next = bytes.get(i + 13).copied();
                let ok = match next {
                    None => true,
                    Some(b'#' | b'\\') => true,
                    _ => false,
                };
                if ok {
                    return Some(slice.to_string());
                }
            }
        }
        i += 1;
    }
    None
}

pub fn choose_xiaomi_2_pro_candidate(
    candidates: &[XiaomiCandidate],
    configured_address: Option<&str>,
) -> Option<XiaomiCandidate> {
    let configured_token = configured_address
        .and_then(|a| device_token_from_address(a).ok())
        .unwrap_or_default();

    if !configured_token.is_empty() {
        if let Some(c) = candidates
            .iter()
            .find(|c| c.device_token == configured_token)
        {
            return Some(c.clone());
        }
    }
    if candidates.len() == 1 {
        return Some(candidates[0].clone());
    }
    let hardware: Vec<_> = candidates
        .iter()
        .filter(|c| c.hardware_match)
        .cloned()
        .collect();
    if hardware.len() == 1 {
        return Some(hardware[0].clone());
    }
    None
}

/// 发现 + 连接（阻塞，应在专用线程中调用）
pub fn discover_and_connect(configured_address: Option<&str>) -> Result<XiaomiConnection, String> {
    #[cfg(target_os = "windows")]
    {
        return windows_discover_and_connect(configured_address);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = configured_address;
        Err("小米遥控器连接仅支持 Windows".into())
    }
}

/// 枚举已配对的小米候选设备（供设备选择 IPC 使用；非 Windows 返回空表）
pub fn discover_xiaomi_candidates() -> Vec<XiaomiCandidate> {
    #[cfg(target_os = "windows")]
    {
        windows_discover_candidates().unwrap_or_else(|e| {
            // 不静默吞错：枚举失败的真正原因必须留痕，否则界面只剩“未选择”。
            log::warn!("小米设备枚举失败: {e}");
            Vec::new()
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// 保持连接监控，直到 stop 置位或设备断开
pub fn monitor_connection(
    conn: &XiaomiConnection,
    stop: Arc<XiaomiRuntime>,
    app: Option<tauri::AppHandle>,
) -> Result<(), String> {
    if let Some(app) = app.clone() {
        crate::bridges::xiaomi::key_log::start_key_logger(
            app,
            Arc::clone(&stop),
            conn.address_u64,
            conn.atvv_interface_id.clone(),
        );
    }
    #[cfg(target_os = "windows")]
    {
        return windows_monitor_connection(conn.address_u64, stop);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (conn, stop, app);
        Err("小米遥控器连接仅支持 Windows".into())
    }
}

#[cfg(target_os = "windows")]
fn windows_discover_and_connect(
    configured_address: Option<&str>,
) -> Result<XiaomiConnection, String> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    let candidates = windows_discover_candidates()?;
    log::info!("Xiaomi discovery found {} candidate(s)", candidates.len());
    for c in &candidates {
        log::info!(
            "  candidate name={} address={} hw={}",
            c.name,
            c.address,
            c.hardware_match
        );
    }

    let candidate = if let Some(addr) = configured_address.filter(|s| !s.trim().is_empty()) {
        // 配置了地址：优先精确匹配；没有候选时仍尝试直接连接
        choose_xiaomi_2_pro_candidate(&candidates, Some(addr)).or_else(|| {
            let address = normalize_bluetooth_address(addr).ok()?;
            let address_u64 = address_to_u64(&address).ok()?;
            Some(XiaomiCandidate {
                name: "MI RC".into(),
                address: address.clone(),
                address_u64,
                device_token: device_token_from_address(&address).unwrap_or_default(),
                hardware_match: false,
                interface_id: String::new(),
            })
        })
    } else {
        choose_xiaomi_2_pro_candidate(&candidates, None)
    };

    let Some(candidate) = candidate else {
        if candidates.len() > 1 {
            return Err(format!(
                "发现 {} 个小米候选设备，请仅保留当前 2 Pro 配对后重试，或在设置中填写蓝牙地址",
                candidates.len()
            ));
        }
        return Err(
            "未找到已配对的小米遥控器 2 Pro。请先在 Windows 蓝牙设置中配对「MI RC」".into(),
        );
    };

    windows_open_and_verify(&candidate)
}

#[cfg(target_os = "windows")]
fn map_winrt_null(context: &str, err: windows::core::Error) -> String {
    // WinRT 异步成功但返回 null 时，windows-rs 常报 0x00000000「操作成功完成」
    let code = err.code().0 as u32;
    if code == 0 {
        format!("{context}：设备对象为空。请确认遥控器已在 Windows 配对，并拿近电脑后重试")
    } else {
        format!("{context}: {err}")
    }
}

#[cfg(target_os = "windows")]
fn windows_discover_candidates() -> Result<Vec<XiaomiCandidate>, String> {
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService;
    use windows::Devices::Enumeration::DeviceInformation;

    // WinRT 异步枚举要求调用线程初始化 COM。设备选择 IPC 跑在 tokio 的
    // spawn_blocking 线程上（未初始化），不在此处补初始化会以
    // CO_E_NOTINITIALIZED 失败——错误被上层 unwrap_or_default 吞掉，
    // 界面表现为“一台都没扫到”。S_FALSE / RPC_E_CHANGED_MODE 可忽略。
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    let uuid = GUID::from_u128(0xab5e0001_5a21_4f05_bc7d_af01f617b664);
    let selector = GattDeviceService::GetDeviceSelectorFromUuid(uuid)
        .map_err(|e| format!("GetDeviceSelectorFromUuid 失败: {e}"))?;

    let collection = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .map_err(|e| format!("FindAllAsyncAqsFilter 失败: {e}"))?
        .get()
        .map_err(|e| format!("枚举 GATT 接口失败: {e}"))?;

    let size = collection.Size().map_err(|e| format!("Size 失败: {e}"))?;
    let mut by_token: HashMap<String, XiaomiCandidate> = HashMap::new();

    for i in 0..size {
        let info = collection
            .GetAt(i)
            .map_err(|e| format!("GetAt({i}) 失败: {e}"))?;
        let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
        let id = info.Id().map(|n| n.to_string()).unwrap_or_default();
        if let Some(candidate) = xiaomi_candidate_from_interface(&name, &id) {
            let replace = match by_token.get(&candidate.device_token) {
                None => true,
                Some(existing) => candidate.hardware_match && !existing.hardware_match,
            };
            if replace {
                by_token.insert(candidate.device_token.clone(), candidate);
            }
        }
    }

    let mut list: Vec<_> = by_token.into_values().collect();
    list.sort_by_key(|c| (!c.hardware_match, c.device_token.clone()));
    Ok(list)
}

#[cfg(target_os = "windows")]
fn windows_open_and_verify(candidate: &XiaomiCandidate) -> Result<XiaomiConnection, String> {
    log::info!(
        "CONNECTING Xiaomi remote={} address={} interface={}",
        candidate.name,
        candidate.address,
        candidate.interface_id
    );

    // 对齐 v1.3.3：优先用 AQS 枚举到的 ATVV 接口 FromId + OpenAsync。
    // 跳过此步会导致后续 input_session FromId 返回空对象 (fromid_null)，
    // 只能走地址路径并常遇到 AccessDenied，音频信号/语音键 ATVV 全部失败。
    if !candidate.interface_id.is_empty() {
        match windows_open_via_gatt_interface(candidate) {
            Ok(conn) => return Ok(conn),
            Err(e) => {
                log::warn!("GATT FromId 路径失败，回退地址打开: {e}");
            }
        }
    }

    windows_open_via_address(candidate)
}

#[cfg(target_os = "windows")]
fn windows_open_via_gatt_interface(
    candidate: &XiaomiCandidate,
) -> Result<XiaomiConnection, String> {
    use windows::core::HSTRING;
    use windows::Devices::Bluetooth::BluetoothLEDevice;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattDeviceService, GattOpenStatus, GattSharingMode,
    };

    let id = HSTRING::from(candidate.interface_id.as_str());
    let service = GattDeviceService::FromIdAsync(&id)
        .map_err(|e| format!("GattDeviceService::FromIdAsync 失败: {e}"))?
        .get()
        .map_err(|e| map_winrt_null("打开 ATVV GATT 服务失败", e))?;

    // 新版 WinRT 需要显式 Open
    match service.OpenAsync(GattSharingMode::SharedReadOnly) {
        Ok(op) => match op.get() {
            Ok(status)
                if status == GattOpenStatus::Success || status == GattOpenStatus::AlreadyOpened => {
            }
            Ok(status) => {
                return Err(format!("打开 ATVV 服务状态异常: {status:?}"));
            }
            Err(e) => {
                // 部分系统 OpenAsync 不可用/失败时仍可继续读 DeviceId
                log::warn!("GattDeviceService::OpenAsync: {e}");
            }
        },
        Err(e) => log::warn!("GattDeviceService::OpenAsync 不可用: {e}"),
    }

    let device_id = service
        .DeviceId()
        .map_err(|e| format!("读取 GATT DeviceId 失败: {e}"))?;

    let device = BluetoothLEDevice::FromIdAsync(&device_id)
        .map_err(|e| format!("BluetoothLEDevice::FromIdAsync 失败: {e}"))?
        .get()
        .map_err(|e| map_winrt_null("通过 DeviceId 打开 BLE 设备失败", e))?;

    let name = device
        .Name()
        .map(|n| n.to_string())
        .unwrap_or_else(|_| candidate.name.clone());
    let addr = device.BluetoothAddress().unwrap_or(candidate.address_u64);

    log::info!(
        "CONNECTED via GATT interface remote={name} address={}",
        format_address(addr)
    );

    let atvv_iface = service
        .DeviceId()
        .map(|id| id.to_string())
        .unwrap_or_else(|_| candidate.interface_id.clone());
    if atvv_iface != candidate.interface_id {
        log::info!("ATVV service DeviceId={atvv_iface}");
    }

    // 已通过 ATVV 服务接口打开，视为 ATVV 可用
    Ok(XiaomiConnection {
        name: if name.is_empty() {
            candidate.name.clone()
        } else {
            name
        },
        address: format_address(addr),
        address_u64: addr,
        atvv_interface_id: atvv_iface,
    })
}

#[cfg(target_os = "windows")]
fn windows_open_via_address(candidate: &XiaomiCandidate) -> Result<XiaomiConnection, String> {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothLEDevice};

    let device = BluetoothLEDevice::FromBluetoothAddressAsync(candidate.address_u64)
        .map_err(|e| format!("FromBluetoothAddressAsync 失败: {e}"))?
        .get()
        .map_err(|e| map_winrt_null("打开 BLE 设备失败", e))?;

    let name = device
        .Name()
        .map(|n| n.to_string())
        .unwrap_or_else(|_| candidate.name.clone());
    if name.is_empty() && candidate.name.is_empty() {
        return Err(format!(
            "未找到已配对 BLE 设备: {}（请确认 Windows 已配对，且遥控器在范围内并已唤醒）",
            candidate.address
        ));
    }

    log::info!("CONNECTED remote={name}; discovering ATVV");

    let services_result = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| format!("GetGattServices 失败: {e}"))?
        .get()
        .map_err(|e| format!("GATT 服务发现失败: {e}"))?;

    let status = services_result
        .Status()
        .map_err(|e| format!("读取 GATT status 失败: {e}"))?;
    if status != GattCommunicationStatus::Success {
        return Err(format!("GATT 服务发现状态异常: {status:?}"));
    }

    let services = services_result
        .Services()
        .map_err(|e| format!("读取 Services 失败: {e}"))?;
    let count = services
        .Size()
        .map_err(|e| format!("Services.Size 失败: {e}"))?;

    let target_guid = windows::core::GUID::from_u128(0xab5e0001_5a21_4f05_bc7d_af01f617b664);
    let mut found_atvv = false;
    let mut atvv_interface_id = String::new();
    for i in 0..count {
        let svc = services
            .GetAt(i)
            .map_err(|e| format!("Service.GetAt 失败: {e}"))?;
        let uuid = svc.Uuid().map_err(|e| format!("Service.Uuid 失败: {e}"))?;
        if uuid == target_guid {
            found_atvv = true;
            if let Ok(id) = svc.DeviceId() {
                atvv_interface_id = id.to_string();
            }
            break;
        }
    }

    if !found_atvv {
        return Err(
            "已打开蓝牙设备，但未找到 ATVV 语音服务。请确认是小米遥控器 2 Pro (MI RC)".into(),
        );
    }

    if atvv_interface_id.is_empty() {
        atvv_interface_id = candidate.interface_id.clone();
    } else {
        log::info!("ATVV service DeviceId={atvv_interface_id}");
    }

    log::info!("ATVV DISCOVERED remote={name}");

    Ok(XiaomiConnection {
        name: if name.is_empty() {
            candidate.name.clone()
        } else {
            name
        },
        address: candidate.address.clone(),
        address_u64: candidate.address_u64,
        atvv_interface_id,
    })
}

#[cfg(target_os = "windows")]
fn windows_monitor_connection(
    _address_u64: u64,
    runtime: Arc<XiaomiRuntime>,
) -> Result<(), String> {
    // 断连由 input_session 在同一 BLE 句柄上监听；此处不再打开第三个句柄。
    let wait_start = std::time::Instant::now();
    while !runtime.running.load(Ordering::SeqCst)
        && !runtime.should_stop()
        && wait_start.elapsed() < Duration::from_secs(30)
    {
        std::thread::sleep(Duration::from_millis(50));
    }

    // 等三件事之一：用户停止、桥接已停、语音会话结束。
    // 语音会话结束必须能唤醒这里，否则重连循环永远不会进入下一轮，
    // 自动重连从未发生过（会话失败后只能靠用户手动点「一键修复」）。
    while !runtime.should_stop()
        && runtime.running.load(Ordering::SeqCst)
        && !runtime.reconnect_pending()
    {
        std::thread::sleep(Duration::from_millis(200));
    }
    // 只在用户主动停止时清 running。语音会话结束是「要重建会话」，
    // 不是「桥接死了」——running 保持 true，桥接活着，重连循环会自己接上。
    // 若这里清掉 running，前端会把 bridge_alive 读成 false 而误弹修复卡。
    if runtime.should_stop() {
        runtime.running.store(false, Ordering::SeqCst);
        Ok(())
    } else {
        log::warn!("Xiaomi remote disconnected");
        Err("遥控器已断开连接".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // 串行化：测试共用 ATVV_SUBSCRIBED 全局，并行会互踩
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn diagnose_codes() {
        let _g = TEST_LOCK.lock().unwrap();
        mark_atvv_subscribed(true);
        assert_eq!(diagnose_voice(false).code, "ok");
        reset_atvv_subscribed();
        let d = diagnose_voice(false);
        assert_eq!(d.code, "bridge_down");
        assert_eq!(d.layer, "bridge");
    }

    /// 会话失败必须让重连循环知道要重来。
    /// 回归点：以前 ATVV 会话失败没人上报，monitor 永远等不到信号，
    /// 自动重连从未发生，只能靠用户手动点「一键修复」。
    #[test]
    fn session_failure_requests_reconnect_and_counts() {
        let rt = XiaomiRuntime::new();
        assert!(!rt.reconnect_pending());
        assert!(!rt.is_auto_recovering());

        let first = rt.report_session_failure();
        assert_eq!(first, 1);
        assert!(rt.reconnect_pending(), "monitor 必须能被唤醒");
        assert!(rt.is_auto_recovering(), "前端需要知道软件在自愈");

        let second = rt.report_session_failure();
        assert_eq!(second, 2);
        assert_eq!(rt.atvv_fail_count(), 2);
    }

    /// 成功建立会话后失败计数归零，重新开始计算。
    #[test]
    fn success_resets_failure_budget() {
        let rt = XiaomiRuntime::new();
        rt.report_session_failure();
        rt.report_session_failure();
        assert_eq!(rt.atvv_fail_count(), 2);

        rt.clear_fail_count();
        assert_eq!(rt.atvv_fail_count(), 0);
        assert!(!rt.is_auto_recovering(), "恢复成功后不再算自动恢复中");
    }

    /// 放弃自动重连后必须解除恢复标志，否则前端永远不提示用户处理。
    #[test]
    fn give_up_clears_auto_recovering() {
        let rt = XiaomiRuntime::new();
        rt.report_session_failure();
        assert!(rt.is_auto_recovering());

        rt.give_up_auto_recover();
        assert!(!rt.is_auto_recovering());
    }

    /// 新一轮尝试不能清掉「正在自愈」标志，否则重建过程中前端会弹修复卡。
    /// 也不该清失败计数——计数只在真的成功时归零。
    #[test]
    fn new_attempt_keeps_recovering_flag_and_budget() {
        let rt = XiaomiRuntime::new();
        rt.report_session_failure();

        rt.clear_reconnect_pending();
        assert!(!rt.reconnect_pending(), "monitor 要能继续等待新会话");
        assert!(rt.is_auto_recovering(), "重建期间不能弹修复卡");
        assert_eq!(rt.atvv_fail_count(), 1, "失败预算不能每轮清零");
    }
}
