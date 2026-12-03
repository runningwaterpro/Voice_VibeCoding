<script setup lang="ts">
/**
 * 遥控器选择：列出 Windows 已配对的遥控器（小米 / G9N9N），点击切换活跃设备。
 *
 * 第一性原理：设备选择是用户唯一「必须能找到」的设置项——选错设备等于应用
 * 完全不工作。所以它放在齿轮打开的设置弹层里，而不是藏在没有入口的路由页。
 * 不会自动选：扫描到多台时等用户点，单台时也显式展示并可选。
 */
import { computed, onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import type { BridgeType, DeviceCandidate, DeviceScanResult } from "../types";

const emit = defineEmits<{
  /** 切换成功：父组件据此关闭弹层并跳到对应设备页 */
  switched: [BridgeType];
}>();

const BRIDGE_LABEL: Record<BridgeType, string> = {
  xiaomi: "小米",
  g9n9n: "G9N9N",
};

const candidates = ref<DeviceCandidate[]>([]);
const active = ref<DeviceCandidate | null>(null);
const scanning = ref(false);
const busy = ref(false);
const msg = ref("");

function keyOf(c: DeviceCandidate): string {
  return `${c.bridge_type}:${c.address}`;
}

const activeKey = computed(() => (active.value ? keyOf(active.value) : ""));

async function scan() {
  if (scanning.value) return;
  scanning.value = true;
  msg.value = "";
  try {
    const result = await invoke<DeviceScanResult>("enumerate_devices");
    candidates.value = result.candidates;
    active.value = result.active;
    if (result.candidates.length === 0) {
      msg.value =
        "未扫描到已配对的遥控器。请先在 Windows「设置 → 蓝牙和其他设备」里配对遥控器，再点“重新扫描”。";
    }
  } catch (e) {
    msg.value = `扫描失败：${String(e)}`;
  } finally {
    scanning.value = false;
  }
}

async function choose(c: DeviceCandidate) {
  if (busy.value) return;
  busy.value = true;
  msg.value = "";
  try {
    await invoke<DeviceCandidate>("select_device", {
      bridgeType: c.bridge_type,
      address: c.address,
    });
    active.value = c;
    window.dispatchEvent(new CustomEvent("device-switched"));
    emit("switched", c.bridge_type);
  } catch (e) {
    msg.value = `选择失败：${String(e)}`;
  } finally {
    busy.value = false;
  }
}

onMounted(() => {
  void scan();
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

    <p class="picker-current">
      当前：
      <b v-if="active">{{ BRIDGE_LABEL[active.bridge_type] }} · {{ active.name || active.address }}</b>
      <span v-else>未选择</span>
    </p>

    <ul v-if="candidates.length" class="picker-list">
      <li v-for="c in candidates" :key="keyOf(c)">
        <button
          type="button"
          class="picker-option"
          :class="{ on: keyOf(c) === activeKey }"
          :disabled="busy"
          @click="choose(c)"
        >
          <span class="picker-badge">{{ BRIDGE_LABEL[c.bridge_type] }}</span>
          <span class="picker-name">{{ c.name || "未命名设备" }}</span>
          <span class="picker-addr">{{ c.address }}</span>
          <span v-if="keyOf(c) === activeKey" class="picker-check" aria-label="当前使用">✓</span>
        </button>
      </li>
    </ul>

    <p v-if="msg" class="picker-msg">{{ msg }}</p>
  </section>
</template>

<style scoped>
.device-picker {
  padding-bottom: 10px;
  margin-bottom: 4px;
  border-bottom: 1px solid #2a3038;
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
  border: 1px solid #3a4250;
  border-radius: 6px;
  cursor: pointer;
}
.picker-rescan:hover:not(:disabled) {
  color: var(--text);
  border-color: #4d5768;
}
.picker-rescan:disabled {
  opacity: 0.55;
  cursor: default;
}
.picker-current {
  margin: 6px 0 8px;
  font-size: 12px;
  color: var(--text-secondary);
}
.picker-current b {
  color: var(--text);
  font-weight: 600;
}
.picker-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin: 0;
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
  background: #22272f;
  border: 1px solid #2a3038;
  border-radius: 8px;
  cursor: pointer;
  transition: border-color 140ms ease, background 140ms ease;
}
.picker-option:hover:not(:disabled) {
  background: #262c35;
  border-color: #4d5768;
}
.picker-option.on {
  border-color: #4f8cff;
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
  background: #2d343e;
  border-radius: 4px;
}
.picker-name {
  flex: 1 1 auto;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.picker-addr {
  flex: none;
  font-size: 11px;
  color: var(--text-secondary);
}
.picker-check {
  flex: none;
  color: #4f8cff;
}
.picker-msg {
  margin: 8px 0 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-secondary);
}
@media (prefers-reduced-motion: reduce) {
  .picker-option {
    transition: none;
  }
}
</style>
