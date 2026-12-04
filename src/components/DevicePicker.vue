<script setup lang="ts">
/**
 * 遥控器选择：列出 Windows 已配对的遥控器（小米 / G9N9N），选中即连接。
 *
 * 第一性原理：用户打开设置是为了"换成这台遥控器并让它工作"，不是"记录一个偏好"。
 * 所以：选中 → 持久化 → 启动桥接 → 显示连接结果，连上才离开设置；失败留在原地给原因。
 *
 * 只有在打开、点"重新扫描"、窗口重新获得焦点时才枚举（事件驱动，零轮询）。
 */
import { computed, onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useBridgeStore } from "../stores/bridge";
import type { BridgeType, DeviceCandidate, DeviceScanResult } from "../types";

const emit = defineEmits<{
  /** 连接成功：父组件据此关闭弹层并跳到对应设备页 */
  switched: [BridgeType];
  /** 开始连接：父组件据此禁用关闭按钮 */
  switching: [];
}>();

const bridge = useBridgeStore();

const BRIDGE_LABEL: Record<BridgeType, string> = {
  xiaomi: "小米",
  g9n9n: "G9N9N",
};

/** 连接结果最多等多久再交回设备页（设备页有实时状态，这里只负责"马上能用"的反馈） */
const CONNECT_WAIT_MS = 6000;
const CONNECT_POLL_MS = 500;
const FOCUS_RESCAN_DEBOUNCE_MS = 800;

const candidates = ref<DeviceCandidate[]>([]);
const active = ref<DeviceCandidate | null>(null);
const scanning = ref(true);
const busy = ref(false);
const msg = ref("");
const msgTone = ref<"info" | "error">("info");

let inFlight = false;
let focusTimer: ReturnType<typeof setTimeout> | null = null;

function keyOf(c: DeviceCandidate): string {
  return `${c.bridge_type}:${c.address}`;
}

const activeKey = computed(() => (active.value ? keyOf(active.value) : ""));

/** MAC 只在同类型多台时才显示（消歧义）；单台时是噪声。 */
function showAddress(c: DeviceCandidate): boolean {
  return candidates.value.filter((x) => x.bridge_type === c.bridge_type).length > 1;
}

function statusOf(type: BridgeType): { text: string; tone: "ok" | "warn" | "idle" | "error" } {
  const st = bridge.devices[type].status;
  if (st === "Connected") return { text: "已连接", tone: "ok" };
  if (st === "Connecting") return { text: "连接中…", tone: "warn" };
  if (st.startsWith("Error")) return { text: "连接失败", tone: "error" };
  return { text: "未连接", tone: "idle" };
}

function errorDetail(type: BridgeType): string {
  return bridge.devices[type].status.replace(/^Error[|:]\s*/, "");
}

function setMsg(text: string, tone: "info" | "error" = "info") {
  msg.value = text;
  msgTone.value = tone;
}

async function scan() {
  if (inFlight) return;
  inFlight = true;
  scanning.value = true;
  try {
    const result = await invoke<DeviceScanResult>("enumerate_devices");
    candidates.value = result.candidates;
    active.value = result.active;
    if (result.candidates.length === 0) {
      setMsg("未扫描到已配对的遥控器。先在 Windows 配好遥控器，再点“重新扫描”。");
    } else if (result.candidates.length > 1 && !result.active) {
      setMsg("检测到多台遥控器，请选择一台使用。");
    } else {
      setMsg("");
    }
    // 状态在这一刻刷新一次（打开弹层 / 重扫时），不新增轮询。
    await bridge.refreshAll();
  } catch (e) {
    setMsg(`扫描失败：${String(e)}`, "error");
  } finally {
    inFlight = false;
    scanning.value = false;
  }
}

async function waitForConnect(type: BridgeType): Promise<"connected" | "error" | "pending"> {
  const deadline = Date.now() + CONNECT_WAIT_MS;
  while (Date.now() < deadline) {
    await bridge.refreshStatus(type);
    const st = bridge.devices[type].status;
    if (st === "Connected") return "connected";
    if (st.startsWith("Error")) return "error";
    await new Promise((r) => setTimeout(r, CONNECT_POLL_MS));
  }
  return "pending";
}

