//! G9N9N HID over GATT 按键订阅与事件分发（T3）。
//!
//! 订阅 HID 服务 0x1812 的 Report 特征 notify（事件驱动，无轮询），报文 →
//! `button_report::parse_button_report` → 按下/松开 → **复用小米现有按键
//! 管道**（`xiaomi::key_log` 的 KeyEmitGate 去重 + `emit_key_phase` 发
//! `xiaomi-key` 事件 + `key_mapping::on_remote_button` 执行映射注入），
//! 不新建发射通道：
//!
//! - 按下：去重门放行 → xiaomi-key down + 映射注入；被去重 → 只跑映射
//!   （与 `xiaomi::input_session::handle_hid_payload` 同结构）。
//! - 松开：xiaomi-key up + 清状态（cancel_repeat / direct_signal），
//!   不注入（对齐小米松开语义）。
//!
//! AppHandle 走静态槽（`bind_app`，与 `voice_meter` / `conflict_guard`
//! 同款先例），由 lib.rs setup 绑定一次，notify 回调线程即可发射。

use crate::bridges::g9n9n::button_report::{parse_button_report, ButtonEvent};
use crate::bridges::xiaomi::key_log::{button_label, emit_key_and_map, KeyEmitGate};
use parking_lot::Mutex;
use std::sync::Arc;
use tauri::AppHandle;

/// HID over GATT 服务 UUID（与小米 input_session 常量集一致）
pub(crate) const HID_SERVICE: u128 = 0x00001812_0000_1000_8000_00805f9b34fb;
const HID_REPORT: u128 = 0x00002a4d_0000_1000_8000_00805f9b34fb;
const HID_CONTROL_POINT: u128 = 0x00002a4c_0000_1000_8000_00805f9b34fb;
const HID_PROTOCOL_MODE: u128 = 0x00002a4e_0000_1000_8000_00805f9b34fb;

/// AppHandle 槽：lib.rs setup 绑定（小米 voice_meter / conflict_guard 同款先例）。
static APP: Mutex<Option<AppHandle>> = Mutex::new(None);

/// 在 app setup 时绑定，供 notify 回调线程发射 xiaomi-key 事件。
pub fn bind_app(app: AppHandle) {
    let mut g = APP.lock();
    *g = Some(app);
}

pub(crate) fn bound_app() -> Option<AppHandle> {
    APP.lock().clone()
}

