//! 多端同步（桌面端）：把本地比游标新的日程和删除墓碑推给 `/api/v1/sync`，
//! 再把服务器回来的记录按「后写胜出」合并进本地库。
//!
//! 契约见 `_开发文档.md` §13：稳定 `uid`、UTC ISO 的 `updated_at`、墓碑 `deleted=true`。
//! 游标存在 settings 的 `sync_cursor`（服务器回的 `server_time`）。

use serde_json::{json, Value};
use std::collections::HashSet;

/// 稳定的 FNV-1a 64 位哈希，用来给作业 / 通知生成确定性 uid：
/// 同一条数据每次同步 uid 不变，服务器按 (账号, kind, uid) 去重，不会越推越多。
fn fnv1a(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= 0x1f;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// G13：把缓存的「最近作业」（eLearning To Do）打包成 `kind=homework` 的同步条目。
/// 桌面端是作业的生产者，手机端只拉不推；uid 由 (标题, 课程, 截止, 链接) 稳定算出。
fn homework_items(store: &crate::store::Store) -> Vec<Value> {
    let now = crate::now_iso();
    let mut out = Vec::new();
    for item in crate::elearn::cached_items(store) {
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let course = item.get("course").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let due = item.get("due").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let due_at = item.get("due_at").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let kind = item.get("kind").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if title.is_empty() {
            continue;
        }
        let uid = format!("hw-{}", fnv1a(&[&title, &course, &due_at, &url]));
        let payload = json!({
            "title": title,
            "course": course,
            "due": due,
            "due_at": due_at,
            "url": url,
            "kind": kind,
        });
        out.push(json!({
            "kind": "homework",
            "uid": uid,
            "payload": payload.to_string(),
            "updated_at": now,
            "deleted": false,
        }));
    }
    out
}

/// G13：把本地「教务 / 校园」类通知打包成 `kind=campus_notice` 的同步条目。
/// 用和 `notice_only_edu` 同一把筛子，只推像教务的通知，不推订阅的其它站点。
fn campus_notice_items(store: &crate::store::Store) -> Vec<Value> {
    let now = crate::now_iso();
    let mut out = Vec::new();
    let Ok(rows) = store.notice_list(1000, false) else {
        return out;
    };
    for row in rows {
        let title = row.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = row.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let published = row
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let source = row.get("source").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if title.is_empty() || !crate::notices_auto::looks_edu(&url, &title) {
            continue;
        }
        let uid = format!("nt-{}", fnv1a(&[&title, &url]));
        let payload = json!({
            "title": title,
            "url": url,
            "published_at": published,
            "source": source,
        });
        out.push(json!({
            "kind": "campus_notice",
            "uid": uid,
            "payload": payload.to_string(),
            "updated_at": now,
            "deleted": false,
        }));
    }
    out
}

/// 读上次成功推送后记下的 uid 快照（存 settings，JSON 数组）。
fn pushed_snapshot(store: &crate::store::Store, key: &str) -> Vec<String> {
    match store.setting(key) {
        Some(text) => serde_json::from_str::<Vec<String>>(&text).unwrap_or_default(),
        None => Vec::new(),
    }
}

/// 把本次成功推送的 uid 集合写回快照，下次据此算出「消失的条目 → 墓碑」。
fn save_pushed_snapshot(store: &crate::store::Store, key: &str, uids: &[String]) {
    let text = serde_json::to_string(uids).unwrap_or_else(|_| "[]".to_string());
    let _ = store.set_setting(key, &text);
}

/// 上次推过、这次没有的 uid → 墓碑。守卫：当前集合为空时不推任何墓碑——
/// 本地缓存被清空 / 从没拉取时，宁可让手机端留着旧条目，也不能把它有的数据一并删光。
fn disappeared(prev: &[String], current: &HashSet<String>) -> Vec<String> {
    if current.is_empty() {
        return Vec::new();
    }
    prev.iter()
        .filter(|uid| !current.contains(uid.as_str()))
        .cloned()
        .collect()
}

/// 同步一次，返回给前端的摘要
pub fn sync_now() -> Result<Value, String> {
    let store = crate::get_store();
    let cursor = store.setting("sync_cursor").unwrap_or_default();

    let mut items: Vec<Value> = Vec::new();
    for row in store.sync_events_since(&cursor).map_err(|e| e.to_string())? {
        let payload = json!({
            "title": row.title,
            "description": row.description,
            "date": row.date,
            "start_time": row.start_time,
            "end_time": row.end_time,
            "remind_minutes": row.remind_minutes,
            "color": row.color,
            "done": row.done,
            "repeat": row.repeat,
            "repeat_until": row.repeat_until,
            "done_dates": row.done_dates,
            "repeat_skip": row.repeat_skip,
        });
        items.push(json!({
            "kind": "event",
            "uid": row.uid,
            "payload": payload.to_string(),
            "updated_at": row.updated_at,
            "deleted": false,
        }));
    }
    for (uid, deleted_at) in store
        .sync_tombstones_since(&cursor)
        .map_err(|e| e.to_string())?
    {
        items.push(json!({
            "kind": "event",
            "uid": uid,
            "payload": "{}",
            "updated_at": deleted_at,
            "deleted": true,
        }));
    }

    // G13：把「最近作业」和「教务通知」也一起推上去（桌面端是生产者，手机端只拉）。
    let homework = homework_items(&store);
    let notices = campus_notice_items(&store);
    let hw_uids: Vec<String> = homework
        .iter()
        .filter_map(|v| v.get("uid").and_then(|u| u.as_str()).map(|s| s.to_string()))
        .collect();
    let nt_uids: Vec<String> = notices
        .iter()
        .filter_map(|v| v.get("uid").and_then(|u| u.as_str()).map(|s| s.to_string()))
        .collect();
    let pushed_homework = homework.len();
    let pushed_notices = notices.len();
    items.extend(homework);
    items.extend(notices);

    // G13 墓碑：本地已经消失的作业 / 通知要推 deleted=true，否则手机端会永远留着旧条目。
    // disappeared() 自带「当前集合为空不推」的守卫，防止缓存被清空时误删手机端全部数据。
    let now = crate::now_iso();
    let hw_set: HashSet<String> = hw_uids.iter().cloned().collect();
    let nt_set: HashSet<String> = nt_uids.iter().cloned().collect();
    for uid in disappeared(&pushed_snapshot(&store, "sync_pushed_homework"), &hw_set) {
        items.push(json!({
            "kind": "homework",
            "uid": uid,
            "payload": "{}",
            "updated_at": now,
            "deleted": true,
        }));
    }
    for uid in disappeared(&pushed_snapshot(&store, "sync_pushed_notices"), &nt_set) {
        items.push(json!({
            "kind": "campus_notice",
            "uid": uid,
            "payload": "{}",
            "updated_at": now,
            "deleted": true,
        }));
    }

    let pushed = items.len();
    let body = json!({ "since": cursor, "items": items });
    let reply = crate::account::post_json_auth(&store, "/api/v1/sync", &body)
        .map_err(|e| e.to_string())?;
    let server_time = reply
        .get("server_time")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();

    let mut applied = 0usize;
    if let Some(list) = reply.get("items").and_then(|value| value.as_array()) {
        for item in list {
            let kind = item.get("kind").and_then(|value| value.as_str()).unwrap_or("");
            if kind == "campus_notice" {
                // 手机端/其他端推上来的教务通知：落进本地通知表，和本地抓到的走同一套展示
                if item.get("deleted").and_then(|v| v.as_bool()).unwrap_or(false) {
                    continue;
                }
                if let Some(payload) = item
                    .get("payload")
                    .and_then(|v| v.as_str())
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                {
                    let field = |key: &str| {
                        payload.get(key).and_then(|v| v.as_str()).unwrap_or("")
                    };
                    let title = field("title");
                    if !title.is_empty() {
                        let source = {
                            let raw = field("source");
                            if raw.is_empty() { "campus".to_string() } else { raw.to_string() }
                        };
                        let _ = store.add_notice(&source, title, field("url"), field("published_at"));
                        applied += 1;
                    }
                }
                continue;
            }
            if kind != "event" {
                continue;
            }
            let uid = item.get("uid").and_then(|value| value.as_str()).unwrap_or("");
            let updated_at = item
                .get("updated_at")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let deleted = item
                .get("deleted")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            if uid.is_empty() || updated_at.is_empty() {
                continue;
            }
            let payload: Value = item
                .get("payload")
                .and_then(|value| value.as_str())
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or(Value::Null);
            store
                .sync_apply_event(uid, &payload, updated_at, deleted)
                .map_err(|e| e.to_string())?;
            applied += 1;
        }
    }

    if !server_time.is_empty() {
        let _ = store.set_setting("sync_cursor", &server_time);
    }
    // 推送成功才把 uid 快照写回：失败时保留旧快照，下次同步重算墓碑，不会误删。
    save_pushed_snapshot(&store, "sync_pushed_homework", &hw_uids);
    save_pushed_snapshot(&store, "sync_pushed_notices", &nt_uids);
    Ok(json!({
        "ok": true,
        "pushed": pushed,
        "pushed_homework": pushed_homework,
        "pushed_notices": pushed_notices,
        "applied": applied,
        "server_time": server_time,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> crate::store::Store {
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        crate::store::Store::open().expect("建临时库失败")
    }

    #[test]
    fn recurring_events_survive_sync_from_older_clients() {
        let store = crate::store::Store::open_at(std::path::Path::new(":memory:")).unwrap();
        let mut data = json!({"title":"组会","date":"2026-12-01","repeat":"weekly",
            "repeat_until":"2026-12-22","done_dates":"2026-12-08","repeat_skip":"2026-12-15"});
        store.sync_apply_event("series", &data, "2026-12-01T00:00:00Z", false).unwrap();
        let legacy = json!({"title":"组会更新","date":"2026-12-01"});
        store.sync_apply_event("series", &legacy, "2026-12-02T00:00:00Z", false).unwrap();
        let row = store.sync_events_since("").unwrap().pop().unwrap();
        assert_eq!(row.repeat, "weekly");
        assert_eq!(row.repeat_until, "2026-12-22");
        assert_eq!(row.done_dates, "2026-12-08");
        assert_eq!(row.repeat_skip, "2026-12-15");
        assert!(store.events_on("2026-12-08").unwrap()[0].done);
        assert!(store.events_on("2026-12-15").unwrap().is_empty());
        data["repeat_skip"] = json!("");
        store.sync_apply_event("series", &data, "2026-12-03T00:00:00Z", false).unwrap();
        assert_eq!(store.events_on("2026-12-15").unwrap().len(), 1);
    }

    #[test]
    fn sync_apply_event_inserts_then_updates() {
        let store = temp_store("danlume-sync-apply");
        let payload = json!({
            "title": "同步来的日程",
            "description": "",
            "date": "2026-11-24",
            "start_time": "09:00",
            "end_time": "10:00",
            "remind_minutes": 10,
            "color": "violet",
            "done": false,
        });
        store
            .sync_apply_event("uid-1", &payload, "2026-11-24T01:00:00Z", false)
            .unwrap();
        assert_eq!(store.events_on("2026-11-24").unwrap().len(), 1);
        // 更旧的时间戳不会覆盖
        let older = json!({"title": "旧标题", "date": "2026-11-24"});
        store
            .sync_apply_event("uid-1", &older, "2026-11-23T01:00:00Z", false)
            .unwrap();
        let rows = store.events_on("2026-11-24").unwrap();
        assert_eq!(rows[0].title, "同步来的日程");
        // 更新的会覆盖
        let newer = json!({"title": "新标题", "date": "2026-11-24", "start_time": "11:00", "end_time": "12:00"});
        store
            .sync_apply_event("uid-1", &newer, "2026-11-25T01:00:00Z", false)
            .unwrap();
        let rows = store.events_on("2026-11-24").unwrap();
        assert_eq!(rows[0].title, "新标题");
        // 墓碑删除
        store
            .sync_apply_event("uid-1", &Value::Null, "2026-11-26T01:00:00Z", true)
            .unwrap();
        assert!(store.events_on("2026-11-24").unwrap().is_empty());
    }

    #[test]
    fn delete_records_tombstone() {
        let store = temp_store("danlume-sync-tombstone");
        let id = store
            .add_event(&crate::store::EventInput {
                title: Some("要删的".to_string()),
                description: None,
                date: Some("2026-11-24".to_string()),
                start_time: None,
                end_time: None,
                remind_minutes: None,
                clear_remind: false,
                color: None,
                done: None,
                repeat: None,
            })
            .unwrap();
        assert!(store.delete_event(id).unwrap());
        let tombstones = store.sync_tombstones_since("2000-01-01T00:00:00Z").unwrap();
        assert_eq!(tombstones.len(), 1);
    }

    #[test]
    fn fnv1a_is_stable_and_distinct() {
        let a = fnv1a(&["线性代数", "第11周作业", "2026-11-30T15:59:59Z"]);
        let b = fnv1a(&["线性代数", "第11周作业", "2026-11-30T15:59:59Z"]);
        let c = fnv1a(&["线性代数", "第12周作业", "2026-11-30T15:59:59Z"]);
        assert_eq!(a, b, "同输入同 uid");
        assert_ne!(a, c, "不同输入不同 uid");
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn homework_items_push_stable_uid_and_payload() {
        let store = temp_store("danlume-sync-homework");
        store
            .set_setting(
                "homework_assignments",
                r#"[{"title":"第11周作业","course":"线性代数","due":"2026-11-30","due_at":"2026-11-30T15:59:59Z","url":"https://x","kind":"assignment"}]"#,
            )
            .unwrap();
        let items = homework_items(&store);
        assert_eq!(items.len(), 1);
        let one = &items[0];
        assert_eq!(one.get("kind").and_then(|v| v.as_str()), Some("homework"));
        assert!(one.get("uid").and_then(|v| v.as_str()).unwrap_or("").starts_with("hw-"));
        let payload: Value =
            serde_json::from_str(one.get("payload").and_then(|v| v.as_str()).unwrap()).unwrap();
        assert_eq!(payload["title"], "第11周作业");
        assert_eq!(payload["course"], "线性代数");
        // 再跑一次 uid 不变（去重去重的关键）
        let again = homework_items(&store);
        assert_eq!(again[0]["uid"], one["uid"]);
    }

    #[test]
    fn campus_notice_items_only_push_edu() {
        let store = temp_store("danlume-sync-notice");
        store
            .add_notice("notice", "选课通知", "https://jwc.fudan.edu.cn/x", "2026-11-28")
            .unwrap();
        store
            .add_notice("notice", "某商业站", "https://news.example.com/y", "2026-11-28")
            .unwrap();
        let items = campus_notice_items(&store);
        assert_eq!(items.len(), 1, "只推像教务的通知");
        let one = &items[0];
        assert_eq!(one.get("kind").and_then(|v| v.as_str()), Some("campus_notice"));
        assert!(one.get("uid").and_then(|v| v.as_str()).unwrap_or("").starts_with("nt-"));
        let payload: Value =
            serde_json::from_str(one.get("payload").and_then(|v| v.as_str()).unwrap()).unwrap();
        assert_eq!(payload["title"], "选课通知");
    }

    #[test]
    fn disappeared_returns_missing_uids_but_not_on_empty_current() {
        let prev = vec!["hw-a".to_string(), "hw-b".to_string(), "hw-c".to_string()];
        let mut current = HashSet::new();
        current.insert("hw-a".to_string());
        current.insert("hw-c".to_string());
        // 少了 b → 只推 b 的墓碑
        assert_eq!(disappeared(&prev, &current), vec!["hw-b".to_string()]);

        // 当前集合为空（缓存被清空 / 从没拉过）→ 不推任何墓碑
        let empty = HashSet::new();
        assert!(disappeared(&prev, &empty).is_empty());

        // 首次同步（上次快照为空）→ 不推墓碑
        assert!(disappeared(&[], &current).is_empty());
    }

    #[test]
    fn pushed_snapshot_roundtrips() {
        let store = temp_store("danlume-sync-snapshot");
        let uids = vec!["hw-a".to_string(), "nt-b".to_string()];
        save_pushed_snapshot(&store, "sync_pushed_homework", &uids);
        assert_eq!(pushed_snapshot(&store, "sync_pushed_homework"), uids);
        // 没写过的键返回空
        assert!(pushed_snapshot(&store, "sync_pushed_notices").is_empty());
    }
}
