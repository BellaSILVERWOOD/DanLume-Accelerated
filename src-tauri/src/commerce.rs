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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_support_message_is_rejected() {
        assert!(send_support("consult", "", " ").is_err());
    }
}
