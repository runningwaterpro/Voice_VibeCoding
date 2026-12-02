<script setup lang="ts">
/**
 * 通用遥控器示意渲染器：由布局清单（RemoteLayout）驱动，
 * 复用小米 RemoteHotspot 的样式类与动效（key-cap / dpad / vol-rocker），
 * 零新视觉模式。按键以 data-key-id 标记，与 KeyMappingStage 的取键方式一致。
 */
import { computed, ref } from "vue";
import type { RemoteKeySpec, RemoteLayout } from "./remoteSchematic";

const props = defineProps<{
  layout: RemoteLayout;
  selectedId?: string | null;
  hoverId?: string | null;
}>();

const emit = defineEmits<{
  select: [buttonId: string];
  hover: [buttonId: string | null];
}>();

const rootRef = ref<HTMLElement | null>(null);

function keyEl(id: string): HTMLElement | null {
  return (
    rootRef.value?.querySelector(`[data-key-id="${id}"]`) as HTMLElement | null
  );
}

defineExpose({ keyEl, rootRef });

/** 独立定位的圆键（well + key-cap） */
const capKeys = computed(() =>
  props.layout.keys.filter((k) => k.kind === "cap-sm" || k.kind === "cap-md")
);

/** 十字组：五键共用一个定位 */
const dpadKey = computed(() => props.layout.keys.find((k) => k.kind === "dpad") || null);
const dpadIds = computed(() =>
  props.layout.keys.filter((k) => k.kind === "dpad").map((k) => k.id)
);
const dpadDirIds = computed(() =>
  (["up", "down", "left", "right"] as const).filter((id) => dpadIds.value.includes(id))
);

/** 音量组：volume_up / volume_down 共用定位 */
const volKey = computed(
  () => props.layout.keys.find((k) => k.kind === "vol") || null
);
const volKeys = computed(() => props.layout.keys.filter((k) => k.kind === "vol"));

const schemStyle = computed(() => ({
  "--schem-w": `${props.layout.width}px`,
  "--schem-h": `${props.layout.height}px`,
} as Record<string, string>));

function posStyle(k: RemoteKeySpec): Record<string, string> {
  return { left: `${k.x}px`, top: `${k.y}px` };
}

function labelOf(id: string): string {
  return props.layout.keys.find((k) => k.id === id)?.label || id;
}

function classes(k: RemoteKeySpec): Record<string, boolean> {
  return {
    [k.kind === "cap-md" ? "key-cap key-cap-md" : "key-cap key-cap-sm"]: true,
    active: props.selectedId === k.id,
    hover: props.hoverId === k.id,
  };
}
</script>

