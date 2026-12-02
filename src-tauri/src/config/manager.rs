//! 配置管理器 — 管理所有设备配置
//!
//! 配置文件存放于 %APPDATA%\RemoteBridgeHub\
//! - xiaomi.json   — RC003 配置
//! - settings.json — 全局设置

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

// ============================================================
// 数据类型定义
// ============================================================

/// 按键动作类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "value")]
pub enum KeyAction {
    /// 单个虚拟键码
    SingleKey(u16),
    /// 组合键（修饰符 + 键）
    ComboKey(Vec<u16>),
    /// 文本输入
    TextInput(String),
    /// 启动应用
    LaunchApp(String),
    /// 无动作
    None,
}

impl Default for KeyAction {
    fn default() -> Self {
        KeyAction::None
    }
}

/// 触发模式
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum TriggerMode {
    /// 点击型：点一下开始（松手继续），再点结束并提交（需 MIC_OPEN 保活）
    Toggle,
    /// 按住型：按下说话，松开结束
    Hold,
}

impl Default for TriggerMode {
    fn default() -> Self {
        TriggerMode::Hold
    }
}

/// 语音键抬起后的附加行为（适配开关式输入法）
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum VoiceReleaseBehavior {
    /// 仅松开按住的组合键
    #[default]
    None,
    /// 松开后再完整点按一次同一组合（开了再关）
    TapSameChord,
}

/// 设备配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfig {
    /// 按键别名：button_id → 显示名称
    pub button_aliases: HashMap<String, String>,
    /// 按键绑定：button_id → 动作
    pub button_bindings: HashMap<String, KeyAction>,
    /// 语音快捷键
    pub voice_hotkey: Option<Vec<String>>,
    /// 语音触发模式
    #[serde(default)]
    pub trigger_mode: TriggerMode,
    /// 语音键抬起后的附加行为
    #[serde(default)]
    pub voice_release_behavior: VoiceReleaseBehavior,
    /// 蓝牙地址（仅小米）
    pub bluetooth_address: Option<String>,
    /// 语音增益 dB（对齐 Python gain_db）
    #[serde(default = "default_gain_db")]
    pub gain_db: f32,
    /// 自动增益（true 时增益由输入电平自动调节）
    #[serde(default)]
    pub gain_auto: bool,
    /// 断线重连间隔秒
    #[serde(default = "default_retry_delay")]
    pub retry_delay: f32,
    /// 是否启用语音快捷键
    #[serde(default = "default_true")]
    pub voice_shortcut_enabled: bool,
    /// TV 键就绪延迟秒
    #[serde(default = "default_tv_delay")]
    pub tv_action_ready_delay: f32,
    /// 特殊键抑制
    #[serde(default = "default_true")]
    pub special_key_hook_enabled: bool,
    /// HID Tap
    #[serde(default = "default_true")]
    pub hid_report_tap_enabled: bool,
}

fn default_gain_db() -> f32 {
    10.0
}
fn default_retry_delay() -> f32 {
    3.0
}
fn default_tv_delay() -> f32 {
    2.0
}
fn default_true() -> bool {
    true
}

impl DeviceConfig {
    pub fn new() -> Self {
        Self {
            button_aliases: HashMap::new(),
            button_bindings: HashMap::new(),
            voice_hotkey: Some(vec!["rightalt".into()]),
            trigger_mode: TriggerMode::Hold,
            voice_release_behavior: VoiceReleaseBehavior::None,
            bluetooth_address: None,
            gain_db: default_gain_db(),
            gain_auto: true,
            retry_delay: default_retry_delay(),
            voice_shortcut_enabled: true,
            tv_action_ready_delay: default_tv_delay(),
            special_key_hook_enabled: true,
            hid_report_tap_enabled: true,
        }
    }
}

/// 全局设置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalSettings {
    /// 开机自启
    pub autostart: bool,
    /// 界面语言
    pub language: String,
    /// 最小化到托盘
    pub minimize_to_tray: bool,
    /// 启动后最小化到托盘（不显示主窗口）
    #[serde(default)]
    pub start_minimized_to_tray: bool,
    /// 用户忽略的更新版本（直到更高版本再提示）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored_update_version: Option<String>,
    /// 手动选择的活跃设备：`"{bridge_type}:{address}"`；None = 未手动选过
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_device: Option<String>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            autostart: false,
            language: "zh-CN".to_string(),
            minimize_to_tray: true,
            start_minimized_to_tray: false,
            ignored_update_version: None,
            active_device: None,
        }
    }
}

