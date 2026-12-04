/**
 * G9N9N 遥控器示意布局清单。
 *
 * 坐标按 Google Chromecast 语音遥控器实物比例（画布 180×380）：
 * - 顶部：电源 / 语音（两个小圆键并排）
 * - 中部左：大十字键（上/下/左/右/确定）
 * - 中部右：音量条（垂直，与十字键并排）
 * - 十字下方：播放/暂停、静音（两个中圆键并排）
 * - 再下方：菜单/主页/返回（三连小圆键）
 * - 底部：YouTube/Netflix/信号源（三连小圆键）
 */
import type { RemoteLayout } from "./remoteSchematic";

export const G9N9N_KEY_IDS = [
  "power",
  "mic",
  "play_pause",
  "up",
  "down",
  "left",
  "right",
  "ok",
  "mute",
  "menu",
  "home",
  "back",
  "volume_up",
  "volume_down",
  "youtube",
  "netflix",
  "input",
  "custom",
] as const;

export const G9N9N_LAYOUT: RemoteLayout = {
  label: "G9N9N",
  width: 180,
  height: 380,
  keys: [
    { id: "power", label: "电源", kind: "cap-sm", x: 20, y: 14, icon: ["M12 4v7", "M7.35 6.8a6.65 6.65 0 1 0 9.3 0"] },
    { id: "mic", label: "语音", kind: "cap-sm", x: 128, y: 14, icon: ["M9.4 4.5h5.2v8.6H9.4z", "M7.4 12.4a4.6 4.6 0 0 0 9.2 0"] },
    { id: "up", label: "上", kind: "dpad", x: 14, y: 56 },
    { id: "down", label: "下", kind: "dpad", x: 14, y: 56 },
    { id: "left", label: "左", kind: "dpad", x: 14, y: 56 },
    { id: "right", label: "右", kind: "dpad", x: 14, y: 56 },
    { id: "ok", label: "确定", kind: "dpad", x: 14, y: 56 },
    { id: "volume_up", label: "音量+", kind: "vol", x: 138, y: 70, icon: ["M12 7.5v9M7.5 12h9"] },
    { id: "volume_down", label: "音量-", kind: "vol", x: 138, y: 70, icon: ["M7.5 12h9"] },
    { id: "play_pause", label: "播放/暂停", kind: "cap-md", x: 20, y: 190, icon: ["M7.5 5.5v13l10-6.5z", "M15.5 5.5h2.2v13h-2.2z", "M19 5.5h2.2v13H19z"] },
    { id: "mute", label: "静音", kind: "cap-md", x: 110, y: 190, icon: ["M4 9.5v5h3.5l4.5 4v-13l-4.5 4z", "M16.5 9.5l5 5M21.5 9.5l-5 5"] },
    { id: "menu", label: "菜单", kind: "cap-sm", x: 20, y: 244, icon: ["M7 8.2h10M7 12h10M7 15.8h10"] },
    { id: "home", label: "主页", kind: "cap-sm", x: 74, y: 244, icon: ["M5.2 11.4 12 5.6l6.8 5.8", "M7.4 10.5V17.6h9.2V10.5"] },
    { id: "back", label: "返回", kind: "cap-sm", x: 128, y: 244, icon: ["M14.2 7 9.2 12l5 5"] },
    { id: "youtube", label: "YouTube", kind: "cap-sm", x: 20, y: 296, icon: ["M4 6.5a2.8 2.8 0 0 1 2.8-2.8h10.4A2.8 2.8 0 0 1 20 6.5v11a2.8 2.8 0 0 1-2.8 2.8H6.8A2.8 2.8 0 0 1 4 17.5z", "M10 9.5v5l4.5-2.5z"] },
    { id: "netflix", label: "Netflix", kind: "cap-sm", x: 74, y: 296, icon: ["M4 6.5a2.8 2.8 0 0 1 2.8-2.8h10.4A2.8 2.8 0 0 1 20 6.5v11a2.8 2.8 0 0 1-2.8 2.8H6.8A2.8 2.8 0 0 1 4 17.5z", "M10.5 9.5v5.5M10.5 9.5l5.5 5.5M16 9.5v5.5"] },
    { id: "input", label: "信号源", kind: "cap-sm", x: 128, y: 296, icon: ["M4 7h16v10H4z", "M8.5 10v4l3.5-2z"] },
    { id: "custom", label: "自定义", kind: "cap-sm", x: 74, y: 340, icon: ["M12 6.5l1.4 3 3 1.4-3 1.4L12 16.3l-1.4-3-3-1.4 3-1.4z"] },
  ],
};
