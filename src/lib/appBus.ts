// 应用内的「跳页 + 打开网址」信箱
//
// 场景（用户 2026-11-12）：作业提醒卡片上的「打开」应该用**应用内置**的浏览器打开
// （作业页里贴着 eLearning 的那个子 Webview），而不是弹到系统浏览器。
// 但那个 Webview 只在「作业」页挂载，所以要能：① 切到作业页；② 把网址塞给它。
//
// App.vue 监听 `pendingPage` 切页；HomeworkPage 挂载/刷新时取走 `pendingEmbedUrl`。
import { ref } from "vue";

/** 主页面 key（左导航的一页；"ai" 不是页面，是右栏停在 AI 标签） */
export type PageKey =
  | "dashboard"
  | "calendar"
  | "mail"
  | "notices"
  | "memos"
  | "homework"
  | "ehall"
  | "classroom"
  | "course"
  | "docs"
  | "lit"
  | "latex"
  | "student"
  | "settings";

/** 左导航 / 底部标签栏共用的一项 */
export interface NavItem {
  key: PageKey | "ai";
  label: string;
  glyph: string;
  desktopOnly?: boolean;
}

/** 请求切到哪一页（消费后置空）；类型跟着左导航走，别在这里抄一份 */
export const pendingPage = ref<string | null>(null);
/** 成功退出后由主界面收起原生导航并重新显示账号门。 */
export const accountLoggedOut = ref(0);
/** 请求用内置浏览器打开哪个地址（消费后置空） */
export const pendingEmbedUrl = ref("");

/**
 * 请求把一段提问预填进 AI 面板的输入框（消费后置空）。
 * 文献页「发给 AI 提问」用：App.vue 看到就切到 AI 标签，走 mascotBus 的老链路填进草稿。
 */
export const pendingAiPrompt = ref("");

/** 让 AI 面板带着这段提问打开（文献页用） */
export function askAi(prompt: string): void {
  const text = (prompt || "").trim();
  if (!text) return;
  pendingAiPrompt.value = text;
}

/** 切到「作业」页，并用内置浏览器打开这个地址 */
export function openInAppBrowser(url: string): void {
  const text = (url || "").trim();
  if (!text) return;
  pendingEmbedUrl.value = text;
  pendingPage.value = "homework";
}
