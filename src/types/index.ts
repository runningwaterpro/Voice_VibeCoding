// 前端类型定义

export type BridgeType = "xiaomi" | "g9n9n";

export type BridgeStatus =
  | "Disconnected"
  | "Connecting"
  | "Connected"
  | "Error"
  | `Error|${string}`
  | `Error: ${string}`;

export interface DeviceInfo {
  bridge_type: BridgeType;
  status: BridgeStatus;
  device_name: string | null;
  device_address: string | null;
  battery_level: number | null;
  /** 最后一次读到电量的本机时间（epoch ms）；null = 从未读到 */
  battery_observed_at: number | null;
}

/** 设备枚举候选 */
export interface DeviceCandidate {
  bridge_type: BridgeType;
  name: string;
  address: string;
}

/** 一次设备扫描结果：候选列表 + 活跃设备 */
export interface DeviceScanResult {
  candidates: DeviceCandidate[];
  /** 恰好一个候选时自动选中；手动选择优先；否则 null（等用户选） */
  active: DeviceCandidate | null;
}

export interface KeyAction {
  type: "SingleKey" | "ComboKey" | "TextInput" | "LaunchApp" | "None";
  value: number | number[] | string | null;
}

export type TriggerMode = "Toggle" | "Hold";
/** Toggle=点击型快捷键；Hold=按住型快捷键（传声仍为按住遥控语音键） */

/**
 * 语音键抬起后的附加行为。
 * - None：仅松开按住的组合键
 * - TapSameChord：松开后再完整点按一次同一组合（适配开关式输入法）
 */
export type VoiceReleaseBehavior = "None" | "TapSameChord";

export interface DeviceConfig {
  button_aliases: Record<string, string>;
  button_bindings: Record<string, KeyAction>;
  voice_hotkey: string[] | null;
  trigger_mode: TriggerMode;
  bluetooth_address: string | null;
  /** 麦克风增益 dB（对齐 Python gain_db，默认 10） */
  gain_db?: number;
  /** 自动增益（true 时增益由输入电平自动调节） */
  gain_auto?: boolean;
  /** 是否注入语音快捷键（传声与此项无关） */
  voice_shortcut_enabled?: boolean;
  /** 语音键抬起后的附加行为（缺省 None，兼容旧配置） */
  voice_release_behavior?: VoiceReleaseBehavior;
}

export interface GlobalSettings {
  autostart: boolean;
  language: string;
  minimize_to_tray: boolean;
  start_minimized_to_tray?: boolean;
  ignored_update_version?: string | null;
  /** 手动选择的活跃设备：`"{bridge_type}:{address}"`；null = 未手动选过 */
  active_device?: string | null;
}

export interface AppUpdateInfo {
  checked: boolean;
  /** semver 上确有新版本（可下载） */
  updateAvailable: boolean;
  /** 用户已忽略该版本的自动提醒 */
  promptSuppressed?: boolean;
  /** 兼容：与 promptSuppressed 相同 */
  ignored: boolean;
  currentVersion: string;
  latestVersion: string;
  notes: string;
  giteePage: string;
  githubPage: string;
  setupUrl: string;
  source: string;
  error?: string | null;
}

export interface AppUpdateDownloadProgress {
  downloaded: number;
  total?: number | null;
  percent?: number | null;
}

export interface VoiceSnapshot {
  generation: number;
  worker_alive: boolean;
  device_connected: boolean;
  voice_channel: boolean;
  voice_ready: boolean;
  first_audio_packet: boolean;
  pressed: boolean;
  injection: string;
  audio: string;
  phase: string;
  status_code: string;
  detail: string;
  primary_action: string;
  resources_clean: boolean;
  /** 后端正在自动重建语音会话，用户不需要做任何事 */
  auto_recovering: boolean;
}

export interface AudioDevice {
  name: string;
  id: string;
  is_input: boolean;
  is_default: boolean;
}
