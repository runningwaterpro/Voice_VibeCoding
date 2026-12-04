//! 小米输入会话 — 对齐 Python `XiaomiGattHidSession` + ATVV Control
//!
//! - 返回键：HID usage `0xF1`（Windows kbdhid 丢弃）→ GATT HID Report
//! - 音量±：HID usage `0x80`/`0x81`（GATT）或由上层 VK 并行兜底
//! - 语音键：ATVV Control opcode `0x08`/`0x04`/`0x00`

use crate::bridges::xiaomi::buttons::XiaomiButton;
use crate::bridges::xiaomi::connect::{
    atvv_audio_subscribed, mark_atvv_audio_subscribed, mark_atvv_subscribed, reset_atvv_subscribed,
    XiaomiRuntime,
};
use crate::bridges::xiaomi::key_log::{
    button_label, emit_key_and_map, emit_key_phase, emit_message, KeyEmitGate,
};
use crate::bridges::xiaomi::key_mapping;
use crate::bridges::xiaomi::voice_session::{
    VoiceEvent, VoiceSession, VoiceSessionAdapters, VoiceSnapshot,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// 遥控器未连接（休眠 / 不在范围内）的错误标识。
///
/// 这不是故障：遥控器静置一段时间后会断开 BLE，用户按一下任意键，
/// Windows 才会重新建链。实测开机时遥控器就是睡眠状态，链路根本没建立。
/// 上层据此判定为「等遥控器」，不消耗自动重连次数，也不弹修复卡。
pub const REMOTE_ABSENT_ERR: &str = "遥控器未连接（等待按键唤醒）";

/// 轻量修复：强制会话立刻重试 ATVV 订阅（不整桥重启）
static FORCE_ATVV_RETRY: AtomicBool = AtomicBool::new(false);

pub fn poke_atvv_retry() {
    FORCE_ATVV_RETRY.store(true, Ordering::SeqCst);
}

fn take_force_atvv_retry() -> bool {
    FORCE_ATVV_RETRY.swap(false, Ordering::SeqCst)
}

/// 唤醒证据：按键/语音事件置位，会话循环消费。
static BATTERY_READ_REQUEST: AtomicBool = AtomicBool::new(false);

/// 设备值变化时会自己 Notify（实测设备产出值到界面 < 1 秒），Notify 是主来源。
/// 上次读数超过这个年龄时，一次唤醒值得补读一次——覆盖「设备已更新但推送
/// 被节流/漏发」这种无法排除的情况。
const BATTERY_STALE_TRIGGER: Duration = Duration::from_secs(5 * 60);
/// 完全没有唤醒时的兜底间隔（只用来发现 Notify 通道已死）。
const BATTERY_VIGILANCE_INTERVAL: Duration = Duration::from_secs(20 * 60);
/// 两次兜底读的最小间隔，避免通道失效后连续失败读。
const BATTERY_RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// 任何按键/语音事件都说明遥控器此刻醒着；是否真的读由会话循环按年龄判断。
pub fn request_battery_read() {
    BATTERY_READ_REQUEST.store(true, Ordering::SeqCst);
}

fn take_battery_read_request() -> bool {
    BATTERY_READ_REQUEST.swap(false, Ordering::SeqCst)
}

const HID_SERVICE: u128 = 0x00001812_0000_1000_8000_00805f9b34fb;
const HID_REPORT: u128 = 0x00002a4d_0000_1000_8000_00805f9b34fb;
const HID_REPORT_REFERENCE: u128 = 0x00002908_0000_1000_8000_00805f9b34fb;
const HID_CONTROL_POINT: u128 = 0x00002a4c_0000_1000_8000_00805f9b34fb;
const HID_PROTOCOL_MODE: u128 = 0x00002a4e_0000_1000_8000_00805f9b34fb;

const ATVV_SERVICE: u128 = 0xab5e0001_5a21_4f05_bc7d_af01f617b664;
const ATVV_TX: u128 = 0xab5e0002_5a21_4f05_bc7d_af01f617b664;
const ATVV_AUDIO: u128 = 0xab5e0003_5a21_4f05_bc7d_af01f617b664;
const ATVV_CONTROL: u128 = 0xab5e0004_5a21_4f05_bc7d_af01f617b664;

/// 标准 BLE Battery Service / Battery Level
const BATTERY_SERVICE: u128 = 0x0000180f_0000_1000_8000_00805f9b34fb;
const BATTERY_LEVEL: u128 = 0x00002a19_0000_1000_8000_00805f9b34fb;

const GET_CAPS_V10: [u8; 6] = [0x0A, 0x01, 0x00, 0x00, 0x03, 0x03];

/// 解析 RC003 HID 报告（对齐 Python `handle_direct_hid_report` / `decode_rc003_ioctl_output`）
pub fn parse_hid_usages(payload: &[u8]) -> HashSet<u16> {
    let mut usages = HashSet::new();
    let data: &[u8] = if payload.len() == 9 && payload.starts_with(&[0x01, 0x00, 0x00]) {
        // HidOverGatt IOCTL：3 字节前缀 + 6 字节 usages
        &payload[3..]
    } else if payload.len() == 7 && payload[0] == 1 {
        // 带 report id=1 前缀
        &payload[1..]
    } else if payload.len() >= 6 && payload.len() % 2 == 0 {
        payload
    } else if payload.len() > 6 && (payload.len() - 1) % 2 == 0 && payload[0] <= 0x0F {
        // 其它小 report id 前缀
        &payload[1..]
    } else {
        payload
    };

    if data.is_empty() || data.len() % 2 != 0 {
        return usages;
    }
    for chunk in data.chunks_exact(2) {
        let usage = u16::from_le_bytes([chunk[0], chunk[1]]);
        if usage != 0 {
            usages.insert(usage);
        }
    }
    usages
}

/// 启动 GATT HID + ATVV（阻塞直到 stop）。任一通道成功即可。
pub fn run_input_session(
    app: AppHandle,
    address_u64: u64,
    atvv_interface_id: String,
    runtime: Arc<XiaomiRuntime>,
    gate: Arc<KeyEmitGate>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_run_input_session(app, address_u64, atvv_interface_id, runtime, gate)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, address_u64, atvv_interface_id, runtime, gate);
        Err("仅支持 Windows".into())
    }
}

#[cfg(target_os = "windows")]
struct InputSessionExitGuard {
    runtime: Arc<XiaomiRuntime>,
    generation: u64,
}

#[cfg(target_os = "windows")]
impl Drop for InputSessionExitGuard {
    fn drop(&mut self) {
        if self.runtime.is_current_generation(self.generation) {
            self.runtime.session_active.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(target_os = "windows")]
fn windows_run_input_session(
    app: AppHandle,
    address_u64: u64,
    atvv_interface_id: String,
    runtime: Arc<XiaomiRuntime>,
    gate: Arc<KeyEmitGate>,
) -> Result<(), String> {
    use crate::bridges::xiaomi::tv_gate;
    use crate::bridges::xiaomi::voice_pcm;
    use crate::config::manager::ConfigManager;
    use tauri::Manager;
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattCommunicationStatus, GattDeviceService,
    };
    use windows::Devices::Bluetooth::{
        BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
    };
    use windows::Foundation::TypedEventHandler;

    let session_generation = runtime.next_generation();
    runtime.session_cancelled.store(false, Ordering::SeqCst);
    runtime.session_active.store(true, Ordering::SeqCst);
    let _exit_guard = InputSessionExitGuard {
        runtime: Arc::clone(&runtime),
        generation: session_generation,
    };
    crate::bridges::xiaomi::voice_session::clear_latest_snapshot();
    log::info!("XIAOMI input session generation={session_generation}");

    tv_gate::mark_connecting();
    reset_atvv_subscribed();
    crate::ipc::tray::sync_runtime_icons(&app, crate::ipc::tray::TrayIconKind::Init);

    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }

    let cfg = app
        .try_state::<ConfigManager>()
        .and_then(|m| m.get_device_config("xiaomi").ok());
    let gain_db = cfg.as_ref().map(|c| c.gain_db).unwrap_or(10.0);
    let tv_delay = cfg.as_ref().map(|c| c.tv_action_ready_delay).unwrap_or(2.0);

