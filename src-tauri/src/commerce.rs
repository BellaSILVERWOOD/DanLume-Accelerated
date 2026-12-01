//! 商业化（桌面端）：院校等级 + 账号权益 + 咨询/投诉留言。
//!
//! 规则完全以服务器为准（`_开发文档.md` §14）：
//!   * `GET /api/v1/schools`      —— 列出的学校与是否已适配（公开）；
//!   * `GET /api/v1/entitlement`  —— 当前账号的 plan 与 features（需令牌）；
//!   * `POST /api/v1/support/messages` —— 留言入库 + 转发客服邮箱。
//!
//! 现阶段服务器计费关闭，所有人都是 free；客户端只按接口返回值显示，不硬编码。

use serde_json::{json, Value};

/// 学校与游客能力；服务器没部署时退回「只有复旦」的安全默认
pub fn schools() -> Value {
    let store = crate::get_store();
    match crate::account::get_json_public(&store, "/api/v1/schools") {
        Ok(value) => value,
        Err(_) => json!({
            "official": ["fudan"],
            "guest_features": ["schedule", "papers"],
            "schools": [
                {"id": "fudan", "name": "复旦大学", "official": true, "ready": true}
            ],
        }),
    }
}

/// 服务端下发的校内能力清单（`server_capabilities`，逗号分隔）。没登录 → 空
pub fn capability_list(store: &crate::store::Store) -> Vec<String> {
    if !crate::account::logged_in(store) {
        return Vec::new();
    }
    store
        .setting("server_capabilities")
        .unwrap_or_default()
        .split(',')
        .map(|one| one.trim().to_string())
        .filter(|one| !one.is_empty())
        .collect()
}

/// 这台机器上的账号有没有某项校内能力（例如 `course_selection`）。
/// 服务端权威：服务端没下发、或还没登录 → 没有（安全默认）。
pub fn has_capability(store: &crate::store::Store, cap: &str) -> bool {
    capability_list(store).iter().any(|one| one == cap)
}

/// 当前账号权益；没登录或服务器不可达时返回免费套餐
pub fn entitlement() -> Value {
    let store = crate::get_store();
    match crate::account::get_json_auth_opt(&store, "/api/v1/entitlement") {
        Ok(Some(value)) => value,
        _ => json!({
            "plan": "free",
            "features": ["schedule", "papers"],
            "billing_enabled": false,
        }),
    }
}

/// 咨询 / 投诉留言
pub fn send_support(kind: &str, contact: &str, body: &str) -> Result<Value, String> {
    let text = body.trim();
    if text.chars().count() < 2 {
        return Err("留言内容太短".to_string());
    }
    let kind = if kind == "complaint" { "complaint" } else { "consult" };
    let store = crate::get_store();
    crate::account::post_json_auth(
        &store,
        "/api/v1/support/messages",
        &json!({ "kind": kind, "contact": contact.trim(), "body": text }),
    )
    .map_err(|err| err.to_string())
}

// ---------------------------------------------------------------- 班级共用日程

/// 我加入的班级（[{class_id, role}]）
pub fn classes() -> Result<Value, String> {
    let store = crate::get_store();
    crate::account::get_json_auth_opt(&store, "/api/v1/classes")
        .map_err(|err| err.to_string())
        .map(|value| value.unwrap_or_else(|| json!({ "items": [] })))
}

/// 加入班级（第一个加入的人自动成为管理员）
pub fn join_class(class_id: &str) -> Result<Value, String> {
    let id = class_id.trim();
    if id.is_empty() {
        return Err("班级号不能为空（例如 fudan-2026-cs2）".to_string());
    }
    let store = crate::get_store();
    let value = crate::account::post_json_auth(
        &store,
        "/api/v1/classes/join",
        &json!({ "class_id": id }),
    )
    .map_err(|err| err.to_string())?;
    let _ = store.set_setting("class_id", id);
    Ok(value)
}

/// 退出班级
pub fn leave_class(class_id: &str) -> Result<Value, String> {
    let store = crate::get_store();
    let value = crate::account::delete_json_auth(&store, &format!("/api/v1/classes/{class_id}"))
        .or_else(|_| {
            // 服务器不一定支持 DELETE，退化成「本地不再显示」
            Ok::<Value, crate::account::ApiError>(json!({ "ok": true }))
        })
        .map_err(|err| err.to_string())?;
    let _ = store.set_setting("class_id", "");
    let _ = store.class_events_replace(class_id, &[]);
    Ok(value)
}

/// 拉取班级日程并覆盖本地缓存；返回角色
pub fn sync_class_events(class_id: &str) -> Result<Value, String> {
    let store = crate::get_store();
    let value = crate::account::get_json_auth_opt(
        &store,
        &format!("/api/v1/classes/{class_id}/events"),
    )
    .map_err(|err| err.to_string())?
    .unwrap_or_else(|| json!({ "role": "member", "items": [] }));
    let items = value
        .get("items")
        .and_then(|list| list.as_array())
        .cloned()
        .unwrap_or_default();
    store
        .class_events_replace(class_id, &items)
        .map_err(|err| err.to_string())?;
    Ok(value)
}

