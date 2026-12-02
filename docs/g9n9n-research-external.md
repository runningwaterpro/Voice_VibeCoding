# remote-buddy-windows 调查报告（G9N9N 相关）

调查对象：https://github.com/zfdang/remote-buddy-windows（Remote Buddy Windows 版，36 stars，197 commits，仓库存在且活跃）
调查日期：2026-12-02（只读调查，未改动任何仓库文件）

---

## 1. License（开源协议）

**结论：GPL-3.0-only。**

- README 明确声明"本项目以 GPL-3.0-only 开源发布"，仓库根目录含 `LICENSE` 文件（GPL-3.0 全文）。
- 源码文件头部带 `SPDX-License-Identifier: GPL-3.0-only`（如 `G9N9NProtocol.cs`、`WinRtBluetoothManager.cs`）。
- 对借鉴的含义：
  - **协议事实/常量不受版权保护**：ATVV 报文布局、Consumer Usage 码表、UUID 等属于事实与思想层面，可自由借鉴、重新实现（不受 GPL 传染）。
  - **复制代码受 GPL-3.0 约束**：直接拷贝本项目源码（衍生作品）必须同样以 GPL-3.0 开源并保留版权声明；不能把代码片段并入闭源项目。
- 证据：
  - https://github.com/zfdang/remote-buddy-windows （README"开源许可"节）
  - https://github.com/zfdang/remote-buddy-windows/blob/main/LICENSE
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Core/Protocols/G9N9NProtocol.cs （文件头 SPDX 声明）

## 2. 是否支持 G9N9N（设备名模式）

**结论：支持，且是该项目实测验证最深入的 Chromecast 设备之一。**

- 硬件标识：VID `18D1`、PID `9450`（即 Google Chromecast Voice Remote G9N9N；PnP ID 解出 `18D1:9450:0110`，HID ProductVersion 有 `0x0110`/`0x011B` 两批）。
- 广播名实测为 `Chromecast Remote`；DIS 型号 `A0`、制造商 `Google Inc.`。
- 设备名匹配逻辑（`G9N9NProtocol.IsCandidate`）：把设备名转小写并把 `_`、`-` 替换为空格后，只要包含以下任一子串即视为候选：
  - `chromecast`
  - `g9n9n`
  - `gy3le`（Google TV Streamer 遥控器，同系列）
  - `google tv`
- 真机验证状态：Windows 11 已验证语音与多枚普通键（`0x0029` 句柄 8 字节样机）；其余批次（固件 26.2 / 26.7 / `HID 0x011B`）协议实现并通过单元测试，真机验收待补。
- 证据：
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/device-protocols.md （"RC003（VID 2717、PID 32B8…）与 G9N9N（VID 18D1、PID 9450，名称 Chromecast Remote）已在 Windows 11 上验证"）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Core/Protocols/G9N9NProtocol.cs （`IsCandidate` 实现）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/g9n9n-compatibility.md （GATT 全景实测：广播名 `Chromecast Remote`，DIS/PnP 详情）

## 3. GATT 服务/特征 UUID

**结论：语音走私有 ATVV 服务 `AB5E0001`，按键走标准 HID 服务 `0x1812`。**

ATVV（Android TV Voice）服务组（文档与代码常量一致）：

| 角色 | UUID | 属性 |
| --- | --- | --- |
| 主服务 Service | `AB5E0001-5A21-4F05-BC7D-AF01F617B664` | — |
| 主机写入 Transmit | `AB5E0002-5A21-4F05-BC7D-AF01F617B664` | Write / Write Without Response |
| 音频流上报 Audio | `AB5E0003-5A21-4F05-BC7D-AF01F617B664` | Notify |
| 控制状态 Control | `AB5E0004-5A21-4F05-BC7D-AF01F617B664` | Notify / Indicate |

按键相关标准服务：

| 服务/特征 | UUID | 用途 |
| --- | --- | --- |
| HID over GATT 服务 | `00001812-0000-1000-8000-00805F9B34FB`（`0x1812`） | 普通键 HID 报告所在区间（按句柄范围过滤 ETW 通知） |
| Device Information 服务 | `0x180A` | 读型号/固件/制造商/PnP（`0x2A24/26/27/28/29/50`） |
| Battery 服务 | `0x180F`（`0x2A19`） | 电量通知（被排除在按键解码外） |

ATVV 控制 opcode 常量（ATVV v1.0+）：

