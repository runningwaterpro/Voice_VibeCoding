<script setup lang="ts">
import { ref, onMounted, onUnmounted, computed } from "vue";
import { storeToRefs } from "pinia";
import { useBridgeStore } from "../stores/bridge";
import { useVoiceStatusStore } from "../stores/voiceStatus";
import { useAppUpdateStore } from "../stores/appUpdate";
import { cancelPoll, pollEvery, type PollTask } from "../utils/statusPoll";
import SettingsSheet from "./SettingsSheet.vue";

const bridge = useBridgeStore();
const voiceStatus = useVoiceStatusStore();
const appUpdate = useAppUpdateStore();
const { updateInfo, shouldShowPassivePrompt } = storeToRefs(appUpdate);

const showSettingsSheet = ref(false);

/** 顶栏会话摘要：来自主机状态（阶段 A） */
const session = ref({
  tone: "idle" as "idle" | "ok" | "warn" | "fail",
  title: "正在启动…",
  sub: "",
});
let hostPoll: PollTask | null = null;

/** 活跃设备：谁连着谁活跃（两桥同时连接时小米优先，与电池芯片同一判定） */
const activeDevice = computed<"xiaomi" | "g9n9n">(() =>
  bridge.devices.xiaomi.status === "Connected" ? "xiaomi" : "g9n9n",
);

const xiaomiStatusText = computed(() => bridge.statusLabel(bridge.devices.xiaomi.status));

/** 兜底标题跟随活跃设备：G9N9N 连着时不再显示小米语境状态 */
const activeStatusText = computed(() =>
  activeDevice.value === "g9n9n"
    ? bridge.statusLabel(bridge.devices.g9n9n.status)
    : xiaomiStatusText.value,
);

// 电量芯片跟随活跃设备：小米连接时显示小米电量，否则显示 G9N9N 电量。
const batteryRaw = computed(() =>
  activeDevice.value === "xiaomi"
    ? bridge.devices.xiaomi.battery_level
    : bridge.devices.g9n9n.battery_level,
);
const batteryText = computed(() =>
  batteryRaw.value == null ? "—" : `${Math.round(batteryRaw.value)}%`,
);
const batteryTone = computed(() => {
  const v = batteryRaw.value;
  if (v == null) return "unknown";
  if (v <= 15) return "crit";
  if (v <= 30) return "low";
  return "ok";
});

async function refreshSession() {
  await voiceStatus.refresh();
  const snapshot = voiceStatus.snapshot;
  if (!snapshot) {
    session.value = { tone: "idle", title: activeStatusText.value, sub: "" };
    return;
  }
  if (snapshot.voice_ready) {
    session.value = { tone: "ok", title: "语音可用", sub: "" };
  } else {
    session.value = {
      tone: snapshot.phase === "disconnected" ? "idle" : "warn",
      title: snapshot.detail || "语音未就绪",
      sub: snapshot.first_audio_packet ? "首个音频包已验证" : "",
    };
  }
}

function stopHostPoll() {
  cancelPoll(hostPoll);
  hostPoll = null;
}

function refreshHeader() {
  void refreshSession();
  // 顶栏电量跟随「谁连着」：两台都可能成为活跃设备，都读一次。
  // get_device_status 只是克隆内存状态，两个 IPC / 2s 的开销可忽略。
  void bridge.refreshAll();
}

function startHostPoll() {
  stopHostPoll();
  refreshHeader();
  // 常驻注册，可见性交给共用调度器（Rust `ui-visibility` 事件）。
  //
  // 不能用 `document.hidden` 决定「是否注册」：主窗口以 visible:false 创建，
  // 页面挂载时就是 hidden；之后从托盘恢复，WebView2 不保证派发
  // visibilitychange。任务从未注册过，恢复可见也无从重启——顶栏电量与
  // 连接状态会一直停在挂载那一刻（表现为灰色「—」）。
  hostPoll = pollEvery(refreshHeader, 2000);
}

onMounted(async () => {
  try {
    await voiceStatus.init();
  } catch (error) {
    console.warn("voice status init failed", error);
  }
  startHostPoll();
});

onUnmounted(() => {
  stopHostPoll();
});

</script>

<template>
  <!-- 状态栏：应用状态 + 应用操作（品牌与窗口控制在 WindowTitlebar） -->
  <header class="topnav">
    <div class="session-chip" role="status" aria-live="polite">
      <span :class="['session-dot', `tone-${session.tone}`]" />
      <span class="session-title">{{ session.title }}</span>
      <span v-if="session.sub" class="session-sub">{{ session.sub }}</span>
      <template v-if="shouldShowPassivePrompt">
        <span class="brand-update-badge">新版本 V{{ updateInfo!.latestVersion }}</span>
        <button type="button" class="brand-update-btn" @click="appUpdate.openModal()">
          查看更新内容
        </button>
      </template>
    </div>

    <div
      class="battery-chip"
      :class="`is-${batteryTone}`"
      title="遥控器电池电量"
      aria-label="遥控器电池"
    >
      <svg class="battery-ico" viewBox="0 0 24 24" aria-hidden="true">
        <rect x="2" y="7" width="17" height="10" rx="2" fill="none" stroke="currentColor" stroke-width="1.5" />
        <path d="M21 10v4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        <rect class="battery-fill" x="4" y="9" width="10" height="6" rx="1" fill="currentColor" />
      </svg>
      <span>{{ batteryText }}</span>
    </div>

    <div class="nav-actions">
      <button
        type="button"
        class="nav-item"
        @click="showSettingsSheet = true"
        title="设置"
        aria-label="设置"
      >
        <svg class="ico-gear" viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="3" />
          <path
            d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"
          />
        </svg>
        <span class="nav-label">设置</span>
      </button>
      <!-- 退出只在托盘：窗口内不暴露进程级退出 -->
    </div>
  </header>

  <SettingsSheet v-if="showSettingsSheet" @close="showSettingsSheet = false" />
