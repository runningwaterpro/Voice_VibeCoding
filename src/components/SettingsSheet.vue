<script setup lang="ts">
import { ref } from "vue";
import { storeToRefs } from "pinia";
import { useRouter } from "vue-router";
import { useGlobalSettingsStore } from "../stores/globalSettings";
import DevicePicker from "./DevicePicker.vue";
import type { BridgeType } from "../types";

const emit = defineEmits<{
  close: [];
}>();
const globalSettings = useGlobalSettingsStore();
const { settings } = storeToRefs(globalSettings);
const router = useRouter();

const switching = ref(false);

/** 切换设备后关闭弹层并跳到该设备的页面，用户紧接着就能点连接 */
async function onDeviceSwitched(type: BridgeType) {
  switching.value = false;
  emit("close");
  await router.push(type === "g9n9n" ? "/g9n9n" : "/xiaomi");
}

function onSwitching() {
  switching.value = true;
}
</script>

<template>
  <div class="settings-backdrop" role="presentation" @click.self="!switching && emit('close')">
    <div class="settings-sheet" role="dialog" aria-modal="true" aria-labelledby="setTitle">
      <header class="settings-head">
        <h2 id="setTitle">设置</h2>
        <div v-if="switching" class="switching-indicator">
          <div class="switching-track"><div class="switching-bar"></div></div>
          <span>正在切换遥控器…</span>
        </div>
      </header>

      <DevicePicker @switched="onDeviceSwitched" @switching="onSwitching" />

      <div class="settings-list">
        <label class="setting-row">
          <span class="setting-lab">
            <b>开机自启</b>
            <span>登录 Windows 后自动启动</span>
          </span>
          <button
            type="button"
            class="switch"
            :class="{ on: settings.autostart }"
            :aria-pressed="settings.autostart"
            aria-label="开机自启"
            @click.prevent="settings.autostart = !settings.autostart; globalSettings.save()"
          >
            <span class="switch-knob" />
          </button>
        </label>
        <label class="setting-row">
          <span class="setting-lab">
            <b>启动后最小化到托盘</b>
            <span>不显示主窗口，托盘图标就绪</span>
          </span>
          <button
            type="button"
            class="switch"
            :class="{ on: settings.start_minimized_to_tray }"
            :aria-pressed="settings.start_minimized_to_tray"
            aria-label="启动后最小化到托盘"
            @click.prevent="settings.start_minimized_to_tray = !settings.start_minimized_to_tray; globalSettings.save()"
          >
            <span class="switch-knob" />
          </button>
        </label>
        <label class="setting-row">
          <span class="setting-lab">
            <b>关闭到托盘</b>
            <span>点关闭时进托盘，而不是退出</span>
          </span>
          <button
            type="button"
            class="switch"
            :class="{ on: settings.minimize_to_tray }"
            :aria-pressed="settings.minimize_to_tray"
            aria-label="关闭到托盘"
            @click.prevent="settings.minimize_to_tray = !settings.minimize_to_tray; globalSettings.save()"
          >
            <span class="switch-knob" />
          </button>
        </label>
      </div>

      <footer class="settings-foot">
        <button type="button" class="settings-btn close" :disabled="switching" @click="emit('close')">关闭</button>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.settings-backdrop {
  position: fixed;
  inset: 0;
  z-index: 2000;
  display: flex;
  align-items: flex-start;
  justify-content: center;
  padding: 48px 16px;
  background: rgba(0, 0, 0, 0.55);
  overflow: auto;
  animation: sheet-backdrop-in 180ms cubic-bezier(0.23, 1, 0.32, 1);
}
.settings-sheet {
  width: min(520px, 100%);
  background: var(--panel);
  border: 1px solid var(--edge, #343b46);
  border-radius: 12px;
  padding: 16px 18px 14px;
  color: var(--text);
  transform-origin: center;
  animation: sheet-in 180ms cubic-bezier(0.23, 1, 0.32, 1);
}
@keyframes sheet-backdrop-in {
  from { opacity: 0; }
  to { opacity: 1; }
}
@keyframes sheet-in {
  from { opacity: 0; transform: scale(0.97); }
  to { opacity: 1; transform: scale(1); }
}
@media (prefers-reduced-motion: reduce) {
  .settings-backdrop, .settings-sheet, .switch, .switch-knob, .settings-btn, .switching-bar {
    animation: none !important;
    transition: none !important;
    transform: none !important;
  }
}
.settings-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 10px;
}
.settings-head h2 {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
}
.switching-indicator {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  color: var(--text-secondary);
}
.switching-track {
  width: 60px;
  height: 4px;
  border-radius: 2px;
  background: var(--border);
  overflow: hidden;
}
.switching-bar {
  height: 100%;
  border-radius: inherit;
  background: linear-gradient(90deg, #4db6a4, #3a9a8a);
  animation: switching-progress 1.2s ease-in-out infinite;
}
@keyframes switching-progress {
  0% { width: 0; }
  50% { width: 100%; }
  100% { width: 0; }
}
.setting-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 0;
  border-bottom: 1px solid #2a3038;
  cursor: default;
}
.setting-row:last-of-type { border-bottom: none; }
.setting-lab { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.setting-lab b { font-weight: 500; font-size: 13.5px; }
.setting-lab span { font-size: 12px; color: var(--text-secondary); }
.switch {
  position: relative;
  width: 40px;
  height: 22px;
  border-radius: 99px;
  background: #3a424e;
  border: none;
  flex-shrink: 0;
  cursor: pointer;
  padding: 0;
  transition: background-color 150ms cubic-bezier(0.23, 1, 0.32, 1);
}
.switch-knob {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: #c5cad1;
  transition: transform 150ms cubic-bezier(0.23, 1, 0.32, 1), background-color 150ms;
  pointer-events: none;
}
.switch.on { background: #2f6a5f; }
.switch.on .switch-knob { transform: translateX(18px); background: var(--success, #4db6a4); }
.settings-foot {
  display: flex;
  justify-content: flex-end;
  margin-top: 10px;
  padding-top: 10px;
  border-top: 1px solid #2a3038;
}
.settings-btn {
  min-height: 28px;
  padding: 0 14px;
  border-radius: 6px;
  border: 1px solid var(--edge, #343b46);
  background: var(--panel-2, #262c35);
  color: var(--text-secondary);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  transition: transform 160ms cubic-bezier(0.23, 1, 0.32, 1), background-color 150ms, color 150ms;
}
.settings-btn:hover:not(:disabled) { color: var(--text); border-color: var(--text-secondary); }
.settings-btn:active:not(:disabled) { transform: scale(0.97); }
.settings-btn:disabled { opacity: 0.5; cursor: not-allowed; }
</style>