| Opcode | 名称 | 方向 |
| --- | --- | --- |
| `0x0A` | GET_CAPABILITIES | 主机→遥控器 |
| `0x0B` | CAPABILITIES_RESP | 遥控器→主机 |
| `0x08` | START_SEARCH（语音键按下通知） | 遥控器→主机 |
| `0x0C` | MIC_OPEN / MIC_REFUSED | 双向 |
| `0x04` | AUDIO_START（含动态 SessionID） | 遥控器→主机 |
| `0x0A` | AUDIO_SYNC（ADPCM 状态校准） | 遥控器→主机 |
| `0x0D` | MIC_CLOSE（带 SessionID） | 主机→遥控器 |
| `0x00` | AUDIO_STOP | 遥控器→主机 |
| `0x0E` | MIC_EXTEND（每 8 秒保活） | 主机→遥控器 |

- 证据：
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/device-protocols.md （第二节完整 ATVV 报文结构）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Platform.Windows/Bluetooth/WinRtBluetoothManager.cs （`HidServiceUuid = 00001812-…`、`ATVVProtocol.ServiceUuid/TransmitUuid/AudioUuid/ControlUuid` 匹配逻辑）

## 4. 按键报文（report）字节位含义

**结论：G9N9N 普通键走 HID over GATT，支持 4 种 ATT 载荷编码（按批次不同），松开报文为全零。**

| 载荷类别 | 长度 | 格式 | 适用批次 |
| --- | --- | --- | --- |
| 8 字节索引 | 8 | `[idx, 0, 0, 0, 0, 0, 0, 0]` | Windows 实测 `0x0029` 样机 |
| 1 字节索引 | 1 | `[idx]`，松开 `00` | `A0 / FW 26.7`、`0x0110 / 26.0` |
| 2 字节索引 | 2 | `[idx1, idx2]`（仅解码首键） | `0x0110 / FW 26.2` |
| Consumer Usage | 2/3 字节 | 小端 16-bit `[lo, hi]`（如 `9E 01` = 0x019E） | `HID 0x011B` |
| 含 Report ID | 3 字节 | 首字节 `0x01`（索引）或 `0x02`（Usage） | 显式带 ID 头 |

索引表（Report 1，idx 1..17；松开 = 全 0）：

| idx | 键 | Consumer Usage（16-bit） |
| --- | --- | --- |
| 01 | 电源 Power | `0x019E` |
| 02 | 播放/暂停 | `0x00CD` |
| 03/04/05/06 | 上/下/左/右 | `0x0042/43/44/45` |
| 07 | 确认 Ok | `0x0041` |
| 08 | 静音 | `0x00E2` |
| 09 | 菜单 | `0x0221` |
| 0A | 主页 Home | `0x0223` |
| 0B | 返回 Back | `0x0224` |
| 0C/0D | 音量加/减 | `0x00E9/0x00EA` |
| 0E/0F | YouTube/Netflix | `0x0077/0x0078` |
| 10 | 自定义 | `0x0079` |
| 11 | 输入源 Input | `0x0089`（也接受 `0x0189`） |

解析防误判细节：2 字节索引强制首字节 `>= 1`，避免把 ATVV `AUDIO_STOP`（`00 02`）误读为播放/暂停；索引值 1..17 与 Consumer Usage 低字节（>= 0x21）数值空间不相交。Windows 上 WinRT 枚举 HID Report 特征返回 `AccessDenied`，实际按键靠 BthPort ETW（Event 402）抓 ATT 通知解码。
- 证据：
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/g9n9n-buttons.md （键码总表）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/g9n9n-compatibility.md （第三节 14 键对照表与 4 类载荷格式）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Core/Protocols/G9N9NProtocol.cs （`TryParseReport/TryParseReport1/TryParseReport2` 解析实现）

## 5. 语音按键的编码/通道

**结论：语音键不是 HID 按键报告，而是独立的 ATVV GATT 控制通道；音频走独立 Notify 特征。**

流程（状态机）：