    let device = BluetoothLEDevice::FromBluetoothAddressAsync(address_u64)
        .map_err(|e| format!("input session open: {e}"))?
        .get()
        .map_err(|e| format!("input session get: {e}"))?;

    // 遥控器休眠时 BLE 链路根本没建立，这里读到的就是「未连接」。
    // 实测开机后连续 50 秒都是这个状态，直到用户按一下遥控器才建链，
    // 所以这不是竞态、等下去不会自己好。短暂复查只为覆盖「刚醒还没连稳」，
    // 等不到就交给重连循环继续试——它现在会一直重试且不消耗失败次数。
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
        std::thread::sleep(Duration::from_millis(500));
    }
    if !connected {
        log::info!("BLE link not up; remote is asleep or out of range");
        return Err(REMOTE_ABSENT_ERR.into());
    }

    let runtime_conn = Arc::clone(&runtime);
    let conn_token = device
        .ConnectionStatusChanged(&TypedEventHandler::new(
            move |sender: &Option<BluetoothLEDevice>, _args| {
                if let Some(dev) = sender {
                    if let Ok(status) = dev.ConnectionStatus() {
                        if status == BluetoothConnectionStatus::Disconnected
                            && runtime_conn.is_current_generation(session_generation)
                        {
                            log::warn!("Xiaomi remote disconnected (input session)");
                            // 非用户主动断开 → 标记异常，用于托盘图标区分
                            if !runtime_conn.should_stop() {
                                runtime_conn
                                    .abnormal_disconnect
                                    .store(true, Ordering::SeqCst);
                            }
                            runtime_conn.cancel_session();
                            // 断线不经过 ObserveReadiness，必须显式改写归因，
                            // 否则 latest_snapshot 保留断线前 status_code，
                            // 前端会误弹「一键修复」。
                            crate::bridges::xiaomi::voice_session::publish_remote_absent();
                            crate::bridges::xiaomi::key_mapping::release_voice_resources();
                        } else if status == BluetoothConnectionStatus::Disconnected {
                            log::debug!(
                                "Ignoring stale Xiaomi disconnect generation={session_generation}"
                            );
                        }
                    }
                }
                Ok(())
            },
        ))
        .map_err(|e| format!("ConnectionStatusChanged: {e}"))?;

    runtime.running.store(true, Ordering::SeqCst);

    let services = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| e.to_string())?;
    if services.Status().ok() != Some(GattCommunicationStatus::Success) {
        return Err("GATT 服务发现失败".into());
    }
    let services = services.Services().map_err(|e| e.to_string())?;
    let count = services.Size().map_err(|e| e.to_string())?;

    let hid_guid = GUID::from_u128(HID_SERVICE);
    let atvv_guid = GUID::from_u128(ATVV_SERVICE);
    let battery_guid = GUID::from_u128(BATTERY_SERVICE);
    let report_guid = GUID::from_u128(HID_REPORT);
    let report_ref_guid = GUID::from_u128(HID_REPORT_REFERENCE);
    let protocol_guid = GUID::from_u128(HID_PROTOCOL_MODE);
    let control_point_guid = GUID::from_u128(HID_CONTROL_POINT);

    let mut hid_service: Option<GattDeviceService> = None;
    let mut atvv_service: Option<GattDeviceService> = None;
    let mut battery_service: Option<GattDeviceService> = None;
    for i in 0..count {
        let svc = services.GetAt(i).map_err(|e| e.to_string())?;
        let uuid = svc.Uuid().map_err(|e| e.to_string())?;
        if uuid == hid_guid {
            hid_service = Some(svc);
        } else if uuid == atvv_guid {
            atvv_service = Some(svc);
        } else if uuid == battery_guid {
            battery_service = Some(svc);
        }
    }

    let active_usages: Arc<Mutex<HashSet<u16>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut tokens: Vec<(
        GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )> = Vec::new();
    let mut hid_ok = false;
    let mut atvv_ok = false;

    // 默认跳过 GATT HID：Windows Microsoft HID 独占时 Open/CCCD 会抢占设备，
    // 导致原生音量失效且又收不到报告。生产路径用 HID Tap（对齐 Python 注释）。
    // 仅当显式设置 REMOTE_BRIDGE_XIAOMI_FORCE_GATT_HID=1 时尝试（Windows HID 关闭时的 fallback）。
    let force_gatt_hid = std::env::var("REMOTE_BRIDGE_XIAOMI_FORCE_GATT_HID")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if force_gatt_hid {
        if let Some(hid) = hid_service.as_ref() {
            try_subscribe_gatt_hid(
                &app,
                hid,
                &gate,
                &active_usages,
                &mut tokens,
                &mut hid_ok,
                protocol_guid,
                control_point_guid,
                report_guid,
                report_ref_guid,
            );
        } else {
            log::warn!("FORCE_GATT_HID set but HID service not found");
        }
    } else {
        log::info!(
            "Skip GATT HID open (use HID Tap for back/volume); set \
             REMOTE_BRIDGE_XIAOMI_FORCE_GATT_HID=1 only if Windows HID is disabled"
        );
        emit_message(
            &app,
            "跳过 GATT HID（避免抢占 Windows 音量；返回/音量走 HID Tap）",
        );
    }

    // ---- ATVV Control：语音键（对齐 v1.3.3：FromId 优先，再地址路径）----
    let mut last_atvv_fail: Option<AtvvFailReason> = None;
    for attempt in 0..8 {
        if atvv_ok {
            break;
        }
        if attempt > 0 {
            log::info!("ATVV subscribe retry attempt={attempt}");
            std::thread::sleep(Duration::from_millis(500));
        }

        // 1) 发现阶段 AQS 接口 FromId（连接时已 Open 过，成功率最高）
        if !atvv_interface_id.is_empty() {
            match subscribe_atvv_from_interface(
                &app,
                &atvv_interface_id,
                &gate,
                &mut tokens,
                gain_db,
                session_generation,
            ) {
                Ok(true) => {
                    atvv_ok = true;
                    emit_message(&app, "ATVV 语音键/音频已订阅（FromId）");
                }
                Ok(false) => {
                    let reason = AtvvFailReason::chars_incomplete();
                    log_atvv_fail("FromId", &reason, attempt);
                    last_atvv_fail = Some(reason);
                }
                Err(e) => {
                    let reason = AtvvFailReason::from_error(&e);
                    log_atvv_fail("FromId", &reason, attempt);
                    if attempt == 0 {
                        emit_message(
                            &app,
                            &format!("ATVV FromId 失败，回退地址打开: {}", reason.label),
                        );
                    }
                    last_atvv_fail = Some(reason);
                }
            }
        }

        // 2) 回退：设备枚举到的 ATVV 服务（地址路径）
        if !atvv_ok {
            if let Some(atvv) = atvv_service.as_ref() {
                match subscribe_atvv_service(
                    &app,
                    atvv,
                    &gate,
                    &mut tokens,
                    gain_db,
                    session_generation,
                ) {
                    Ok(true) => {
                        atvv_ok = true;
                        emit_message(&app, "ATVV 语音键/音频已订阅");
                    }
                    Ok(false) => {
                        let reason = AtvvFailReason::chars_incomplete();
                        log_atvv_fail("address-path", &reason, attempt);
                        last_atvv_fail = Some(reason);
                    }
                    Err(e) => {
                        let reason = AtvvFailReason::from_error(&e);
                        log_atvv_fail("address-path", &reason, attempt);
                        last_atvv_fail = Some(reason);
                    }
                }
            } else if atvv_interface_id.is_empty() {
                let reason = AtvvFailReason::service_missing();
                log_atvv_fail("address-path", &reason, attempt);
                last_atvv_fail = Some(reason);
            }
        }
    }

    if atvv_ok {
        mark_atvv_subscribed(true);
        // 真的订阅上了：失败计数归零，重连上限重新开始计算。
        runtime.clear_fail_count();
        // 语音通道通了才算「已连接」。connect.rs 的探测走缓存 GATT，
        // 遥控器睡眠时也会「成功」；若那时就标 Connected，托盘会标红，
        // 前端也会以为遥控器已就绪，从而误弹「一键修复」。
        publish_connected(&app);
        log::info!("ATVV subscribe ok after diagnostics");
    }

    // ---- Battery Level（0x180F / 0x2A19）----
    // 与 ATVV 解耦：语音通道失败时仍应能显示电量
    let mut battery_ch: Option<GattCharacteristic> = None;
    // 本会话是否已经拿到过一个电量值（只用于连上后的快速补读判断）
    let mut battery_known = false;
    if let Some(batt) = battery_service.as_ref() {
        match setup_battery_monitor(&app, batt, &mut tokens) {
            Ok(ch) => {
                match read_battery_level(&ch) {
                    Ok(level) => {
                        log::info!("XIAOMI BATTERY read level={level}% (session start)");
                        publish_battery(&app, level, true);
                        battery_known = true;
                    }
                    Err(e) => log::info!("XIAOMI BATTERY read failed at session start: {e}"),
                }
                battery_ch = Some(ch);
            }
            Err(e) => {
                log::warn!("XIAOMI BATTERY setup failed: {e}");
                emit_message(&app, &format!("电量读取失败: {e}"));
            }
        }
    } else {
        log::info!("XIAOMI BATTERY service 0x180F not found on device");
    }

    if !atvv_ok {
        if battery_ch.is_none() {
            tv_gate::reset();
            return Err("无法订阅 ATVV 通知（语音键依赖 ATVV；返回/音量依赖 HID Tap）".into());
        }
        log::warn!("ATVV subscribe failed; continuing for battery monitor");
        let reason = last_atvv_fail.unwrap_or_else(AtvvFailReason::unknown);
        log::warn!(
            "ATVV FAIL code={} recoverable={} hint={}",
            reason.code,
            reason.recoverable,
            reason.hint
        );
        emit_message(
            &app,
            &format!(
                "ATVV 不可用：{}（{}；电量仍会刷新；{}）",
                reason.label,
                reason.code,
                if reason.recoverable {
                    "将后台重试，或请重连"
                } else {
                    "请重连遥控器"
                }
            ),
        );
        crate::bridges::xiaomi::conflict_guard::notify_atvv_failed(&format!(
            "{} ({})",
            reason.label, reason.code
        ));
    }

    let mode = match (hid_ok, atvv_ok) {
        (true, true) => "GATT HID+ATVV",
        (true, false) => "GATT HID",
        (false, true) => "ATVV（语音+音频）",
        _ if battery_ch.is_some() => "Battery",
        _ => "GATT",
    };
    emit_message(&app, &format!("输入会话已启动 ({mode})"));
    log::info!(
        "Input session running mode={mode} atvv={atvv_ok} battery={} subscriptions={}",
        battery_ch.is_some(),
        tokens.len()
    );
    if atvv_ok {
        tv_gate::mark_ready(Duration::from_secs_f32(tv_delay.max(0.0)));
        // 同步预热一次；失败则后台继续重试
        if let Err(e) = voice_pcm::ensure_started() {
            log::warn!("VB-CABLE PCM not ready yet: {e}");
            emit_message(
                &app,
                &format!("语音音频：VB-CABLE 未就绪（{e}）；快捷键仍可用"),
            );
            voice_pcm::warmup_async();
        }
    } else if battery_ch.is_some() {
        tv_gate::mark_ready(Duration::from_secs_f32(tv_delay.max(0.0)));
    }

    crate::bridges::xiaomi::key_mapping::set_input_session_active(true);

    // 语音就绪状态：会话激活后按 ATVV 订阅结果切换托盘图标
    crate::ipc::tray::sync_runtime_icons(
        &app,
        if atvv_ok {
            crate::ipc::tray::TrayIconKind::Ready
        } else {
            crate::ipc::tray::TrayIconKind::Error
        },
    );

    let mut since_batt = Instant::now();
    let mut battery_fail_streak: u32 = 0;
    let mut since_pcm_warm = Instant::now();
    let mut since_atvv_retry = Instant::now();
    let mut atvv_periodic_failures: u32 = 0;
    const ATVV_PERIODIC_MAX_FAILURES: u32 = 10;
    const ATVV_PERIODIC_RETRY_SECS: u64 = 30;
    while !runtime.should_stop() && !runtime.session_is_cancelled() {
        if !runtime.is_current_generation(session_generation) {
            break;
        }
        // ponytail: 固定 2s 足够覆盖 2s PCM 预热 / 30s ATVV / 60s 电量；更细 deadline 不必
        std::thread::sleep(Duration::from_millis(2000));
        let force_retry = take_force_atvv_retry();
        if force_retry {
            // 用户点了修复：清空历史失败次数，允许立刻再订
            atvv_periodic_failures = 0;
        }
        if !atvv_ok
            && (force_retry
                || (atvv_periodic_failures < ATVV_PERIODIC_MAX_FAILURES
                    && since_atvv_retry.elapsed() >= Duration::from_secs(ATVV_PERIODIC_RETRY_SECS)))
        {
            atvv_periodic_failures += 1;
            since_atvv_retry = Instant::now();
            log::info!(
                "ATVV periodic retry attempt={atvv_periodic_failures}/{ATVV_PERIODIC_MAX_FAILURES} force={force_retry}"
            );
            if let Some(atvv) = atvv_service.as_ref() {
                match subscribe_atvv_service(
                    &app,
                    atvv,
                    &gate,
                    &mut tokens,
                    gain_db,
                    session_generation,
                ) {
                    Ok(true) => {
                        atvv_ok = true;
                        atvv_periodic_failures = 0;
                        mark_atvv_subscribed(true);
                        // 后台重试成功也是真的连上了：清失败预算并对外标 Connected，
                        // 否则前端会一直认为遥控器没连上。
                        runtime.clear_fail_count();
                        publish_connected(&app);
                        emit_message(&app, "ATVV 语音键/音频已订阅（后台重试成功）");
                        log::info!("ATVV subscribe recovered on periodic retry");
                        crate::ipc::tray::sync_runtime_icons(
                            &app,
                            crate::ipc::tray::TrayIconKind::Ready,
                        );
                        tv_gate::mark_ready(Duration::from_secs_f32(tv_delay.max(0.0)));
                        if let Err(e) = voice_pcm::ensure_started() {
                            log::warn!("VB-CABLE PCM not ready after ATVV retry: {e}");
                            voice_pcm::warmup_async();
                        }
                    }
                    Ok(false) => {
                        log::debug!(
                            "ATVV periodic retry: {}",
                            AtvvFailReason::chars_incomplete().code
                        );
                    }
                    Err(e) => {
                        let reason = AtvvFailReason::from_error(&e);
                        log::debug!(
                            "ATVV periodic retry still failing code={} raw={e}",
                            reason.code
                        );
                    }
                }
            }
            if atvv_periodic_failures >= ATVV_PERIODIC_MAX_FAILURES && !atvv_ok {
                log::warn!(
                    "ATVV periodic retry exhausted after {ATVV_PERIODIC_MAX_FAILURES} attempts"
                );
                emit_message(&app, "ATVV 后台重试已停止，请点击「修复 ATVV 连接」重试");
            }
        }
        // 会话中保持 PCM 通路预热（路由重启后自动恢复）
        if atvv_ok && !voice_pcm::is_ready() && since_pcm_warm.elapsed() >= Duration::from_secs(2) {
            since_pcm_warm = Instant::now();
            voice_pcm::warmup_async();
        }
        // 电量：Notify 是主来源。按键唤醒时若上次读数已超过 5 分钟，补读一次，
        // 覆盖「设备已更新但推送被节流/漏发」的情况；无按键时只做低频看门狗。
        let battery_wake = take_battery_read_request();
        if let Some(ch) = battery_ch.as_ref() {
            let quiet = battery_quiet_for(&app);
            let stale = quiet.map_or(true, |q| q >= BATTERY_STALE_TRIGGER);
            let quiet_long = quiet.map_or(true, |q| q >= BATTERY_VIGILANCE_INTERVAL);
            let due = (battery_wake && stale)
                || (quiet_long && since_batt.elapsed() >= BATTERY_RETRY_INTERVAL)
                || (!battery_known
                    && battery_fail_streak < 3
                    && since_batt.elapsed() >= Duration::from_secs(3));
            if due {
                since_batt = Instant::now();
                match read_battery_level(ch) {
                    Ok(level) => {
                        battery_known = true;
                        if battery_fail_streak > 0 {
                            log::info!(
                                "XIAOMI BATTERY read recovered after {battery_fail_streak} failures"
                            );
                            battery_fail_streak = 0;
                        }
                        let changed = battery_level_changed(&app, level);
                        log::info!("XIAOMI BATTERY read level={level}% changed={changed}");
                        publish_battery(&app, level, false);
                    }
                    Err(e) => {
                        battery_fail_streak += 1;
                        if battery_fail_streak == 1 {
                            log::info!("XIAOMI BATTERY read failed: {e}");
                        }
                    }
                }
            }
        }
    }

    let owns_current_session = runtime.is_current_generation(session_generation);
    if owns_current_session {
        crate::bridges::xiaomi::key_mapping::release_voice_resources();
        crate::bridges::xiaomi::key_mapping::set_input_session_active(false);
        // 区分异常断开（红色）和正常断开（回到呼吸灯等待重连）
        if runtime.is_abnormal_disconnect() {
            crate::ipc::tray::sync_runtime_icons(&app, crate::ipc::tray::TrayIconKind::Error);
        } else {
            crate::ipc::tray::sync_runtime_icons(&app, crate::ipc::tray::TrayIconKind::Init);
        }
        tv_gate::reset();
        mark_atvv_subscribed(false);
        runtime.session_active.store(false, Ordering::SeqCst);
    } else {
        log::debug!("Skipping stale input-session cleanup generation={session_generation}");
    }
    let _ = device.RemoveConnectionStatusChanged(conn_token);
    for (ch, token) in tokens {
        let _ = ch.RemoveValueChanged(token);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn publish_connected(app: &AppHandle) {
    use crate::bridges::{BridgeState, BridgeStatus, BridgeType};

    if let Some(state) = app.try_state::<BridgeState>() {
        state.update_status(BridgeType::Xiaomi, BridgeStatus::Connected);
    }
}

/// 距上次成功写到电量（读或 Notify）过去了多久；从未有时为 None。
#[cfg(target_os = "windows")]
fn battery_quiet_for(app: &AppHandle) -> Option<Duration> {
    use crate::bridges::{BridgeState, BridgeType};
    use tauri::Manager;

    let at = app
        .try_state::<BridgeState>()
        .and_then(|s| s.get_info(BridgeType::Xiaomi).battery_observed_at)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some(Duration::from_millis(now.saturating_sub(at)))
}

/// 当前显示的电量是否已经等于 `level`（用于抑制重复日志与重复 UI 消息）。
#[cfg(target_os = "windows")]
fn battery_level_changed(app: &AppHandle, level: u8) -> bool {
    use crate::bridges::{BridgeState, BridgeType};
    use tauri::Manager;

    app.try_state::<BridgeState>()
        .map(|s| s.get_info(BridgeType::Xiaomi).battery_level != Some(level))
        .unwrap_or(true)
}

#[cfg(target_os = "windows")]
fn publish_battery(app: &AppHandle, level: u8, force_emit: bool) {
    use crate::bridges::{BridgeState, BridgeType};
    use tauri::Manager;

    // 变化判定对齐 BridgeState 而不是会话局部变量：Notify 也写状态，
    // 否则 Notify 之后紧跟的那次读会重复推一条同样的值。
    let changed = battery_level_changed(app, level);
    if let Some(state) = app.try_state::<BridgeState>() {
        state.update_device_info(BridgeType::Xiaomi, None, None, Some(level));
    }
    if force_emit || changed {
        emit_message(app, &format!("电量 {level}%"));
    }
}

#[cfg(target_os = "windows")]
fn setup_battery_monitor(
    app: &AppHandle,
    service: &windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
) -> Result<windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic, String> {
    use crate::bridges::{BridgeState, BridgeType};
    use tauri::Manager;
    use windows::core::GUID;
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
        GattCommunicationStatus, GattOpenStatus, GattSharingMode,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::DataReader;

    match service.OpenAsync(GattSharingMode::SharedReadOnly) {
        Ok(op) => match op.get() {
            Ok(status)
                if status == GattOpenStatus::Success || status == GattOpenStatus::AlreadyOpened => {
            }
            Ok(status) => log::warn!("XIAOMI BATTERY OpenAsync status={status:?}"),
            Err(e) => log::warn!("XIAOMI BATTERY OpenAsync: {e}"),
        },
        Err(e) => log::warn!("XIAOMI BATTERY OpenAsync unavailable: {e}"),
    }

    let level_guid = GUID::from_u128(BATTERY_LEVEL);
    let result = service
        .GetCharacteristicsForUuidWithCacheModeAsync(level_guid, BluetoothCacheMode::Uncached)
        .map_err(|e| format!("Battery GetCharacteristics: {e}"))?
        .get()
        .map_err(|e| format!("Battery GetCharacteristics get: {e}"))?;
    if result.Status().ok() != Some(GattCommunicationStatus::Success) {
        return Err(format!(
            "Battery characteristics status={:?}",
            result.Status()
        ));
    }
    let chars = result
        .Characteristics()
        .map_err(|e| format!("Battery Characteristics: {e}"))?;
    if chars.Size().unwrap_or(0) == 0 {
        return Err("Battery Level characteristic missing".into());
    }
    let ch = chars.GetAt(0).map_err(|e| format!("Battery GetAt: {e}"))?;

    // 通知：电量变化时刷新 UI（可选，失败仍可轮询读）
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
                                let changed = battery_level_changed(&app2, level);
                                if let Some(state) = app2.try_state::<BridgeState>() {
                                    state.update_device_info(
                                        BridgeType::Xiaomi,
                                        None,
                                        None,
                                        Some(level),
                                    );
                                }
                                if changed {
                                    emit_message(&app2, &format!("电量 {level}%"));
                                }
                                log::info!(
                                    "XIAOMI BATTERY notify level={level}% changed={changed}"
                                );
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
            log::info!("XIAOMI BATTERY notify subscribed");
        } else {
            let _ = ch.RemoveValueChanged(token);
            log::info!("XIAOMI BATTERY notify unsupported; will poll");
        }
    }

    Ok(ch)
}