<template>
  <div
    ref="rootRef"
    class="remote-schematic"
    :style="schemStyle"
    :aria-label="`遥控器示意${layout.label ? `（${layout.label}）` : ''}`"
  >
    <!-- 圆键：well + key-cap（小米同构） -->
    <div
      v-for="k in capKeys"
      :key="k.id"
      class="well schem-pos"
      :class="k.kind === 'cap-md' ? 'well-md' : 'well-sm'"
      :style="posStyle(k)"
    >
      <button
        type="button"
        :class="classes(k)"
        :data-key-id="k.id"
        :aria-label="k.label"
        @mouseenter="emit('hover', k.id)"
        @mouseleave="emit('hover', null)"
        @click="emit('select', k.id)"
      >
        <svg class="key-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path
            v-for="d in k.icon || []"
            :key="d"
            :d="d"
            fill="none"
            stroke="currentColor"
            stroke-width="1.55"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </button>
    </div>

    <!-- 十字组：well-dpad + dpad（小米同构） -->
    <div
      v-if="dpadKey"
      class="well well-dpad schem-pos"
      :style="posStyle(dpadKey)"
    >
      <div class="dpad">
        <button
          v-if="dpadIds.includes('ok')"
          type="button"
          class="key-ok"
          :class="{ active: selectedId === 'ok', hover: hoverId === 'ok' }"
          data-key-id="ok"
          :aria-label="labelOf('ok')"
          @mouseenter="emit('hover', 'ok')"
          @mouseleave="emit('hover', null)"
          @click="emit('select', 'ok')"
        />
        <button
          v-for="dir in dpadDirIds"
          :key="dir"
          type="button"
          class="dpad-dir"
          :class="[
            `dpad-${dir}`,
            { active: selectedId === dir, hover: hoverId === dir },
          ]"
          :data-key-id="dir"
          :aria-label="labelOf(dir)"
          @mouseenter="emit('hover', dir)"
          @mouseleave="emit('hover', null)"
          @click="emit('select', dir)"
        >
          <span class="dpad-dot" />
        </button>
      </div>
    </div>

    <!-- 音量组：well-vol + vol-rocker（小米同构） -->
    <div
      v-if="volKey"
      class="well well-vol schem-pos"
      :style="posStyle(volKey)"
    >
      <div class="vol-rocker" role="group" aria-label="音量">
        <button
          v-for="k in volKeys"
          :key="k.id"
          type="button"
          class="vol-half"
          :class="{ active: selectedId === k.id, hover: hoverId === k.id }"
          :data-key-id="k.id"
          :aria-label="k.label"
          @mouseenter="emit('hover', k.id)"
          @mouseleave="emit('hover', null)"
          @click="emit('select', k.id)"
        >
          <span class="vol-hit">
            <svg class="key-icon key-icon-vol" viewBox="0 0 24 24" aria-hidden="true">
              <path
                v-for="d in k.icon || []"
                :key="d"
                :d="d"
                fill="none"
                stroke="currentColor"
                stroke-width="1.6"
                stroke-linecap="round"
              />
            </svg>
          </span>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.remote-schematic {
  --body-hi: #f6f7f9;
  --body-mid: #eef0f3;
  --body-lo: #e4e7ec;
  --well: #9aa0a8;
  --key: #1c1d1f;
  --key-hi: #2a2b2e;
  --ink: #d7dbe0;
  /* 尺寸由布局清单驱动（--schem-w / --schem-h） */
  position: relative;
  width: var(--schem-w, 130px);
  height: var(--schem-h, 260px);
  user-select: none;
  border-radius: 14px;
  border: 1px solid #c5cad1;
  background:
    linear-gradient(90deg, rgba(0, 0, 0, 0.03) 0%, transparent 14%, transparent 86%, rgba(0, 0, 0, 0.03) 100%),
    linear-gradient(180deg, var(--body-hi) 0%, var(--body-mid) 42%, var(--body-lo) 100%);
  box-shadow: none;
}

/* 清单坐标定位 */
.schem-pos {
  position: absolute;
}

.well {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border-radius: 999px;
  background: transparent;
  box-shadow: none;
}

.well-sm {
  width: 32px;
  height: 32px;
  padding: 0;
}

.well-md {
  width: 40px;
  height: 40px;
  padding: 0;
}

.well-vol {
  width: 40px;
  height: 88px;
  padding: 0;
  border-radius: 20px;
}

.well-dpad {
  width: 116px;
  height: 116px;
  padding: 0;
  border-radius: 50%;
}

.key-icon {
  width: 18px;
  height: 18px;
  display: block;
  pointer-events: none;
}

.key-icon-vol {
  width: 20px;
  height: 20px;
}

/* 一般圆键：扁平实色，无外圈虚边 */
.key-cap {
  width: 100%;
  height: 100%;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: #1c1d1f;
  color: var(--ink);
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  box-shadow: none;
  transition: background 0.15s, box-shadow 0.15s, color 0.15s, border-color 0.15s;
}

/* 电源 / 语音：无阴影，只用深灰圆边框 */
.key-cap-sm {
  background: #f0f2f5;
  color: #1a1b1d;
  border: 1px solid #5c6370;
  box-shadow: none;
}

/* 返回/主页/菜单/TV：与音量±同构的 34px 圆透镜，四周留深色 well */
.key-cap-md {
  width: 34px;
  height: 34px;
}

/* 选中 / 悬停：深键面 + 半透明青绿罩（与音量±同构，不整底替换） */
.key-cap:hover,
.key-cap.hover,
.key-cap.active,
.dpad-dir:hover,
.dpad-dir.hover,
.dpad-dir.active,
.key-ok:hover,
.key-ok.hover,
.key-ok.active {
  color: #e8faf6;
  background: linear-gradient(rgba(77, 182, 164, 0.48), rgba(77, 182, 164, 0.48)), #1c1d1f;
  box-shadow: inset 0 0 0 1.5px rgba(153, 230, 218, 0.95);
}

