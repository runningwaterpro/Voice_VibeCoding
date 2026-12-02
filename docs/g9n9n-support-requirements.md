# G9N9N（Google Chromecast 语音遥控器）接入需求

> 用途：新会话的执行依据。本文件只描述「在 Voice VibeCoding 中增加 G9N9N 支持」这一件事。
> 状态：需求整理，未开始实现。已核实的技术事实标了文件和行号，其余为待确认项。

## 1. 目标

让 Google Chromecast 语音遥控器 G9N9N 在 Voice VibeCoding 里像小米遥控器 2 Pro 一样日常可用：

- 每个实体键可以映射成键盘快捷键 / 组合键 / 文本 / 启动应用；
- 按住语音键说话，声音经 VB-CABLE 交给输入法转文字；
- 选中 G9N9N 时界面显示 G9N9N 自己的遥控器外观和按键，小米的配置不受影响。

## 2. 已确认的要求

| 编号 | 要求 |
| --- | --- |
| R1 | 在 `D:\dev\rust\Voice_VibeCoding-capture-diag` 内实现，不要动 `D:\dev\remote-buddy-windows` 或其它项目 |
| R2 | 能力对齐小米 2 Pro：按键映射复用现有 `KeyAction`（SingleKey / ComboKey / TextInput / LaunchApp / None），语音键可用 |
| R3 | 语音键沿用现有链路：遥控器麦克风 → ATVV → PCM → VB-CABLE → 输入法；触发方式（按住 / 点击切换）沿用现有设置 |
| R4 | 两套遥控器的界面与按键映射互相独立，切换设备不覆盖对方配置 |
| R5 | 界面必须一屏看全，不能因为 G9N9N 比小米更高而出现"遥控器被截断"或需要用户手动拉大窗口 |
| R6 | 不要增加"最近按键 / 实时报告"这类常驻信息（应用平时最小化在托盘，不看界面；如无必要勿增实体） |
| R7 | 型号识别可能出错（蓝牙名不一定可靠），必须允许用户手动纠正成正确型号 |
| R8 | 完成后推送分支跑 CI，**不要合并到 main**，由用户安装后真机验证 |
| R9 | 最小改动，不顺手重构无关模块；不引入新的抽象层除非它确实消除重复 |

## 3. 待确认（实现前先问用户）

- **S1 默认动作**：YouTube / Netflix / 输入源 这三颗键默认绑定什么？建议默认不绑定（显示"未设置"），避免按下去发出用户没预期的按键。当前小米默认值可参考，但不要照抄。
- **S2 型号范围**：是否同时支持 Google TV Streamer（GY3LE）？两者按键集合不同，会多一处布局维护成本。
- **S3 语音通道**：G9N9N 的语音是否与小米共用同一 ATVV 服务（`ab5e0001-5a21-4f05-bc7d-af01f617b664`）需真机确认。若共用，语音侧改动很小；若不共用，需要第二套订阅。
- **S4 识别方式**：只做"设置里手动选型号"，还是"先按蓝牙名自动识别、错了再手动覆盖"？后者体验更好，但需要记住用户的手动选择不被下次扫描覆盖。
- **S5 按键上报缺口**：G9N9N 部分按键只出现在 BthPort ETW 通道、不出现在标准 HID Consumer 报告里。需要先确认本项目现有捕获路径能否拿到全部按键；拿不到时是否接受引入 ETW。

## 4. 现状与接缝（已核实）

| 事实 | 位置 |
| --- | --- |
| 桥接类型只有小米一种：`export type BridgeType = "xiaomi"` | `src/types/index.ts` |
| 按键标识是语义字符串：`power / mic / up / left / ok / right / down / back / volume_up / home / volume_down / menu / tv` | `src/components/KeyMappingStage.vue:43` |
| 物理按键到字符串 id 的映射在一处枚举里（`VolumeUp → "volume_up"` 等） | `src-tauri/src/ble_bridge.rs:70` 附近 |
| 映射配置结构：`button_bindings: Record<buttonId, KeyAction>`，另有 `button_aliases` | `src/types/index.ts` |
| 映射界面是三列网格：`224px auto 224px`，`max-width: 720px`，侧列 `max-height: 480px` 内部滚动 | `src/components/KeyMappingStage.vue:927` |
| 遥控器外观是 CSS/SVG 手绘示意图（不是位图），按键用 `data-key-id` 标记 | `src/components/RemoteHotspot.vue` |
| 窗口高度自动贴合内容：`fitWindowHeightToContent()`，范围 480–900；超过 900 才由主区滚动 | `src/App.vue:182` |
| 语音链路：ATVV GATT `ab5e0001-5a21-4f05-bc7d-af01f617b664` + IMA/DVI ADPCM + VB-CABLE | `src-tauri/src/ble_bridge.rs:3`、`adpcm_decoder.rs` |
| 全部源码中 `G9N9N` / `Chromecast` / `Google` 零命中 | 全仓库 grep |

结论：这是"新增第二个桥接"，不是"改已有界面"。R5 在本项目里已经由窗口自动贴高解决，不需要另做画布自适应；新增一套 G9N9N 示意图时，按同样的贴合逻辑做，高度上限不突破 900 即可。

## 5. 验收标准

1. 配对 G9N9N 后，设备能识别为 G9N9N（或可手动选为 G9N9N），界面切换到 G9N9N 的示意图与按键集合。
2. G9N9N 的每颗实体键都能单独录入/清除/手动组合，录入后按实体键能触发对应动作。
3. 按住语音键说话，输入法收到文字；松开结束（或按现有触发方式切换）。
4. 切回小米设备，原有映射、别名、语音设置完全不变；再切回 G9N9N，配置也不变。
5. 窗口高度在 480–900 区间内，遥控器示意图和按键卡片都不被截断、不需要手动拉大窗口。
6. 小米链路的现有行为（含语音、热键、防冲突）没有回归。

## 6. 明确不做

- 不加"最近按键"或调试用常驻信息（R6）。
- 不改小米链路的既有行为。
- 不做多台遥控器同时映射。
- 不在 `remote-buddy-windows` 里做任何改动（那里的历史改动已全部清理，工作区干净）。

## 7. 交付流程

1. 从 `main` 拉分支（例：`feat/g9n9n`），全程不推送 main。
2. 本地 `npm run build` / Rust 检查通过，现有测试全绿。
3. 推送到 `runningwaterpro/Voice_VibeCoding` 的分支，触发 CI。
4. 由用户安装构建产物做真机验证，验收标准见第 5 节。