/// BLE Battery Level (0x2A19) 把 0xFF 当作「未知」，其余按百分比截断。
#[cfg(target_os = "windows")]
fn battery_level_byte(raw: u8) -> Option<u8> {
    if raw == 0xFF {
        None
    } else {
        Some(raw.min(100))
    }
}

#[cfg(target_os = "windows")]
fn read_battery_level(
    ch: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
) -> Result<u8, String> {
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Storage::Streams::DataReader;

    let result = ch
        .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| format!("read request: {e}"))?
        .get()
        .map_err(|e| format!("read await: {e}"))?;
    let status = result.Status().map_err(|e| format!("status: {e}"))?;
    if status != GattCommunicationStatus::Success {
        return Err(format!("status {status:?}"));
    }
    let buf = result.Value().map_err(|e| format!("value: {e}"))?;
    let reader = DataReader::FromBuffer(&buf).map_err(|e| format!("reader: {e}"))?;
    let len = reader.UnconsumedBufferLength().unwrap_or(0);
    if len == 0 {
        return Err("empty value".into());
    }
    let mut data = [0u8; 1];
    reader
        .ReadBytes(&mut data)
        .map_err(|e| format!("read bytes: {e}"))?;
    battery_level_byte(data[0]).ok_or_else(|| "unknown (0xFF)".to_string())
}

