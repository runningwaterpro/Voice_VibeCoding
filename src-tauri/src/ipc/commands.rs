//! Tauri IPC 命令 — 前端调用后端的所有接口

use crate::bridges::xiaomi::connect::{self, XiaomiRuntime};
use crate::bridges::xiaomi::voice_session::{
    snapshot_from_readiness, AudioOutcome, InjectionOutcome, PrimaryAction, VoicePhase,
    VoiceSnapshot,
};
use crate::bridges::{BridgeState, BridgeStatus, BridgeType, DeviceCandidate, DeviceInfo};
use crate::config::manager::{ConfigManager, DeviceConfig, GlobalSettings, KeyAction};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

// ============================================================
// 前端请求/响应类型
// ============================================================

#[derive(Debug, Serialize, Deserialize)]
pub struct AudioDevice {
    pub name: String,
    pub id: String,
    pub is_input: bool,
    pub is_default: bool,
}

// ============================================================
// 命令实现
// ============================================================

/// 前端 WebView 心跳（WebView2 健康守卫用；页面 JS 存活时每 5s 调用一次）
#[tauri::command]
pub fn webview_ping() {
    crate::webview_guard::ping();
}

/// 前端挂载时读一次界面可见性；之后跟随 `ui-visibility` 事件。
#[tauri::command]
pub fn get_ui_visible() -> bool {
    crate::ui_state::ui_visible()
}

/// 前端 visibilitychange：隐藏时停 voice_meter UI 路（只能收紧，不能放宽）
#[tauri::command]
pub fn set_voice_meter_ui(visible: bool) {
    crate::bridges::xiaomi::voice_meter::set_ui_visible(visible);
}

/// 前端 onMounted：按启动策略显示或最小化到托盘（不用 hide）
#[tauri::command]
pub fn reveal_main_on_frontend_ready(app: AppHandle) {
    crate::webview_recovery::reveal_main_on_frontend_ready(&app);
}

/// 前端挂好 `tray-auto-repair` 监听后调用：取走托盘“一键修复”的待办。
#[tauri::command]
pub fn take_pending_tray_repair() -> bool {
    crate::webview_recovery::take_pending_tray_repair()
}

/// 获取指定设备的连接状态
#[tauri::command]
pub async fn get_device_status(
    bridge_type: String,
    state: State<'_, BridgeState>,
) -> Result<DeviceInfo, String> {
    let bt = parse_bridge_type(&bridge_type)?;
    Ok(state.get_info(bt))
}

/// 一次设备扫描的结果：候选列表 + 解析出的活跃设备
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceScanResult {
    pub candidates: Vec<DeviceCandidate>,
    /// 恰好一个候选时自动选中；手动选择优先且不被扫描覆盖；否则 None
    pub active: Option<DeviceCandidate>,
}

/// 枚举已配对候选设备（小米 + G9N9N），并解析当前活跃设备
#[tauri::command]
pub async fn enumerate_devices(app: AppHandle) -> Result<DeviceScanResult, String> {
    let app_for_job = app.clone();
    tokio::task::spawn_blocking(move || {
        let config_manager = app_for_job.state::<ConfigManager>();
        enumerate_devices_now(config_manager.inner())
    })
    .await
    .map_err(|e| format!("enumerate task: {e}"))?
}

pub fn enumerate_devices_now(config_manager: &ConfigManager) -> Result<DeviceScanResult, String> {
    let xiaomi = crate::bridges::xiaomi::connect::discover_xiaomi_candidates();
    let g9n9n = crate::bridges::g9n9n::connect::discover_g9n9n_candidates();
    let candidates: Vec<DeviceCandidate> = xiaomi
        .iter()
        .map(|c| DeviceCandidate {
            bridge_type: BridgeType::Xiaomi,
            name: c.name.clone(),
            address: c.address.clone(),
        })
        .chain(g9n9n.iter().map(|c| DeviceCandidate {
            bridge_type: BridgeType::G9N9N,
            name: c.name.clone(),
            address: c.address.clone(),
        }))
        .collect();

    let manual = config_manager
        .get_global_settings()
        .ok()
        .and_then(|s| s.active_device);
    let active = crate::bridges::resolve_active_device(&candidates, manual.as_deref());
    if candidates.len() > 1 || active.is_some() {
        log::info!(
            "device scan: {} candidate(s), active={}",
            candidates.len(),
            active
                .as_ref()
                .map(|a| format!("{}:{}", a.bridge_type, a.address))
                .unwrap_or_default()
        );
    }
    Ok(DeviceScanResult { candidates, active })
}

/// 手动选择活跃设备并持久化（settings.json.active_device，下次扫描不覆盖）
#[tauri::command]
pub async fn select_device(
    bridge_type: String,
    address: String,
    app: AppHandle,
    state: State<'_, BridgeState>,
    config_manager: State<'_, ConfigManager>,
) -> Result<DeviceCandidate, String> {
    let bt = parse_bridge_type(&bridge_type)?;
    let address = crate::bridges::xiaomi::connect::normalize_bluetooth_address(&address)?;
    let mut settings = config_manager.get_global_settings()?;
    settings.active_device = Some(crate::bridges::format_device_selection(bt, &address));
    config_manager.save_global_settings(&settings)?;
    state.update_status(bt, BridgeStatus::Connecting);
    // 资源纪律：仅活跃设备订阅——手动切换时停掉另一桥接的运行时。
    stop_other_bridge(&app, bt);
    log::info!("device manual selection: {bt}:{address}");
    Ok(DeviceCandidate {
        bridge_type: bt,
        name: String::new(),
        address,
    })
}

/// 停止非活跃桥接的运行时（仅活跃设备订阅的资源纪律）。
fn stop_other_bridge(app: &AppHandle, active: BridgeType) {
    use tauri::Manager;
    match active {
        BridgeType::Xiaomi => {
            if let Some(r) =
                app.try_state::<std::sync::Arc<crate::bridges::g9n9n::connect::G9N9NRuntime>>()
            {
                r.request_stop();
            }
        }
        BridgeType::G9N9N => {
            if let Some(r) =
                app.try_state::<std::sync::Arc<crate::bridges::xiaomi::connect::XiaomiRuntime>>()
            {
                r.request_stop();
            }
        }
    }
}

/// 启动桥接连接
#[tauri::command]
pub async fn start_bridge(
    bridge_type: String,
    app: AppHandle,
    state: State<'_, BridgeState>,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    let bt = parse_bridge_type(&bridge_type)?;
    state.update_status(bt, BridgeStatus::Connecting);
    match bt {
        BridgeType::Xiaomi => start_xiaomi_bridge(app, &state, &config_manager).await,
        BridgeType::G9N9N => start_g9n9n_bridge(app, &state, &config_manager).await,
    }
}

