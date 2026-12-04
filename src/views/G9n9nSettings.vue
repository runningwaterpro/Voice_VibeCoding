<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useBridgeStore } from "../stores/bridge";
import { useConfigStore } from "../stores/config";
import KeyMappingStage from "../components/KeyMappingStage.vue";
import { G9N9N_LAYOUT } from "../components/g9n9nLayout";
import type { BridgeType, DeviceConfig } from "../types";

const bridge = useBridgeStore();
const configStore = useConfigStore();
const type: BridgeType = "g9n9n";

const device = computed(() => bridge.devices[type]);
const config = computed(() => configStore.configs[type]);
const configLoadState = computed(() => configStore.loadStates[type]);

// G9N9N 按键分组（数据驱动传给 KeyMappingStage，与小米清单同结构）
const LEFT_KEYS = [
  "power",
  "up",
  "left",
  "ok",
  "back",
  "home",
  "mute",
];
const RIGHT_KEYS = [
  "mic",
  "right",
  "down",
  "volume_up",
  "volume_down",
  "youtube",
  "netflix",
];

// 实体键脉冲：T3 复用小米发射管道（xiaomi-key 事件），与小米页同款同步高亮
const pressPulse = ref<{ id: string; seq: number; phase: "down" | "up" } | null>(null);
let pressSeq = 0;
let unlistenKey: UnlistenFn | null = null;

onMounted(() => {
  void bridge.refreshStatus(type);
  void configStore.loadConfig(type);
  listen<{ buttonId?: string; phase?: string }>("xiaomi-key", (event) => {
    const id = event.payload.buttonId;
    if (!id) return;
    pressPulse.value = {
      id,
      seq: ++pressSeq,
      phase: event.payload.phase === "up" ? "up" : "down",
    };
  })
    .then((fn) => {
      unlistenKey = fn;
    })
    .catch((e) => console.warn("listen xiaomi-key failed:", e));
});

onUnmounted(() => {
  unlistenKey?.();
  if (gainToastTimer) clearTimeout(gainToastTimer);
});

async function saveG9n9nConfig(cfg: DeviceConfig): Promise<boolean> {
  return configStore.saveConfig(type, cfg);
}

function retryLoadConfig() {
  void configStore.loadConfig(type);
}

// 电量显示
const batteryLevel = computed(() => device.value.battery_level);
const batteryText = computed(() =>
  batteryLevel.value == null ? "—" : `${Math.round(batteryLevel.value)}%`,
);

// 增益控件（与小米页同款，复用 configStore 的 gain_db / gain_auto）
const GAIN_MIN = -12;
const GAIN_MAX = 30;
const GAIN_STEP = 1;
const gainToastVisible = ref(false);
const gainToastMessage = ref("");
const gainToastError = ref(false);
let gainToastTimer: ReturnType<typeof setTimeout> | null = null;
function showGainToast(message: string, isError = false) {
  gainToastMessage.value = message;
  gainToastError.value = isError;
  gainToastVisible.value = true;
  if (gainToastTimer) clearTimeout(gainToastTimer);
  gainToastTimer = setTimeout(() => {
    gainToastVisible.value = false;
    gainToastTimer = null;
  }, 2500);
}
const gainDb = computed({
  get: () => config.value?.gain_db ?? 10,
  set: (v: number | string) => {
    if (!config.value) return;
    const n = typeof v === "number" ? v : Number(v);
    if (Number.isNaN(n)) return;
    config.value.gain_db = Math.min(GAIN_MAX, Math.max(GAIN_MIN, n));
    void saveG9n9nConfig({ ...config.value }).then((ok) => {
      if (ok) showGainToast("增益已保存");
      else showGainToast("增益保存失败", true);
    });
  },
});
const gainAuto = computed({
  get: () => config.value?.gain_auto ?? false,
  set: (v: boolean) => {
    if (!config.value) return;
    config.value.gain_auto = v;
    void saveG9n9nConfig({ ...config.value }).then((ok) => {
      if (ok) showGainToast(v ? "自动增益已开启" : "自动增益已关闭");
      else showGainToast("增益保存失败", true);
    });
  },
});
function stepGain(delta: number) {
  gainDb.value = Math.min(GAIN_MAX, Math.max(GAIN_MIN, gainDb.value + delta));
}
function toggleGainAuto() {
  gainAuto.value = !gainAuto.value;
}
</script>