/// Windows HID 关闭时的可选 GATT HID fallback（默认不调用）
#[cfg(target_os = "windows")]
fn try_subscribe_gatt_hid(
    app: &AppHandle,
    hid: &windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    gate: &Arc<KeyEmitGate>,
    active_usages: &Arc<Mutex<HashSet<u16>>>,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
    hid_ok: &mut bool,
    protocol_guid: windows::core::GUID,
    control_point_guid: windows::core::GUID,
    report_guid: windows::core::GUID,
    report_ref_guid: windows::core::GUID,
) {
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattCharacteristicProperties,
        GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
        GattSharingMode,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::DataReader;

    // 对齐 Python：只用 SharedReadOnly；绝不 SharedReadAndWrite（会抢占）
    if let Err(e) = hid
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
    {
        log::warn!("HID DIRECT open SharedReadOnly failed: {e}");
        emit_message(app, "GATT HID 无法 SharedReadOnly（Windows HID 可能独占）");
        return;
    }

    match hid.GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached) {
        Ok(op) => match op.get() {
            Ok(chars_result)
                if chars_result.Status().ok() == Some(GattCommunicationStatus::Success) =>
            {
                if let Ok(chars) = chars_result.Characteristics() {
                    let n = chars.Size().unwrap_or(0);
                    for i in 0..n {
                        let Ok(ch) = chars.GetAt(i) else { continue };
                        let Ok(uuid) = ch.Uuid() else { continue };
                        let props = ch
                            .CharacteristicProperties()
                            .unwrap_or(GattCharacteristicProperties(0));

                        if uuid == protocol_guid
                            && (props.contains(GattCharacteristicProperties::Write)
                                || props
                                    .contains(GattCharacteristicProperties::WriteWithoutResponse))
                        {
                            write_gatt_byte(&ch, 1, "protocol_report_mode");
                            continue;
                        }
                        if uuid == control_point_guid
                            && (props.contains(GattCharacteristicProperties::Write)
                                || props
                                    .contains(GattCharacteristicProperties::WriteWithoutResponse))
                        {
                            write_gatt_byte(&ch, 1, "exit_suspend");
                            continue;
                        }

                        if uuid != report_guid {
                            continue;
                        }
                        let can_notify = props.contains(GattCharacteristicProperties::Notify)
                            || props.contains(GattCharacteristicProperties::Indicate);
                        if !can_notify {
                            continue;
                        }

                        let (report_id, report_type) = read_report_reference(&ch, report_ref_guid);
                        if report_type != 0 && report_type != 1 {
                            continue;
                        }

                        let app2 = app.clone();
                        let usages2 = Arc::clone(active_usages);
                        let gate2 = Arc::clone(gate);
                        let handler = TypedEventHandler::new(
                            move |_sender: &Option<GattCharacteristic>,
                                  args: &Option<
                                windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
                            >| {
                                if let Some(args) = args {
                                    if let Ok(buf) = args.CharacteristicValue() {
                                        if let Ok(reader) = DataReader::FromBuffer(&buf) {
                                            let len = reader
                                                .UnconsumedBufferLength()
                                                .unwrap_or(0)
                                                as usize;
                                            let mut data = vec![0u8; len];
                                            let _ = reader.ReadBytes(&mut data);
                                            handle_hid_payload(
                                                &app2, &usages2, &gate2, &data,
                                            );
                                        }
                                    }
                                }
                                Ok(())
                            },
                        );

                        let cccd = if props.contains(GattCharacteristicProperties::Notify) {
                            GattClientCharacteristicConfigurationDescriptorValue::Notify
                        } else {
                            GattClientCharacteristicConfigurationDescriptorValue::Indicate
                        };

                        if let Ok(token) = ch.ValueChanged(&handler) {
                            match ch
                                .WriteClientCharacteristicConfigurationDescriptorAsync(cccd)
                                .and_then(|op| op.get())
                            {
                                Ok(status) if status == GattCommunicationStatus::Success => {
                                    tokens.push((ch.clone(), token));
                                    *hid_ok = true;
                                    log::info!(
                                        "Subscribed HID report id={report_id} type={report_type}"
                                    );
                                }
                                Ok(status) => {
                                    let _ = ch.RemoveValueChanged(token);
                                    log::warn!("HID CCCD write failed status={status:?}");
                                }
                                Err(e) => {
                                    let _ = ch.RemoveValueChanged(token);
                                    log::warn!("HID CCCD write error: {e}");
                                }
                            }
                        }
                    }
                }
                if !*hid_ok {
                    log::warn!("HID DIRECT unavailable no_input_reports");
                    let _ = hid.Close();
                }
            }
            Ok(_) => {
                log::warn!(
                    "HID DIRECT unavailable characteristics_status; windows_hid_active=true"
                );
                let _ = hid.Close();
            }
            Err(e) => log::warn!("HID GetCharacteristics failed: {e}"),
        },
        Err(e) => log::warn!("HID GetCharacteristicsAsync failed: {e}"),
    }
}

