import { createRouter, createWebHashHistory } from "vue-router";
import XiaomiSettings from "../views/XiaomiSettings.vue";
import G9n9nSettings from "../views/G9n9nSettings.vue";
import DeviceHome from "../views/DeviceHome.vue";
import GlobalSettings from "../views/GlobalSettings.vue";

const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      // 按活跃设备动态落地（见 DeviceHome.vue），不再硬编码 xiaomi
      path: "/",
      name: "home",
      component: DeviceHome,
    },
    {
      path: "/xiaomi",
      name: "xiaomi",
      component: XiaomiSettings,
    },
    {
      path: "/g9n9n",
      name: "g9n9n",
      component: G9n9nSettings,
    },
    {
      path: "/settings",
      name: "settings",
      component: GlobalSettings,
    },
  ],
});

export default router;