<template>
  <div class="page">
    <div class="page-body">
      <!-- 电量 + 增益条 -->
      <section class="card status-bar">
        <div class="status-left">
          <span class="battery-chip" :class="{ low: batteryLevel != null && batteryLevel < 20 }">
            <svg class="battery-icon" viewBox="0 0 24 24" aria-hidden="true">
              <rect x="2" y="8" width="17" height="8" rx="2" fill="none" stroke="currentColor" stroke-width="1.5" />
              <rect x="20" y="10" width="2" height="4" rx="1" fill="currentColor" />
              <rect x="4" y="10" width="12" height="4" rx="1" fill="currentColor" />
            </svg>
            {{ batteryText }}
          </span>
          <span class="device-status">{{ bridge.statusLabel(device.status) }}</span>
        </div>
        <div class="gain-inline">
          <span class="gain-inline-label">增益</span>
          <div class="number-stepper" role="group" aria-label="增益分贝">
            <button type="button" class="stepper-btn" aria-label="减小增益" :disabled="gainAuto" @click="stepGain(-GAIN_STEP)">−</button>
            <input type="number" class="gain-input" :value="gainAuto ? 10 : gainDb" :min="GAIN_MIN" :max="GAIN_MAX" :step="GAIN_STEP" :disabled="gainAuto" />
            <button type="button" class="stepper-btn" aria-label="增大增益" :disabled="gainAuto || gainDb >= GAIN_MAX" @click="stepGain(GAIN_STEP)">+</button>
          </div>
          <span class="gain-auto-toggle">
            <button type="button" class="toggle-switch" :class="{ on: gainAuto }" role="switch" :aria-checked="gainAuto" aria-label="自动增益" @click="toggleGainAuto"></button>
            <span class="gain-auto-text">自动</span>
          </span>
        </div>
      </section>

      <section v-if="configLoadState === 'loading'" class="card">
        <p class="mapping-placeholder-text">正在加载按键映射…</p>
      </section>

      <section v-else-if="configLoadState === 'error'" class="card">
        <p class="mapping-error-text">
          配置未能加载，按键映射区域无法显示。
          <span v-if="configStore.loadErrors[type]">（{{ configStore.loadErrors[type] }}）</span>
        </p>
        <button class="btn btn-secondary" type="button" @click="retryLoadConfig">重试加载</button>
      </section>

      <section v-else-if="config" class="card">
        <KeyMappingStage
          :config="config"
          :persist-config="saveG9n9nConfig"
          :press-pulse="pressPulse"
          :left-ids="LEFT_KEYS"
          :right-ids="RIGHT_KEYS"
          :remote-layout="G9N9N_LAYOUT"
        />
      </section>
    </div>

    <Transition name="gain-toast">
      <div
        v-if="gainToastVisible"
        class="gain-toast"
        :class="{ 'gain-toast--error': gainToastError }"
      >
        {{ gainToastMessage }}
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.page {
  width: 100%;
  max-width: none;
  box-sizing: border-box;
}
.page-body {
  display: flex;
  flex-direction: column;
  gap: 16px;
  width: 100%;
}
.card {
  background: var(--card-bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 16px;
}
.status-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 12px;
}
.status-left {
  display: flex;
  align-items: center;
  gap: 12px;
}
.battery-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 13px;
  font-weight: 500;
  color: var(--text);
}
.battery-chip.low {
  color: var(--danger);
}
.battery-icon {
  width: 20px;
  height: 20px;
}
.device-status {
  font-size: 13px;
  color: var(--text-secondary);
}
.gain-inline {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 4px;
  padding-top: 8px;
  border-top: 1px dashed var(--border);
}
.gain-inline-label {
  font-size: 12px;
  color: var(--text-secondary);
  flex-shrink: 0;
}
.number-stepper {
  display: inline-flex;
  align-items: center;
  border: 1px solid var(--border);
  border-radius: 6px;
  overflow: hidden;
}
.stepper-btn {
  width: 28px;
  height: 28px;
  border: none;
  background: var(--panel-2);
  color: var(--text);
  font-size: 14px;
  cursor: pointer;
}
.stepper-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.stepper-btn + .gain-input,
.gain-input + .stepper-btn {
  border-left: 1px solid var(--border);
}
.gain-input {
  width: 56px;
  padding: 6px 4px;
  border: none;
  border-radius: 0;
  font-size: 13px;
  text-align: center;
  background: transparent;
  font-variant-numeric: tabular-nums;
  -moz-appearance: textfield;
  appearance: textfield;
}
.gain-input::-webkit-outer-spin-button,
.gain-input::-webkit-inner-spin-button {
  -webkit-appearance: none;
  margin: 0;
}
.gain-input:disabled {
  opacity: 0.5;
}
.gain-auto-toggle {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  margin-left: 4px;
  flex-shrink: 0;
}
.toggle-switch {
  position: relative;
  width: 32px;
  height: 18px;
  border-radius: 99px;
  border: none;
  background: #3a424e;
  cursor: pointer;
  padding: 0;
  transition: background-color 150ms cubic-bezier(0.23, 1, 0.32, 1);
  flex-shrink: 0;
}
.toggle-switch::after {
  content: "";
  position: absolute;
  top: 3px;
  left: 3px;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: #c5cad1;
  transition: transform 150ms cubic-bezier(0.23, 1, 0.32, 1);
}
.toggle-switch.on {
  background: #2f6a5f;
}
.toggle-switch.on::after {
  transform: translateX(14px);
  background: var(--success);
}
.gain-auto-text {
  font-size: 11px;
  color: var(--text-secondary);
}
.mapping-placeholder-text,
.mapping-error-text {
  margin: 0;
  font-size: 13px;
  color: var(--text-secondary);
}
.mapping-error-text {
  color: var(--danger);
  margin-bottom: 10px;
}
.btn {
  height: 32px;
  padding: 0 14px;
  border-radius: 6px;
  border: 1px solid transparent;
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
}
.btn-secondary {
  background: var(--card-bg);
  border-color: var(--border);
  color: var(--text);
}
@media (prefers-reduced-motion: reduce) {
  .toggle-switch,
  .toggle-switch::after {
    transition: none !important;
  }
  .gain-toast {
    transition: none !important;
  }
}
.gain-toast {
  position: fixed;
  bottom: 24px;
  left: 50%;
  transform: translateX(-50%);
  padding: 8px 16px;
  border-radius: 8px;
  background: var(--panel, #1e2530);
  color: var(--text);
  font-size: 13px;
  box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3);
  z-index: 3000;
  transition: opacity 200ms ease, transform 200ms ease;
}
.gain-toast--error {
  background: var(--danger, #e25555);
  color: #fff;
}
.gain-toast-enter-active,
.gain-toast-leave-active {
  transition: opacity 200ms ease, transform 200ms ease;
}
.gain-toast-enter-from,
.gain-toast-leave-to {
  opacity: 0;
  transform: translateX(-50%) translateY(10px);
}
</style>