async fn start_xiaomi_bridge(
    app: AppHandle,
    state: &BridgeState,
    config_manager: &ConfigManager,
) -> Result<(), String> {
    let runtime = app.state::<Arc<XiaomiRuntime>>();
    let _lifecycle = runtime.lifecycle.lock();
    if runtime.running.load(std::sync::atomic::Ordering::SeqCst) || runtime.session_is_active() {
        return Ok(());
    }
    runtime.clear_stop();
    runtime
        .running
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let config = config_manager.get_device_config("xiaomi")?;
    let retry = std::time::Duration::from_secs_f32(config.retry_delay.max(0.5));
    let configured = config.bluetooth_address.clone();

    let runtime = Arc::clone(&runtime);
    let app_handle = app.clone();

    std::thread::Builder::new()
        .name("xiaomi-worker".into())
        .spawn(move || {
            xiaomi_reconnect_loop(app_handle, runtime, configured, retry);
        })
        .map_err(|e| format!("启动小米 worker 失败: {e}"))?;

    let _ = state; // 状态由 worker 更新
    Ok(())
}

/// 启动 G9N9N 桥接（T1 骨架：连接/断开/重试；按键与语音订阅留给 T3/T4）
async fn start_g9n9n_bridge(
    app: AppHandle,
    state: &BridgeState,
    config_manager: &ConfigManager,
) -> Result<(), String> {
    let runtime = app.state::<Arc<crate::bridges::g9n9n::connect::G9N9NRuntime>>();
    let _lifecycle = runtime.lifecycle.lock();
    if runtime.is_running() {
        return Ok(());
    }
    runtime.clear_stop();
    runtime.set_running(true);

    let config = config_manager.get_device_config("g9n9n")?;
    let retry = std::time::Duration::from_secs_f32(config.retry_delay.max(0.5));
    let configured = config.bluetooth_address.clone();

    let runtime = Arc::clone(&runtime);
    let app_handle = app.clone();

    std::thread::Builder::new()
        .name("g9n9n-worker".into())
        .spawn(move || {
            g9n9n_reconnect_loop(app_handle, runtime, configured, retry);
        })
        .map_err(|e| format!("启动 G9N9N worker 失败: {e}"))?;

    let _ = state; // 状态由 worker 更新
    Ok(())
}

/// G9N9N 重连循环：断线后按 retry_delay 自动重连（骨架，与小米同语义）
fn g9n9n_reconnect_loop(
    app: AppHandle,
    runtime: Arc<crate::bridges::g9n9n::connect::G9N9NRuntime>,
    mut configured: Option<String>,
    retry: std::time::Duration,
) {
    while !runtime.should_stop() {
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_status(BridgeType::G9N9N, BridgeStatus::Connecting);
        }

        let addr = configured.clone();
        let connect_result = crate::bridges::g9n9n::connect::discover_and_connect(addr.as_deref());
        let connection = match connect_result {
            Ok(c) => c,
            Err(e) => {
                log::warn!("G9N9N connect failed: {e}; retry in {retry:?}");
                if let Some(state) = app.try_state::<BridgeState>() {
                    if !runtime.should_stop() {
                        state.update_status(
                            BridgeType::G9N9N,
                            BridgeStatus::Error(format!("{e}（将自动重试）")),
                        );
                    }
                }
                if crate::bridges::g9n9n::connect::wait_interruptible(&runtime, retry) {
                    break;
                }
                continue;
            }
        };

        configured = Some(connection.address.clone());
        if let Some(mgr) = app.try_state::<ConfigManager>() {
            if let Ok(mut cfg) = mgr.get_device_config("g9n9n") {
                cfg.bluetooth_address = Some(connection.address.clone());
                let _ = mgr.save_device_config("g9n9n", &cfg);
            }
        }
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_device_info(
                BridgeType::G9N9N,
                Some(connection.name.clone()),
                Some(connection.address.clone()),
                None,
            );
        }
        log::info!(
            "G9N9N bridge ready name={} address={}",
            connection.name,
            connection.address
        );
        crate::ipc::tray::sync_runtime_icons(&app, crate::ipc::tray::TrayIconKind::Init);

        let _ =
            crate::bridges::g9n9n::connect::monitor_connection(&connection, Arc::clone(&runtime));

        if runtime.should_stop() {
            if let Some(state) = app.try_state::<BridgeState>() {
                state.update_status(BridgeType::G9N9N, BridgeStatus::Disconnected);
            }
            crate::ipc::tray::sync_runtime_icons(&app, crate::ipc::tray::TrayIconKind::Init);
            break;
        }
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_status(BridgeType::G9N9N, BridgeStatus::Connecting);
        }
        if crate::bridges::g9n9n::connect::wait_interruptible(&runtime, retry) {
            break;
        }
    }
    runtime.set_running(false);
}

/// 供 lib 自动连接复用的公开入口
pub fn xiaomi_reconnect_loop_public(
    app: AppHandle,
    runtime: Arc<XiaomiRuntime>,
    configured: Option<String>,
    retry: std::time::Duration,
) {
    xiaomi_reconnect_loop(app, runtime, configured, retry);
}

/// ATVV 会话自动重连上限。与 key_log 里的同名常量保持一致语义：
/// 超过后停止自动重试，提示用户处理，避免真故障时无限重启。
const ATVV_AUTO_RECONNECT_MAX: u32 = 3;

