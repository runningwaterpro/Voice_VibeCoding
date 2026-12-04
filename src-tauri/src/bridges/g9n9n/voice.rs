//! G9N9N（Google Chromecast 语音遥控器）ATVV 语音链路。
//!
//! 协议（私有 ATVV 服务组，与小米 ATVV 同 UUID 组）：
//! - 服务 `AB5E0001-…`；Transmit（主机写）`AB5E0002`；Audio（设备 notify 音频流）
//!   `AB5E0003`；Control（设备 notify 控制）`AB5E0004`。
//! - 控制流：设备 Control notify `0x08` START_SEARCH → 主机写 Transmit `0x0C`
//!   MIC_OPEN → 设备回 `0x04` AUDIO_START（`[0x04, Interaction, Codec, SessionID]`，
//!   SessionID 动态捕获）→ 音频经 Audio notify 持续上报（IMA ADPCM 16kHz）
//!   → 主机每 8 秒写 `0x0E` MIC_EXTEND 保活 → 主机写 `0x0D` MIC_CLOSE（带
//!   SessionID）→ 设备回 `0x00` AUDIO_STOP。
//!
//! 纪律：复用小米链路的 ADPCM 解码（`xiaomi::adpcm_decoder`）与 VB-CABLE
//! 音频输出（`xiaomi::voice_pcm`），不复制管道；事件驱动无轮询；保活线程
//! 仅在会话期间存在，空闲零成本。小米链路零改动（复用其管道，不改其行为）。
//!
//! 纯逻辑（opcode 表 / 状态机 / SessionID 捕获）跨平台可单测；
//! GATT 订阅与写帧只在 Windows 编译，端到端待真机验证。

use std::time::Duration;

// ---------------------------------------------------------------------------
// 纯逻辑：opcode 常量表 / 状态机 / SessionID（跨平台，可单测）
// ---------------------------------------------------------------------------

/// ATVV 服务组 UUID（与小米 ATVV 同一私有服务组）。
pub const ATVV_SERVICE_UUID: u128 = 0xab5e0001_5a21_4f05_bc7d_af01f617b664;
/// Transmit 特征 UUID（主机写 MIC_OPEN / MIC_EXTEND / MIC_CLOSE）。
pub const ATVV_TX_UUID: u128 = 0xab5e0002_5a21_4f05_bc7d_af01f617b664;
/// Audio 特征 UUID（设备 notify IMA ADPCM 音频流）。
pub const ATVV_AUDIO_UUID: u128 = 0xab5e0003_5a21_4f05_bc7d_af01f617b664;
/// Control 特征 UUID（设备 notify 控制流）。
pub const ATVV_CONTROL_UUID: u128 = 0xab5e0004_5a21_4f05_bc7d_af01f617b664;

/// Control notify opcode（设备 → 主机）。
pub const CTRL_START_SEARCH: u8 = 0x08;
pub const CTRL_AUDIO_START: u8 = 0x04;
pub const CTRL_AUDIO_STOP: u8 = 0x00;
/// 解码器同步（predictor/step_index），被动接收，不动状态机。
pub const CTRL_AUDIO_SYNC: u8 = 0x0A;
/// 能力上报（frame_size），被动接收，不动状态机。
pub const CTRL_CAPS: u8 = 0x0B;

/// Transmit write opcode（主机 → 设备）。
pub const TX_MIC_OPEN: u8 = 0x0C;
pub const TX_MIC_CLOSE: u8 = 0x0D;
pub const TX_MIC_EXTEND: u8 = 0x0E;

/// MIC_EXTEND 保活间隔：仅会话期间存在保活线程，空闲零成本。
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(8);

/// AUDIO_START 帧头长度：`[0x04, Interaction, Codec, SessionID...]`。
const AUDIO_START_HEADER: usize = 3;

/// 语音状态机状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceState {
    /// 空闲，等设备 START_SEARCH。
    Idle,
    /// 已写 MIC_OPEN，等设备 AUDIO_START。
    MicOpenSent,
    /// AUDIO_START 已收，音频流动，保活中。
    Streaming,
    /// 已写 MIC_CLOSE，等设备 AUDIO_STOP 确认。
    Closing,
}

/// 状态机事件（设备 notify opcode + 主机侧事件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceEvent {
    /// 设备 Control 0x08 START_SEARCH（语音键按下）。
    DeviceStartSearch,
    /// 设备 Control 0x04 AUDIO_START。
    DeviceAudioStart,
    /// 设备 Control 0x00 AUDIO_STOP（用户松开 / 语音结束）。
    DeviceAudioStop,
    /// 主机主动要关（stop / 断连）。
    HostCloseRequested,
    /// MIC_OPEN 写成功回执（确认，不改状态）。
    HostMicOpenWritten,
    /// MIC_CLOSE 写成功回执。
    HostMicCloseWritten,
}

/// 状态机要求主机执行的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceAction {
    /// 写 Transmit MIC_OPEN。
    WriteMicOpen,
    /// 写 Transmit MIC_CLOSE（携带当前 SessionID）。
    WriteMicClose,
}

/// 一次转移的结果：下一状态 + 可选主机动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceTransition {
    pub state: VoiceState,
    pub action: Option<VoiceAction>,
}

