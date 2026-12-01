<script setup lang="ts">
// iPhone 底部标签栏：只有手机尺寸的 iOS 设备才显示（iPad / 桌面端不挂这个组件）。
//   [首页] [日历] [作业] [梅子] [设置] [更多]
// 「梅子」= 右栏 AI 实例；「更多」= 打开左侧抽屉（点「全部页面」进全量导航）。
import IconGlyph from "../components/IconGlyph.vue";
import type { GlyphName } from "../icons";
import type { PageKey } from "../lib/appBus";

// 手机底部只放 5 个高频入口（其余页面从「更多」里的抽屉进）
const TABS: { key: PageKey | "ai"; label: string; glyph: GlyphName }[] = [
  { key: "dashboard", label: "首页", glyph: "INFO" },
  { key: "calendar", label: "日历", glyph: "CALENDAR" },
  { key: "homework", label: "作业", glyph: "DOWNLOAD" },
  { key: "ai", label: "梅子", glyph: "INFO" },
  { key: "settings", label: "设置", glyph: "SETTINGS" },
];

const props = defineProps<{
  current: PageKey;
  dockTab?: "日程" | "AI" | "文献";
  dockVisible?: boolean;
}>();
const emit = defineEmits<{
  (e: "navigate", key: PageKey): void;
  (e: "ai"): void;
  (e: "more"): void;
}>();

function isActive(item: { key: PageKey | "ai" }): boolean {
  if (item.key === "ai") return Boolean(props.dockVisible) && props.dockTab === "AI";
  return props.current === item.key;
}

function tap(key: PageKey | "ai") {
  if (key === "ai") emit("ai");
  else emit("navigate", key);
}
</script>

<template>
  <nav class="bottom-bar">
    <button
      v-for="item in TABS"
      :key="item.key"
      class="tab"
      :class="{ active: isActive(item) }"
      @click="tap(item.key)"
    >
      <IconGlyph :name="item.glyph" :size="18" />
      <span class="label">{{ item.label }}</span>
    </button>
    <button class="tab" @click="emit('more')">
      <IconGlyph name="MORE" :size="18" />
      <span class="label">更多</span>
    </button>
  </nav>
</template>

<style scoped>
.bottom-bar {
  flex: none;
  display: flex;
  align-items: stretch;
  height: 54px;
  padding-bottom: env(safe-area-inset-bottom, 0px);
  border-top: 1px solid var(--border-soft);
  background: var(--window-top, var(--card));
  -webkit-backdrop-filter: var(--material-blur, none);
  backdrop-filter: var(--material-blur, none);
  z-index: 60;
}
.tab {
  flex: 1 1 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 2px;
  border: none;
  background: transparent;
  color: var(--muted);
  font-family: inherit;
  font-size: 10.5px;
  cursor: pointer;
  -webkit-tap-highlight-color: transparent;
}
.tab .label {
  line-height: 1;
}
.tab.active {
  color: var(--accent);
}
</style>
