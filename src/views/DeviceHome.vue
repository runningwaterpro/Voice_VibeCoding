<script setup lang="ts">
/**
 * 默认落地页：按已选活跃设备跳到对应遥控器页（不再硬编码 xiaomi）。
 * 扫描失败时回退小米页（历史默认）。
 */
import { onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useRouter } from "vue-router";
import type { DeviceScanResult } from "../types";

const router = useRouter();

onMounted(async () => {
  let target = "/xiaomi";
  try {
    const result = await invoke<DeviceScanResult>("enumerate_devices");
    if (result.active?.bridge_type === "g9n9n") target = "/g9n9n";
  } catch (e) {
    console.warn("device home scan failed:", e);
  }
  await router.replace(target);
});
</script>

<template>
  <div class="device-home" aria-busy="true">正在定位设备…</div>
</template>

<style scoped>
.device-home {
  padding: 24px 0;
  font-size: 13px;
  color: var(--text-secondary);
}
</style>