/// 纯状态机转移表。未知事件与冗余事件保持原状态、不动作（防御性）。
///
/// 关键路径：Idle --START_SEARCH--> MicOpenSent(写 MIC_OPEN)
/// --AUDIO_START--> Streaming --AUDIO_STOP/HostClose--> Closing(写 MIC_CLOSE)
/// --AUDIO_STOP/HostMicCloseWritten--> Idle。
pub fn transition(state: VoiceState, event: VoiceEvent) -> VoiceTransition {
    match (state, event) {
        // 正常开启：设备 START_SEARCH → 主机写 MIC_OPEN。
        (VoiceState::Idle, VoiceEvent::DeviceStartSearch) => VoiceTransition {
            state: VoiceState::MicOpenSent,
            action: Some(VoiceAction::WriteMicOpen),
        },
        // 设备先报 AUDIO_START（未收到 START_SEARCH）：容忍，直接进入流式。
        (VoiceState::Idle, VoiceEvent::DeviceAudioStart) => VoiceTransition {
            state: VoiceState::Streaming,
            action: None,
        },
        // MIC_OPEN 已写，等 AUDIO_START。
        (VoiceState::MicOpenSent, VoiceEvent::DeviceAudioStart) => VoiceTransition {
            state: VoiceState::Streaming,
            action: None,
        },
        // 流式中设备报 AUDIO_STOP（用户松开）：主机补写 MIC_CLOSE 正式关闭。
        (VoiceState::Streaming, VoiceEvent::DeviceAudioStop) => VoiceTransition {
            state: VoiceState::Closing,
            action: Some(VoiceAction::WriteMicClose),
        },
        // 主机主动关闭（stop/断连）。
        (VoiceState::Streaming, VoiceEvent::HostCloseRequested) => VoiceTransition {
            state: VoiceState::Closing,
            action: Some(VoiceAction::WriteMicClose),
        },
        // MIC_CLOSE 已写，等设备 AUDIO_STOP 确认。
        (VoiceState::Closing, VoiceEvent::DeviceAudioStop) => VoiceTransition {
            state: VoiceState::Idle,
            action: None,
        },
        (VoiceState::Closing, VoiceEvent::HostMicCloseWritten) => VoiceTransition {
            state: VoiceState::Idle,
            action: None,
        },
        // 其余（冗余 START_SEARCH、写回执、未知组合）：保持原状态。
        (state, _) => VoiceTransition {
            state,
            action: None,
        },
    }
}

/// 从 AUDIO_START 帧动态捕获 SessionID：`[0x04, Interaction, Codec, SessionID...]`
/// 取帧头之后的全部字节；帧不合法时返回 None。
pub fn extract_session_id(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.first() != Some(&CTRL_AUDIO_START) || payload.len() < AUDIO_START_HEADER + 1 {
        return None;
    }
    Some(payload[AUDIO_START_HEADER..].to_vec())
}

/// MIC_OPEN 帧：`[0x0C, 0x00]`（Interaction=0；此时还没有 SessionID）。
pub fn build_mic_open() -> Vec<u8> {
    vec![TX_MIC_OPEN, 0x00]
}

/// MIC_EXTEND 帧：`[0x0E, SessionID...]`（8 秒保活）。
pub fn build_mic_extend(session_id: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(session_id.len() + 1);
    frame.push(TX_MIC_EXTEND);
    frame.extend_from_slice(session_id);
    frame
}

/// MIC_CLOSE 帧：`[0x0D, SessionID...]`。
pub fn build_mic_close(session_id: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(session_id.len() + 1);
    frame.push(TX_MIC_CLOSE);
    frame.extend_from_slice(session_id);
    frame
}

