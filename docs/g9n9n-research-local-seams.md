# G9N9N 接入接缝调查 — Voice_VibeCoding-capture-diag

> 只读调查，未改动任何代码。仓库内已有 `docs/g9n9n-support-requirements.md`（需求整理），本报告为架构接缝核实，行号以当前工作区为准。

## 1. BridgeType（桥接类型枚举）

**结论：后端枚举与前端字符串类型双向各定义一处，取值目前只有 `Xiaomi`，IPC 层由 `parse_bridge_type` 白名单解析，未知类型直接报错。**

后端定义：
- `src-tauri/src/bridges/mod.rs:9-11` — `pub enum BridgeType { Xiaomi }`，`#[serde(rename_all = "lowercase")]`，序列化为 `"xiaomi"`
- `src-tauri/src/bridges/mod.rs:13-19` — Display 实现（"小米遥控器"）
- `src-tauri/src/bridges/mod.rs:83-85` — `BridgeState` 只持有一个字段 `xiaomi: RwLock<DeviceInfo>`；`update_status` / `update_device_info` / `get_info`（101-145 行）全部 `match bridge_type { BridgeType::Xiaomi => ... }`

前端定义：
- `src/types/index.ts:3` — `export type BridgeType = "xiaomi";`
- `src/types/index.ts:13-21` — `DeviceInfo.bridge_type: BridgeType`

端到端消费链：
- IPC 命令全部接收 `bridge_type: String` 参数：`get_device_status`（`src-tauri/src/ipc/commands.rs:60-66`）、`start_bridge`（69-79）、`stop_bridge`（253-282）、`get_config`（286-292）、`save_config`（296-303）、`update_key_mapping`（318-328）
- 字符串 → 枚举解析：`src-tauri/src/ipc/commands.rs:1185-1190` `parse_bridge_type`（只认 `"xiaomi"`，否则报"仅支持 RC003"）；字符串 → 配置文件名：`commands.rs:1192-1197` `bridge_type_to_device`
- 前端 Pinia store 按 `Record<BridgeType, ...>` 键控：`src/stores/bridge.ts:7-16`（devices/loading）、`src/stores/config.ts:9-19`（configs/loadStates/loadErrors），方法 `refreshStatus/startBridge/stopBridge/loadConfig/saveConfig/updateKeyMapping` 均以 `type: BridgeType` 为参数（`stores/bridge.ts:22-62`、`stores/config.ts:23-83`）

**接缝结论：加 G9N9N 需改 3 处枚举本体（mod.rs 枚举+BridgeState 字段、index.ts 类型、parse_bridge_type/bridge_type_to_device 两个 match），store 层 Record 结构天然支持多设备。**

## 2. 设备识别方式

**结论：小米 2 Pro 靠"ATVV GATT 服务 AQS 枚举已配对设备 → VID/PID 硬件 token 匹配 + 蓝牙名兜底 + MAC 提取"，不是广播扫描；配置里的 bluetooth_address 优先级最高。**

- 发现入口：`src-tauri/src/bridges/xiaomi/connect.rs:514-551` `windows_discover_candidates` — 用 ATVV 服务 UUID 做 `GetDeviceSelectorFromUuid`（519-521），`FindAllAsyncAqsFilter` 枚举**已配对**的 Windows 设备接口（523-526），不扫描广播
- 硬件 token（主判据）：`connect.rs:117-118` `XIAOMI_2_PRO_HARDWARE_TOKEN = "dev_vid&012717_pid&32b8"`（VID 0127=小米、PID 32B8=RC003，在接口 ID 中匹配）
- 名字兜底（第二判据）：`connect.rs:122-127` `XIAOMI_2_PRO_NAMES = ["mi rc", "xiaomi bluetooth remote 2 pro", "小米蓝牙语音遥控器", "小米蓝牙遥控器 2 pro"]`，注释明说"漏一个名字就可能选不到设备"
- 候选构造：`connect.rs:323-352` `xiaomi_candidate_from_interface` — hardware_match 或 name_match 任一命中即入选；MAC 从接口 ID 用 `regex_lite_find_mac`（354-377，正则 `[_-]([0-9a-f]{12})`）提取
- 选择优先级：`connect.rs:379-407` `choose_xiaomi_2_pro_candidate` — 配置地址精确匹配 > 唯一候选 > hardware_match 唯一
- 配置地址优先：`connect.rs:469-485` `windows_discover_and_connect` — 配置了地址时先精确匹配，无候选也直接按地址连
- 连接校验：`connect.rs:553+` `windows_open_and_verify` — 打开设备并校验 ATVV 服务存在（713 行"未找到 ATVV 语音服务"报错）
- 旧扫描路径（仅存）：`src-tauri/src/bridges/xiaomi/ble_bridge.rs:118-126` `ScanFilter::default()` 名字过滤 "MI RC" + RSSI -80

