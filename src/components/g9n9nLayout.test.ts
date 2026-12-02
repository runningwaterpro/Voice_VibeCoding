import { describe, expect, it } from "vitest";
import { G9N9N_KEY_IDS, G9N9N_LAYOUT } from "./g9n9nLayout";
import type { RemoteKeyKind, RemoteLayout } from "./remoteSchematic";

/** 票 T5 要求的按键清单（逐字来自票面） */
const REQUIRED_IDS = [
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
  it("按键集合与票面条目一致", () => {
    expect(keyIds(G9N9N_LAYOUT).sort()).toEqual([...REQUIRED_IDS].sort());
    expect(G9N9N_KEY_IDS).toEqual([...REQUIRED_IDS]);
  });

  it("buttonId 唯一且数量与票面条目一致", () => {
    const ids = keyIds(G9N9N_LAYOUT);
    expect(ids).toHaveLength(REQUIRED_IDS.length);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("每个按键有非空 label、合法 kind 与图标（dpad 方向/确定除外）", () => {
    for (const k of G9N9N_LAYOUT.keys) {
      expect(k.label.trim().length).toBeGreaterThan(0);
      expect(KIND_SIZE[k.kind]).toBeDefined();
      const isDpad = k.kind === "dpad";
      if (isDpad) {
        expect(k.icon).toBeUndefined();
      } else {
        expect(k.icon).toBeDefined();
        expect(k.icon!.length).toBeGreaterThan(0);
      }
    }
  });

  it("所有按键坐标都在画布范围内", () => {
    for (const k of G9N9N_LAYOUT.keys) {
      const size = KIND_SIZE[k.kind];
      expect(k.x).toBeGreaterThanOrEqual(0);
      expect(k.y).toBeGreaterThanOrEqual(0);
      expect(k.x + size.w).toBeLessThanOrEqual(G9N9N_LAYOUT.width);
      expect(k.y + size.h).toBeLessThanOrEqual(G9N9N_LAYOUT.height);
    }
  });

  it("十字键五键共用一个十字组定位", () => {
    const dpads = G9N9N_LAYOUT.keys.filter((k) => k.kind === "dpad");
    expect(dpads.map((k) => k.id).sort()).toEqual(["down", "left", "ok", "right", "up"]);
    const origins = new Set(dpads.map((k) => `${k.x},${k.y}`));
    expect(origins.size).toBe(1);
  });

  it("音量±成对出现在同一个音量组", () => {
    const vols = G9N9N_LAYOUT.keys.filter((k) => k.kind === "vol");
    expect(vols.map((k) => k.id).sort()).toEqual(["volume_down", "volume_up"]);
    const origins = new Set(vols.map((k) => `${k.x},${k.y}`));
    expect(origins.size).toBe(1);
  });

  it("独立按键之间不重叠（音量±共用一组、十字五键共用一组除外）", () => {
    const caps = G9N9N_LAYOUT.keys.filter((k) => k.kind !== "dpad" && k.kind !== "vol");
    for (let i = 0; i < caps.length; i++) {
      for (let j = i + 1; j < caps.length; j++) {
        const a = caps[i];
        const b = caps[j];
        const overlap =
          a.x < b.x + KIND_SIZE[a.kind].w &&
          b.x < a.x + KIND_SIZE[a.kind].w &&
          a.y < b.y + KIND_SIZE[a.kind].h &&
          b.y < a.y + KIND_SIZE[a.kind].h;
        expect(overlap).toBe(false);
      }
    }
  });
});