/// ATVV 订阅失败分类（写入日志 / UI；便于区分可自愈与需用户操作）
#[derive(Debug, Clone)]
struct AtvvFailReason {
    /// 机器可读：access_denied / unreachable / protocol_error / fromid_null / …
    code: &'static str,
    /// 短中文标签
    label: &'static str,
    /// 处理建议
    hint: &'static str,
    /// 后台重试/重连是否可能恢复
    recoverable: bool,
}

impl AtvvFailReason {
    fn unknown() -> Self {
        Self {
            code: "unknown",
            label: "未知错误",
            hint: "查看 app.log 中 ATVV FAIL 行",
            recoverable: true,
        }
    }

    fn service_missing() -> Self {
        Self {
            code: "service_missing",
            label: "设备上未发现 ATVV 服务",
            hint: "确认已配对小米 2 Pro，并靠近电脑后重连",
            recoverable: false,
        }
    }

    fn chars_incomplete() -> Self {
        Self {
            code: "chars_incomplete",
            label: "ATVV 特征不完整（缺 Control）",
            hint: "固件/缓存异常，尝试断开蓝牙后重连",
            recoverable: true,
        }
    }

    fn from_error(err: &str) -> Self {
        let lower = err.to_ascii_lowercase();
        // Windows GattCommunicationStatus: Success=0 Unreachable=1 ProtocolError=2 AccessDenied=3
        if err.contains("GattCommunicationStatus(3)")
            || lower.contains("accessdenied")
            || lower.contains("access denied")
        {
            return Self {
                code: "access_denied",
                label: "GATT 拒绝访问（特征被占用）",
                hint: "常见于 HID Tap/WUDFHost 抢占；软件会先停 Tap 再订、并后台重试",
                recoverable: true,
            };
        }
        if err.contains("GattCommunicationStatus(1)") || lower.contains("unreachable") {
            return Self {
                code: "unreachable",
                label: "遥控器 GATT 不可达",
                hint: "请靠近电脑、确认遥控器未休眠后重连",
                recoverable: true,
            };
        }
        if err.contains("GattCommunicationStatus(2)") || lower.contains("protocolerror") {
            return Self {
                code: "protocol_error",
                label: "GATT 协议错误",
                hint: "链路抖动；软件会重试，仍失败请重连",
                recoverable: true,
            };
        }
        if lower.contains("fromid")
            && (err.contains("0x00000000")
                || lower.contains("null")
                || err.contains("操作成功完成"))
        {
            return Self {
                code: "fromid_null",
                label: "FromId 返回空服务对象",
                hint: "接口路径失效或服务未就绪；会改走地址路径并重试",
                recoverable: true,
            };
        }
        if lower.contains("cccd") {
            return Self {
                code: "cccd_failed",
                label: "无法写入 Notify（CCCD）",
                hint: "通知订阅被拒，多与 AccessDenied 同类；后台会重试",
                recoverable: true,
            };
        }
        if lower.contains("getcharacteristics") {
            return Self {
                code: "get_chars_failed",
                label: "读取 ATVV 特征失败",
                hint: "见具体 GattCommunicationStatus；软件已做 Uncached→Cached 回退",
                recoverable: true,
            };
        }
        Self {
            code: "other",
            label: "ATVV 订阅失败",
            hint: "详见日志原文",
            recoverable: true,
        }
    }
}

fn log_atvv_fail(path: &str, reason: &AtvvFailReason, attempt: u32) {
    log::warn!(
        "ATVV FAIL path={path} attempt={attempt} code={} recoverable={} label={} hint={}",
        reason.code,
        reason.recoverable,
        reason.label,
        reason.hint
    );
}

