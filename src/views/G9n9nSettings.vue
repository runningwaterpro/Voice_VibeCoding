<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { useRouter } from "vue-router";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useBridgeStore } from "../stores/bridge";
import { useConfigStore } from "../stores/config";
import RemoteSchematic from "../components/RemoteSchematic.vue";
import KeyMappingStage from "../components/KeyMappingStage.vue";
import { G9N9N_LAYOUT } from "../components/g9n9nLayout";
import type { BridgeType, DeviceConfig } from "../types";

const router = useRouter();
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
  "menu",
  "mute",
];
const RIGHT_KEYS = [
  "mic",
  "play_pause",
  "right",
  "down",
  "volume_up",
  "volume_down",
  "youtube",
  "netflix",
  "custom",
  "input",
];

const selectedId = ref<string | null>(null);
const hoverId = ref<string | null>(null);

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
});

async function saveG9n9nConfig(cfg: DeviceConfig): Promise<boolean> {
  return configStore.saveConfig(type, cfg);
}

function retryLoadConfig() {
  void configStore.loadConfig(type);
}

function onSchematicSelect(id: string) {
  selectedId.value = selectedId.value === id ? null : id;
}

function onSchematicHover(id: string | null) {
  hoverId.value = id;
}

function toggleConnection() {
  if (device.value.status === "Connected") {
    bridge.stopBridge(type);
  } else {
    bridge.startBridge(type);
  }
}
</script>

<template>
  <div class="page">
    <header class="page-header">
      <div class="header-left">
        <button class="btn btn-secondary" type="button" @click="router.push('/')">
          ← 返回
        </button>
        <h2>G9N9N 遥控器</h2>
      </div>
    </header>

    <div class="page-body">
      <section class="card">
        <div class="device-line">
          <span class="device-state">状态：{{ bridge.statusLabel(device.status) }}</span>
          <button
            class="btn btn-secondary"
            type="button"
            :disabled="bridge.loading[type]"
            @click="toggleConnection"
          >
            {{ device.status === "Connected" ? "断开" : "连接" }}
          </button>
          <span v-if="device.device_name" class="device-name">
            名称：{{ device.device_name }}
          </span>
          <span v-else class="device-name device-name-empty">名称：—</span>
        </div>
      </section>

      <section class="card">
        <h3 class="card-title">按键示意</h3>
        <div class="schematic-wrap">
          <RemoteSchematic
            :layout="G9N9N_LAYOUT"
            :selected-id="selectedId"
            :hover-id="hoverId"
            @select="onSchematicSelect"
            @hover="onSchematicHover"
          />
        </div>
        <p class="schematic-hint">示意按 G9N9N 实物比例排布，点击按键可高亮。</p>
      </section>

      <section v-if="configLoadState === 'loading'" class="card">
        <p class="mapping-placeholder-text">正在加载按键映射…</p>
      </section>

      <section v-else-if="configLoadState === 'error'" class="card">
        <p class="mapping-error-text">
          配置未能加载，按键映射区域无法显示。
          <span v-if="configStore.loadErrors[type]">（{{ configStore.loadErrors[type] }}）</span>
        </p>
        <button class="btn btn-secondary" type="button" @click="retryLoadConfig">
          重试加载
        </button>
      </section>

      <section v-else-if="config" class="card">
        <h3 class="card-title">按键映射</h3>
        <KeyMappingStage
          :config="config"
          :persist-config="saveG9n9nConfig"
          :press-pulse="pressPulse"
          :left-ids="LEFT_KEYS"
          :right-ids="RIGHT_KEYS"
        />
      </section>
    </div>
  </div>
</template>

<style scoped>
.page {
  width: 100%;
  max-width: none;
  box-sizing: border-box;
}
.page-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 10px;
}
.page-header h2 {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
}
.header-left {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
  flex: 1;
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
.card-title {
  margin: 0 0 12px;
  font-size: 15px;
  font-weight: 600;
}
.device-line {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 12px;
  font-size: 13px;
  color: var(--text);
}
.device-state {
  font-weight: 500;
}
.device-name {
  color: var(--text-secondary);
}
.device-name-empty {
  opacity: 0.6;
}
.schematic-wrap {
  display: flex;
  justify-content: center;
  padding: 8px 0 4px;
}
.schematic-hint {
  margin: 10px 0 0;
  font-size: 12px;
  color: var(--text-secondary);
  text-align: center;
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
  transition: transform 160ms cubic-bezier(0.23, 1, 0.32, 1),
    background-color 150ms cubic-bezier(0.23, 1, 0.32, 1),
    border-color 150ms cubic-bezier(0.23, 1, 0.32, 1),
    color 150ms cubic-bezier(0.23, 1, 0.32, 1);
}
.btn:active:not(:disabled) {
  transform: scale(0.97);
}
.btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}
.btn-secondary {
  background: var(--card-bg);
  border-color: var(--border);
  color: var(--text);
}
.btn-secondary:hover:not(:disabled) {
  background: var(--panel-2);
}
@media (prefers-reduced-motion: reduce) {
  .btn {
    transition: none !important;
    transform: none !important;
  }
}
</style>