/** 选中并连接：持久化 → 启动桥接 → 等结果 */
async function connect(c: DeviceCandidate) {
  if (busy.value) return;
  busy.value = true;
  emit("switching");
  setMsg("");
  try {
    await invoke<DeviceCandidate>("select_device", {
      bridgeType: c.bridge_type,
      address: c.address,
    });
    active.value = c;
    window.dispatchEvent(new CustomEvent("device-switched"));

    await bridge.startBridge(c.bridge_type);
    const outcome = await waitForConnect(c.bridge_type);

    if (outcome === "error") {
      setMsg(`连接失败：${errorDetail(c.bridge_type)}`, "error");
      return;
    }
    if (outcome === "pending") {
      // 后台仍在重连；设备页有实时状态，先放人过去。
      setMsg("已开始连接，正在进入设备页…");
    }
    emit("switched", c.bridge_type);
  } catch (e) {
    setMsg(`选择失败：${String(e)}`, "error");
  } finally {
    busy.value = false;
  }
}

async function choose(c: DeviceCandidate) {
  const isCurrent = keyOf(c) === activeKey.value;
  // 点当前设备：已连接时什么也不做（不重复持久化、不关弹层）；未连接则允许重连。
  if (isCurrent && statusOf(c.bridge_type).tone === "ok") {
    setMsg(`正在使用 ${BRIDGE_LABEL[c.bridge_type]} · ${c.name || c.address}`);
    return;
  }
  await connect(c);
}

async function openBluetoothSettings() {
  try {
    await invoke("open_bluetooth_settings");
  } catch (e) {
    setMsg(`打开蓝牙设置失败：${String(e)}`, "error");
  }
}

function scheduleFocusRescan() {
  if (focusTimer) clearTimeout(focusTimer);
  focusTimer = setTimeout(() => {
    focusTimer = null;
    if (!busy.value) void scan();
  }, FOCUS_RESCAN_DEBOUNCE_MS);
}

onMounted(() => {
  void scan();
  window.addEventListener("focus", scheduleFocusRescan);
});

onUnmounted(() => {
  window.removeEventListener("focus", scheduleFocusRescan);
  if (focusTimer) clearTimeout(focusTimer);
});
</script>

<template>
  <section class="device-picker">
    <div class="picker-head">
      <h3>遥控器</h3>
      <button
        type="button"
        class="picker-rescan"
        :disabled="scanning || busy"
        @click="scan"
      >
        {{ scanning ? "扫描中…" : "重新扫描" }}
      </button>
    </div>

    <p v-if="scanning && !candidates.length" class="picker-msg">正在扫描已配对的遥控器…</p>

    <template v-else-if="candidates.length === 1">
      <div class="picker-single">
        <span class="picker-name">{{ candidates[0].name || "未命名设备" }}</span>
        <span class="picker-status" :class="`is-${statusOf(candidates[0].bridge_type).tone}`">
          {{ busy ? "连接中…" : statusOf(candidates[0].bridge_type).text }}
        </span>
        <span
          v-if="bridge.devices[candidates[0].bridge_type].battery_level != null"
          class="picker-battery"
        >
          电量 {{ bridge.devices[candidates[0].bridge_type].battery_level }}%
        </span>
        <span v-if="showAddress(candidates[0])" class="picker-addr">
          {{ candidates[0].address }}
        </span>
        <button
          v-if="!busy && statusOf(candidates[0].bridge_type).tone !== 'ok'"
          type="button"
          class="picker-connect"
          @click="connect(candidates[0])"
        >
          连接
        </button>
      </div>
    </template>

    <ul v-else-if="candidates.length > 1" class="picker-list">
      <li v-for="c in candidates" :key="keyOf(c)">
        <button
          type="button"
          class="picker-option"
          :class="{ on: keyOf(c) === activeKey }"
          :aria-current="keyOf(c) === activeKey ? 'true' : undefined"
          :disabled="busy"
          @click="choose(c)"
        >
          <span class="picker-badge">{{ BRIDGE_LABEL[c.bridge_type] }}</span>
          <span class="picker-name">{{ c.name || "未命名设备" }}</span>
          <span v-if="showAddress(c)" class="picker-addr">{{ c.address }}</span>
          <span
            v-if="keyOf(c) === activeKey"
            class="picker-status"
            :class="`is-${statusOf(c.bridge_type).tone}`"
          >
            {{ busy ? "连接中…" : statusOf(c.bridge_type).text }}
          </span>
          <span v-else class="picker-use">使用</span>
        </button>
      </li>
    </ul>

    <p v-if="msg" class="picker-msg" :class="{ 'is-error': msgTone === 'error' }">
      {{ msg }}
    </p>

    <button
      v-if="!scanning && candidates.length === 0"
      type="button"
      class="picker-open-settings"
      @click="openBluetoothSettings"
    >
      打开 Windows 蓝牙设置
    </button>
  </section>
