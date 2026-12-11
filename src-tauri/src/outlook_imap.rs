//! Microsoft device authorization for the desktop IMAP inbox.
use crate::{secrets, store::Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    sync::Mutex,
    time::{Duration, Instant},
};

const BASE: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
const SCOPE: &str = "https://outlook.office.com/IMAP.AccessAsUser.All offline_access";
const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";

#[derive(Deserialize, Serialize)]
struct Grant {
    client: String,
    refresh: String,
}

struct Pending {
    id: String,
    client: String,
    user: String,
    device: String,
    expires: Instant,
    next: Instant,
    interval: Duration,
}

struct Cached {
    user: String,
    token: String,
    expires: Instant,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
// Refresh requests are serialized: a rotated refresh token must be persisted before reuse.
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

pub fn supported(host: &str, port: u16) -> bool {
    port == 993 && host.trim().eq_ignore_ascii_case("outlook.office365.com")
}

fn key(user: &str) -> String {
    format!("secret:outlook_imap:{}", user.trim().to_lowercase())
}

pub fn linked(store: &Store, user: &str) -> bool {
    store.setting(&key(user)).is_some_and(|s| !s.is_empty())
}

fn saved_user(store: &Store) -> Result<String, String> {
    let host = store.setting("imap_host").unwrap_or_default();
    let port = store.setting("imap_port").unwrap_or_default();
    if !supported(&host, port.parse().unwrap_or(993)) {
        return Err("请先将收件服务器保存为 outlook.office365.com，端口 993".into());
    }
    let user = store
        .setting("imap_user")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    if !user.contains('@') || user.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("请先保存 Outlook 收件邮箱地址".into());
    }
    Ok(user)
}

fn post(store: &Store, endpoint: &str, form: &[(&str, &str)]) -> Result<Value, String> {
    let url = format!("{BASE}/{endpoint}");
    let builder = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .redirects(0);
    let req = crate::net::with_proxy(builder, store, &url)
        .build()
        .post(&url);
    let response = match req.send_form(form) {
        Ok(resp) => resp,
        Err(ureq::Error::Status(_, resp)) => resp,
        Err(_) => return Err("连接微软授权服务失败，请检查网络".into()),
    };
    response
        .into_json()
        .map_err(|_| "微软授权服务返回了无效数据".into())
}

fn required<'a>(data: &'a Value, field: &str) -> Result<&'a str, String> {
    data[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "微软授权响应不完整，请重新授权".into())
}

fn persist(store: &Store, user: &str, grant: &Grant) -> Result<(), String> {
    let payload = serde_json::to_string(grant).map_err(|_| "授权信息编码失败")?;
    let protected = secrets::protect(&payload)?;
    if !(protected.starts_with("dpapi:") || protected.starts_with(secrets::APPLE_PREFIX)) {
        return Err("系统凭据保护不可用，无法保存 Outlook 授权".into());
    }
    store
        .set_setting(&key(user), &protected)
        .map_err(|e| e.to_string())
}

fn begin(store: &Store, client: &str) -> Result<Value, String> {
    let user = saved_user(store)?;
    let client = client.trim();
    let parts: Vec<_> = client.split('-').collect();
    if parts.iter().map(|p| p.len()).ne([8, 4, 4, 4, 12])
        || !parts
            .iter()
            .all(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("请输入应用注册页的客户端 ID（GUID）".into());
    }
    let mut pending = PENDING.lock().map_err(|_| "授权状态不可用")?;
    let data = post(
        store,
        "devicecode",
        &[("client_id", client), ("scope", SCOPE)],
    )?;
    if data.get("error").is_some() {
        return Err("微软未接受该应用，请检查客户端 ID、公共客户端设置及 IMAP 委托权限".into());
    }
    let code = required(&data, "user_code")?;
    let device = required(&data, "device_code")?;
    let interval = Duration::from_secs(data["interval"].as_u64().unwrap_or(5).clamp(1, 300));
    let expiry = Duration::from_secs(data["expires_in"].as_u64().unwrap_or(900).min(3600));
    let now = Instant::now();
    let id = format!("{:032x}", rand::random::<u128>());
    *pending = Some(Pending {
        id: id.clone(),
        client: client.into(),
        user: user.clone(),
        device: device.into(),
        expires: now + expiry,
        next: now + interval,
        interval,
    });
    Ok(json!({"id":id,"user":user,"code":code,"wait":interval.as_secs()}))
}

fn poll(store: &Store, id: &str) -> Result<Value, String> {
    let mut slot = PENDING.lock().map_err(|_| "授权状态不可用")?;
    let flow = slot
        .as_mut()
        .filter(|p| p.id == id)
        .ok_or("授权已结束，请重新开始")?;
    if Instant::now() >= flow.expires || saved_user(store).ok().as_ref() != Some(&flow.user) {
        *slot = None;
        return Err("授权已过期或收件账号已切换，请重新开始".into());
    }
    let remaining = flow.next.saturating_duration_since(Instant::now());
    if !remaining.is_zero() {
        return Ok(json!({"wait":remaining.as_secs()+1}));
    }
    let data = post(
        store,
        "token",
        &[
            ("client_id", &flow.client),
            ("grant_type", GRANT_TYPE),
            ("device_code", &flow.device),
        ],
    )?;
    match data["error"].as_str() {
        Some("authorization_pending") => {}
        Some("slow_down") => flow.interval += Duration::from_secs(5),
        Some(_) => {
            *slot = None;
            return Err("微软授权未完成或已取消，可以重新开始".into());
        }
        None => {
            let refresh = required(&data, "refresh_token")?;
            let mut cache = CACHE.lock().map_err(|_| "授权缓存不可用")?;
            persist(
                store,
                &flow.user,
                &Grant {
                    client: flow.client.clone(),
                    refresh: refresh.into(),
                },
            )?;
            *cache = None;
            *slot = None;
            return Ok(json!({"done":true}));
        }
    }
    flow.next = Instant::now() + flow.interval;
    Ok(json!({"wait":flow.interval.as_secs()}))
}