</template>

<style scoped>
.topnav {
  display: flex;
  align-items: center;
  gap: 16px;
  height: 40px;
  padding: 0 16px;
  /* 略深于机身，与标题栏、内容三区分层 */
  background: #12151a;
  color: var(--sidebar-text);
  user-select: none;
  flex-shrink: 0;
  min-width: 0;
  border-bottom: 1px solid var(--edge, #343b46);
  /* 标题栏已在上：状态栏不再抢顶圆角 */
  border-radius: 0;
}

.session-chip {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex: 1;
  font-size: 12.5px;
  overflow: hidden;
}
.session-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
  background: #64748b;
}
.session-dot.tone-ok {
  background: #34d399;
  box-shadow: 0 0 6px rgba(52, 211, 153, 0.7);
}
.session-dot.tone-warn {
  background: #fbbf24;
  box-shadow: 0 0 6px rgba(251, 191, 36, 0.6);
}
.session-dot.tone-fail {
  background: #f87171;
  box-shadow: 0 0 6px rgba(248, 113, 113, 0.6);
}
.session-title {
  font-weight: 600;
  color: #fff;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  flex-shrink: 0;
}
.session-sub {
  color: #94a3b8;
  font-size: 12px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
  flex: 1;
}
.battery-chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex-shrink: 0;
  padding: 3px 8px;
  border-radius: 999px;
  border: 1px solid rgba(255, 255, 255, 0.08);
  background: var(--panel);
  color: var(--text-secondary);
  font-size: 11.5px;
  font-family: "Cascadia Mono", ui-monospace, Consolas, monospace;
  transition: transform 160ms cubic-bezier(0.23, 1, 0.32, 1);
}
.battery-chip .battery-ico {
  width: 14px;
  height: 14px;
  color: var(--success);
}
.battery-chip.is-low .battery-ico {
  color: var(--warning);
}
.battery-chip.is-crit .battery-ico {
  color: var(--danger);
}
.battery-chip.is-unknown .battery-ico {
  color: var(--dim, #5c6673);
}
.single-device-label {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 12px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--sidebar-text);
  cursor: pointer;
  font-size: 13px;
  font-weight: 500;
  white-space: nowrap;
}
.single-device-label:hover {
  background: #ffffff14;
  color: #fff;
}
.single-device-label.active {
  background: var(--sidebar-active);
  color: #fff;
}
.nav-connect.busy {
  opacity: 0.6;
  cursor: wait;
}

.brand {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}

.brand-name {
  font-size: 13px;
  font-weight: 600;
  color: #fff;
  letter-spacing: 0.01em;
  white-space: nowrap;
}

.brand-ver {
  font-size: 11px;
  color: #94a3b8;
}

.brand-update-badge {
  font-size: 11px;
  font-weight: 600;
  color: var(--primary);
  white-space: nowrap;
}

.brand-update-btn {
  height: 24px;
  padding: 0 8px;
  border: 1px solid rgba(77, 182, 164, 0.45);
  border-radius: 4px;
  background: rgba(77, 182, 164, 0.15);
  color: #99e6da;
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: background 0.15s ease, color 0.15s ease;
}

.brand-update-btn:hover {
  background: rgba(77, 182, 164, 0.28);
  color: #fff;
}

.nav-row {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow-x: auto;
  flex: 1;
}

.nav-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  margin-left: auto;
  flex-shrink: 0;
}

.ico-gear {
  width: 14px;
  height: 14px;
  flex-shrink: 0;
  stroke: currentColor;
  fill: none;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.nav-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 12px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--sidebar-text);
  cursor: pointer;
  font-size: 13px;
  font-weight: 500;
  white-space: nowrap;
  transition: background 0.15s cubic-bezier(0.23, 1, 0.32, 1),
    color 0.15s cubic-bezier(0.23, 1, 0.32, 1),
    transform 160ms cubic-bezier(0.23, 1, 0.32, 1);
}

.nav-item:hover {
  background: rgba(255, 255, 255, 0.08);
  color: #fff;
}

.nav-item:active:not(:disabled) {
  transform: scale(0.97);
}

.nav-item.active {
  background: var(--sidebar-active);
  color: #fff;
}

.dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex-shrink: 0;
  background: #64748b;
}

.dot.connected {
  background: var(--success);
}

.dot.connecting {
  background: var(--warning);
}

.dot.error {
  background: var(--danger);
}

.dot.disconnected {
  background: #64748b;
}

@media (prefers-reduced-motion: reduce) {
  .nav-item,
  .nav-item:active,
  .nav-btn,
  .battery-chip {
    transition: none !important;
    transform: none !important;
  }
}
</style>