/// 对齐 Python `atvv_live_bridge.run`：断线后按 retry_delay 自动重连
fn xiaomi_reconnect_loop(
    app: AppHandle,
    runtime: Arc<XiaomiRuntime>,
    mut configured: Option<String>,
    retry: std::time::Duration,
) {
    while !runtime.should_stop() {
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_status(BridgeType::Xiaomi, BridgeStatus::Connecting);
        }

        let addr = configured.clone();
        let connect_result = connect::discover_and_connect(addr.as_deref());
        let connection = match connect_result {
            Ok(c) => c,
            Err(e) => {
                log::warn!("Xiaomi connect failed: {e}; retry in {retry:?}");
                if let Some(state) = app.try_state::<BridgeState>() {
                    if !runtime.should_stop() {
                        state.update_status(
                            BridgeType::Xiaomi,
                            BridgeStatus::Error(format!("{e}（将自动重试）")),
                        );
                    }
                }
                if wait_interruptible(&runtime, retry) {
                    break;
                }
                continue;
            }
        };

        configured = Some(connection.address.clone());
        // 新一轮会话开始：清掉上一次的会话结束标志，让 monitor 继续等。
        // 不清的话 monitor 立刻返回，重连会变成空转。
        runtime.clear_reconnect_pending();
        if let Some(mgr) = app.try_state::<ConfigManager>() {
            if let Ok(mut cfg) = mgr.get_device_config("xiaomi") {
                cfg.bluetooth_address = Some(connection.address.clone());
                let _ = mgr.save_device_config("xiaomi", &cfg);
            }
        }
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_device_info(
                BridgeType::Xiaomi,
                Some(connection.name.clone()),
                Some(connection.address.clone()),
                None,
            );
            // 这里不能标 Connected：discover 走的是缓存 GATT，遥控器还在睡眠时
            // 也会「成功」。标了 Connected 会让托盘变红、前端以为遥控器已就绪
            // 从而误弹「一键修复」。真正的 Connected 由语音通道订阅成功时给出
            // （input_session 的 publish_connected）。
        }
        log::info!(
            "Xiaomi bridge ready name={} address={}",
            connection.name,
            connection.address
        );

        let result =
            connect::monitor_connection(&connection, Arc::clone(&runtime), Some(app.clone()));
        // The input session owns voice/PCM cleanup; the reconnect loop must not
        // stop resources that may already belong to a newer generation.

        if runtime.should_stop() {
            if let Some(state) = app.try_state::<BridgeState>() {
                state.update_status(BridgeType::Xiaomi, BridgeStatus::Disconnected);
            }
            break;
        }

        match result {
            Ok(()) => log::info!("Xiaomi monitor ended; reconnecting..."),
            Err(e) => log::warn!("Xiaomi disconnected: {e}; reconnecting..."),
        }
        // 语音会话结束会唤醒 monitor（靠 reconnect_pending 标志）。
        // 超过自动重连上限就停下，交给用户处理，避免真故障时无限重启。
        if runtime.reconnect_pending() && runtime.atvv_fail_count() > ATVV_AUTO_RECONNECT_MAX {
            log::error!(
                "ATVV auto-reconnect gave up after {} attempts; waiting for user",
                runtime.atvv_fail_count()
            );
            if let Some(state) = app.try_state::<BridgeState>() {
                state.update_status(
                    BridgeType::Xiaomi,
                    BridgeStatus::Error("语音通道连续无法建立（已停止自动重试）".into()),
                );
            }
            // 放弃自动重连：解除恢复标志，让前端重新把问题告诉用户。
            runtime.give_up_auto_recover();
            runtime
                .running
                .store(false, std::sync::atomic::Ordering::SeqCst);
            break;
        }
        if let Some(state) = app.try_state::<BridgeState>() {
            state.update_status(BridgeType::Xiaomi, BridgeStatus::Connecting);
        }
        if wait_interruptible(&runtime, retry) {
            break;
        }
    }
    runtime
        .running
        .store(false, std::sync::atomic::Ordering::SeqCst);
}