1. 按下语音键 → 设备在 **Control 特征（AB5E0004）** 发 Notify `0x08` START_SEARCH。
2. 主机回写 **Transmit 特征（AB5E0002）** `0x0C` MIC_OPEN（v1.0+ 带版本/codec 字节）。
3. 设备回 `0x04` AUDIO_START：`[0x04, Interaction, Codec, SessionID]`，**SessionID 动态捕获**，后续关麦/保活必须携带。
4. 音频流：设备经 **Audio 特征（AB5E0003）Notify** 持续上报 4-bit IMA ADPCM（16 kHz，解码为 16-bit 单声道 PCM；`Codec=0x02` 表示 16 kHz）。
5. 主机每 8 秒发 `0x0E` MIC_EXTEND 保活；收到 `0x0A` AUDIO_SYNC 时用其中的 Predictor/StepIndex 重置解码器（BLE 丢包后防白噪声）。
6. 结束：主机发 `0x0D` MIC_CLOSE（带 SessionID）→ 设备回 `0x00` AUDIO_STOP → 排空残余帧。

语音按键模式：默认"智能切换"（SmartToggle），700 ms 区分短按/长按——短按松开触发 AudioStop 后重开麦进入免提，再按一次结束；长按松开直接收尾；设备设置也可选"按住说话"。语音占用按"先行占用"原则在多遥控器间仲裁。
- 证据：
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/device-protocols.md （第二节 opcode 表 + mermaid 状态机；第三节 ADPCM 算法）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/g9n9n-buttons.md （"语音键"节）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Platform.Windows/Bluetooth/WinRtBluetoothManager.cs （`StartVoiceSessionAsync`、`_currentSessionId`、keepalive 定时器、Control/Audio ValueChanged 订阅）

## 6. 语言/技术栈（蓝牙实现方式）

**结论：.NET 10（C# 13）+ WPF，蓝牙用 Windows 原生 WinRT BLE API，按键额外用 BthPort ETW 内核事件。**

| 层 | 技术 |
| --- | --- |
| 运行时/语言 | .NET 10 LTS（C# 13），自包含单文件发布 |
| 界面 | WPF + WPF-UI 4.0.3 |
| 蓝牙 BLE | WinRT BLE API：`Windows.Devices.Bluetooth`（`BluetoothLEDevice`、`BluetoothLEAdvertisementWatcher`）、`Windows.Devices.Bluetooth.GenericAttributeProfile`（GATT 服务/特征读写与 Notify 订阅）——非 Win32 第三方库 |
| 普通键捕获 | 三路：Win32 `RegisterRawInputDevices`（Raw Input）、直接 HID 接口、BthPort ETW Event 402（内核 HCI/L2CAP/ATT 帧，含 1/2/3/8 字节脱敏截断处理）；按蓝牙设备地址/ContainerId 路由 |
| 按键注入 | Win32 `SendInput`（40 字节 x64 对齐结构）做普通键映射 |
| 语音快捷键 | HIDMaestro + usbip-win2 的 USB/IP 虚拟键盘（签名驱动，绕开 `LLKHF_INJECTED` 过滤与 UIPI） |
| 音频 | 纯 C# IMA ADPCM 解码器（含 AUDIO_SYNC 校准）+ NAudio WASAPI Render → VB-CABLE 虚拟麦克风 |
| 构建 | dotnet SDK + GitHub Actions；无原生 C/C++ 蓝牙代码 |

注意：WinRT GATT 只做语音 ATVV 服务；普通 HID 按键因 WinRT 枚举受限而主要依赖 ETW。
- 证据：
  - https://github.com/zfdang/remote-buddy-windows （README"架构与技术栈"表）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/src/RemoteBuddy.Platform.Windows/Bluetooth/WinRtBluetoothManager.cs （using 列表与实现）
  - https://raw.githubusercontent.com/zfdang/remote-buddy-windows/main/docs/windows-ble-input-layers.md （各层信号对照，README 链接）

---

## 附：关键文件索引（raw.githubusercontent.com/zfdang/remote-buddy-windows/main/…）

- `README.md`
- `LICENSE`
- `src/RemoteBuddy.Core/Protocols/G9N9NProtocol.cs`（设备识别 + 按键解码）
- `src/RemoteBuddy.Core/Protocols/XiaomiProtocol.cs`（与 G9N9N 同文件）
- `src/RemoteBuddy.Platform.Windows/Bluetooth/WinRtBluetoothManager.cs`（WinRT GATT + ATVV 状态机）
- `src/RemoteBuddy.Platform.Windows/Input/ChromecastEtwReceiver.cs`（G9N9N ETW 接收器，README 引用）
- `src/RemoteBuddy.Core/Protocols/G9N9NSmartToggleSession.cs`（智能语音键状态机，README 引用）
- `docs/device-protocols.md`、`docs/g9n9n-buttons.md`、`docs/g9n9n-compatibility.md`、`docs/windows-remote-input.md`