// ---------------------------------------------------------------------------
// Windows：GATT 订阅 + 事件回调 + 保活线程（端到端待真机）
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use crate::bridges::xiaomi::adpcm_decoder::AdpcmDecoder;
    use parking_lot::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tauri::{AppHandle, Emitter, Manager};
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService;

    /// ATVV Control/Audio 订阅成功标志（ipc current_voice_snapshot 按活跃设备消费）。
    static VOICE_CHANNEL_READY: AtomicBool = AtomicBool::new(false);

    /// Control/Audio 订阅是否就绪（小米桥快照的 g9n9n 对位字段）。
    pub fn voice_channel_ready() -> bool {
        VOICE_CHANNEL_READY.load(Ordering::SeqCst)
    }

    /// 语音键按键映射优先：用户配置了 mic→键映射时注入键并返回 true（跳过语音会话）。
    /// 未配置时返回 false，由调用方回退到 ATVV 语音会话。
    fn handle_mic_key_mapping(app: &AppHandle) -> bool {
        let Some(config) = crate::bridges::xiaomi::key_mapping::load_device_config(app, "g9n9n")
        else {
            return false;
        };
        let vks = crate::bridges::xiaomi::key_mapping::resolve_voice_hotkey(&config);
        if vks.is_empty() {
            return false;
        }
        // 注入键 + 发 xiaomi-key 事件供 UI 高亮。
        crate::bridges::xiaomi::key_log::emit_key_and_map(app, "g9n9n", "mic", "语音", true);
        log::info!("G9N9N VOICE key mapping injected vks={vks:?}");
        true
    }

    /// 一次语音会话的全部可变状态。回调与保活线程共享。
    struct AtvvVoiceInner {
        /// stop_voice_session 置位后所有回调 no-op。
        stop: AtomicBool,
        /// Transmit 特征；stop 时置 None 使残留回调写不出帧。
        tx: Option<windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic>,
        state: VoiceState,
        /// AUDIO_START 动态捕获；MIC_EXTEND / MIC_CLOSE 携带它。
        session_id: Option<Vec<u8>>,
        decoder: AdpcmDecoder,
        pending: Vec<u8>,
        frame_size: usize,
        pending_sync: Option<(i32, i32)>,
        frames: u64,
        /// 保活线程存活标志：进入 Closing / stop 时置 false。
        keepalive_alive: Arc<AtomicBool>,
    }

    impl AtvvVoiceInner {
        fn new(
            tx: Option<windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic>,
        ) -> Self {
            Self {
                stop: AtomicBool::new(false),
                tx,
                state: VoiceState::Idle,
                session_id: None,
                decoder: AdpcmDecoder::new_ima(),
                pending: Vec::new(),
                frame_size: 120,
                pending_sync: None,
                frames: 0,
                keepalive_alive: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    /// 当前会话句柄；stop_voice_session 摘取并停用旧的。
    static CURRENT: Mutex<Option<Arc<Mutex<AtvvVoiceInner>>>> = Mutex::new(None);

    /// 订阅 ATVV Control + Audio 特征，驱动语音状态机。
    ///
    /// 阻塞仅发生在订阅阶段；之后全部由 notify 回调事件驱动。
    /// 重复调用前必须先 `stop_voice_session()`。
    fn start_voice_session_inner(
        app: &AppHandle,
        device: &windows::Devices::Bluetooth::BluetoothLEDevice,
        atvv_interface_id: &str,
    ) -> Result<(), String> {
        use windows::core::GUID;
        use windows::Devices::Bluetooth::BluetoothCacheMode;
        use windows::Devices::Bluetooth::GenericAttributeProfile::{
            GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
            GattCommunicationStatus,
        };
        use windows::Foundation::TypedEventHandler;

        // ---- 取 ATVV 服务 ----
        // 优先 FromIdAsync（走配对设备 AQS 接口 Id，与小米
        // subscribe_atvv_from_interface 同款路径）：避开特征发现 AccessDenied
        // （真机 2026-12-04：设备对象服务发现路径被系统占用，AccessDenied(3)）。
        // 接口 Id 缺失（配置地址直连兜底）时退回设备服务发现。
        let atvv = if atvv_interface_id.is_empty() {
            discover_atvv_service_from_device(device)?
        } else {
            crate::bridges::g9n9n::connect::open_gatt_service_from_id(atvv_interface_id, "ATVV")?
        };

        // ---- 发现三个特征 ----
        let chars_result = atvv
            .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .map_err(|e| format!("ATVV GetCharacteristics: {e}"))?
            .get()
            .map_err(|e| format!("ATVV GetCharacteristics get: {e}"))?;
        let chars_result = if chars_result
            .Status()
            .ok()
            .is_some_and(|s| s == GattCommunicationStatus::Success)
        {
            chars_result
        } else {
            atvv.GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Cached)
                .map_err(|e| format!("ATVV GetCharacteristics(cached): {e}"))?
                .get()
                .map_err(|e| format!("ATVV GetCharacteristics(cached) get: {e}"))?
        };
        if !chars_result
            .Status()
            .ok()
            .is_some_and(|s| s == GattCommunicationStatus::Success)
        {
            return Err(format!(
                "ATVV 特征发现失败: {}",
                describe_gatt_comm_status(chars_result.Status().ok())
            ));
        }
        let chars = chars_result
            .Characteristics()
            .map_err(|e| format!("ATVV Characteristics: {e}"))?;
        let n = chars
            .Size()
            .map_err(|e| format!("ATVV Characteristics size: {e}"))?;

        let tx_guid = GUID::from_u128(ATVV_TX_UUID);
        let audio_guid = GUID::from_u128(ATVV_AUDIO_UUID);
        let control_guid = GUID::from_u128(ATVV_CONTROL_UUID);
        let mut tx: Option<GattCharacteristic> = None;
        let mut audio: Option<GattCharacteristic> = None;
        let mut control: Option<GattCharacteristic> = None;
        for i in 0..n {
            let ch = chars
                .GetAt(i)
                .map_err(|e| format!("ATVV GetAt({i}): {e}"))?;
            let uuid = ch.Uuid().map_err(|e| format!("ATVV Uuid: {e}"))?;
            if uuid == tx_guid {
                tx = Some(ch);
            } else if uuid == audio_guid {
                audio = Some(ch);
            } else if uuid == control_guid {
                control = Some(ch);
            }
        }
        // Control 是控制流入口；Transmit 缺失则写不出 MIC_OPEN，语音不可用。
        let control = control.ok_or_else(|| "ATVV Control 特征缺失".to_string())?;
        let tx = tx.ok_or_else(|| "ATVV Transmit 特征缺失".to_string())?;

        // ---- 建状态 + 订阅 Control ----
        let inner = Arc::new(Mutex::new(AtvvVoiceInner::new(Some(tx.clone()))));
        let app2 = app.clone();
        let inner_ctrl = Arc::clone(&inner);
        let control_handler = TypedEventHandler::new(
            move |_sender: &Option<GattCharacteristic>,
                  args: &Option<
                windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
            >| {
                if let Some(args) = args {
                    if let Ok(buf) = args.CharacteristicValue() {
                        if let Ok(reader) = windows::Storage::Streams::DataReader::FromBuffer(&buf)
                        {
                            let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                            let mut data = vec![0u8; len];
                            let _ = reader.ReadBytes(&mut data);
                            handle_control(&app2, &inner_ctrl, &data);
                        }
                    }
                }
                Ok(())
            },
        );
        let token = control
            .ValueChanged(&control_handler)
            .map_err(|e| format!("ATVV Control ValueChanged: {e}"))?;
        let cccd_status = control
            .WriteClientCharacteristicConfigurationDescriptorAsync(
                GattClientCharacteristicConfigurationDescriptorValue::Notify,
            )
            .and_then(|op| op.get());
        if !matches!(cccd_status, Ok(GattCommunicationStatus::Success)) {
            let _ = control.RemoveValueChanged(token);
            return Err(format!(
                "ATVV Control CCCD notify 失败: {}",
                describe_gatt_comm_status(cccd_status.ok())
            ));
        }
        log::info!("G9N9N ATVV control subscribed");

        // ---- 订阅 Audio（ADPCM → VB-CABLE）----
        let mut audio_subscribed = false;
        if let Some(audio_ch) = audio {
            let inner_audio = Arc::clone(&inner);
            let audio_handler = TypedEventHandler::new(
                move |_sender: &Option<GattCharacteristic>,
                      args: &Option<
                    windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
                >| {
                    if let Some(args) = args {
                        if let Ok(buf) = args.CharacteristicValue() {
                            if let Ok(reader) =
                                windows::Storage::Streams::DataReader::FromBuffer(&buf)
                            {
                                let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                                let mut data = vec![0u8; len];
                                let _ = reader.ReadBytes(&mut data);
                                handle_audio(&inner_audio, &data);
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
                    audio_subscribed = true;
                    log::info!("G9N9N ATVV audio subscribed");
                } else {
                    let _ = audio_ch.RemoveValueChanged(audio_token);
                    log::warn!("G9N9N ATVV audio CCCD failed");
                }
            }
        } else {
            log::warn!("G9N9N ATVV audio characteristic not found");
        }

        if !audio_subscribed {
            // Control 订阅成功但 Audio 不可用：语音流无法接收，视为订阅失败。
            return Err("ATVV Audio 特征缺失/CCCD 失败".into());
        }

        // Audio 走小米链路同一管道：后台预热 VB-CABLE 通路。
        crate::bridges::xiaomi::voice_pcm::warmup_async();
        *CURRENT.lock() = Some(Arc::clone(&inner));
        VOICE_CHANNEL_READY.store(true, Ordering::SeqCst);
        emit_voice(app, VoiceState::Idle, &None);
        log::info!("G9N9N ATVV voice session ready");
        Ok(())
    }

    /// 最近一次 ATVV 订阅失败原因（None = 就绪或从未失败）。
    /// ipc 快照按活跃设备消费，透出 UI 明示原因（票 T11 验收项）。
    static LAST_VOICE_ERROR: Mutex<Option<String>> = Mutex::new(None);

    /// 最近一次 ATVV 订阅失败原因（供 ipc 快照透出 UI）。
    pub fn last_voice_error() -> Option<String> {
        LAST_VOICE_ERROR.lock().clone()
    }

    /// 订阅入口：失败原因统一留痕后返回（供 ipc 快照透出 UI）。
    /// 成功清除留痕（语义：反映最近一次订阅结果）。
    pub fn start_voice_session(
        app: &AppHandle,
        device: &windows::Devices::Bluetooth::BluetoothLEDevice,
        atvv_interface_id: &str,
    ) -> Result<(), String> {
        let result = start_voice_session_inner(app, device, atvv_interface_id);
        match &result {
            Err(e) => {
                log::warn!("G9N9N ATVV 订阅失败: {e}");
                *LAST_VOICE_ERROR.lock() = Some(e.clone());
            }
            Ok(()) => {
                *LAST_VOICE_ERROR.lock() = None;
            }
        }
        result
    }

    /// 设备对象服务发现兜底（接口 Id 缺失时）：Uncached 失败回退 Cached。
    fn discover_atvv_service_from_device(
        device: &windows::Devices::Bluetooth::BluetoothLEDevice,
    ) -> Result<GattDeviceService, String> {
        use windows::core::GUID;
        use windows::Devices::Bluetooth::BluetoothCacheMode;
        use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;

        let services_result = device
            .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .map_err(|e| format!("ATVV GetGattServices: {e}"))?
            .get()
            .map_err(|e| format!("ATVV GetGattServices get: {e}"))?;
        let services_result = if services_result
            .Status()
            .ok()
            .is_some_and(|s| s == GattCommunicationStatus::Success)
        {
            services_result
        } else {
            device
                .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Cached)
                .map_err(|e| format!("ATVV GetGattServices(cached): {e}"))?
                .get()
                .map_err(|e| format!("ATVV GetGattServices(cached) get: {e}"))?
        };
        if !services_result
            .Status()
            .ok()
            .is_some_and(|s| s == GattCommunicationStatus::Success)
        {
            return Err("ATVV 服务发现失败".into());
        }
        let services = services_result
            .Services()
            .map_err(|e| format!("ATVV Services: {e}"))?;
        let count = services
            .Size()
            .map_err(|e| format!("ATVV Services size: {e}"))?;
        let atvv_guid = GUID::from_u128(ATVV_SERVICE_UUID);
        for i in 0..count {
            let svc = services
                .GetAt(i)
                .map_err(|e| format!("ATVV GetAt({i}): {e}"))?;
            let uuid = svc.Uuid().map_err(|e| format!("ATVV Uuid: {e}"))?;
            if uuid == atvv_guid {
                return Ok(svc);
            }
        }
        Err("设备上未发现 ATVV 服务".into())
    }

    /// 停止会话：置 stop、补写 MIC_CLOSE（若仍开着）、复位状态与音频。
    pub fn stop_voice_session() {
        VOICE_CHANNEL_READY.store(false, Ordering::SeqCst);
        let inner = CURRENT.lock().take();
        let Some(inner) = inner else {
            return;
        };
        let mut st = inner.lock();
        st.stop.store(true, Ordering::SeqCst);
        st.keepalive_alive.store(false, Ordering::SeqCst);
        if matches!(st.state, VoiceState::Streaming | VoiceState::Closing) {
            if let Some(tx) = st.tx.take() {
                let bytes = build_mic_close(st.session_id.as_deref().unwrap_or(&[]));
                write_tx_bytes(&tx, &bytes, "MIC_CLOSE(stop)");
            }
        }
        st.tx = None;
        st.state = VoiceState::Idle;
        st.session_id = None;
        st.pending.clear();
        st.pending_sync = None;
        st.frames = 0;
        st.decoder.reset();
        drop(st);
        // 会话被强制中断时也要释放已按下的语音快捷键，避免热键卡住。
        release_voice_shortcut();
        let _ = crate::bridges::xiaomi::voice_pcm::end_session();
        crate::bridges::xiaomi::voice_meter::set_session(false);
        log::info!("G9N9N ATVV voice session stopped");
    }

    /// 读 G9N9N 自己的设备配置（与小米隔离，票 IKZZW0）。
    fn load_g9n9n_config(app: &AppHandle) -> Option<crate::config::manager::DeviceConfig> {
        let mgr = app.try_state::<crate::config::manager::ConfigManager>()?;
        mgr.get_device_config("g9n9n").ok()
    }

    /// 进入流式时按下语音快捷键（读 G9N9N 配置；未配置/失败时音频照常流动）。
    fn press_voice_shortcut(app: &AppHandle) {
        let Some(config) = load_g9n9n_config(app) else {
            log::warn!("G9N9N VOICE no config manager");
            return;
        };
        let chord = crate::bridges::xiaomi::key_mapping::resolve_voice_hotkey(&config);
        if chord.is_empty() {
            log::warn!("G9N9N VOICE shortcut empty (audio still flows)");
            return;
        }
        if let Err(e) = crate::bridges::xiaomi::key_mapping::press_voice_hotkey(&chord) {
            log::warn!("G9N9N VOICE shortcut press failed: {e}");
        } else {
            log::info!("G9N9N VOICE shortcut down vks={chord:?}");
        }
    }

    /// 释放语音快捷键（会话收尾 / 强制停止时调用，幂等）。
    fn release_voice_shortcut() {
        if let Err(e) = crate::bridges::xiaomi::key_mapping::release_voice_hotkey() {
            log::warn!("G9N9N VOICE shortcut release failed: {e}");
        }
    }

    /// Control notify 分发：AUDIO_SYNC / CAPS 被动更新解码参数，其余走状态机。
    fn handle_control(app: &AppHandle, inner: &Arc<Mutex<AtvvVoiceInner>>, payload: &[u8]) {
        let Some(&opcode) = payload.first() else {
            return;
        };
        let mut st = inner.lock();
        if st.stop.load(Ordering::SeqCst) {
            return;
        }
        // 被动元数据：不动状态机（对齐小米 ATVV 语义）。
        match opcode {
            CTRL_AUDIO_SYNC if payload.len() >= 7 => {
                let predictor = i16::from_be_bytes([payload[4], payload[5]]) as i32;
                let step_index = payload[6] as i32;
                st.pending.clear();
                st.pending_sync = Some((predictor, step_index));
                log::info!("G9N9N ATVV AUDIO_SYNC predictor={predictor} step={step_index}");
                return;
            }
            CTRL_CAPS if payload.len() >= 7 => {
                let frame_size = u16::from_be_bytes([payload[5], payload[6]]) as usize;
                if frame_size > 0 {
                    st.frame_size = frame_size;
                }
                log::info!("G9N9N ATVV CAPS frame_size={frame_size}");
                return;
            }
            CTRL_CAPS => log::info!("G9N9N ATVV CAPS received"),
            _ => {}
        }

        let event = match opcode {
            CTRL_START_SEARCH => {
                // 语音键优先走按键映射：用户配置了 mic→键映射时注入键，不启动语音会话。
                // 未配置时回退到 ATVV 语音会话（按住说话）。
                if handle_mic_key_mapping(app) {
                    return;
                }
                VoiceEvent::DeviceStartSearch
            }
            CTRL_AUDIO_START => VoiceEvent::DeviceAudioStart,
            CTRL_AUDIO_STOP => {
                // 语音键走按键映射时也要释放键。
                crate::bridges::xiaomi::key_mapping::on_remote_button(app, "g9n9n", "mic", false);
                VoiceEvent::DeviceAudioStop
            }
            _ => {
                log::debug!("G9N9N ATVV opcode=0x{opcode:02X} ignored");
                return;
            }
        };

        let t = transition(st.state, event);
        // AUDIO_START 必须能捕获到 SessionID，否则进入流式也没有保活凭据。
        let session_id = if event == VoiceEvent::DeviceAudioStart {
            let sid = extract_session_id(payload);
            if sid.is_none() {
                log::warn!("G9N9N ATVV AUDIO_START 缺 SessionID，忽略本次开启");
            }
            sid
        } else {
            None
        };
        if event == VoiceEvent::DeviceAudioStart && session_id.is_none() {
            return;
        }

        // 状态机要求的写帧（fire-and-forget，与小米 atvv_write_tx 同款）。
        if let Some(action) = t.action {
            let label = match action {
                VoiceAction::WriteMicOpen => "MIC_OPEN",
                VoiceAction::WriteMicClose => "MIC_CLOSE",
            };
            let bytes = match action {
                VoiceAction::WriteMicOpen => build_mic_open(),
                VoiceAction::WriteMicClose => {
                    build_mic_close(st.session_id.as_deref().unwrap_or(&[]))
                }
            };
            if let Some(tx) = st.tx.as_ref() {
                write_tx_bytes(tx, &bytes, label);
            }
        }

        apply_transition(app, &mut st, t.state, session_id);
    }

    /// 状态落地 + 会话副作用（开流 / 关流 / 起保活）。
    fn apply_transition(
        app: &AppHandle,
        st: &mut AtvvVoiceInner,
        next: VoiceState,
        session_id: Option<Vec<u8>>,
    ) {
        let prev = st.state;
        if next == VoiceState::Closing {
            st.keepalive_alive.store(false, Ordering::SeqCst);
        }
        st.state = next;
        match next {
            VoiceState::Streaming => {
                st.session_id = session_id;
                st.decoder.reset_with(0, 0);
                st.pending.clear();
                st.pending_sync = None;
                st.frames = 0;
                st.keepalive_alive.store(true, Ordering::SeqCst);
                // CLEAR：让 router 开 CABLE 输出流（小米 voice_pcm 同语义）。
                let _ = crate::bridges::xiaomi::voice_pcm::clear();
                crate::bridges::xiaomi::voice_meter::set_session(true);
                if let Some(tx) = st.tx.clone() {
                    let sid = st.session_id.clone().unwrap_or_default();
                    spawn_keepalive(tx, sid, Arc::clone(&st.keepalive_alive));
                }
                emit_voice(app, next, &st.session_id);
                log::info!("G9N9N ATVV streaming (prev={prev:?})");
                // 语音快捷键：按住说话端到端（T8）——按下快捷键让输入法进入听写。
                // 未配置快捷键或注入失败时仅告警，音频照常进 VB-CABLE。
                press_voice_shortcut(app);
            }
            VoiceState::Idle => {
                st.session_id = None;
                release_voice_shortcut();
                let _ = crate::bridges::xiaomi::voice_pcm::end_session();
                crate::bridges::xiaomi::voice_meter::set_session(false);
                emit_voice(app, next, &None);
            }
            _ => {}
        }
    }

    /// Audio notify 分发：仅 Streaming 状态的帧有效，ADPCM → VB-CABLE。
    fn handle_audio(inner: &Arc<Mutex<AtvvVoiceInner>>, payload: &[u8]) {
        {
            let st = inner.lock();
            if st.stop.load(Ordering::SeqCst) || st.state != VoiceState::Streaming {
                return;
            }
        }
        let mut st = inner.lock();
        st.pending.extend_from_slice(payload);
        while st.pending.len() >= st.frame_size {
            let frame_size = st.frame_size;
            let frame: Vec<u8> = st.pending.drain(..frame_size).collect();
            if let Some((pred, idx)) = st.pending_sync.take() {
                st.decoder.reset_with(pred, idx);
            }
            let raw = st.decoder.decode_bytes(&frame);
            crate::bridges::xiaomi::voice_meter::on_input_pcm(&raw);
            let gain = crate::bridges::xiaomi::voice_gain::gain_db();
            let samples = crate::bridges::xiaomi::adpcm_decoder::postprocess(&raw, gain);
            st.frames += 1;
            if st.frames == 1 || st.frames == 10 || st.frames % 200 == 0 {
                let (sent, dropped) = crate::bridges::xiaomi::voice_pcm::stats();
                log::debug!(
                    "G9N9N ATVV AUDIO frames={} sent={} drop={}",
                    st.frames,
                    sent,
                    dropped
                );
            }
            if let Err(e) = crate::bridges::xiaomi::voice_pcm::push_16k(&samples) {
                log::warn!("G9N9N ATVV push_16k failed: {e}");
            }
        }
    }

    /// 保活线程：每 8 秒写 MIC_EXTEND；仅会话期间存在，空闲零成本。
    /// 会话结束（Closing / stop）置 keepalive_alive=false，线程 ≤8s 内自退。
    fn spawn_keepalive(
        tx: windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        session_id: Vec<u8>,
        alive: Arc<AtomicBool>,
    ) {
        std::thread::Builder::new()
            .name("g9n9n-atvv-keepalive".into())
            .spawn(move || {
                while alive.load(Ordering::SeqCst) {
                    std::thread::sleep(KEEPALIVE_INTERVAL);
                    if !alive.load(Ordering::SeqCst) {
                        break;
                    }
                    write_tx_bytes(&tx, &build_mic_extend(&session_id), "MIC_EXTEND");
                }
                log::debug!("G9N9N ATVV keepalive exited");
            })
            .map_err(|e| log::warn!("G9N9N keepalive spawn failed: {e}"))
            .ok();
    }

    /// 写 Transmit（fire-and-forget，与小米 atvv_write_tx 同款）。
    fn write_tx_bytes(
        tx: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        bytes: &[u8],
        label: &str,
    ) {
        use windows::Devices::Bluetooth::GenericAttributeProfile::GattWriteOption;
        use windows::Storage::Streams::DataWriter;
        if let Ok(writer) = DataWriter::new() {
            if writer.WriteBytes(bytes).is_ok() {
                if let Ok(buf) = writer.DetachBuffer() {
                    let _ =
                        tx.WriteValueWithOptionAsync(&buf, GattWriteOption::WriteWithoutResponse);
                    log::info!("G9N9N ATVV {label} sent");
                }
            }
        }
    }

    fn emit_voice(app: &AppHandle, state: VoiceState, session_id: &Option<Vec<u8>>) {
        let name = match state {
            VoiceState::Idle => "idle",
            VoiceState::MicOpenSent => "micOpenSent",
            VoiceState::Streaming => "streaming",
            VoiceState::Closing => "closing",
        };
        let _ = app.emit(
            "g9n9n-voice-state",
            serde_json::json!({ "state": name, "sessionId": session_id.clone() }),
        );
    }

    fn describe_gatt_comm_status(
        status: Option<
            windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus,
        >,
    ) -> &'static str {
        use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
        match status {
            Some(GattCommunicationStatus::Success) => "Success(0)",
            Some(GattCommunicationStatus::Unreachable) => "Unreachable(1)=设备不可达",
            Some(GattCommunicationStatus::ProtocolError) => "ProtocolError(2)=协议错误",
            Some(GattCommunicationStatus::AccessDenied) => "AccessDenied(3)=特征被占用",
            Some(_) => "UnknownStatus",
            None => "StatusUnavailable",
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{last_voice_error, start_voice_session, stop_voice_session, voice_channel_ready};

#[cfg(not(target_os = "windows"))]
pub fn start_voice_session(
    _app: &tauri::AppHandle,
    _atvv_interface_id: &str,
) -> Result<(), String> {
    Err("G9N9N 语音链路仅支持 Windows".into())
}

#[cfg(not(target_os = "windows"))]
pub fn stop_voice_session() {}

// ---------------------------------------------------------------------------
// 单测：opcode 表 / 状态机转移 / SessionID 捕获（纯逻辑层面）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opcode_table_values() {
        assert_eq!(CTRL_START_SEARCH, 0x08);
        assert_eq!(CTRL_AUDIO_START, 0x04);
        assert_eq!(CTRL_AUDIO_STOP, 0x00);
        assert_eq!(CTRL_AUDIO_SYNC, 0x0A);
        assert_eq!(CTRL_CAPS, 0x0B);
        assert_eq!(TX_MIC_OPEN, 0x0C);
        assert_eq!(TX_MIC_CLOSE, 0x0D);
        assert_eq!(TX_MIC_EXTEND, 0x0E);
        assert_eq!(KEEPALIVE_INTERVAL, Duration::from_secs(8));
    }

    #[test]
    fn atvv_service_group_uuids() {
        assert_eq!(ATVV_SERVICE_UUID, 0xab5e0001_5a21_4f05_bc7d_af01f617b664);
        assert_eq!(ATVV_TX_UUID, 0xab5e0002_5a21_4f05_bc7d_af01f617b664);
        assert_eq!(ATVV_AUDIO_UUID, 0xab5e0003_5a21_4f05_bc7d_af01f617b664);
        assert_eq!(ATVV_CONTROL_UUID, 0xab5e0004_5a21_4f05_bc7d_af01f617b664);
    }

    /// 完整生命周期：START_SEARCH→MIC_OPEN→AUDIO_START→streaming→close。
    #[test]
    fn state_machine_full_lifecycle() {
        // 设备 START_SEARCH → 主机写 MIC_OPEN。
        let t = transition(VoiceState::Idle, VoiceEvent::DeviceStartSearch);
        assert_eq!(t.state, VoiceState::MicOpenSent);
        assert_eq!(t.action, Some(VoiceAction::WriteMicOpen));

        // 设备 AUDIO_START → 进入流式，无动作。
        let t = transition(t.state, VoiceEvent::DeviceAudioStart);
        assert_eq!(t.state, VoiceState::Streaming);
        assert_eq!(t.action, None);

        // 设备 AUDIO_STOP（用户松开）→ 主机补写 MIC_CLOSE。
        let t = transition(t.state, VoiceEvent::DeviceAudioStop);
        assert_eq!(t.state, VoiceState::Closing);
        assert_eq!(t.action, Some(VoiceAction::WriteMicClose));

        // MIC_CLOSE 写好 / 设备回 AUDIO_STOP → 回到空闲。
        let t = transition(t.state, VoiceEvent::HostMicCloseWritten);
        assert_eq!(t.state, VoiceState::Idle);
        assert_eq!(t.action, None);
        let t = transition(VoiceState::Closing, VoiceEvent::DeviceAudioStop);
        assert_eq!(t.state, VoiceState::Idle);
    }

    /// 主机主动关闭路径（stop / 断连）。
    #[test]
    fn state_machine_host_close() {
        let t = transition(VoiceState::Streaming, VoiceEvent::HostCloseRequested);
        assert_eq!(t.state, VoiceState::Closing);
        assert_eq!(t.action, Some(VoiceAction::WriteMicClose));
        let t = transition(t.state, VoiceEvent::HostMicCloseWritten);
        assert_eq!(t.state, VoiceState::Idle);
    }

    /// 设备在校准前取消：MIC_OPEN 已写但没等到 AUDIO_START。
    #[test]
    fn state_machine_device_cancels_before_start() {
        let t = transition(VoiceState::MicOpenSent, VoiceEvent::DeviceAudioStop);
        assert_eq!(t.state, VoiceState::Idle);
        assert_eq!(t.action, None);
    }

    /// 冗余 / 未知事件不改变状态（MIC_OPEN 回执、流式中再收 START_SEARCH）。
    #[test]
    fn state_machine_ignores_redundant_and_unknown() {
        let t = transition(VoiceState::MicOpenSent, VoiceEvent::HostMicOpenWritten);
        assert_eq!(t.state, VoiceState::MicOpenSent);
        let t = transition(VoiceState::Streaming, VoiceEvent::DeviceStartSearch);
        assert_eq!(t.state, VoiceState::Streaming);
        let t = transition(VoiceState::Streaming, VoiceEvent::DeviceAudioStart);
        assert_eq!(t.state, VoiceState::Streaming);
        let t = transition(VoiceState::Idle, VoiceEvent::HostMicCloseWritten);
        assert_eq!(t.state, VoiceState::Idle);
        let t = transition(VoiceState::Idle, VoiceEvent::DeviceAudioStop);
        assert_eq!(t.state, VoiceState::Idle);
    }

    /// 未收到 START_SEARCH 直接来 AUDIO_START：容忍并进入流式。
    #[test]
    fn state_machine_unsolicited_audio_start() {
        let t = transition(VoiceState::Idle, VoiceEvent::DeviceAudioStart);
        assert_eq!(t.state, VoiceState::Streaming);
        assert_eq!(t.action, None);
    }

    /// SessionID 动态捕获：[0x04, Interaction, Codec, SessionID...]。
    #[test]
    fn session_id_captured_from_audio_start() {
        let payload = [0x04u8, 0x00, 0x01, 0x5A, 0x3C, 0x91];
        assert_eq!(extract_session_id(&payload), Some(vec![0x5A, 0x3C, 0x91]));
        // 1 字节 SessionID 也合法。
        assert_eq!(
            extract_session_id(&[0x04, 0x00, 0x00, 0x77]),
            Some(vec![0x77])
        );
    }

    #[test]
    fn session_id_rejects_invalid_frames() {
        // 非 AUDIO_START 帧头。
        assert_eq!(extract_session_id(&[0x08, 0x00, 0x01, 0x5A]), None);
        // 帧头不足 4 字节（无 SessionID 位置）。
        assert_eq!(extract_session_id(&[0x04, 0x00]), None);
        assert_eq!(extract_session_id(&[]), None);
    }

    /// 帧构造：MIC_OPEN 无 SessionID；EXTEND/CLOSE 携带它。
    #[test]
    fn payload_builders() {
        assert_eq!(build_mic_open(), vec![TX_MIC_OPEN, 0x00]);
        assert_eq!(
            build_mic_extend(&[0x5A, 0x3C, 0x91]),
            vec![0x0E, 0x5A, 0x3C, 0x91]
        );
        assert_eq!(
            build_mic_close(&[0x5A, 0x3C, 0x91]),
            vec![0x0D, 0x5A, 0x3C, 0x91]
        );
        // SessionID 缺失时退化为纯 opcode 帧。
        assert_eq!(build_mic_extend(&[]), vec![TX_MIC_EXTEND]);
        assert_eq!(build_mic_close(&[]), vec![TX_MIC_CLOSE]);
    }
}
