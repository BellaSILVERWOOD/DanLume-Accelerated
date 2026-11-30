// 平台探测：前端判断当前跑在 Windows / macOS / iPad / 手机 / 桌面浏览器里。
//
// 桌面端（Tauri）里 `navigator.userAgent` / `navigator.platform` 就能区分 Windows 与 macOS；
// iPad 上 WKWebView 的 UA 带 "iPad"，同时 iPadOS 13+ 会伪装成 MacIntel，所以再配合
// `navigator.maxTouchPoints` 判触屏（iPad 有触摸、Mac 没有）。
//
// 后端也有 `account::platform()`（`std::env::consts::OS`），但那走一次 IPC 才拿得到；
// 这里纯前端探测，进任何页面都能同步用，不阻塞首屏。

const ua = typeof navigator !== "undefined" ? navigator.userAgent : "";
const platform =
  typeof navigator !== "undefined" ? (navigator.platform || "") : "";
const maxTouchPoints =
  typeof navigator !== "undefined" && navigator.maxTouchPoints
    ? navigator.maxTouchPoints
    : 0;

/** 桌面 macOS（MacBook / iMac / Mac mini …） */
export const isMac = /Macintosh|Mac OS X/i.test(ua) || /Mac/i.test(platform);

/** 苹果移动端：iPhone / iPad（含 iPadOS 伪装成 MacIntel 的情况） */
export const isIOS = /iPhone|iPad|iPod/i.test(ua) || (isMac && maxTouchPoints > 1);

/** iPad：够大、是触屏的 iOS 设备 */
export const isIPad = /iPad/i.test(ua) || (isIOS && maxTouchPoints > 1);

/** 触屏设备（手机 / 平板） */
export const isTouch = maxTouchPoints > 0;

/** 真正的桌面端（有鼠标、窗口、托盘、子 Webview 这些能力） */
export const isDesktop = !isIOS;

/** 快捷键主键：macOS 用 ⌘（Cmd），其它平台用 Ctrl */
export const modKey = isMac ? "Cmd" : "Ctrl";
export const modSymbol = isMac ? "⌘" : "Ctrl";