pub fn access(store: &Store, user: &str) -> Result<String, String> {
    let user = user.trim().to_lowercase();
    let mut cache = CACHE.lock().map_err(|_| "授权缓存不可用")?;
    if let Some(c) = cache
        .as_ref()
        .filter(|c| c.user == user && Instant::now() < c.expires)
    {
        return Ok(c.token.clone());
    }
    let ciphertext = store
        .setting(&key(&user))
        .ok_or("请先授权 Outlook 收件箱")?;
    let grant: Grant = serde_json::from_str(&secrets::unprotect(&ciphertext)?)
        .map_err(|_| "请重新授权 Outlook 收件箱")?;
    let data = post(
        store,
        "token",
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &grant.client),
            ("refresh_token", &grant.refresh),
        ],
    )?;
    if data["error"].is_string() {
        return Err("Outlook 续期失败，请在收件箱设置里重新授权".into());
    }
    let token = required(&data, "access_token")?.to_owned();
    if let Some(rotated) = data["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty() && *s != grant.refresh)
    {
        persist(
            store,
            &user,
            &Grant {
                client: grant.client,
                refresh: rotated.into(),
            },
        )?;
    }
    let lifetime = data["expires_in"]
        .as_u64()
        .unwrap_or(0)
        .min(86400)
        .saturating_sub(90);
    *cache = Some(Cached {
        user,
        token: token.clone(),
        expires: Instant::now() + Duration::from_secs(lifetime),
    });
    Ok(token)
}

pub struct Xoauth<'a> {
    user: &'a str,
    token: &'a str,
    sent: Cell<bool>,
}
impl<'a> Xoauth<'a> {
    pub fn new(user: &'a str, token: &'a str) -> Self {
        Self {
            user,
            token,
            sent: Cell::new(false),
        }
    }
}
impl imap::Authenticator for Xoauth<'_> {
    type Response = String;
    fn process(&self, challenge: &[u8]) -> String {
        if !challenge.is_empty() || self.sent.replace(true) {
            return String::new();
        }
        format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
    }
}

#[tauri::command]
pub async fn outlook_imap_auth(
    webview: tauri::Webview,
    action: String,
    value: String,
) -> Result<Value, String> {
    let url = webview.url().map_err(|_| "无法识别授权窗口")?;
    let trusted = matches!(
        (url.scheme(), url.host_str()),
        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
    ) || (cfg!(debug_assertions)
        && url.scheme() == "http"
        && url.host_str() == Some("localhost")
        && url.port() == Some(5273));
    if webview.label() != "main" || !trusted {
        return Err("请从旦光主窗口的收件箱设置授权".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let store = crate::get_store();
        match action.as_str() {
            "status" => {
                let user = saved_user(store).unwrap_or_default();
                Ok(json!({"linked":!user.is_empty() && linked(store,&user),"user":user}))
            }
            "begin" => begin(store, &value),
            "poll" => poll(store, &value),
            "cancel" => {
                let mut slot = PENDING.lock().map_err(|_| "授权状态不可用")?;
                if slot.as_ref().is_some_and(|p| p.id == value) {
                    *slot = None;
                }
                Ok(json!({}))
            }
            "disconnect" => {
                let user = saved_user(store)?;
                if value != user {
                    return Err("收件账号已变化，请重新打开设置".into());
                }
                let mut pending = PENDING.lock().map_err(|_| "授权状态不可用")?;
                let mut cache = CACHE.lock().map_err(|_| "授权缓存不可用")?;
                store
                    .set_setting(&key(&user), "")
                    .map_err(|e| e.to_string())?;
                if pending.as_ref().is_some_and(|p| p.user == user) {
                    *pending = None;
                }
                *cache = None;
                Ok(json!({}))
            }
            _ => Err("未知的授权操作".into()),
        }
    })
    .await
    .map_err(|_| "授权任务未能完成".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use imap::Authenticator;
    #[test]
    fn limit_token_to_microsoft_imap_tls() {
        assert!(supported("Outlook.Office365.com", 993));
        assert!(!supported("outlook.office365.com.invalid", 993));
        assert!(!supported("outlook.office365.com", 143));
    }
    #[test]
    fn sasl_responds_only_to_initial_challenge() {
        let auth = Xoauth::new("demo@example.edu", "sample");
        assert_eq!(
            auth.process(&[]),
            "user=demo@example.edu\x01auth=Bearer sample\x01\x01"
        );
        assert_eq!(auth.process(b"error"), "");
        assert_eq!(auth.process(&[]), "");
        assert_eq!(
            key(" DEMO@example.edu "),
            "secret:outlook_imap:demo@example.edu"
        );
    }
}