#[cfg(target_os = "windows")]
pub(crate) fn describe_gatt_comm_status(
    status: Option<windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus>,
) -> &'static str {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    match status {
        Some(GattCommunicationStatus::Success) => "Success(0)",
        Some(GattCommunicationStatus::Unreachable) => "Unreachable(1)=遥控器不可达",
        Some(GattCommunicationStatus::ProtocolError) => "ProtocolError(2)=协议错误",
        Some(GattCommunicationStatus::AccessDenied) => "AccessDenied(3)=特征被占用/拒绝访问",
        Some(_) => "UnknownStatus",
        None => "StatusUnavailable",
    }
}

#[cfg(target_os = "windows")]
fn subscribe_atvv_from_interface(
    app: &AppHandle,
    interface_id: &str,
    gate: &Arc<KeyEmitGate>,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
    gain_db: f32,
    generation: u64,
) -> Result<bool, String> {
    use windows::core::HSTRING;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattDeviceService, GattSharingMode,
    };

    let id = HSTRING::from(interface_id);
    let service = GattDeviceService::FromIdAsync(&id)
        .map_err(|e| format!("ATVV FromIdAsync: {e}"))?
        .get()
        .map_err(|e| format!("ATVV FromId get: {e}"))?;

    // 对齐 v1.3.3：FromId 后显式 Open（SharedReadOnly 优先）
    let _ = service
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
        .or_else(|_| {
            service
                .OpenAsync(GattSharingMode::SharedReadAndWrite)
                .and_then(|op| op.get())
        });

    subscribe_atvv_service(app, &service, gate, tokens, gain_db, generation)
}

struct AtvvVoiceAdapters;

impl VoiceSessionAdapters for AtvvVoiceAdapters {
    fn prepare_audio(&mut self) -> Result<(), String> {
        crate::bridges::xiaomi::voice_pcm::ensure_pcm_ready_on_press()
    }

    fn clear_audio(&mut self) -> Result<(), String> {
        crate::bridges::xiaomi::voice_pcm::clear()
    }

    fn end_audio(&mut self) -> Result<(), String> {
        crate::bridges::xiaomi::voice_pcm::end_session()
    }

    fn press_hotkey(&mut self, chord: &[u16]) -> Result<(), String> {
        key_mapping::press_voice_hotkey(chord)
    }

    fn release_hotkey(&mut self, _chord: &[u16]) -> Result<(), String> {
        key_mapping::release_voice_hotkey()
    }

    fn push_audio(&mut self, frame: &[u8]) -> Result<(), String> {
        if frame.len() % 2 != 0 {
            return Err("odd PCM frame length".into());
        }
        let samples: Vec<i16> = frame
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        crate::bridges::xiaomi::voice_pcm::push_16k(&samples)
    }

    fn release_all(&mut self) -> Result<(), String> {
        key_mapping::release_voice_hotkey()?;
        crate::bridges::xiaomi::hid_injector::release_all()
    }
}

const AUDIO_SETTLE_GUARD: Duration = Duration::from_millis(80);

/// ATVV 语音会话共享状态
struct AtvvVoiceState {
    decoder: crate::bridges::xiaomi::adpcm_decoder::AdpcmDecoder,
    streaming: bool,
    pending: Vec<u8>,
    frame_size: usize,
    pending_sync: Option<(i32, i32)>,
    gain_db: f32,
    frames: u64,
    /// 遥控语音键当前是否按下
    remote_pressed: bool,
    /// 丢弃上一次按压结束后短暂到达的旧音频帧
    audio_quarantine_until: Option<Instant>,
    voice: VoiceSession<AtvvVoiceAdapters>,
}

#[cfg(target_os = "windows")]
fn atvv_write_tx(
    tx: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
    bytes: &[u8],
    label: &str,
) {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattWriteOption;
    use windows::Storage::Streams::DataWriter;
    if let Ok(writer) = DataWriter::new() {
        if writer.WriteBytes(bytes).is_ok() {
            if let Ok(buf) = writer.DetachBuffer() {
                let _ = tx.WriteValueWithOptionAsync(&buf, GattWriteOption::WriteWithoutResponse);
                log::info!("ATVV {label} sent");
            }
        }
    }
}

fn emit_voice_snapshot(app: &AppHandle, snapshot: &VoiceSnapshot) {
    crate::bridges::xiaomi::voice_session::publish_snapshot(snapshot);
    let _ = app.emit("voice-snapshot", snapshot.clone());
}

fn notify_voice_phase(app: &AppHandle, gate: &KeyEmitGate, pressed: bool) {
    if pressed {
        let _ = gate.try_emit("mic");
    }
    emit_key_phase(app, "mic", button_label("mic"), pressed);
}

fn arm_atvv_voice_state(st: &mut AtvvVoiceState, clear_frames: bool) {
    st.streaming = true;
    st.pending.clear();
    st.decoder.reset_with(0, 0);
    st.pending_sync = None;
    if clear_frames {
        st.frames = 0;
    }
}

/// Press the RC003 voice button through the production VoiceSession seam.
fn on_voice_remote_press(app: &AppHandle, gate: &KeyEmitGate, state: &Arc<Mutex<AtvvVoiceState>>) {
    let config = app
        .try_state::<crate::config::manager::ConfigManager>()
        .and_then(|manager| manager.get_device_config("xiaomi").ok());
    let chord = config
        .as_ref()
        .map(|config| key_mapping::resolve_voice_hotkey(config))
        .unwrap_or_default();

    let snapshot = {
        let Ok(mut st) = state.lock() else {
            return;
        };
        if st.remote_pressed {
            return;
        }
        if let Some(config) = config.as_ref() {
            crate::bridges::xiaomi::voice_gain::begin_voice_gain_session(
                config.gain_auto,
                config.gain_db,
            );
        }
        arm_atvv_voice_state(&mut st, true);
        st.remote_pressed = true;
        st.voice.handle(VoiceEvent::ObserveReadiness {
            worker_alive: true,
            device_connected: true,
            voice_channel: crate::bridges::xiaomi::connect::atvv_subscribed()
                && atvv_audio_subscribed(),
            audio_ready: crate::audio::vb_cable::voice_env_status().ready
                && crate::audio::pcm_router::audio_router_ready(),
            winuhid_ready: crate::bridges::xiaomi::hid_injector::is_available_current(),
        });
        let snapshot = st.voice.handle(VoiceEvent::Press { chord });
        st.remote_pressed = snapshot.pressed;
        if !snapshot.pressed {
            st.streaming = false;
        }
        snapshot
    };

    emit_voice_snapshot(app, &snapshot);
    if snapshot.pressed {
        notify_voice_phase(app, gate, true);
        crate::bridges::xiaomi::voice_meter::set_session(true);
    } else {
        log::warn!(
            "XIAOMI ATVV voice press rejected code={} detail={}",
            snapshot.status_code,
            snapshot.detail
        );
    }
}

/// Release the RC003 voice button through the same session seam.
fn on_voice_remote_release(
    app: &AppHandle,
    gate: &KeyEmitGate,
    state: &Arc<Mutex<AtvvVoiceState>>,
) {
    let snapshot = {
        let Ok(mut st) = state.lock() else {
            return;
        };
        if !st.remote_pressed {
            return;
        }
        st.streaming = false;
        st.audio_quarantine_until = Some(Instant::now() + AUDIO_SETTLE_GUARD);
        st.pending.clear();
        let snapshot = st.voice.handle(VoiceEvent::Release);
        st.remote_pressed = snapshot.pressed;
        snapshot
    };

    emit_voice_snapshot(app, &snapshot);
    notify_voice_phase(app, gate, false);
    if !snapshot.resources_clean {
        log::warn!(
            "XIAOMI ATVV voice release incomplete code={} detail={}",
            snapshot.status_code,
            snapshot.detail
        );
    }
    crate::bridges::xiaomi::voice_meter::set_session(false);
}