fn wait_interruptible(runtime: &XiaomiRuntime, total: std::time::Duration) -> bool {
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

/// 停止桥接连接
#[tauri::command]
pub async fn stop_bridge(
    bridge_type: String,
    app: AppHandle,
    state: State<'_, BridgeState>,
) -> Result<(), String> {
    let bt = parse_bridge_type(&bridge_type)?;
    if bt == BridgeType::Xiaomi {
        if let Some(runtime) = app.try_state::<Arc<XiaomiRuntime>>() {
            let _lifecycle = runtime.lifecycle.lock();
            runtime.request_stop();
            crate::bridges::xiaomi::key_mapping::release_voice_resources();
            // 与 restart 一致：等 worker 把 running 置 false，否则立刻 start 会报「已在运行」
            for _ in 0..50 {
                if !runtime.running.load(std::sync::atomic::Ordering::SeqCst)
                    && !runtime.session_is_active()
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if runtime.running.load(std::sync::atomic::Ordering::SeqCst)
                || runtime.session_is_active()
            {
                return Err("小米桥接尚未退出，请稍后再试".into());
            }
        }
    }
    if bt == BridgeType::G9N9N {
        if let Some(runtime) = app.try_state::<Arc<crate::bridges::g9n9n::connect::G9N9NRuntime>>()
        {
            let _lifecycle = runtime.lifecycle.lock();
            runtime.request_stop();
            for _ in 0..50 {
                if !runtime.is_running() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if runtime.is_running() {
                return Err("G9N9N 桥接尚未退出，请稍后再试".into());
            }
        }
    }
    state.update_status(bt, BridgeStatus::Disconnected);
    Ok(())
}

/// 获取设备配置
#[tauri::command]
pub async fn get_config(
    bridge_type: String,
    config_manager: State<'_, ConfigManager>,
) -> Result<DeviceConfig, String> {
    let device = bridge_type_to_device(&bridge_type)?;
    config_manager.get_device_config(device)
}

/// 保存设备配置
#[tauri::command]
pub async fn save_config(
    bridge_type: String,
    config: DeviceConfig,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    let device = bridge_type_to_device(&bridge_type)?;
    config_manager.save_device_config(device, &config)
}

/// 获取按键映射
#[tauri::command]
pub async fn get_key_mappings(
    bridge_type: String,
    config_manager: State<'_, ConfigManager>,
) -> Result<HashMap<String, KeyAction>, String> {
    let device = bridge_type_to_device(&bridge_type)?;
    let config = config_manager.get_device_config(device)?;
    Ok(config.button_bindings)
}

/// 更新单个按键映射
#[tauri::command]
pub async fn update_key_mapping(
    bridge_type: String,
    button_id: String,
    action: KeyAction,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    let device = bridge_type_to_device(&bridge_type)?;
    let mut config = config_manager.get_device_config(device)?;
    config.button_bindings.insert(button_id, action);
    config_manager.save_device_config(device, &config)
}

/// 开始快捷键捕获（物理键会被临时吞掉，松手/按完后自动完成）
#[tauri::command]
pub async fn capture_shortcut_start(
    app: AppHandle,
    session: State<'_, crate::bridges::shared::shortcut_capture::ShortcutCaptureSession>,
) -> Result<(), String> {
    session.start(app)?;
    log::info!("Shortcut capture started");
    Ok(())
}

/// 取消快捷键捕获
#[tauri::command]
pub async fn capture_shortcut_stop(
    session: State<'_, crate::bridges::shared::shortcut_capture::ShortcutCaptureSession>,
) -> Result<Vec<u32>, String> {
    session.cancel()?;
    log::info!("Shortcut capture cancelled");
    Ok(vec![])
}

/// 记录一次录入期间的按键活动，延长无操作超时。
#[tauri::command]
pub async fn capture_shortcut_activity(
    session: State<'_, crate::bridges::shared::shortcut_capture::ShortcutCaptureSession>,
) -> Result<(), String> {
    session.extend_capture_deadline();
    Ok(())
}

/// 轮询录制快照：最终结果（若有）+ 当前进度标签。
/// 进度走 IPC 兜底，避免仅依赖 `shortcut-capture-progress` emit（部分机器上会丢/延迟）。
#[tauri::command]
pub async fn capture_shortcut_poll(
    session: State<'_, crate::bridges::shared::shortcut_capture::ShortcutCaptureSession>,
) -> Result<crate::bridges::shared::shortcut_capture::ShortcutPollSnapshot, String> {
    Ok(session.poll_snapshot())
}

/// 获取音频设备列表
#[tauri::command]
pub async fn get_audio_devices() -> Result<Vec<AudioDevice>, String> {
    Ok(vec![])
}

/// 获取桥接日志
#[tauri::command]
pub async fn get_bridge_logs(bridge_type: String) -> Result<Vec<String>, String> {
    let _ = parse_bridge_type(&bridge_type)?;
    Ok(vec![])
}

/// 设置开机自启
#[tauri::command]
pub async fn set_autostart(
    enable: bool,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    crate::bridges::xiaomi::autostart::set_autostart_enabled(enable)?;
    let mut settings = config_manager.get_global_settings()?;
    settings.autostart = crate::bridges::xiaomi::autostart::is_autostart_enabled();
    config_manager.save_global_settings(&settings)
}

/// 获取开机自启状态
#[tauri::command]
pub async fn get_autostart(config_manager: State<'_, ConfigManager>) -> Result<bool, String> {
    let settings = config_manager.get_global_settings()?;
    Ok(settings.autostart || crate::bridges::xiaomi::autostart::is_autostart_enabled())
}

/// 获取全局设置
#[tauri::command]
pub async fn get_global_settings(
    config_manager: State<'_, ConfigManager>,
) -> Result<GlobalSettings, String> {
    let mut settings = config_manager.get_global_settings()?;
    // 开机自启以注册表实况为准，避免 UI 与系统不一致
    settings.autostart = crate::bridges::xiaomi::autostart::is_autostart_enabled();
    Ok(settings)
}

/// 保存全局设置
#[tauri::command]
pub async fn save_global_settings(
    settings: GlobalSettings,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    crate::bridges::xiaomi::autostart::set_autostart_enabled(settings.autostart)?;
    // 再读一遍注册表，把真实结果写回配置文件
    let mut synced = settings;
    synced.autostart = crate::bridges::xiaomi::autostart::is_autostart_enabled();
    // 前端关于页保存时可能不带忽略版本字段，避免被清空
    if synced.ignored_update_version.is_none() {
        if let Ok(existing) = config_manager.get_global_settings() {
            synced.ignored_update_version = existing.ignored_update_version;
        }
    }
    // 手动选择的活跃设备同理：前端不透传时不能把用户选择清掉
    if synced.active_device.is_none() {
        if let Ok(existing) = config_manager.get_global_settings() {
            synced.active_device = existing.active_device;
        }
    }
    config_manager.save_global_settings(&synced)?;
    Ok(())
}

// ============================================================
// 对齐 Python xiaomi_main 主窗口：状态 / 重启 / 日志 / 退出
// ============================================================

#[derive(Debug, Serialize, Deserialize)]
pub struct XiaomiHostStatusItem {
    pub id: String,
    pub label: String,
    pub state_label: String,
    /// ok | warn | error
    pub tone: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct XiaomiHostStatus {
    pub bridge_alive: bool,
    pub audio_alive: bool,
    pub cable_ready: bool,
    /// WinUHid 虚拟键盘（语音唤醒）
    pub winuhid_ready: bool,
    /// 输入会话在跑且 ATVV 已订阅
    pub atvv_ok: bool,
    pub status_text: String,
    pub detail: String,
    /// ok | warn | error
    pub tone: String,
    pub items: Vec<XiaomiHostStatusItem>,
}

/// 对齐 Python `_poll`：按键桥接 + 语音路由 + VB-CABLE
#[tauri::command]
pub async fn get_xiaomi_host_status(app: AppHandle) -> Result<XiaomiHostStatus, String> {
    Ok(xiaomi_host_status_now(&app))
}

#[tauri::command]
pub async fn get_voice_snapshot(app: AppHandle) -> Result<VoiceSnapshot, String> {
    let snapshot = current_voice_snapshot(&app);
    let _ = app.emit("voice-snapshot", snapshot.clone());
    Ok(snapshot)
}

/// G9N9N 桥活跃时的语音快照（票 T11）。
///
/// 字段语义对齐小米快照；差异：G9N9N 语音路径不用 WinUHid（快捷键走
/// 组合键注入），voice_ready 不含 winuhid 项；generation 恒 0
/// （G9N9N 会话无代际计数，快照即实况）。
fn g9n9n_voice_snapshot(app: &AppHandle) -> VoiceSnapshot {
    let worker_alive = app
        .try_state::<std::sync::Arc<crate::bridges::g9n9n::connect::G9N9NRuntime>>()
        .map(|runtime| runtime.is_running())
        .unwrap_or(false);
    let voice_channel = crate::bridges::g9n9n::voice::voice_channel_ready();
    let audio_ready = crate::audio::vb_cable::voice_env_status().ready
        && crate::audio::pcm_router::audio_router_ready();
    let voice_ready = worker_alive && voice_channel && audio_ready;
    // detail 单一 owner（String）：失败分支拼接 last_voice_error 真实原因，
    // 避免局部 String 借用逃逸（票 T11 验收项）。
    let mut detail = String::new();
    let (phase, status_code, primary_action) = if voice_ready {
        detail = "语音环境已就绪".into();
        (VoicePhase::Ready, "ready", PrimaryAction::None)
    } else if !worker_alive {
        detail = "桥接未运行".into();
        (
            VoicePhase::Recovering,
            "bridge_down",
            PrimaryAction::RestartBridge,
        )
    } else if !voice_channel {
        // 订阅失败原因透出 UI：start_voice_session 失败时
        // last_voice_error 留痕真实原因（AccessDenied 等）。
        let base = "G9N9N ATVV 语音通道尚未就绪";
        detail = match crate::bridges::g9n9n::voice::last_voice_error() {
            Some(err) => format!("{base}: {err}"),
            None => base.to_string(),
        };
        (
            VoicePhase::Recovering,
            "voice_channel_missing",
            PrimaryAction::Retry,
        )
    } else {
        detail = "音频路由尚未就绪".into();
        (
            VoicePhase::Recovering,
            "audio_missing",
            PrimaryAction::RepairAudio,
        )
    };
    // 托盘图标：G9N9N 语音就绪时蓝，未就绪时橙（ Init ）。
    if voice_ready {
        crate::ipc::tray::sync_runtime_icons(app, crate::ipc::tray::TrayIconKind::Ready);
    } else {
        crate::ipc::tray::sync_runtime_icons(app, crate::ipc::tray::TrayIconKind::Init);
    }

    VoiceSnapshot {
        generation: 0,
        worker_alive,
        // 调用方 current_voice_snapshot 已按 G9N9N Connected 分流至此，
        // device_connected 恒 true；若将来有别的调用方，需改为实况查询。
        device_connected: true,
        voice_channel,
        voice_ready,
        first_audio_packet: false,
        pressed: false,
        injection: InjectionOutcome::NotAttempted,
        audio: if audio_ready {
            AudioOutcome::Ready
        } else {
            AudioOutcome::Unknown
        },
        phase,
        status_code: status_code.into(),
        detail: detail.into(),
        primary_action,
        resources_clean: true,
        auto_recovering: false,
    }
}

pub fn current_voice_snapshot(app: &AppHandle) -> VoiceSnapshot {
    // 按活跃设备取数（票 T11）：G9N9N 已连接时查 G9N9N 桥，
    // 不再把小米语境的语音状态误显给 G9N9N 用户。
    let g9n9n_connected = app
        .try_state::<BridgeState>()
        .map(|state| state.get_info(BridgeType::G9N9N).status == BridgeStatus::Connected)
        .unwrap_or(false);
    if g9n9n_connected {
        return g9n9n_voice_snapshot(app);
    }
    let worker_alive = app
        .try_state::<Arc<XiaomiRuntime>>()
        .map(|runtime| runtime.running.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false);
    let device_connected = app
        .try_state::<BridgeState>()
        .map(|state| state.get_info(BridgeType::Xiaomi).status == BridgeStatus::Connected)
        .unwrap_or(false);
    let cable_ready = crate::audio::vb_cable::voice_env_status().ready;
    let voice_channel = crate::bridges::xiaomi::connect::atvv_subscribed()
        && crate::bridges::xiaomi::connect::atvv_audio_subscribed();
    let audio_ready = cable_ready && crate::audio::pcm_router::audio_router_ready();
    let winuhid_ready = crate::bridges::xiaomi::winuhid_env::env_status().ready;
    let generation = app
        .try_state::<Arc<XiaomiRuntime>>()
        .map(|runtime| runtime.current_generation())
        .unwrap_or(0);
    let current = snapshot_from_readiness(
        generation,
        worker_alive,
        device_connected,
        voice_channel,
        audio_ready,
        winuhid_ready,
    );
    // 后端正在自动重建会话：这是它自己在修，用户不需要做任何事。
    let auto_recovering = app
        .try_state::<Arc<XiaomiRuntime>>()
        .map(|rt| rt.is_auto_recovering())
        .unwrap_or(false);
    if let Some(mut live) = crate::bridges::xiaomi::voice_session::latest_snapshot() {
        if live.generation == generation {
            live.worker_alive = current.worker_alive;
            live.device_connected = current.device_connected;
            live.voice_channel = current.voice_channel;
            live.voice_ready = current.voice_ready;
            live.auto_recovering = auto_recovering;
            if !current.voice_ready {
                live.phase = current.phase;
                live.status_code = current.status_code;
                live.detail = current.detail;
                live.primary_action = current.primary_action;
            }
            return live;
        }
    }
    let mut current = current;
    current.auto_recovering = auto_recovering;
    current
}

/// BLE / 虚拟声卡输送电平快照（页面初次打开兜底）
#[tauri::command]
pub async fn get_xiaomi_voice_meter(
) -> Result<crate::bridges::xiaomi::voice_meter::VoiceMeterSnapshot, String> {
    Ok(crate::bridges::xiaomi::voice_meter::current_snapshot())
}

pub fn xiaomi_host_status_now(app: &AppHandle) -> XiaomiHostStatus {
    let bridge_alive = app
        .try_state::<Arc<XiaomiRuntime>>()
        .map(|r| r.running.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false);
    let audio_alive = crate::audio::pcm_router::audio_router_ready();
    let cable_ready = crate::audio::vb_cable::voice_env_status().ready;
    // Status must observe the current WinUHid capability, not a stale cache.
    let winuhid_ready = crate::bridges::xiaomi::winuhid_env::env_status().ready;
    let atvv_ok = crate::bridges::xiaomi::connect::atvv_subscribed()
        && crate::bridges::xiaomi::connect::atvv_audio_subscribed();

    let items = vec![
        XiaomiHostStatusItem {
            id: "cable".into(),
            label: "虚拟声卡".into(),
            state_label: if cable_ready {
                "已安装".into()
            } else {
                "未检测到".into()
            },
            tone: if cable_ready {
                "ok".into()
            } else {
                "error".into()
            },
        },
        XiaomiHostStatusItem {
            id: "winuhid".into(),
            label: "虚拟键盘".into(),
            state_label: if winuhid_ready {
                "已就绪".into()
            } else {
                "未就绪".into()
            },
            tone: if winuhid_ready {
                "ok".into()
            } else {
                "error".into()
            },
        },
        XiaomiHostStatusItem {
            id: "audio".into(),
            label: "语音路由".into(),
            state_label: if audio_alive {
                "运行中".into()
            } else {
                "已停止".into()
            },
            tone: if audio_alive {
                "ok".into()
            } else {
                "error".into()
            },
        },
        XiaomiHostStatusItem {
            id: "bridge".into(),
            label: "按键桥接".into(),
            state_label: if bridge_alive {
                "监听中".into()
            } else {
                "未启动".into()
            },
            tone: if bridge_alive {
                "ok".into()
            } else {
                "error".into()
            },
        },
    ];

    let (status_text, detail, tone) = if bridge_alive
        && audio_alive
        && cable_ready
        && winuhid_ready
        && atvv_ok
    {
        ("运行正常".into(), String::new(), "ok".into())
    } else if bridge_alive && !winuhid_ready {
        (
            "虚拟键盘未就绪".into(),
            "语音唤醒需要 WinUHid（硬件级按键）。可点「修复虚拟键盘」自动安装内嵌驱动（需管理员确认）。".into(),
            "warn".into(),
        )
    } else if bridge_alive && !atvv_ok {
        let d = crate::bridges::xiaomi::connect::diagnose_voice(true);
        // 后端正在自动重建会话：这是它自己在修，不需要用户做任何事，
        // 也不该被当成「需要处理」的故障来提示。
        let auto_recovering = app
            .try_state::<Arc<XiaomiRuntime>>()
            .map(|rt| rt.is_auto_recovering())
            .unwrap_or(false);
        if auto_recovering {
            (
                "正在自动恢复".to_string(),
                "语音通道正在重建，软件会自动重试，无需操作。".to_string(),
                "warn".into(),
            )
        } else if d.code == "pair_missing" {
            ("未找到遥控器".to_string(), d.message, "warn".into())
        } else {
            // atvv_not_subscribed：遥控器休眠或通道闲置掉线。
            // 重连循环会一直重试，用户按一下遥控器就能醒，不需要点修复。
            ("等待遥控器唤醒".to_string(), d.message, "warn".into())
        }
    } else if !cable_ready {
        (
            "语音环境未就绪".into(),
            "未检测到 VB-CABLE。可点「虚拟声卡修复」安装或修复。".into(),
            "warn".into(),
        )
    } else if bridge_alive && !audio_alive {
        (
            "语音路由未就绪".into(),
            "可点「重启桥接」或「虚拟声卡修复」后重试。".into(),
            "warn".into(),
        )
    } else if !bridge_alive {
        (
            "桥接未运行".into(),
            "可点「重启桥接」或打开日志检查。".into(),
            "error".into(),
        )
    } else {
        (
            "部分服务异常".into(),
            "可点「重启桥接」或「虚拟声卡修复」。".into(),
            "warn".into(),
        )
    };

    let voice_ready = bridge_alive && audio_alive && cable_ready && winuhid_ready && atvv_ok;
    // 托盘：绿=语音就绪；红=需要修的软件故障；黄=还在等（桥接未起或遥控器不在）。
    // 遥控器只是不在身边时不能标红：软件正在自动重连，红标会让用户误以为要处理。
    let remote_present = app
        .try_state::<BridgeState>()
        .map(|state| state.get_info(BridgeType::Xiaomi).status == BridgeStatus::Connected)
        .unwrap_or(false);
    let tray_kind = if voice_ready {
        crate::ipc::tray::TrayIconKind::Ready
    } else if !bridge_alive || !remote_present {
        crate::ipc::tray::TrayIconKind::Init
    } else {
        crate::ipc::tray::TrayIconKind::Error
    };
    crate::ipc::tray::sync_runtime_icons(app, tray_kind);

    XiaomiHostStatus {
        bridge_alive,
        audio_alive,
        cable_ready,
        winuhid_ready,
        atvv_ok,
        status_text,
        detail,
        tone,
        items,
    }
}

/// 对齐 Python `workers.restart_bridge`
#[tauri::command]
pub async fn restart_xiaomi_bridge(
    app: AppHandle,
    state: State<'_, BridgeState>,
    config_manager: State<'_, ConfigManager>,
) -> Result<(), String> {
    restart_xiaomi_bridge_inner(&app, &state, &config_manager)
}

pub fn restart_xiaomi_bridge_inner(
    app: &AppHandle,
    state: &BridgeState,
    config_manager: &ConfigManager,
) -> Result<(), String> {
    log::info!("XIAOMI host: restart bridge requested");
    append_host_log(config_manager, "bridge restart requested");
    crate::ipc::tray::sync_runtime_icons(app, crate::ipc::tray::TrayIconKind::Init);

    let runtime = app
        .try_state::<Arc<XiaomiRuntime>>()
        .ok_or_else(|| "XiaomiRuntime missing".to_string())?;
    let _lifecycle = runtime.lifecycle.lock();

    // 仅停 BLE worker；HID Tap 为进程级单例，重启不解绑 30684（避免自占用）
    {
        let t_wait = std::time::Instant::now();
        let was_running = runtime.running.load(std::sync::atomic::Ordering::SeqCst);
        runtime.request_stop();
        crate::bridges::xiaomi::key_mapping::release_voice_resources();
        // 等旧 worker 退出
        let mut exited = false;
        for _ in 0..50 {
            if !runtime.running.load(std::sync::atomic::Ordering::SeqCst) {
                exited = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        log::info!(
            "XIAOMI restart wait stop was_running={was_running} exited={exited} wait_ms={}",
            t_wait.elapsed().as_millis()
        );
    }

    // 语音路由挂了则一并拉起（比 Python 更稳，不破坏 restart_bridge 语义）
    if !crate::audio::pcm_router::audio_router_ready() {
        if let Err(e) = crate::audio::pcm_router::spawn_audio_router_process() {
            log::warn!("audio router respawn on restart: {e}");
            append_host_log(config_manager, &format!("audio respawn failed: {e}"));
        } else {
            crate::bridges::xiaomi::voice_pcm::warmup_async();
        }
    }

    if runtime.running.load(std::sync::atomic::Ordering::SeqCst) || runtime.session_is_active() {
        log::error!("XIAOMI restart abort: worker still running after wait");
        return Err("旧桥接尚未退出，请稍后再试".into());
    }

    let config = config_manager.get_device_config("xiaomi")?;
    let retry = std::time::Duration::from_secs_f32(config.retry_delay.max(0.5));
    let configured = config.bluetooth_address.clone();

    runtime.clear_stop();
    runtime
        .running
        .store(true, std::sync::atomic::Ordering::SeqCst);
    state.update_status(BridgeType::Xiaomi, BridgeStatus::Connecting);

    let app_handle = app.clone();
    let runtime = Arc::clone(&runtime);
    std::thread::Builder::new()
        .name("xiaomi-worker".into())
        .spawn(move || {
            xiaomi_reconnect_loop(app_handle, runtime, configured, retry);
        })
        .map_err(|e| format!("重启 worker 失败: {e}"))?;

    append_host_log(config_manager, "bridge restart spawned");
    Ok(())
}

/// 检测小米语音环境（VB-CABLE）；已就绪则直接 Repair，否则前端弹出内嵌/下载选择
#[tauri::command]
pub async fn check_xiaomi_voice_env() -> Result<crate::audio::vb_cable::VoiceEnvActionResult, String>
{
    Ok(
        tokio::task::spawn_blocking(crate::audio::vb_cable::check_or_prompt)
            .await
            .map_err(|e| format!("voice env task: {e}"))?,
    )
}

#[tauri::command]
pub async fn get_xiaomi_voice_env_status() -> Result<crate::audio::vb_cable::VoiceEnvStatus, String>
{
    Ok(crate::audio::vb_cable::voice_env_status_fresh())
}

/// source: "embedded" | "embedded_force" | "download_page" | "download_zip"
#[tauri::command]
pub async fn repair_xiaomi_voice_env(
    source: String,
) -> Result<crate::audio::vb_cable::VoiceEnvActionResult, String> {
    let source = source.to_ascii_lowercase();
    log::info!("XIAOMI VOICE env repair enter source={source}");
    let result = tokio::task::spawn_blocking(move || match source.as_str() {
        "embedded" => crate::audio::vb_cable::install_embedded(),
        "embedded_force" => crate::audio::vb_cable::install_embedded_force(),
        "download_page" => crate::audio::vb_cable::open_download_page(),
        "download_zip" => crate::audio::vb_cable::open_download_zip(),
        other => Err(format!(
            "未知来源: {other}，可选 embedded / embedded_force / download_page / download_zip"
        )),
    })
    .await
    .map_err(|e| {
        log::error!("XIAOMI VOICE env repair task join failed: {e}");
        format!("voice repair task: {e}")
    })?;
    match &result {
        Ok(r) => log::info!(
            "XIAOMI VOICE env repair done ok={} ready={} needsReboot={} msg={}",
            r.ok,
            r.ready,
            r.needs_reboot,
            r.message
        ),
        Err(e) => log::error!("XIAOMI VOICE env repair failed: {e}"),
    }
    result
}

/// WinUHid 虚拟键盘状态（语音唤醒依赖）
#[tauri::command]
pub async fn get_xiaomi_winuhid_status(
) -> Result<crate::bridges::xiaomi::winuhid_env::WinUHidEnvStatus, String> {
    Ok(
        tokio::task::spawn_blocking(crate::bridges::xiaomi::winuhid_env::env_status)
            .await
            .map_err(|e| format!("winuhid status task: {e}"))?,
    )
}

/// 应用内下载 VB-CABLE 驱动包（dest_path 由前端 save 对话框选定）
#[tauri::command]
pub async fn download_xiaomi_vbcable_zip(app: AppHandle, dest_path: String) -> Result<(), String> {
    let url = crate::audio::vb_cable::DOWNLOAD_ZIP_URL.to_string();
    let dest = std::path::PathBuf::from(dest_path.trim());
    if dest.as_os_str().is_empty() {
        return Err("保存路径为空".into());
    }
    crate::file_download::spawn_vbcable_zip_download(app, url, dest)
}

#[tauri::command]
pub fn cancel_xiaomi_vbcable_zip_download() -> Result<(), String> {
    crate::file_download::request_cancel_vbcable_zip_download();
    Ok(())
}

#[tauri::command]
pub fn cancel_xiaomi_winuhid_zip_download() -> Result<(), String> {
    crate::file_download::request_cancel_winuhid_zip_download();
    Ok(())
}

/// 部署 DLL + 提权安装内嵌 WinUHid 驱动；source 可选 embedded / export / download_page / download_zip
#[tauri::command]
pub async fn repair_xiaomi_winuhid(
    source: Option<String>,
    force: Option<bool>,
) -> Result<crate::bridges::xiaomi::winuhid_env::WinUHidActionResult, String> {
    let force = force.unwrap_or(false);
    log::info!("XIAOMI WINUHID repair enter source={source:?} force={force}");
    let result: crate::bridges::xiaomi::winuhid_env::WinUHidActionResult = if let Some(src) = source
    {
        tokio::task::spawn_blocking(move || {
            crate::bridges::xiaomi::winuhid_env::repair_with_source(&src, force)
        })
        .await
        .map_err(|e| {
            log::error!("XIAOMI WINUHID repair task join failed: {e}");
            format!("winuhid repair task: {e}")
        })??
    } else if force {
        tokio::task::spawn_blocking(|| crate::bridges::xiaomi::winuhid_env::repair_embedded(true))
            .await
            .map_err(|e| {
                log::error!("XIAOMI WINUHID repair task join failed: {e}");
                format!("winuhid repair task: {e}")
            })??
    } else {
        tokio::task::spawn_blocking(crate::bridges::xiaomi::winuhid_env::check_or_repair)
            .await
            .map_err(|e| {
                log::error!("XIAOMI WINUHID repair task join failed: {e}");
                format!("winuhid repair task: {e}")
            })?
    };
    log::info!(
        "XIAOMI WINUHID repair done ok={} needsReboot={} msg={}",
        result.ok,
        result.needs_reboot,
        result.message
    );
    Ok(result)
}

/// 应用内下载 WinUHid 驱动包（dest_path 由前端 save 对话框选定）
#[tauri::command]
pub async fn download_xiaomi_winuhid_zip(app: AppHandle, dest_path: String) -> Result<(), String> {
    let url = crate::bridges::xiaomi::winuhid_env::download_zip_url();
    let dest = std::path::PathBuf::from(dest_path.trim());
    if dest.as_os_str().is_empty() {
        return Err("保存路径为空".into());
    }
    crate::file_download::spawn_winuhid_zip_download(app, url, dest)
}

/// 对齐 Python `open_logs`：打开日志目录
#[tauri::command]
pub async fn open_logs_folder(config_manager: State<'_, ConfigManager>) -> Result<(), String> {
    let dir = config_manager.logs_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("打开日志目录失败: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
        return Err("仅支持 Windows".into());
    }
    Ok(())
}

/// 打开系统蓝牙设置（空态指引用；用户主动触发，不新增常驻进程）
#[tauri::command]
pub async fn open_bluetooth_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        // ShellExecuteW 直接交给系统协议处理器，比 cmd /c start 少一个进程。
        let result = unsafe {
            ShellExecuteW(
                None,
                windows::core::w!("open"),
                windows::core::w!("ms-settings:bluetooth"),
                windows::core::PCWSTR::null(),
                windows::core::PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = result.0 as isize;
        if code <= 32 {
            return Err(format!("打开蓝牙设置失败（ShellExecuteW code={code}）"));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("仅支持 Windows".into())
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppLogPayload {
    pub path: String,
    pub content: String,
}

/// 读取运行日志（末尾一段，供界面展示/复制）
#[tauri::command]
pub async fn get_app_log() -> Result<AppLogPayload, String> {
    let path = crate::logging::log_path()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let content = crate::logging::read_log_text(80_000)?;
    Ok(AppLogPayload { path, content })
}

/// 用系统默认程序打开 app.log
#[tauri::command]
pub async fn open_app_log() -> Result<(), String> {
    crate::logging::open_log_in_editor()
}

/// 对齐 Python `exit`：真正退出进程（非托盘隐藏）
#[tauri::command]
pub async fn quit_application(app: AppHandle) -> Result<(), String> {
    crate::ipc::tray::quit_app_public(&app);
    Ok(())
}

/// 扫描白名单冲突进程（端口 / 其它桥接）
#[tauri::command]
pub async fn get_xiaomi_conflicts(
    include_idle_bridges: Option<bool>,
) -> Result<crate::bridges::xiaomi::conflict_guard::ConflictSnapshot, String> {
    Ok(crate::bridges::xiaomi::conflict_guard::current_snapshot(
        "manual",
        "",
        include_idle_bridges.unwrap_or(true),
    ))
}

/// 结束白名单冲突进程（仅 XiaomiRemoteBridge / remote-bridge-hub / xiaomi_main）
#[tauri::command]
pub async fn kill_xiaomi_conflicts(pids: Vec<u32>) -> Result<Vec<u32>, String> {
    crate::bridges::xiaomi::conflict_guard::kill_whitelisted(&pids)
}

/// 清理冲突后自动重试语音路由
#[tauri::command]
pub async fn retry_xiaomi_after_conflict_clear() -> Result<String, String> {
    crate::bridges::xiaomi::conflict_guard::retry_after_clear()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtvvRepairResult {
    /// awaiting_conflict_clear | done
    pub phase: String,
    pub message: String,
    pub atvv_ok: bool,
    pub had_conflicts: bool,
    /// ok | pair_missing | atvv_not_subscribed | conflict | discover_error | bridge_down
    pub code: String,
    /// true=整桥重启过（电量会闪）
    pub full_restart: bool,
}

/// R2+W：修复 ATVV。有占用则先弹冲突框；`force=true` 表示用户已清完，直接跑流水线。
#[tauri::command]
pub async fn repair_xiaomi_atvv(
    app: AppHandle,
    force: Option<bool>,
) -> Result<AtvvRepairResult, String> {
    let force = force.unwrap_or(false);
    log::info!("XIAOMI ATVV repair enter force={force}");
    if !force {
        let conflicts = crate::bridges::xiaomi::conflict_guard::scan_conflicts(true);
        log::info!(
            "XIAOMI ATVV repair conflict_scan count={} names={:?}",
            conflicts.len(),
            conflicts
                .iter()
                .map(|c| format!("{}({})", c.name, c.pid))
                .collect::<Vec<_>>()
        );
        if !conflicts.is_empty() {
            let snap = crate::bridges::xiaomi::conflict_guard::emit_conflicts_now(
                "atvv_repair",
                "修复 ATVV 前检测到其它遥控桥接进程占用端口或 BLE，请先结束后再继续。",
                true,
            );
            if !snap.processes.is_empty() {
                let names: Vec<_> = snap
                    .processes
                    .iter()
                    .map(|p| format!("{} (PID {})", p.name, p.pid))
                    .collect();
                log::warn!(
                    "XIAOMI ATVV repair awaiting_conflict_clear: {}",
                    names.join("、")
                );
                return Ok(AtvvRepairResult {
                    phase: "awaiting_conflict_clear".into(),
                    message: format!(
                        "发现占用进程：{}。请在弹窗中结束后，将自动继续修复。",
                        names.join("、")
                    ),
                    atvv_ok: false,
                    had_conflicts: true,
                    code: "conflict".into(),
                    full_restart: false,
                });
            }
        }
    }

    let app_for_job = app.clone();
    let t0 = std::time::Instant::now();
    let (ok, msg, code, full_restart) = tokio::task::spawn_blocking(move || {
        let state = app_for_job.state::<BridgeState>();
        let config_manager = app_for_job.state::<ConfigManager>();
        run_atvv_repair_pipeline(&app_for_job, state.inner(), config_manager.inner())
    })
    .await
    .map_err(|e| {
        log::error!("XIAOMI ATVV repair spawn_blocking join failed: {e}");
        format!("ATVV repair task: {e}")
    })??;
    let elapsed_ms = t0.elapsed().as_millis();
    log::info!(
        "XIAOMI ATVV repair result ok={ok} code={code} full_restart={full_restart} elapsed_ms={elapsed_ms} msg={msg}"
    );

    let _ = app.emit(
        "xiaomi-atvv-repair-result",
        serde_json::json!({
            "ok": ok,
            "message": &msg,
            "code": &code,
            "fullRestart": full_restart,
        }),
    );

    Ok(AtvvRepairResult {
        phase: "done".into(),
        message: msg,
        atvv_ok: ok,
        had_conflicts: false,
        code: code.into(),
        full_restart,
    })
}

/// 返回 (ok, message, code, full_restart)
pub(crate) fn run_atvv_repair_pipeline(
    app: &AppHandle,
    state: &BridgeState,
    config_manager: &ConfigManager,
) -> Result<(bool, String, &'static str, bool), String> {
    log::info!("XIAOMI ATVV repair pipeline start");
    let t0 = std::time::Instant::now();
    let bridge_alive = app
        .try_state::<Arc<XiaomiRuntime>>()
        .map(|r| r.running.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false);

    // 轻路径：桥还在 → poke 会话立刻重订，不整桥（电量不闪）
    if bridge_alive && !connect::atvv_subscribed() {
        crate::bridges::xiaomi::input_session::poke_atvv_retry();
        let ok_light = connect::wait_atvv_subscribed(std::time::Duration::from_secs(8));
        log::info!(
            "XIAOMI ATVV repair light path ok={ok_light} elapsed_ms={}",
            t0.elapsed().as_millis()
        );
        if ok_light {
            return Ok((
                true,
                "语音通道已恢复（未重启桥接）".to_string(),
                "ok",
                false,
            ));
        }
    }

    crate::bridges::xiaomi::hid_report_tap::stop_and_join();
    log::info!(
        "XIAOMI ATVV repair hid_tap joined ms={}",
        t0.elapsed().as_millis()
    );
    let restart_started = std::time::Instant::now();
    restart_xiaomi_bridge_inner(app, state, config_manager)?;
    log::info!(
        "XIAOMI ATVV repair restart done ms={}",
        restart_started.elapsed().as_millis()
    );
    let wait_timeout = std::time::Duration::from_secs(12);
    let t2 = std::time::Instant::now();
    let ok = connect::wait_atvv_subscribed(wait_timeout);
    log::info!(
        "XIAOMI ATVV repair wait_atvv ok={ok} waited_ms={} timeout_ms={}",
        t2.elapsed().as_millis(),
        wait_timeout.as_millis()
    );
    let conflicts = crate::bridges::xiaomi::conflict_guard::scan_conflicts(true);
    let host = xiaomi_host_status_now(app);
    log::info!(
        "XIAOMI ATVV repair snapshot atvv_ok={} bridge_alive={} audio_alive={} cable_ready={} winuhid_ready={} conflicts={} total_ms={}",
        host.atvv_ok,
        host.bridge_alive,
        host.audio_alive,
        host.cable_ready,
        host.winuhid_ready,
        conflicts.len(),
        t0.elapsed().as_millis()
    );
    let diag = connect::diagnose_voice(host.bridge_alive);
    let (mut msg, mut code) = if ok {
        ("ATVV 语音通道已恢复（已重启桥接）".to_string(), "ok")
    } else if !conflicts.is_empty() {
        (
            "重连后仍无 ATVV，且仍有桥接占用进程。请结束占用后再点「修复」。".to_string(),
            "conflict",
        )
    } else if !host.bridge_alive {
        (
            "已尝试重启桥接，但桥接未运行。请再点一次「一键修复」或查看日志。".to_string(),
            "bridge_down",
        )
    } else {
        (diag.message.clone(), diag.code)
    };
    // 窄竞态：wait 超时后订阅刚好成功 → diag 会是 ok，但流水线按失败返回
    if !ok && code == "ok" {
        code = "atvv_not_subscribed";
        if msg.is_empty() {
            msg = "遥控器可发现，但语音通道仍未就绪。把遥控器拿近电脑，等它自动连上后再试。".into();
        }
    }
    log::info!("XIAOMI ATVV repair pipeline done atvv_ok={ok} code={code}");
    Ok((ok, msg, code, true))
}

fn append_host_log(_config_manager: &ConfigManager, message: &str) {
    crate::logging::append(message);
}

// ============================================================
// 辅助函数
// ============================================================

fn parse_bridge_type(s: &str) -> Result<BridgeType, String> {
    match s.to_lowercase().as_str() {
        "xiaomi" => Ok(BridgeType::Xiaomi),
        "g9n9n" => Ok(BridgeType::G9N9N),
        _ => Err(format!("未知设备类型: {}", s)),
    }
}

fn bridge_type_to_device(s: &str) -> Result<&str, String> {
    match s.to_lowercase().as_str() {
        "xiaomi" => Ok("xiaomi"),
        "g9n9n" => Ok("g9n9n"),
        _ => Err(format!("未知设备类型: {}", s)),
    }
}