/// 一条报文产出的分发动作（纯数据，便于单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonAction {
    Pressed(&'static str),
    Released(&'static str),
}

/// 按键会话状态：去重门 + 最近按下的键。
///
/// G9N9N 松开报文为全零（不带键 id），松开哪个键靠「最近按下」还原；
/// 与小米 `handle_hid_payload` 的按下/抬起差分语义一致。
pub struct ButtonSession {
    gate: KeyEmitGate,
    last_pressed: Mutex<Option<&'static str>>,
}

impl ButtonSession {
    pub fn new() -> Self {
        // 60ms 去抖与小米一致：防固件 down-up-down 抖动，允许真实快速连按
        Self {
            gate: KeyEmitGate::new(60),
            last_pressed: Mutex::new(None),
        }
    }

    /// 处理一条 notify 载荷（纯状态迁移，可单测）：
    /// 按下 → Pressed(id)；全零松开 → Released(最近按下的键)，无按下记录
    /// 则忽略；无法解析 → None。
    pub fn apply(&self, payload: &[u8]) -> Option<ButtonAction> {
        match parse_button_report(payload) {
            Some(ButtonEvent::Pressed(id)) => {
                *self.last_pressed.lock() = Some(id);
                Some(ButtonAction::Pressed(id))
            }
            Some(ButtonEvent::Released) => match self.last_pressed.lock().take() {
                Some(id) => Some(ButtonAction::Released(id)),
                // 无按下记录的松开：忽略，避免 phantom up
                None => None,
            },
            None => None,
        }
    }
}

/// 按下/松开 → 现有按键管道（与小米 `handle_hid_payload` 同结构）。
///
/// 副作用层（emit / 注入）依赖 AppHandle，与小米同级不单测；
/// 可测的「解析 → 动作」链路由 [`ButtonSession::apply`] 覆盖。
pub fn dispatch(app: &AppHandle, session: &ButtonSession, action: ButtonAction) {
    match action {
        ButtonAction::Pressed(id) => {
            if session.gate.try_emit(id) {
                emit_key_and_map(app, "g9n9n", id, button_label(id), true);
            } else {
                crate::bridges::xiaomi::key_mapping::on_remote_button(app, "g9n9n", id, true);
            }
            log::info!("G9N9N HID key={id} down");
        }
        ButtonAction::Released(id) => {
            // 松开：不注入，只发 up 事件 + 清状态（对齐小米松开语义）
            emit_key_and_map(app, "g9n9n", id, button_label(id), false);
            log::info!("G9N9N HID key={id} up");
        }
    }
}

// ---------------------------------------------------------------------------
// GATT 订阅（Windows WinRT，与小米 try_subscribe_gatt_hid 同款 API 用法）
// ---------------------------------------------------------------------------

#[cfg(target_os = "windows")]
pub fn find_hid_service(
    device: &windows::Devices::Bluetooth::BluetoothLEDevice,
) -> Result<Option<windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService>, String>
{
    use windows::core::GUID;
    use windows::Devices::Bluetooth::{
        BluetoothCacheMode, GenericAttributeProfile::GattCommunicationStatus,
    };

    let result = device
        .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| format!("GetGattServices 失败: {e}"))?
        .get()
        .map_err(|e| format!("GATT 服务发现失败: {e}"))?;
    let status = result
        .Status()
        .map_err(|e| format!("读取 GATT status 失败: {e}"))?;
    if status != GattCommunicationStatus::Success {
        return Err(format!("GATT 服务发现状态异常: {status:?}"));
    }
    let services = result
        .Services()
        .map_err(|e| format!("读取 Services 失败: {e}"))?;
    let count = services
        .Size()
        .map_err(|e| format!("Services.Size 失败: {e}"))?;
    let hid_guid = GUID::from_u128(HID_SERVICE);
    for i in 0..count {
        let svc = services
            .GetAt(i)
            .map_err(|e| format!("Service.GetAt({i}) 失败: {e}"))?;
        let uuid = svc.Uuid().map_err(|e| format!("Service.Uuid 失败: {e}"))?;
        if uuid == hid_guid {
            return Ok(Some(svc));
        }
    }
    Ok(None)
}

/// FromIdAsync 打开 HID 服务（走配对设备 AQS 接口 Id，与小米
/// `subscribe_atvv_from_interface` 同款路径）：避开系统 HID 客户端占用
/// （真机 2026-12-04：设备对象服务发现路径对 HID 特征发现返回 AccessDenied）。
/// 打开成功后委托 [`subscribe_hid_over_gatt`] 完成特征订阅。
#[cfg(target_os = "windows")]
pub fn subscribe_hid_over_gatt_from_id(
    app: &Option<AppHandle>,
    interface_id: &str,
    session: &Arc<ButtonSession>,
) -> Result<
    Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
    String,
> {
    use windows::core::HSTRING;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{GattDeviceService, GattSharingMode};

    let id = HSTRING::from(interface_id);
    let service = GattDeviceService::FromIdAsync(&id)
        .map_err(|e| format!("HID FromIdAsync 失败: {e}"))?
        .get()
        .map_err(|e| format!("HID FromId get 失败: {e}"))?;

    // SharedReadOnly 优先（绝不 SharedReadAndWrite 抢占 Microsoft HID），
    // 失败放宽 SharedReadAndWrite 再试一次
    if let Err(e) = service
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
    {
        log::warn!("G9N9N HID SharedReadOnly 打开失败: {e}，尝试 SharedReadAndWrite");
        service
            .OpenAsync(GattSharingMode::SharedReadAndWrite)
            .and_then(|op| op.get())
            .map_err(|e| format!("HID 服务打开失败: {e}"))?;
    }

    subscribe_hid_over_gatt(app, &service, session)
}

#[cfg(target_os = "windows")]
pub fn subscribe_hid_over_gatt(
    app: &Option<AppHandle>,
    hid: &windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
    session: &Arc<ButtonSession>,
) -> Result<
    Vec<(
        windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )>,
    String,