#[cfg(target_os = "windows")]
fn subscribe_atvv_service(
    app: &AppHandle,
    atvv: &windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    gate: &Arc<KeyEmitGate>,
    tokens: &mut Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
    gain_db: f32,
    generation: u64,
) -> Result<bool, String> {
    use tauri::Manager;
    use windows::core::GUID;
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
        GattCommunicationStatus, GattSharingMode, GattWriteOption,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::{DataReader, DataWriter};

    // 对齐 v1.3.3：订阅前 Open（SharedReadOnly 优先；Exclusive 仅作最后手段）
    let _ = atvv
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
        .or_else(|_| {
            atvv.OpenAsync(GattSharingMode::SharedReadAndWrite)
                .and_then(|op| op.get())
        })
        .or_else(|_| {
            atvv.OpenAsync(GattSharingMode::Exclusive)
                .and_then(|op| op.get())
        });

    let tx_guid = GUID::from_u128(ATVV_TX);
    let audio_guid = GUID::from_u128(ATVV_AUDIO);
    let atvv_control_guid = GUID::from_u128(ATVV_CONTROL);

    let chars_result = atvv
        .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| e.to_string())?;
    let chars_result = if chars_result.Status().ok() == Some(GattCommunicationStatus::Success) {
        chars_result
    } else {
        log::warn!(
            "ATVV GetCharacteristics uncached status={}, retry cached",
            describe_gatt_comm_status(chars_result.Status().ok())
        );
        atvv.GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Cached)
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?
    };
    if chars_result.Status().ok() != Some(GattCommunicationStatus::Success) {
        return Err(format!(
            "ATVV GetCharacteristics status failed: {}",
            describe_gatt_comm_status(chars_result.Status().ok())
        ));
    }
    let chars = chars_result.Characteristics().map_err(|e| e.to_string())?;
    let n = chars.Size().unwrap_or(0);
    let mut tx: Option<GattCharacteristic> = None;
    let mut audio: Option<GattCharacteristic> = None;
    let mut control: Option<GattCharacteristic> = None;
    for i in 0..n {
        let Ok(ch) = chars.GetAt(i) else { continue };
        let Ok(uuid) = ch.Uuid() else { continue };
        if uuid == tx_guid {
            tx = Some(ch);
        } else if uuid == audio_guid {
            audio = Some(ch);
        } else if uuid == atvv_control_guid {
            control = Some(ch);
        }
    }

    let Some(control) = control else {
        return Ok(false);
    };

    let voice_adapters = AtvvVoiceAdapters;
    let mut voice = VoiceSession::new(generation, voice_adapters);
    voice.handle(VoiceEvent::ObserveReadiness {
        worker_alive: true,
        device_connected: true,
        voice_channel: crate::bridges::xiaomi::connect::atvv_subscribed()
            && atvv_audio_subscribed(),
        audio_ready: crate::bridges::xiaomi::voice_pcm::is_ready()
            || crate::audio::pcm_router::audio_router_ready(),
        winuhid_ready: crate::bridges::xiaomi::hid_injector::is_available_current(),
    });
    let voice_state = Arc::new(Mutex::new(AtvvVoiceState {
        decoder: crate::bridges::xiaomi::adpcm_decoder::AdpcmDecoder::new_ima(),
        streaming: false,
        pending: Vec::new(),
        frame_size: 120,
        pending_sync: None,
        gain_db,
        frames: 0,
        remote_pressed: false,
        audio_quarantine_until: None,
        voice,
    }));

    let app2 = app.clone();
    let gate2 = Arc::clone(gate);
    let tx_for_mic = tx.clone();
    let voice_ctrl = Arc::clone(&voice_state);
    let handler = TypedEventHandler::new(
        move |_sender: &Option<GattCharacteristic>,
              args: &Option<
            windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
        >| {
            if app2
                .try_state::<Arc<XiaomiRuntime>>()
                .map(|runtime| !runtime.is_current_generation(generation))
                .unwrap_or(false)
            {
                return Ok(());
            }
            if let Some(args) = args {
                if let Ok(buf) = args.CharacteristicValue() {
                    if let Ok(reader) = DataReader::FromBuffer(&buf) {
                        let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                        let mut data = vec![0u8; len];
                        let _ = reader.ReadBytes(&mut data);
                        handle_atvv_control(&app2, &gate2, &voice_ctrl, tx_for_mic.as_ref(), &data);
                    }
                }
            }
            Ok(())
        },
    );

    let token = control
        .ValueChanged(&handler)
        .map_err(|e| format!("ATVV ValueChanged: {e}"))?;
    let cccd_status = control
        .WriteClientCharacteristicConfigurationDescriptorAsync(
            GattClientCharacteristicConfigurationDescriptorValue::Notify,
        )
        .and_then(|op| op.get());
    let cccd_ok = matches!(cccd_status, Ok(GattCommunicationStatus::Success));
    if !cccd_ok {
        let _ = control.RemoveValueChanged(token);
        return Err(format!(
            "ATVV CCCD notify failed: {}",
            describe_gatt_comm_status(cccd_status.ok())
        ));
    }
    tokens.push((control.clone(), token));
    log::info!("Subscribed ATVV control characteristic");

    // 订阅 AUDIO 特征 → ADPCM → VB-CABLE
    mark_atvv_audio_subscribed(false);
    if let Some(audio_ch) = audio {
        let app_audio = app.clone();
        let voice_audio = Arc::clone(&voice_state);
        let audio_handler = TypedEventHandler::new(
            move |_sender: &Option<GattCharacteristic>,
                  args: &Option<
                windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
            >| {
                if app_audio
                    .try_state::<Arc<XiaomiRuntime>>()
                    .map(|runtime| !runtime.is_current_generation(generation))
                    .unwrap_or(false)
                {
                    return Ok(());
                }
                if let Some(args) = args {
                    if let Ok(buf) = args.CharacteristicValue() {
                        if let Ok(reader) = DataReader::FromBuffer(&buf) {
                            let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                            let mut data = vec![0u8; len];
                            let _ = reader.ReadBytes(&mut data);
                            handle_atvv_audio(&app_audio, &voice_audio, &data);
                        }
                    }
                }
                Ok(())
            },
        );
        if let Ok(audio_token) = audio_ch.ValueChanged(&audio_handler) {
            let audio_cccd = audio_ch
                .WriteClientCharacteristicConfigurationDescriptorAsync(
                    GattClientCharacteristicConfigurationDescriptorValue::Notify,
                )
                .and_then(|op| op.get())
                .map(|s| s == GattCommunicationStatus::Success)
                .unwrap_or(false);
            if audio_cccd {
                mark_atvv_audio_subscribed(true);
                tokens.push((audio_ch.clone(), audio_token));
                log::info!("Subscribed ATVV audio characteristic");
                emit_message(app, "ATVV 麦克风音频已订阅 → VB-CABLE");
            } else {
                let _ = audio_ch.RemoveValueChanged(audio_token);
                log::warn!("ATVV audio CCCD failed");
            }
        }
    } else {
        log::warn!("ATVV audio characteristic not found");
    }

    if let Some(tx) = tx {
        if let Ok(writer) = DataWriter::new() {
            if writer.WriteBytes(&GET_CAPS_V10).is_ok() {
                if let Ok(buf) = writer.DetachBuffer() {
                    let _ = tx
                        .WriteValueWithOptionAsync(&buf, GattWriteOption::WriteWithoutResponse)
                        .and_then(|op| op.get());
                    log::info!("ATVV GET_CAPS sent");
                }
            }
        }
    }
    Ok(true)
}