**接缝结论：G9N9N 需新增自己的硬件 token / 名字表；若沿用 ATVV AQS 枚举发现，则"按服务发现"这一层可复用，识别层需按设备型号分支。**

## 3. ATVV 订阅与按键解析

**结论：ATVV 订阅状态在 connect.rs 用两个 AtomicBool 全局管理，订阅实现在 input_session.rs（control 特征 CCCD + audio 特征 CCCD + ADPCM 解码送 VB-CABLE）；按键解析有两条路径——GATT HID 报告（input_session.rs）与 HID Tap IOCTL（hid_report_tap.rs），最终都收敛到 `XiaomiButton::from_hid_usage` → button_id 字符串 → 发 `xiaomi-key` 事件 + 执行映射注入。**

ATVV UUID 与订阅状态：
- `connect.rs:111-115` — `VOICE_SERVICE_UUID = ab5e0001-5a21-4f05-bc7d-af01f617b664`，TX=ab5e0002、AUDIO=ab5e0003、CONTROL=ab5e0004
- `connect.rs:15-52` — `ATVV_SUBSCRIBED` / `ATVV_AUDIO_SUBSCRIBED` 两个 AtomicBool + `mark_atvv_subscribed` / `mark_atvv_audio_subscribed` / `wait_atvv_subscribed` 等函数
- 订阅流程：`input_session.rs:340-419` 重试循环 → `subscribe_atvv_from_interface`（1158）→ `subscribe_atvv_service`（1380）；control 特征 CCCD 订阅在约 1533 行，audio 特征在 1535-1584 行（订阅后 `mark_atvv_audio_subscribed(true)`）；audio 数据 → `adpcm_decoder.rs`（IMA/DVI ADPCM 16kHz 4-bit）→ VB-CABLE
- 修复入口：`commands.rs:1004` `repair_xiaomi_atvv`、`commands.rs:1089+` `run_atvv_repair_pipeline`；自动重连上限 `commands.rs:126` `ATVV_AUTO_RECONNECT_MAX = 3`

ATVV 控制报告解析（语音键）：
- `input_session.rs:1661-1709` `handle_atvv_control` — 按 `payload[0]` 分发：`0x08` → 向 TX 写 `[0x0C, 0x00]` 发起 MIC_OPEN（1672-1678）；`0x04` → `on_voice_remote_press`（1292，按下开始录音）；`0x00` → `on_voice_remote_release`（1347，松开结束）；`0x0A` → AUDIO_SYNC（1688-1696）；`0x0B` → CAPS frame_size（1697-1706）
- 订阅回调：`input_session.rs:1490-1509` TypedEventHandler 收到 GattValueChanged → 读 buffer → `handle_atvv_control`

按键解析（两条路径）：
- 路径 A（GATT HID 报告）：`input_session.rs:82` `parse_hid_usages` 解析 HID usage 集合；`input_session.rs:1790-1831` `handle_hid_payload` 做按下/抬起差分 → `XiaomiButton::from_hid_usage(usage)`（0xE9/0xEA/0xE2 有专门分支）
- 路径 B（HID Tap IOCTL）：`hid_report_tap.rs:482-531` `handle_ioctl` — `decode_rc003_ioctl_output` 解码 IOCTL 输出 → `payload_usages` → 差分 → 同样的 `from_hid_usage`；`pre_arm_direct_signals`（535-551）提前建 direct_signal 标记
- 按键枚举与语义 id：`ble_bridge.rs:26-42` `XiaomiButton` 枚举、`46-63` `from_hid_usage`（usage → 枚举，含 Windows 会丢的 0xF1 返回键）、`67-85` `to_button_id`（→ "power"/"mic"/"up"/…/"tv" 语义字符串）
- 事件发出与动作执行：`key_log.rs:70-85` `emit_key_phase` 发 `xiaomi-key` 事件（button_id/label/phase），`emit_key_and_map` 同时调 `key_mapping::on_remote_button`（84-85）读 `xiaomi.json` 的 button_bindings 执行注入

**接缝结论：G9N9N 若 ATVV 服务 UUID 相同（S3 待真机确认），订阅骨架可复用；按键 usage 表需按 G9N9N 的 HID report 另建枚举；`xiaomi-key` 事件名与 payload 结构是前端唯一消费点。**

## 4. 设置是否按设备持久化

**结论：是——每个设备一个 `{device}.json`（%APPDATA%\RemoteBridgeHub\），DeviceConfig 结构含 button_bindings/button_aliases/voice_hotkey/bluetooth_address 等；全局设置单独存 settings.json。当前只有 xiaomi.json 一种。**