</template>

<style scoped>
.device-picker {
  padding-bottom: 10px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--edge, #343b46);
}
.picker-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.picker-head h3 {
  margin: 0;
  font-size: 13px;
  font-weight: 600;
  color: var(--text);
}
.picker-rescan {
  padding: 4px 10px;
  font-size: 12px;
  color: var(--text-secondary);
  background: transparent;
  border: 1px solid var(--edge, #343b46);
  border-radius: 6px;
  cursor: pointer;
}
.picker-rescan:hover:not(:disabled) {
  color: var(--text);
  border-color: var(--primary);
}
.picker-rescan:disabled {
  opacity: 0.55;
  cursor: default;
}
.picker-single {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
  padding: 8px 10px;
  font-size: 12px;
  color: var(--text);
  background: var(--panel-2);
  border: 1px solid var(--primary-edge, #2f6a5f);
  border-radius: 8px;
}
.picker-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin: 8px 0 0;
  padding: 0;
  list-style: none;
}
.picker-option {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 7px 9px;
  font-size: 12px;
  color: var(--text);
  text-align: left;
  background: var(--panel-2);
  border: 1px solid var(--edge, #343b46);
  border-radius: 8px;
  cursor: pointer;
  transition: border-color 140ms ease, background 140ms ease;
}
.picker-option:hover:not(:disabled) {
  background: var(--surface-hover);
  border-color: var(--primary);
}
.picker-option.on {
  border-color: var(--primary);
  background: var(--primary-soft);
}
.picker-option:disabled {
  cursor: default;
  opacity: 0.7;
}
.picker-badge {
  flex: none;
  padding: 1px 6px;
  font-size: 11px;
  color: var(--text-secondary);
  background: var(--surface-selected);
  border-radius: 4px;
}
.picker-name {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.picker-addr {
  flex: none;
  font-size: 11px;
  color: var(--text-secondary);
}
.picker-status {
  flex: none;
  font-size: 11px;
}
.picker-status.is-ok {
  color: var(--success);
}
.picker-status.is-warn {
  color: var(--warning);
}
.picker-status.is-error {
  color: var(--danger);
}
.picker-status.is-idle {
  color: var(--text-secondary);
}
.picker-battery {
  flex: none;
  font-size: 11px;
  color: var(--text-secondary);
}
.picker-use {
  flex: none;
  font-size: 11px;
  color: var(--primary);
}
.picker-connect {
  flex: none;
  margin-left: auto;
  padding: 4px 10px;
  font-size: 12px;
  color: var(--text);
  background: transparent;
  border: 1px solid var(--primary-edge, #2f6a5f);
  border-radius: 6px;
  cursor: pointer;
}
.picker-connect:hover {
  border-color: var(--primary);
}
.picker-msg {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-secondary);
}
.picker-msg.is-error {
  color: var(--danger);
}
.picker-open-settings {
  margin-top: 8px;
  padding: 6px 12px;
  font-size: 12px;
  color: var(--text);
  background: transparent;
  border: 1px solid var(--edge, #343b46);
  border-radius: 6px;
  cursor: pointer;
}
.picker-open-settings:hover {
  border-color: var(--primary);
}
@media (prefers-reduced-motion: reduce) {
  .picker-option {
    transition: none;
  }
}
</style>
