import { createApp } from "vue";
import App from "./App.vue";
import "./styles/tokens.css";
import "./styles/base.css";
/* iOS 风格皮肤：只在 html[data-platform="ios"] 时生效（见下方平台探测），桌面端不加载任何样式变化 */
import "./styles/ios.css";
import "./theme";
import { isIOS } from "./lib/platform";

// 平台标记：给 CSS 一个总开关，iOS / iPad 上挂 data-platform="ios"，
// 由 styles/ios.css 接管整套视觉（Liquid Glass 导航栏、分组列表、系统色、SF 字体）。
if (isIOS) {
  document.documentElement.dataset.platform = "ios";
}

createApp(App).mount("#app");

// 旧版是「关闭收进托盘」，重构版先按真正关闭处理（托盘在后续阶段接）
document.addEventListener("contextmenu", (event) => {
  // 界面上不要弹浏览器右键菜单（旧版也没有）
  const target = event.target as HTMLElement;
  if (!target.closest("input, textarea, [contenteditable='true']")) {
    event.preventDefault();
  }
});
