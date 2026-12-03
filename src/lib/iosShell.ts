import { Channel, invoke } from "@tauri-apps/api/core";
import { addEvent, eventsOn, isTauri, type EventRow } from "../api";
import type { PageKey } from "./appBus";
import { isIOS } from "./platform";

export type IosRoute = PageKey | "ai" | "fullCalendar" | "focus";

interface ShellHooks {
  navigate(route: IosRoute): void | Promise<void>;
  fullCalendar(date: string, eventId?: number): void | Promise<void>;
  changed(): void;
}

type Request =
  | { id: string; action: "navigate"; args: { route: IosRoute } }
  | { id: string; action: "fullCalendar"; args: { date: string; eventId?: number } }
  | { id: string; action: "list"; args: { date: string } }
  | { id: string; action: "add"; args: { payload: Partial<EventRow> } }
  | { id: string; action: "update"; args: { id: number; patch: Partial<EventRow> } };

const plugin = "plugin:ios-shell|";
interface Session { hooks: ShellHooks }
let current: Session | undefined;
let lifecycle = Promise.resolve();

// 拆除旧容器与挂载新容器必须按请求顺序执行；退出时先同步撤销旧消息的读写权。
function enqueue<T>(operation: () => Promise<T>): Promise<T> {
  const result = lifecycle.then(operation);
  lifecycle = result.then(() => {}, () => {});
  return result;
}

async function dispatch(request: Request, session: Session): Promise<unknown> {
  switch (request.action) {
    case "navigate":
      await session.hooks.navigate(request.args.route);
      return null;
    case "fullCalendar":
      await session.hooks.fullCalendar(request.args.date, request.args.eventId);
      return null;
    case "list":
      return eventsOn(request.args.date);
    case "add":
      return addEvent(request.args.payload);
    case "update": {
      const updated = await invoke<boolean>("update_event", request.args);
      if (!updated) throw new Error("日程已移除，请返回列表刷新。");
      return true;
    }
    default:
      throw new Error("无法识别原生日历请求");
  }
}

async function onRequest(session: Session, request: Request) {
  if (current !== session) return;
  let json = "null";
  let error: string | undefined;
  try {
    json = JSON.stringify(await dispatch(request, session));
  } catch (cause) {
    error = cause instanceof Error ? cause.message : String(cause);
  }
  if (current !== session) return;
  if (!error && (request.action === "add" || request.action === "update")) {
    // 已写入的数据保持成功；视图刷新失败不应引导用户重复新增。
    try { session.hooks.changed(); } catch (cause) { console.warn("日程视图刷新失败", cause); }
  }
  try {
    await invoke(plugin + "reply", { id: request.id, json, error });
  } catch (cause) {
    if (current === session) console.warn("原生界面接收结果失败", cause);
  }
}

export async function startIosShell(route: IosRoute, hooks: ShellHooks): Promise<boolean> {
  if (!isIOS || !isTauri) return false;
  const previous = current;
  const session = { hooks };
  current = session;
  return enqueue(async () => {
    if (previous) await invoke(plugin + "stop");
    if (current !== session) return false;
    try {
      const channel = new Channel<Request>(request => onRequest(session, request));
      await invoke(plugin + "start", { route, channel });
      return current === session;
    } catch (cause) {
      if (current === session) current = undefined;
      console.warn("iOS 系统导航未能启动", cause);
      return false;
    }
  });
}

export async function selectIosRoute(route: IosRoute): Promise<void> {
  const session = current;
  if (!session) return;
  await enqueue(async () => {
    if (current === session) await invoke(plugin + "select", { route });
  });
}

export async function stopIosShell(): Promise<void> {
  if (!current) return;
  current = undefined;
  await enqueue(() => invoke<void>(plugin + "stop"));
}
