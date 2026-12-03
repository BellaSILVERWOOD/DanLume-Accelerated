import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let vite;
let shell;
let handle;
let channel;
const calls = [];
const hooks = { navigate() {}, fullCalendar() {}, changed() {} };

before(async () => {
  Object.defineProperty(globalThis, "navigator", {
    configurable: true, value: { userAgent: "iPhone", maxTouchPoints: 5 }
  });
  globalThis.window = { __TAURI_INTERNALS__: {
    transformCallback: () => 1,
    invoke: async (name, args) => {
      calls.push({ name, args });
      if (name === "plugin:ios-shell|start") channel = args.channel;
      return handle?.(name, args);
    }
  }};
  vite = await createServer({
    configFile: false,
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, hmr: false, watch: null, ws: false }
  });
  shell = await vite.ssrLoadModule("/src/lib/iosShell.ts");
});
after(async () => { await vite?.close(); });

test("旧日程的部分更新保留缺省字段，找不到记录时回报错误", async () => {
  let refreshes = 0;
  let exists = true;
  handle = (name) => name === "update_event" ? exists : null;
  assert.equal(await shell.startIosShell("calendar", {
    ...hooks, changed: () => { refreshes++; }
  }), true);
  const message = { id: "one", action: "update", args: { id: 9, patch: { title: "调整后" } } };
  await channel.onmessage(message);
  assert.deepEqual(calls.find(c => c.name === "update_event").args, message.args);
  assert.equal(JSON.parse(calls.at(-1).args.json), true);
  exists = false;
  await channel.onmessage({ ...message, id: "two" });
  assert.ok(calls.at(-1).args.error);
  assert.equal(refreshes, 1);
  await shell.stopIosShell();
});

test("退出后旧会话的消息不能写入；再次登录后新会话可以读取", async () => {
  handle = (name) => name === "events_on" ? [{ id: 12 }] : null;
  await shell.startIosShell("dashboard", hooks);
  const old = channel;
  const stopped = shell.stopIosShell();
  const addedBefore = calls.filter(c => c.name === "add_event").length;
  await old.onmessage({ id: "late", action: "add", args: { payload: { title: "旧消息" } } });
  await stopped;
  assert.equal(calls.filter(c => c.name === "add_event").length, addedBefore);
  await shell.startIosShell("calendar", hooks);
  await channel.onmessage({ id: "day", action: "list", args: { date: "2026-12-03" } });
  assert.deepEqual(JSON.parse(calls.at(-1).args.json), [{ id: 12 }]);
  await shell.stopIosShell();
});

test("完整日历收到日期和重复实例 ID，普通路由进入对应页面", async () => {
  const visited = [];
  await shell.startIosShell("dashboard", { ...hooks,
    navigate: route => visited.push(route),
    fullCalendar: (date, id) => visited.push([date, id])
  });
  await channel.onmessage({ id: "nav", action: "navigate", args: { route: "mail" } });
  await channel.onmessage({ id: "full", action: "fullCalendar", args: { date: "2027-01-02", eventId: 17 } });
  assert.deepEqual(visited, ["mail", ["2027-01-02", 17]]);
  await shell.stopIosShell();
});

test("启动中退出再登录，新会话在旧容器拆除后挂载", async () => {
  let release;
  let started;
  const starting = new Promise(resolve => { started = resolve; });
  let first = true;
  handle = name => {
    if (name !== "plugin:ios-shell|start" || !first) return;
    first = false;
    started();
    return new Promise(resolve => { release = resolve; });
  };
  const before = calls.length;
  const old = shell.startIosShell("calendar", hooks);
  await starting;
  const stop = shell.stopIosShell();
  const next = shell.startIosShell("dashboard", hooks);
  release();
  assert.deepEqual(await Promise.all([old, stop, next]), [false, undefined, true]);
  assert.deepEqual(calls.slice(before).map(c => c.name),
    ["plugin:ios-shell|start", "plugin:ios-shell|stop", "plugin:ios-shell|start"]);
  await shell.stopIosShell();
});