> {
    use windows::Devices::Bluetooth::BluetoothCacheMode;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattCharacteristicProperties,
        GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
        GattSharingMode,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::DataReader;
    use crate::bridges::xiaomi::input_session::describe_gatt_comm_status;

    // 对齐小米：只用 SharedReadOnly；SharedReadAndWrite 会抢占 Microsoft HID
    if let Err(e) = hid
        .OpenAsync(GattSharingMode::SharedReadOnly)
        .and_then(|op| op.get())
    {
        return Err(format!("HID 服务无法 SharedReadOnly 打开: {e}"));
    }

    let op = hid
        .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|e| format!("GetCharacteristics 失败: {e}"))?;
    let chars_result = match op.get() {
        Ok(r) if r.Status().ok() == Some(GattCommunicationStatus::Success) => r,
        Ok(r) => {
            // Uncached 失败（真机 AccessDenied 优先例）时再试缓存枚举；
            // cached 结果同样要检查状态（旧代码忽略它，误报「未找到 Report 特征」）
            log::warn!(
                "G9N9N HID GetCharacteristics uncached status={:?}, retry cached",
                r.Status()
            );
            let cached = hid
                .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Cached)
                .map_err(|e| format!("GetCharacteristics(cached) 失败: {e}"))?
                .get()
                .map_err(|e| format!("GetCharacteristics(cached) get 失败: {e}"))?;
            match cached.Status().ok() {
                Some(GattCommunicationStatus::Success) => cached,
                other => {
                    return Err(format!(
                        "GetCharacteristics(cached) 状态异常: {:?}",
                        describe_gatt_comm_status(other)
                    ));
                }
            }
        }
        Err(e) => return Err(format!("GetCharacteristics get 失败: {e}")),
    };
    let chars = chars_result
        .Characteristics()
        .map_err(|e| format!("读取 Characteristics 失败: {e}"))?;
    let n = chars.Size().unwrap_or(0);

    let protocol_guid = windows::core::GUID::from_u128(HID_PROTOCOL_MODE);
    let control_point_guid = windows::core::GUID::from_u128(HID_CONTROL_POINT);
    let report_guid = windows::core::GUID::from_u128(HID_REPORT);

    let mut tokens: Vec<(
        GattCharacteristic,
        windows::Foundation::EventRegistrationToken,
    )> = Vec::new();
    for i in 0..n {
        let Ok(ch) = chars.GetAt(i) else { continue };
        let Ok(uuid) = ch.Uuid() else { continue };
        let props = ch
            .CharacteristicProperties()
            .unwrap_or(GattCharacteristicProperties(0));

        if uuid == protocol_guid
            && (props.contains(GattCharacteristicProperties::Write)
                || props.contains(GattCharacteristicProperties::WriteWithoutResponse))
        {
            write_gatt_byte(&ch, 1, "protocol_report_mode");
            continue;
        }
        if uuid == control_point_guid
            && (props.contains(GattCharacteristicProperties::Write)
                || props.contains(GattCharacteristicProperties::WriteWithoutResponse))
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

        let app2 = app.clone();
        let session2 = Arc::clone(session);
        let handler = TypedEventHandler::new(
            move |_sender: &Option<GattCharacteristic>,
                  args: &Option<
                windows::Devices::Bluetooth::GenericAttributeProfile::GattValueChangedEventArgs,
            >| {
                if let Some(args) = args {
                    if let Ok(buf) = args.CharacteristicValue() {
                        if let Ok(reader) = DataReader::FromBuffer(&buf) {
                            let len = reader.UnconsumedBufferLength().unwrap_or(0) as usize;
                            let mut data = vec![0u8; len];
                            let _ = reader.ReadBytes(&mut data);
                            if let Some(action) = session2.apply(&data) {
                                if let Some(app) = app2.as_ref() {
                                    dispatch(app, &session2, action);
                                } else {
                                    log::debug!("G9N9N HID parsed, app 未绑定不发射: {action:?}");
                                }
                            }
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
                    log::info!("G9N9N HID report notify subscribed");
                }
                Ok(status) => {
                    let _ = ch.RemoveValueChanged(token);
                    log::warn!("G9N9N HID CCCD write failed status={status:?}");
                }
                Err(e) => {
                    let _ = ch.RemoveValueChanged(token);
                    log::warn!("G9N9N HID CCCD write error: {e}");
                }
            }
        }
    }

    if tokens.is_empty() {
        return Err("未找到可订阅的 HID Report 特征（0x2A4D）".into());
    }
    Ok(tokens)
}

/// 向 HID 特征写单字节（Protocol Mode / Control Point，对齐小米 write_gatt_byte）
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
                    Ok(_) => log::info!("G9N9N HID write {label}={value}"),
                    Err(e) => log::warn!("G9N9N HID write {label} failed: {e}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_then_release_tracks_last_key() {
        let s = ButtonSession::new();
        assert_eq!(
            s.apply(&[0x01, 0, 0, 0, 0, 0, 0, 0]),
            Some(ButtonAction::Pressed("power"))
        );
        assert_eq!(
            s.apply(&[0, 0, 0, 0, 0, 0, 0, 0]),
            Some(ButtonAction::Released("power"))
        );
        // 松开后无按下记录的再松开：忽略
        assert_eq!(s.apply(&[0x00]), None);
    }

    #[test]
    fn release_without_press_is_ignored() {
        let s = ButtonSession::new();
        assert_eq!(s.apply(&[0, 0, 0, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn one_byte_index_press_and_release() {
        let s = ButtonSession::new();
        assert_eq!(s.apply(&[0x07]), Some(ButtonAction::Pressed("ok")));
        assert_eq!(s.apply(&[0x00]), Some(ButtonAction::Released("ok")));
    }

    #[test]
    fn two_byte_consumer_usage_press() {
        let s = ButtonSession::new();
        assert_eq!(
            s.apply(&[0xCD, 0x00]),
            Some(ButtonAction::Pressed("play_pause"))
        );
    }

    #[test]
    fn three_byte_report_id_press_and_release() {
        let s = ButtonSession::new();
        assert_eq!(
            s.apply(&[0x02, 0x9E, 0x01]),
            Some(ButtonAction::Pressed("power"))
        );
        assert_eq!(
            s.apply(&[0x01, 0x00, 0x00]),
            Some(ButtonAction::Released("power"))
        );
    }

    #[test]
    fn atvv_audio_stop_payload_is_ignored() {
        // ATVV AUDIO_STOP（00 02）不得被按键链误读
        let s = ButtonSession::new();
        assert_eq!(s.apply(&[0x00, 0x02]), None);
    }

    #[test]
    fn unknown_or_bad_payloads_are_ignored() {
        let s = ButtonSession::new();
        assert_eq!(s.apply(&[0x12]), None); // 未知索引
        assert_eq!(s.apply(&[0x01, 0x00, 0x00, 0x00]), None); // 不支持长度
        assert_eq!(s.apply(&[]), None);
        assert_eq!(s.apply(&[0x03, 0x04]), Some(ButtonAction::Pressed("up")));
    }

    #[test]
    fn second_press_replaces_last_key() {
        let s = ButtonSession::new();
        assert_eq!(s.apply(&[0x03]), Some(ButtonAction::Pressed("up")));
        assert_eq!(s.apply(&[0x04]), Some(ButtonAction::Pressed("down")));
        // 松开还原的是最近按下的 down，不是 up
        assert_eq!(
            s.apply(&[0, 0, 0, 0, 0, 0, 0, 0]),
            Some(ButtonAction::Released("down"))
        );
    }

    #[test]
    fn every_index_presses_then_releases() {
        let cases: &[(u8, &str); 17] = &[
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
        ];
        for &(idx, id) in cases {
            let s = ButtonSession::new();
            assert_eq!(
                s.apply(&[idx]),
                Some(ButtonAction::Pressed(id)),
                "idx {:#04X} 应按下为 {id}",
                idx
            );
            assert_eq!(
                s.apply(&[0x00]),
                Some(ButtonAction::Released(id)),
                "idx {:#04X} 应松开为 {id}",
                idx
            );
        }
    }
}