- 配置目录与文件：`src-tauri/src/config/manager.rs:3-5` 注释（%APPDATA%\RemoteBridgeHub\，xiaomi.json + settings.json）；`manager.rs:199-201` `device_config_path` → `{device}.json`；`manager.rs:204-206` `settings_path` → settings.json
- DeviceConfig 结构：`manager.rs:67-104` — button_aliases（HashMap）、button_bindings（HashMap<String, KeyAction>）、voice_hotkey、trigger_mode、voice_release_behavior、bluetooth_address（注释"仅小米"）、gain_db、gain_auto、retry_delay、voice_shortcut_enabled、tv_action_ready_delay、special_key_hook_enabled、hid_report_tap_enabled
- 读写：`manager.rs:249-258` `get_device_config`（内存缓存 device_cache，key 是设备名字符串）；`manager.rs:289-325` `save_device_config`（tmp 文件 + rename 原子写）
- 设备默认值分支：`manager.rs:356-376` `default_config_for` — `"xiaomi"` 有专门默认按键绑定，其它走 `DeviceConfig::new()`；`manager.rs:266-286` `merge_xiaomi_defaults` 加载时补齐缺失默认项（不覆盖用户已有）
- KeyAction 枚举：`manager.rs:20-33`（SingleKey/ComboKey/TextInput/LaunchApp/None，serde tag="type"）
- 前端镜像类型：`src/types/index.ts:38-52` DeviceConfig、`:23-26` KeyAction、`:54-60` GlobalSettings
- 小米专属逻辑按 `device == "xiaomi"` 硬编码：`manager.rs:226-228`（加载合并）、`291-297`（保存归一化）、`315-321`（增益下发）

**接缝结论：文件层已按设备隔离（`{device}.json`），加 g9n9n.json 零改动；需要扩的是 `default_config_for` / `merge_*` / `save_*` 里的 `device == "xiaomi"` 分支。**

## 5. 前端是否存在设备切换 UI

**结论：不存在。路由只有 /xiaomi 与 /settings 两个页面，XiaomiSettings.vue 里 `const type = "xiaomi" as const` 硬编码，SideNav 直接读 `bridge.devices.xiaomi`，没有任何设备选择器/切换组件。**

- 路由：`src/router/index.ts:5-23` — `/` 重定向 `/xiaomi`，仅 `/xiaomi`（XiaomiSettings）与 `/settings`（GlobalSettings）两条路由
- 设置页硬编码：`src/views/XiaomiSettings.vue:20` — `const type = "xiaomi" as const`；22-25 行 computed 全部按该 type 取 store 数据；启动/停止/修复全部直调 `"xiaomi"`（573-577、1356、1381、1478 等）
- 侧栏：`src/components/SideNav.vue:25-27` — `bridge.devices.xiaomi.status` / `.battery_level` 硬编码；`:65-70` 轮询 `refreshStatus("xiaomi")`；CSS 类名 `single-device-label`（239 行）表明设计上就是单设备
- 遥控器示意图：`src/components/RemoteHotspot.vue` — CSS/SVG 手绘小米遥控器，按键用 `data-key-id` 标记（35-310 行：power/mic/ok/up/left/right/down/back/home/menu/volume_up/volume_down/tv），`:366` 品牌字 "xiaomi"
- store 层反而是多设备就绪的：`Record<BridgeType, DeviceInfo>`（`stores/bridge.ts:7`）、`Record<BridgeType, DeviceConfig|null>`（`stores/config.ts:9`）

**接缝结论：加 G9N9N 需要新增路由页或设备选择器（目前完全没有）；store 按 BridgeType 键控的结构已就绪，XiaomiSettings.vue 的 type 常量是唯一硬编码点。**

## 6. 窗口高度适配

**结论：窗口高度完全由内容自动贴合（480–900px 钳制），无任何按设备调整高度的逻辑；换更高遥控器示意图时只要内容不超 900 主区滚动即可。**

- 核心函数：`src/App.vue:182-216` `fitWindowHeightToContent` — 最大化时跳过；量自然内容高 `measureNaturalContentHeight`（158-180，临时取消 flex 撑满量 main 高度）；`maxH = 900`，`height = Math.min(900, Math.max(contentH + 4, 480))`（207-208）；与当前差 ≤4px 不动作，避免抖动
- 调度：`src/App.vue:218-225` `scheduleFitWindowHeight` — 立即执行 + 300/800/1500/3000/5000ms 五次重试；`App.vue:227-239` onMounted 里"先贴高再显示"（避免启动露黑边）
- 窗口配置：`src-tauri/tauri.conf.json:17-23` — height 520、minHeight 480、maxHeight 900
- 内容区滚动兜底：`src/components/KeyMappingStage.vue:964` 侧列 `max-height: var(--col-max, 480px)` 内部滚动；映射网格 `224px auto 224px`、max-width 720px

**接缝结论：R5（一屏看全）已由自动贴高解决，G9N9N 示意图按同样逻辑做即可，无需新增高度逻辑。**

## 附：相关既有文档

- `docs/g9n9n-support-requirements.md` — 已有的需求整理（R1-R9 要求、S1-S5 待确认、现状接缝表、验收标准），其中"桥接类型只有小米一种"等事实与本报告一致
