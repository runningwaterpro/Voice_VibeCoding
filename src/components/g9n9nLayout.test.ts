import { describe, expect, it } from "vitest";
import { G9N9N_KEY_IDS, G9N9N_LAYOUT } from "./g9n9nLayout";
import type { RemoteKeyKind, RemoteLayout } from "./remoteSchematic";

/** 真实 Google Chromecast 遥控器只有 8 个非 D-pad 按钮 */
const REQUIRED_IDS = [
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

/** 各 kind 复用的小米样式类尺寸（well 尺寸，含井壁） */
const KIND_SIZE: Record<RemoteKeyKind, { w: number; h: number }> = {
  "cap-sm": { w: 32, h: 32 },
  "cap-md": { w: 40, h: 40 },
  dpad: { w: 116, h: 116 },
  vol: { w: 40, h: 88 },
};

function keyIds(layout: RemoteLayout): string[] {
  return layout.keys.map((k) => k.id);
}

describe("G9N9N 布局清单", () => {
  it("按键集合与真实遥控器一致", () => {
    expect(keyIds(G9N9N_LAYOUT).sort()).toEqual([...REQUIRED_IDS].sort());
    expect(G9N9N_KEY_IDS).toEqual([...REQUIRED_IDS]);
  });

  it("buttonId 唯一且数量与真实遥控器一致", () => {
    const ids = keyIds(G9N9N_LAYOUT);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids.length).toBe(14); // 8 非 D-pad + 5 D-pad 方向 + ok
  });

  it("画布尺寸合理", () => {
    expect(G9N9N_LAYOUT.width).toBeGreaterThan(0);
    expect(G9N9N_LAYOUT.height).toBeGreaterThan(G9N9N_LAYOUT.width);
  });

  it("每个按键坐标在画布范围内", () => {
    for (const k of G9N9N_LAYOUT.keys) {
      const size = KIND_SIZE[k.kind];
      expect(k.x).toBeGreaterThanOrEqual(0);
      expect(k.y).toBeGreaterThanOrEqual(0);
      expect(k.x + size.w).toBeLessThanOrEqual(G9N9N_LAYOUT.width);
      expect(k.y + size.h).toBeLessThanOrEqual(G9N9N_LAYOUT.height);
    }
  });

  it("D-pad 五个方向共享同一坐标", () => {
    const dpad = G9N9N_LAYOUT.keys.filter((k) => k.kind === "dpad");
    expect(dpad).toHaveLength(5);
    const first = dpad[0];
    for (const k of dpad) {
      expect(k.x).toBe(first.x);
      expect(k.y).toBe(first.y);
    }
  });

  it("音量条两个半键共享同一坐标", () => {
    const vols = G9N9N_LAYOUT.keys.filter((k) => k.kind === "vol");
    expect(vols).toHaveLength(2);
    expect(vols[0].x).toBe(vols[1].x);
    expect(vols[0].y).toBe(vols[1].y);
  });
});