.key-cap-sm:hover,
.key-cap-sm.hover,
.key-cap-sm.active {
  color: #e8faf6;
  border-color: rgba(153, 230, 218, 0.95);
  background: linear-gradient(rgba(77, 182, 164, 0.48), rgba(77, 182, 164, 0.48)), #1c1d1f;
  box-shadow: inset 0 0 0 1.5px rgba(153, 230, 218, 0.95);
}

/* 方向大环：扁平实色 */
.dpad {
  position: relative;
  width: 100%;
  height: 100%;
  border-radius: 50%;
  background: #1c1d1f;
  box-shadow: none;
  overflow: hidden;
}

.dpad-dir {
  position: absolute;
  z-index: 2;
  border: none;
  background: transparent;
  color: #c9ced4;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0;
  border-radius: 999px;
  transition: background 0.15s, color 0.15s, box-shadow 0.15s;
}

.dpad-dot {
  width: 3px;
  height: 3px;
  border-radius: 50%;
  background: currentColor;
  box-shadow: none;
  opacity: 0.85;
}

/* 确定键：与方向环同色分割，仅等宽细线 */
.key-ok {
  position: absolute;
  left: 50%;
  top: 50%;
  z-index: 1;
  transform: translate(-50%, -50%);
  width: 44px;
  height: 44px;
  border-radius: 50%;
  border: none;
  padding: 0;
  cursor: pointer;
  background: #242628;
  box-shadow: 0 0 0 1px #0f1011;
  transition: background 0.15s, box-shadow 0.15s, color 0.15s;
}

.key-ok:hover,
.key-ok.hover,
.key-ok.active {
  transform: translate(-50%, -50%);
}

.dpad-up {
  left: 50%;
  top: 2px;
  transform: translateX(-50%);
  width: 46px;
  height: 28px;
}
.dpad-up.active,
.dpad-up.hover {
  transform: translateX(-50%);
}

.dpad-down {
  left: 50%;
  bottom: 2px;
  transform: translateX(-50%);
  width: 46px;
  height: 28px;
}
.dpad-down.active,
.dpad-down.hover {
  transform: translateX(-50%);
}

.dpad-left {
  left: 2px;
  top: 50%;
  transform: translateY(-50%);
  width: 28px;
  height: 46px;
}
.dpad-left.active,
.dpad-left.hover {
  transform: translateY(-50%);
}

.dpad-right {
  right: 2px;
  top: 50%;
  transform: translateY(-50%);
  width: 28px;
  height: 46px;
}
.dpad-right.active,
.dpad-right.hover {
  transform: translateY(-50%);
}

/* 音量条：扁平实色，无虚边 */
.vol-rocker {
  width: 100%;
  height: 100%;
  border-radius: 18px;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  background: #1c1d1f;
  box-shadow: none;
}

.vol-half {
  flex: 1;
  border: none;
  background: transparent;
  color: var(--ink);
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0;
}

.vol-half + .vol-half {
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.08);
}

/* 音量 ±：圆形选区，默认无阴影 */
.vol-hit {
  width: 34px;
  height: 34px;
  border-radius: 50%;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  color: inherit;
  box-shadow: none;
  transition: background 0.15s, box-shadow 0.15s, color 0.15s;
}

.vol-half:hover .vol-hit,
.vol-half.hover .vol-hit {
  color: #e8faf6;
  background: rgba(77, 182, 164, 0.48);
  box-shadow: inset 0 0 0 1.5px rgba(153, 230, 218, 0.95);
}

.vol-half.active .vol-hit {
  color: #e8faf6;
  background: rgba(77, 182, 164, 0.48);
  box-shadow: inset 0 0 0 1.5px rgba(153, 230, 218, 0.95);
}

@media (prefers-reduced-motion: reduce) {
  .key-cap,
  .dpad-dir,
  .key-ok,
  .vol-hit {
    transition: none;
  }
}
</style>