// ============================================================
// ConfigManager
// ============================================================

pub struct ConfigManager {
    config_dir: PathBuf,
    /// 设备配置内存缓存：按键热路径避免每次读盘+JSON
    device_cache: Mutex<HashMap<String, DeviceConfig>>,
}

impl ConfigManager {
    /// 创建配置管理器，自动创建配置目录
    pub fn new(app_handle: AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let config_dir = get_config_dir(&app_handle)?;
        fs::create_dir_all(&config_dir)?;
        fs::create_dir_all(config_dir.join("logs")).ok();
        Ok(Self {
            config_dir,
            device_cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn config_dir(&self) -> &PathBuf {
        &self.config_dir
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.config_dir.join("logs")
    }

    /// 获取设备配置文件路径
    fn device_config_path(&self, device: &str) -> PathBuf {
        self.config_dir.join(format!("{}.json", device))
    }

    /// 获取全局设置文件路径
    fn settings_path(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    // ---- 设备配置 ----

    fn load_device_config_from_disk(&self, device: &str) -> Result<DeviceConfig, String> {
        let path = self.device_config_path(device);
        if !path.exists() {
            return Ok(Self::default_config_for(device));
        }

        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(e) => {
                log::warn!("读取 {} 配置失败，使用默认: {}", device, e);
                return Ok(Self::default_config_for(device));
            }
        };

        match serde_json::from_str::<DeviceConfig>(&content) {
            Ok(mut config) => {
                match device {
                    "xiaomi" => Self::merge_xiaomi_defaults(&mut config),
                    "g9n9n" => Self::merge_g9n9n_defaults(&mut config),
                    _ => {}
                }
                Ok(config)
            }
            Err(e) => {
                let backup = path.with_extension("json.bak");
                if fs::rename(&path, &backup).is_ok() {
                    log::warn!(
                        "解析 {} 配置失败，已备份到 {:?} 并恢复默认: {}",
                        device,
                        backup,
                        e
                    );
                } else {
                    log::warn!("解析 {} 配置失败，使用默认: {}", device, e);
                }
                Ok(Self::default_config_for(device))
            }
        }
    }

    /// 获取设备配置（内存缓存；未命中再读盘）
    pub fn get_device_config(&self, device: &str) -> Result<DeviceConfig, String> {
        if let Some(cached) = self.device_cache.lock().get(device).cloned() {
            return Ok(cached);
        }
        let config = self.load_device_config_from_disk(device)?;
        self.device_cache
            .lock()
            .insert(device.to_string(), config.clone());
        Ok(config)
    }

    /// 对齐 Python schema 升级：补齐缺失的默认绑定/别名，不覆盖用户已有项
    fn merge_xiaomi_defaults(config: &mut DeviceConfig) {
        let defaults = Self::default_config_for("xiaomi");
        for (k, v) in defaults.button_aliases {
            config.button_aliases.entry(k).or_insert(v);
        }
        for (k, v) in defaults.button_bindings {
            config.button_bindings.entry(k).or_insert(v);
        }
        if config
            .voice_hotkey
            .as_ref()
            .map(|v| v.is_empty())
            .unwrap_or(true)
        {
            config.voice_hotkey = defaults.voice_hotkey;
        }
        // Legacy Toggle/TapSameChord values remain parseable, but the active
        // RC003 product is hold-only.
        config.trigger_mode = TriggerMode::Hold;
        config.voice_release_behavior = VoiceReleaseBehavior::None;
    }

    /// G9N9N：补齐缺失的基础键绑定/别名，不覆盖用户已有项。
    /// youtube/netflix/input 三键保持未设置（默认 None）。
    fn merge_g9n9n_defaults(config: &mut DeviceConfig) {
        let defaults = Self::default_config_for("g9n9n");
        for (k, v) in defaults.button_aliases {
            config.button_aliases.entry(k).or_insert(v);
        }
        for (k, v) in defaults.button_bindings {
            config.button_bindings.entry(k).or_insert(v);
        }
        if config
            .voice_hotkey
            .as_ref()
            .map(|v| v.is_empty())
            .unwrap_or(true)
        {
            config.voice_hotkey = defaults.voice_hotkey;
        }
    }

    /// 保存设备配置（写临时文件 → sync → rename；并更新缓存）
    pub fn save_device_config(&self, device: &str, config: &DeviceConfig) -> Result<(), String> {
        let mut config = config.clone();
        if device == "xiaomi" {
            crate::bridges::xiaomi::key_mapping::sync_voice_from_mic_binding(&mut config);
            // Normalize legacy values at the persistence boundary too, not only
            // when loading an old file.
            config.trigger_mode = TriggerMode::Hold;
            config.voice_release_behavior = VoiceReleaseBehavior::None;
        }
        let path = self.device_config_path(device);
        let tmp_path = path.with_extension("json.tmp");

        let content =
            serde_json::to_string_pretty(&config).map_err(|e| format!("序列化配置失败: {}", e))?;

        {
            let mut file =
                fs::File::create(&tmp_path).map_err(|e| format!("写入临时文件失败: {}", e))?;
            file.write_all(content.as_bytes())
                .map_err(|e| format!("写入临时文件失败: {}", e))?;
            file.sync_all()
                .map_err(|e| format!("同步临时文件失败: {}", e))?;
        }

        fs::rename(&tmp_path, &path).map_err(|e| format!("替换配置文件失败: {}", e))?;

        if device == "xiaomi" {
            // 自动增益模式下不覆盖 live 值，否则每次保存配置会把手动旧值写回
            if !config.gain_auto {
                crate::bridges::xiaomi::voice_gain::set_gain_db(config.gain_db);
            }
            crate::bridges::xiaomi::voice_gain::set_auto_enabled(config.gain_auto);
        }

        self.device_cache.lock().insert(device.to_string(), config);
        Ok(())
    }

    // ---- 全局设置 ----

    pub fn get_global_settings(&self) -> Result<GlobalSettings, String> {
        let path = self.settings_path();
        if path.exists() {
            let content = fs::read_to_string(&path).map_err(|e| format!("读取设置失败: {}", e))?;
            serde_json::from_str(&content).map_err(|e| format!("解析设置失败: {}", e))
        } else {
            Ok(GlobalSettings::default())
        }
    }

    pub fn save_global_settings(&self, settings: &GlobalSettings) -> Result<(), String> {
        let path = self.settings_path();
        let tmp_path = path.with_extension("json.tmp");

        let content =
            serde_json::to_string_pretty(settings).map_err(|e| format!("序列化设置失败: {}", e))?;

        fs::write(&tmp_path, &content).map_err(|e| format!("写入临时文件失败: {}", e))?;

        fs::rename(&tmp_path, &path).map_err(|e| format!("替换设置文件失败: {}", e))?;

        Ok(())
    }

    // ---- 默认配置 ----

    /// 返回各设备的默认按键映射
    fn default_config_for(device: &str) -> DeviceConfig {
        match device {
            "xiaomi" => DeviceConfig {
                button_aliases: Self::xiaomi_button_aliases(),
                button_bindings: Self::xiaomi_default_bindings(),
                // RC003 voice input is hold-only; the user configures the external
                // input method separately.
                voice_hotkey: Some(vec!["leftctrl".into(), "leftwin".into()]),
                trigger_mode: TriggerMode::Hold,
                bluetooth_address: None,
                gain_db: 10.0,
                retry_delay: 3.0,
                voice_shortcut_enabled: true,
                tv_action_ready_delay: 2.0,
                special_key_hook_enabled: true,
                hid_report_tap_enabled: true,
                ..DeviceConfig::new()
            },
            "g9n9n" => DeviceConfig {
                button_aliases: Self::g9n9n_button_aliases(),
                button_bindings: Self::g9n9n_default_bindings(),
                // 语音键行为由 T3 按 G9N9N 实际按键补齐；先沿用小米默认
                voice_hotkey: Some(vec!["leftctrl".into(), "leftwin".into()]),
                ..DeviceConfig::new()
            },
            _ => DeviceConfig::new(),
        }
    }

    // ---- 小米遥控器默认按键 ----
    fn xiaomi_button_aliases() -> HashMap<String, String> {
        let mut m = HashMap::new();
        m.insert("power".into(), "电源".into());
        m.insert("volume_up".into(), "音量+".into());
        m.insert("volume_down".into(), "音量-".into());
        m.insert("up".into(), "上".into());
        m.insert("down".into(), "下".into());
        m.insert("left".into(), "左".into());
        m.insert("right".into(), "右".into());
        m.insert("dpad_up".into(), "上".into());
        m.insert("dpad_down".into(), "下".into());
        m.insert("dpad_left".into(), "左".into());
        m.insert("dpad_right".into(), "右".into());
        m.insert("ok".into(), "确定".into());
        m.insert("back".into(), "返回".into());
        m.insert("home".into(), "主页".into());
        m.insert("menu".into(), "菜单".into());
        m.insert("mic".into(), "语音".into());
        m.insert("voice".into(), "语音".into());
        m.insert("volume_mute".into(), "静音".into());
        m.insert("mute".into(), "静音".into());
        m.insert("tv".into(), "TV".into());
        m
    }

    fn xiaomi_default_bindings() -> HashMap<String, KeyAction> {
        // v1.3.14 起对齐用户实测调优后的推荐映射（仅首次安装生成，已有用户文件不覆盖）：
        // - menu → Shift+F10：即「鼠标右键」的键盘等价快捷键，通用性最好
        // - home → 空格：Win+D 会最小化所有窗口，媒体/翻页场景下空格更安全
        // - tv → PrtSc：Alt+Esc 切窗易误触，PrtSc 截图更实用
        // - mic/voice → Ctrl+左Win：微信输入法「启动语音输入」快捷键
        let mut m = Self::base_default_bindings();
        m.insert(
            "mic".into(),
            KeyAction::ComboKey(vec![0xA2, 0x5B]), // Left Ctrl + Left Win（微信语音）
        );
        m.insert(
            "voice".into(),
            KeyAction::ComboKey(vec![0xA2, 0x5B]), // 与 mic 一致
        );
        m
    }

    /// G9N9N 默认绑定 = 小米基础键默认值；youtube/netflix/input 三键未设置（None）。
    /// 由 T3 按 G9N9N 实际按键补齐差异。
    fn g9n9n_default_bindings() -> HashMap<String, KeyAction> {
        Self::base_default_bindings()
    }

    /// 小米/G9N9N 共用的基础键默认值
    fn base_default_bindings() -> HashMap<String, KeyAction> {
        // v1.3.14 起对齐用户实测调优后的推荐映射（仅首次安装生成，已有用户文件不覆盖）：
        // - menu → Shift+F10：即「鼠标右键」的键盘等价快捷键，通用性最好
        // - home → 空格：Win+D 会最小化所有窗口，媒体/翻页场景下空格更安全
        // - tv → PrtSc：Alt+Esc 切窗易误触，PrtSc 截图更实用
        let mut m = HashMap::new();
        m.insert("power".into(), KeyAction::SingleKey(0x1B)); // Esc
        m.insert("up".into(), KeyAction::SingleKey(0x26));
        m.insert("down".into(), KeyAction::SingleKey(0x28));
        m.insert("left".into(), KeyAction::SingleKey(0x25));
        m.insert("right".into(), KeyAction::SingleKey(0x27));
        m.insert("ok".into(), KeyAction::SingleKey(0x0D));
        m.insert("back".into(), KeyAction::SingleKey(0x08));
        m.insert("volume_up".into(), KeyAction::SingleKey(0xAF));
        m.insert("volume_down".into(), KeyAction::SingleKey(0xAE));
        m.insert("home".into(), KeyAction::SingleKey(0x20)); // Space
        m.insert(
            "menu".into(),
            KeyAction::ComboKey(vec![0xA0, 0x79]), // Shift+F10 = 鼠标右键
        );
        m.insert("tv".into(), KeyAction::SingleKey(0x2C)); // PrintScreen
        m.insert("volume_mute".into(), KeyAction::SingleKey(0xAD));
        // 兼容旧 UI id
        m.insert("dpad_up".into(), KeyAction::SingleKey(0x26));
        m.insert("dpad_down".into(), KeyAction::SingleKey(0x28));
        m.insert("dpad_left".into(), KeyAction::SingleKey(0x25));
        m.insert("dpad_right".into(), KeyAction::SingleKey(0x27));
        m.insert("mute".into(), KeyAction::SingleKey(0xAD));
        m
    }

    /// G9N9N 按键别名 = 小米基础别名 + youtube/netflix/input
    fn g9n9n_button_aliases() -> HashMap<String, String> {
        let mut m = Self::xiaomi_button_aliases();
        m.insert("youtube".into(), "YouTube".into());
        m.insert("netflix".into(), "Netflix".into());
        m.insert("input".into(), "输入源".into());
        m
    }
}

// ============================================================
// 辅助函数
// ============================================================

/// 获取配置目录路径
fn get_config_dir(app_handle: &AppHandle) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let appdata = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法获取应用数据目录: {}", e))?;
    Ok(appdata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_xiaomi_config() {
        let config = ConfigManager::default_config_for("xiaomi");
        assert_eq!(config.button_aliases.len(), 13);
        assert!(config.button_bindings.contains_key("volume_up"));
        // RC003 voice input is hold-only.
        assert_eq!(
            config.voice_hotkey,
            Some(vec!["leftctrl".to_string(), "leftwin".to_string()])
        );
        assert_eq!(config.trigger_mode, TriggerMode::Hold);
        assert!(
            config.gain_auto,
            "new installs should enable automatic gain"
        );
    }

    #[test]
    fn test_default_xiaomi_bindings_match_tuned_profile() {
        // 全新安装默认映射 = 用户调优后的推荐映射
        let b = ConfigManager::default_config_for("xiaomi").button_bindings;
        assert_eq!(b.get("power"), Some(&KeyAction::SingleKey(0x1B))); // Esc
        assert_eq!(
            b.get("menu"),
            Some(&KeyAction::ComboKey(vec![0xA0, 0x79])) // Shift+F10 = 鼠标右键
        );
        assert_eq!(b.get("home"), Some(&KeyAction::SingleKey(0x20))); // Space
        assert_eq!(b.get("tv"), Some(&KeyAction::SingleKey(0x2C))); // PrtSc
        assert_eq!(
            b.get("mic"),
            Some(&KeyAction::ComboKey(vec![0xA2, 0x5B])) // Ctrl+左Win
        );
        assert_eq!(b.get("voice"), b.get("mic"));
    }

    #[test]
    fn test_merge_xiaomi_defaults_never_overrides_user_bindings() {
        // 已有用户文件：改过 menu/home/tv/voice → merge 只补缺失项，绝不覆盖
        let user_json = r#"{
            "button_aliases": {"power": "电源"},
            "button_bindings": {
                "power": {"type": "SingleKey", "value": 27},
                "menu": {"type": "SingleKey", "value": 91},
                "home": {"type": "SingleKey", "value": 32},
                "tv": {"type": "SingleKey", "value": 44},
                "mic": {"type": "ComboKey", "value": [162, 91]}
            },
            "voice_hotkey": ["leftctrl", "leftwin"],
            "trigger_mode": "Toggle"
        }"#;
        let mut config: DeviceConfig = serde_json::from_str(user_json).unwrap();
        ConfigManager::merge_xiaomi_defaults(&mut config);

        assert_eq!(
            config.button_bindings.get("menu"),
            Some(&KeyAction::SingleKey(0x5B)),
            "用户的 menu=左Win 必须保留"
        );
        assert_eq!(
            config.button_bindings.get("home"),
            Some(&KeyAction::SingleKey(0x20)),
            "用户的 home=空格 必须保留"
        );
        assert_eq!(
            config.button_bindings.get("tv"),
            Some(&KeyAction::SingleKey(0x2C)),
            "用户的 tv=PrtSc 必须保留"
        );
        assert_eq!(
            config.button_bindings.get("back"),
            Some(&KeyAction::SingleKey(0x08)),
            "缺失的 back 由 merge 补齐为默认 Backspace"
        );
        assert_eq!(config.trigger_mode, TriggerMode::Hold);
    }

    #[test]
    fn test_default_g9n9n_config() {
        let config = ConfigManager::default_config_for("g9n9n");
        // 基础键参照小米基础键默认值
        assert_eq!(
            config.button_bindings.get("power"),
            ConfigManager::default_config_for("xiaomi")
                .button_bindings
                .get("power")
        );
        assert_eq!(
            config.button_bindings.get("menu"),
            ConfigManager::default_config_for("xiaomi")
                .button_bindings
                .get("menu")
        );
        assert_eq!(
            config.button_bindings.get("tv"),
            ConfigManager::default_config_for("xiaomi")
                .button_bindings
                .get("tv")
        );
        // youtube/netflix/input 三键默认未设置（None）
        assert!(!config.button_bindings.contains_key("youtube"));
        assert!(!config.button_bindings.contains_key("netflix"));
        assert!(!config.button_bindings.contains_key("input"));
        // 别名齐全
        assert_eq!(
            config.button_aliases.get("youtube"),
            Some(&"YouTube".to_string())
        );
        assert_eq!(
            config.button_aliases.get("netflix"),
            Some(&"Netflix".to_string())
        );
        assert_eq!(
            config.button_aliases.get("input"),
            Some(&"输入源".to_string())
        );
    }

    #[test]
    fn test_merge_g9n9n_defaults_never_overrides_user_bindings() {
        let user_json = r#"{
            "button_aliases": {"power": "电源"},
            "button_bindings": {
                "power": {"type": "SingleKey", "value": 27},
                "menu": {"type": "SingleKey", "value": 91}
            },
            "voice_hotkey": []
        }"#;
        let mut config: DeviceConfig = serde_json::from_str(user_json).unwrap();
        ConfigManager::merge_g9n9n_defaults(&mut config);

        assert_eq!(
            config.button_bindings.get("menu"),
            Some(&KeyAction::SingleKey(0x5B)),
            "用户的 menu 必须保留"
        );
        assert_eq!(
            config.button_bindings.get("back"),
            Some(&KeyAction::SingleKey(0x08)),
            "缺失的 back 由 merge 补齐"
        );
        assert!(
            !config.button_bindings.contains_key("youtube"),
            "三键保持未设置"
        );
        // 空 voice_hotkey 用默认补齐
        assert_eq!(
            config.voice_hotkey,
            Some(vec!["leftctrl".to_string(), "leftwin".to_string()])
        );
    }

    #[test]
    fn test_device_defaults_are_independent() {
        // g9n9n.json 与 xiaomi.json 互不干扰：两份默认配置不共享可变状态
        let mut xiaomi = ConfigManager::default_config_for("xiaomi");
        let mut g9n9n = ConfigManager::default_config_for("g9n9n");
        xiaomi
            .button_bindings
            .insert("youtube".into(), KeyAction::SingleKey(0x59));
        assert!(
            !g9n9n.button_bindings.contains_key("youtube"),
            "改小米不能影响 G9N9N"
        );
        g9n9n.button_bindings.insert("mic".into(), KeyAction::None);
        assert_eq!(
            xiaomi.button_bindings.get("mic"),
            Some(&KeyAction::ComboKey(vec![0xA2, 0x5B])),
            "改 G9N9N 不能影响小米"
        );
    }

    #[test]
    fn test_global_settings_default() {
        let settings = GlobalSettings::default();
        assert!(!settings.autostart);
        assert_eq!(settings.language, "zh-CN");
        assert!(settings.minimize_to_tray);
    }

    #[test]
    fn test_key_action_serialization() {
        let action = KeyAction::SingleKey(0x41);
        let json = serde_json::to_string(&action).unwrap();
        let decoded: KeyAction = serde_json::from_str(&json).unwrap();
        assert_eq!(action, decoded);

        let combo = KeyAction::ComboKey(vec![0x11, 0x41]);
        let json = serde_json::to_string(&combo).unwrap();
        let decoded: KeyAction = serde_json::from_str(&json).unwrap();
        assert_eq!(combo, decoded);
    }

    #[test]
    fn voice_release_behavior_defaults_to_none_when_missing_from_json() {
        let user_json = r#"{
            "button_aliases": {},
            "button_bindings": {},
            "voice_hotkey": ["rightalt"],
            "trigger_mode": "Hold",
            "bluetooth_address": null
        }"#;
        let config: DeviceConfig = serde_json::from_str(user_json).unwrap();
        assert_eq!(config.voice_release_behavior, VoiceReleaseBehavior::None);
    }

    #[test]
    fn voice_release_behavior_roundtrips_tap_same_chord() {
        let mut config = DeviceConfig::new();
        config.voice_release_behavior = VoiceReleaseBehavior::TapSameChord;
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("TapSameChord"));
        let decoded: DeviceConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.voice_release_behavior,
            VoiceReleaseBehavior::TapSameChord
        );
    }

    #[test]
    fn default_configs_use_none_release_behavior() {
        assert_eq!(
            ConfigManager::default_config_for("xiaomi").voice_release_behavior,
            VoiceReleaseBehavior::None
        );
        assert_eq!(
            DeviceConfig::new().voice_release_behavior,
            VoiceReleaseBehavior::None
        );
    }
}