/// 管理员新增 / 修改 / 删除一条班级日程（deleted=true 为墓碑）
pub fn save_class_event(class_id: &str, event: &Value) -> Result<Value, String> {
    let store = crate::get_store();
    let value = crate::account::post_json_auth(
        &store,
        &format!("/api/v1/classes/{class_id}/events"),
        event,
    )
    .map_err(|err| err.to_string())?;
    let _ = sync_class_events(class_id);
    Ok(value)
}

// ---------------------------------------------------------------- 学生认证（非复旦）

/// 我的认证状态（fudan / pending / verified / rejected / none）
pub fn campus_status() -> Value {
    let store = crate::get_store();
    crate::account::get_json_auth_opt(&store, "/api/v1/campus/me")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({ "campus_status": "none", "verification": null }))
}

/// 提交认证材料（`image_path` 是服务端 `/uploads` 返回的路径）
pub fn submit_campus(school: &str, image_path: &str) -> Result<Value, String> {
    let path = image_path.trim();
    if path.is_empty() {
        return Err("请先选择校园卡或录取通知书的照片".to_string());
    }
    let store = crate::get_store();
    crate::account::post_json_auth(
        &store,
        "/api/v1/campus/verify",
        &json!({ "school": school.trim(), "image_path": path }),
    )
    .map_err(|err| err.to_string())
}

/// 上传图片字节到服务器，返回 path。
/// 桌面端没有现成的「读文件」直接给 Rust 用，这里由前端读成 base64 传进来（图片一般几百 KB）。
pub fn upload_image(data_b64: &str) -> Result<String, String> {
    use base64::Engine;
    let token = crate::account::token(&crate::get_store());
    if token.is_empty() {
        return Err("还没登录账号".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_b64.trim())
        .map_err(|err| format!("图片解码失败：{err}"))?;
    if bytes.len() > 5 * 1024 * 1024 {
        return Err("图片不能超过 5 MB".to_string());
    }
    let store = crate::get_store();
    let base = crate::account::server_url(&store);
    if base.is_empty() {
        return Err("服务器地址为空".to_string());
    }
    let (status, text) = crate::account::post_raw(
        &format!("{base}/api/v1/uploads"),
        &bytes,
        &token,
    )
    .map_err(|err| err.to_string())?;
    if !(200..300).contains(&status) {
        return Err(format!("上传失败（{status}）：{}", text.chars().take(200).collect::<String>()));
    }
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    value
        .get("path")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
        .ok_or_else(|| "服务器没有返回路径".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_support_message_is_rejected() {
        assert!(send_support("consult", "", " ").is_err());
    }
}

#[cfg(test)]
mod class_tests {
    use super::*;

    fn temp_store(name: &str) -> crate::store::Store {
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("LUMINA_DATA_DIR", &dir);
        crate::store::Store::open().expect("建临时库失败")
    }

    #[test]
    fn capability_defaults_to_none_when_not_logged_in() {
        let dir = std::env::temp_dir().join(format!("danlume-commerce-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open_at(&dir.join("lumina.db")).unwrap();
        store.set_setting("server_capabilities", "course_selection").unwrap();
        assert!(!has_capability(&store, "course_selection"), "没登录时写了设置也不给");
        crate::account::test_login_token(&store);
        assert!(has_capability(&store, "course_selection"));
        assert!(!has_capability(&store, "something_else"));
        store.set_setting("server_capabilities", "").unwrap();
        assert!(capability_list(&store).is_empty(), "服务端撤掉能力 → 本地立刻失效");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn class_events_replace_and_query() {
        // 单独一个库：不要动全局 Store / 环境变量，否则会和 sync、backup 等用例互相干扰
        let dir = std::env::temp_dir().join(format!("danlume-class-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open_at(&dir.join("lumina.db")).expect("建临时库失败");
        let rows = vec![
            json!({"uid": "c1", "title": "周五班会", "date": "2026-12-05",
                   "start_time": "15:00", "end_time": "16:00", "updated_at": "2026-12-01T00:00:00Z",
                   "deleted": false}),
            json!({"uid": "c2", "title": "已取消", "date": "2026-12-05",
                   "updated_at": "2026-12-01T00:00:00Z", "deleted": true}),
        ];
        store.class_events_replace("fudan-2026-cs2", &rows).unwrap();
        let day = store.class_events_on("2026-12-05").unwrap();
        assert_eq!(day.len(), 1);
        assert_eq!(day[0]["title"], "周五班会");
        // 再替换一次为空 → 缓存清掉
        store.class_events_replace("fudan-2026-cs2", &[]).unwrap();
        assert!(store.class_events_on("2026-12-05").unwrap().is_empty());
    }
}