fn handle_atvv_audio(app: &AppHandle, state: &Arc<Mutex<AtvvVoiceState>>, payload: &[u8]) {
    use crate::bridges::xiaomi::adpcm_decoder::postprocess;
    use crate::bridges::xiaomi::voice_pcm;

    let Ok(mut st) = state.lock() else {
        return;
    };
    if matches!(st.audio_quarantine_until, Some(until) if Instant::now() < until) {
        return;
    }
    if !st.streaming {
        // Audio without a current press is not a valid hold-to-talk session.
        if !st.remote_pressed {
            return;
        }
        st.streaming = true;
        st.pending.clear();
    }
    st.pending.extend_from_slice(payload);
    while st.pending.len() >= st.frame_size {
        let frame_size = st.frame_size;
        let frame: Vec<u8> = st.pending.drain(..frame_size).collect();
        if let Some((pred, idx)) = st.pending_sync.take() {
            st.decoder.reset_with(pred, idx);
        }
        let raw = st.decoder.decode_bytes(&frame);
        // 输入电平：增益前，供 UI 判断是否需要加增益
        crate::bridges::xiaomi::voice_meter::on_input_pcm(&raw);
        // 自动增益：根据输入电平调整（仅 auto 模式下生效）
        if let Some(level) = crate::bridges::xiaomi::voice_meter::current_level() {
            crate::bridges::xiaomi::voice_gain::auto_adjust(level);
        }
        // 用 live 增益（UI 拧到的值），避免会话启动时快照导致与界面不一致
        let live_gain = crate::bridges::xiaomi::voice_gain::gain_db();
        st.gain_db = live_gain;
        let samples = postprocess(&raw, live_gain);
        let frame_bytes: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let had_first_packet = st.voice.snapshot().first_audio_packet;
        let voice_snapshot = st.voice.handle(VoiceEvent::AudioFrame(frame_bytes));
        if voice_snapshot.first_audio_packet && !had_first_packet {
            emit_voice_snapshot(app, &voice_snapshot);
            log::info!("XIAOMI ATVV first audio packet delivered");
        }
        st.frames += 1;
        if st.frames == 1 || st.frames == 10 || st.frames % 200 == 0 {
            let (sent, drop) = voice_pcm::stats();
            log::debug!(
                "XIAOMI ATVV AUDIO frames={} sent={} drop={}",
                st.frames,
                sent,
                drop
            );
        }
    }
}

fn handle_atvv_control(
    app: &AppHandle,
    gate: &KeyEmitGate,
    state: &Arc<Mutex<AtvvVoiceState>>,
    tx: Option<&windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic>,
    payload: &[u8],
) {
    if payload.is_empty() {
        return;
    }
    match payload[0] {
        0x08 => {
            key_mapping::mark_direct_signal("voice");
            key_mapping::mark_direct_signal("mic");
            if let Some(tx) = tx {
                atvv_write_tx(tx, &[0x0C, 0x00], "MIC_OPEN");
            }
            log::info!("XIAOMI ATVV MIC_OPEN request opcode=0x08");
        }
        0x04 => {
            key_mapping::mark_direct_signal("voice");
            key_mapping::mark_direct_signal("mic");
            on_voice_remote_press(app, gate, state);
        }
        0x00 => {
            on_voice_remote_release(app, gate, state);
        }
        0x0A if payload.len() >= 7 => {
            let predictor = i16::from_be_bytes([payload[4], payload[5]]) as i32;
            let step_index = payload[6] as i32;
            if let Ok(mut st) = state.lock() {
                st.pending.clear();
                st.pending_sync = Some((predictor, step_index));
            }
            log::info!("XIAOMI ATVV AUDIO_SYNC predictor={predictor} step={step_index}");
        }
        0x0B if payload.len() >= 7 => {
            let frame_size = u16::from_be_bytes([payload[5], payload[6]]) as usize;
            if let Ok(mut st) = state.lock() {
                if frame_size > 0 {
                    st.frame_size = frame_size;
                }
            }
            log::info!("XIAOMI ATVV CAPS received frame_size={frame_size}");
        }
        0x0B => log::info!("XIAOMI ATVV CAPS received"),
        other => log::debug!("XIAOMI ATVV opcode=0x{other:02X}"),
    }
}

#[cfg(target_os = "windows")]
fn write_gatt_byte(
    ch: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
    value: u8,
    label: &str,
) {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattWriteOption;
    use windows::Storage::Streams::DataWriter;

    if let Ok(writer) = DataWriter::new() {
        if writer.WriteBytes(&[value]).is_ok() {
            if let Ok(buf) = writer.DetachBuffer() {
                match ch
                    .WriteValueWithOptionAsync(&buf, GattWriteOption::WriteWithoutResponse)
                    .and_then(|op| op.get())
                {
                    Ok(_) => log::info!("HID write {label}={value}"),
                    Err(e) => log::warn!("HID write {label} failed: {e}"),
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn read_report_reference(
    ch: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
    report_ref_guid: windows::core::GUID,
) -> (u8, u8) {
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Storage::Streams::DataReader;

    let Ok(op) = ch.GetDescriptorsWithCacheModeAsync(BluetoothCacheMode::Uncached) else {
        return (0, 0);
    };
    let Ok(result) = op.get() else {
        return (0, 0);
    };
    if result.Status().ok() != Some(GattCommunicationStatus::Success) {
        return (0, 0);
    }
    let Ok(descriptors) = result.Descriptors() else {
        return (0, 0);
    };
    let n = descriptors.Size().unwrap_or(0);
    for i in 0..n {
        let Ok(desc) = descriptors.GetAt(i) else {
            continue;
        };
        let Ok(uuid) = desc.Uuid() else { continue };
        if uuid != report_ref_guid {
            continue;
        }
        let Ok(read_op) = desc.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached) else {
            continue;
        };
        let Ok(value_result) = read_op.get() else {
            continue;
        };
        if value_result.Status().ok() != Some(GattCommunicationStatus::Success) {
            continue;
        }
        let Ok(buf) = value_result.Value() else {
            continue;
        };
        let Ok(reader) = DataReader::FromBuffer(&buf) else {
            continue;
        };
        let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
        let mut data = vec![0u8; len];
        let _ = reader.ReadBytes(&mut data);
        if data.len() >= 2 {
            return (data[0], data[1]);
        }
    }
    (0, 0)
}

fn handle_hid_payload(
    app: &AppHandle,
    active: &Arc<Mutex<HashSet<u16>>>,
    gate: &KeyEmitGate,
    payload: &[u8],
) {
    let usages = parse_hid_usages(payload);
    let Ok(mut guard) = active.lock() else {
        return;
    };
    let pressed: Vec<u16> = usages.difference(&guard).copied().collect();
    let released: Vec<u16> = guard.difference(&usages).copied().collect();
    *guard = usages;
    drop(guard);

    for usage in pressed {
        let btn = match usage {
            0x00E9 => XiaomiButton::VolumeUp,
            0x00EA => XiaomiButton::VolumeDown,
            0x00E2 => XiaomiButton::Mute,
            other => XiaomiButton::from_hid_usage(other),
        };
        let id = btn.to_button_id();
        if id == "unknown" {
            log::debug!("HID usage 0x{usage:04X} ignored");
            continue;
        }
        if gate.try_emit(id) {
            emit_key_and_map(app, "xiaomi", id, button_label(id), true);
        } else {
            key_mapping::on_remote_button(app, "xiaomi", id, true);
        }
        log::info!("XIAOMI HID key={id} usage=0x{usage:04X}");
    }
    for usage in released {
        let btn = XiaomiButton::from_hid_usage(usage);
        let id = btn.to_button_id();
        if id != "unknown" {
            emit_key_and_map(app, "xiaomi", id, button_label(id), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_hid_usages;

    #[test]
    fn parse_six_byte_usages() {
        // back=0xF1, vol+=0x80
        let data = [0xF1u8, 0x00, 0x80, 0x00, 0x00, 0x00];
        let u = parse_hid_usages(&data);
        assert!(u.contains(&0x00F1));
        assert!(u.contains(&0x0080));
    }

    #[test]
    fn parse_report_id_prefix() {
        let data = [0x01u8, 0xF1, 0x00, 0x81, 0x00, 0x00, 0x00];
        let u = parse_hid_usages(&data);
        assert!(u.contains(&0x00F1));
        assert!(u.contains(&0x0081));
    }

    #[test]
    fn parse_hidogatt_prefix() {
        let data = [0x01u8, 0x00, 0x00, 0xF1, 0x00, 0x00, 0x00, 0x00, 0x00];
        let u = parse_hid_usages(&data);
        assert!(u.contains(&0x00F1));
    }
}
