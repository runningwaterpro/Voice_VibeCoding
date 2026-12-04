/**
 * G9N9N 遥控器示意布局清单。
 *
 * 坐标按 Google Chromecast 语音遥控器实物比例（画布 165×360）：
 * - 顶部：电源 / 语音（两个小圆键并排）
 * - 中部左：大十字键（上/下/左/右/确定）
 * - 中部右：音量条（垂直，与十字键并排）
 * - 十字下方：静音
 * - 再下方：主页/返回（两连小圆键）
 * - 底部：YouTube/Netflix（两连小圆键）
 *
 * 真实遥控器只有 8 个非 D-pad 按钮：电源、语音、音量条、静音、主页、返回、YouTube、Netflix。
 */
import type { RemoteLayout } from "./remoteSchematic";

export const G9N9N_KEY_IDS = [
  "power",
  "mic",
  "up",
  "down",
  "left",
  "right",
  "ok",
  "mute",
  "home",
  "back",
  "volume_up",
  "volume_down",
  "youtube",
  "netflix",
] as const;

export const G9N9N_LAYOUT: RemoteLayout = {
  label: "G9N9N",
  width: 165,
  height: 360,
  keys: [
    { id: "power", label: "电源", kind: "cap-sm", x: 18, y: 12, icon: ["M12 4v7", "M7.35 6.8a6.65 6.65 0 1 0 9.3 0"] },
    { id: "mic", label: "语音", kind: "cap-sm", x: 115, y: 12, icon: ["M9.4 4.5h5.2v8.6H9.4z", "M7.4 12.4a4.6 4.6 0 0 0 9.2 0"] },
    { id: "up", label: "上", kind: "dpad", x: 12, y: 52 },
    { id: "down", label: "下", kind: "dpad", x: 12, y: 52 },
    { id: "left", label: "左", kind: "dpad", x: 12, y: 52 },
    { id: "right", label: "右", kind: "dpad", x: 12, y: 52 },
    { id: "ok", label: "确定", kind: "dpad", x: 12, y: 52 },
    { id: "volume_up", label: "音量+", kind: "vol", x: 125, y: 66, icon: ["M12 7.5v9M7.5 12h9"] },
    { id: "volume_down", label: "音量-", kind: "vol", x: 125, y: 66, icon: ["M7.5 12h9"] },
    { id: "mute", label: "静音", kind: "cap-md", x: 18, y: 190, icon: ["M4 9.5v5h3.5l4.5 4v-13l-4.5 4z", "M16.5 9.5l5 5M21.5 9.5l-5 5"] },
    { id: "home", label: "主页", kind: "cap-sm", x: 20, y: 244, icon: ["M5.2 11.4 12 5.6l6.8 5.8", "M7.4 10.5V17.6h9.2V10.5"] },
    { id: "back", label: "返回", kind: "cap-sm", x: 114, y: 244, icon: ["M14.2 7 9.2 12l5 5"] },
    { id: "youtube", label: "YouTube", kind: "cap-sm", x: 20, y: 296, icon: ["M4 6.5a2.8 2.8 0 0 1 2.8-2.8h10.4A2.8 2.8 0 0 1 20 6.5v11a2.8 2.8 0 0 1-2.8 2.8H6.8A2.8 2.8 0 0 1 4 17.5z", "M10 9.5v5l4.5-2.5z"] },
    { id: "netflix", label: "Netflix", kind: "cap-sm", x: 114, y: 296, icon: ["M4 6.5a2.8 2.8 0 0 1 2.8-2.8h10.4A2.8 2.8 0 0 1 20 6.5v11a2.8 2.8 0 0 1-2.8 2.8H6.8A2.8 2.8 0 0 1 4 17.5z", "M10.5 9.5v5.5M10.5 9.5l5.5 5.5M16 9.5v5.5"] },
  ],
};
