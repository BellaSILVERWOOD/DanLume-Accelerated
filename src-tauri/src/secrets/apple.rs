use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::{rngs::OsRng, RngCore};
use rusqlite::Connection;

use super::{is_secret_setting, APPLE_PREFIX, B64_PREFIX, DPAPI_PREFIX};

// The generic password contains one AES key. Rotating tokens or saving large
// session cookies only changes their authenticated ciphertext in SQLite.
#[cfg(all(any(target_os = "macos", target_os = "ios"), not(test)))]
fn key(create: bool) -> Result<[u8; 32], String> {
    use core_foundation::data::CFData;
    use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
    use security_framework::passwords::{generic_password, PasswordOptions};
    use security_framework_sys::base::{errSecDuplicateItem, errSecItemNotFound};

    const SERVICE: &str = "com.danlume.app.local-secrets";
    const ACCOUNT: &str = "aes-256-gcm-v1";
    let read = || generic_password(PasswordOptions::new_generic_password(SERVICE, ACCOUNT));
    let error = |e: security_framework::base::Error| format!("无法访问 Apple 钥匙串（{}）", e.code());
    let bytes = match read() {
        Ok(bytes) => bytes,
        Err(e) if create && e.code() == errSecItemNotFound => {
            let mut fresh = [0; 32];
            OsRng.try_fill_bytes(&mut fresh).map_err(|_| "无法生成随机密钥")?;
            let result = ItemAddOptions::new(ItemAddValue::Data {
                class: ItemClass::generic_password(),
                data: CFData::from_buffer(&fresh),
            }).set_service(SERVICE).set_account_name(ACCOUNT).add();
            match result {
                Ok(()) => return Ok(fresh),
                // Another process won the race. Never replace its key.
                Err(e) if e.code() == errSecDuplicateItem => read().map_err(error)?,
                Err(e) => return Err(error(e)),
            }
        }
        Err(e) => return Err(error(e)),
    };
    bytes.try_into().map_err(|_| "Apple 钥匙串中的加密密钥长度异常".into())
}

// Automated tests must never read from or write to the user's keychain.
#[cfg(test)]
fn key(_: bool) -> Result<[u8; 32], String> { Ok([0xa5; 32]) }

pub fn protect(secret: &str) -> Result<String, String> {
    if secret.is_empty() { return Ok(String::new()); }
    let cipher = Aes256Gcm::new(&key(true)?.into());
    let mut nonce = [0; 12];
    OsRng.try_fill_bytes(&mut nonce).map_err(|_| "无法生成随机数")?;
    let encrypted = cipher.encrypt(Nonce::from_slice(&nonce), secret.as_bytes())
        .map_err(|_| "凭据加密失败")?;
    let mut bytes = nonce.to_vec();
    bytes.extend(encrypted);
    Ok(format!("{APPLE_PREFIX}{}", STANDARD.encode(bytes)))
}

pub fn unprotect(payload: &str) -> Result<String, String> {
    let Some(body) = payload.strip_prefix(APPLE_PREFIX) else {
        if let Some(raw) = payload.strip_prefix("plain:") { return Ok(raw.to_owned()); }
        if let Some(raw) = payload.strip_prefix(B64_PREFIX) {
            return String::from_utf8(STANDARD.decode(raw).map_err(|_| "旧凭据编码无效")?)
                .map_err(|_| "旧凭据不是 UTF-8 文本".into());
        }
        if payload.starts_with(DPAPI_PREFIX) || payload.starts_with("keychain:") {
            return Err("无法在当前设备解密这项凭据".into());
        }
        return Ok(payload.to_owned());
    };
    let bytes = STANDARD.decode(body).map_err(|_| "凭据编码无效")?;
    if bytes.len() < 12 + 16 { return Err("凭据密文不完整".into()); }
    let (nonce, ciphertext) = bytes.split_at(12);
    let cipher = Aes256Gcm::new(&key(false)?.into());
    let raw = cipher.decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "凭据密文校验失败，请确认设备和钥匙串")?;
    String::from_utf8(raw).map_err(|_| "凭据不是 UTF-8 文本".into())
}

pub fn migrate_settings(conn: &mut Connection) -> Result<(), String> {
    conn.pragma_update(None, "secure_delete", "ON").map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut query = tx.prepare("SELECT key, value FROM settings WHERE length(value) > 0")
        .map_err(|e| e.to_string())?;
    let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut changes = Vec::new();
    for row in rows {
        let (name, raw) = row.map_err(|e| e.to_string())?;
        if is_secret_setting(&name) && !raw.starts_with("keychain:") && !raw.starts_with(DPAPI_PREFIX) {
            changes.push((name, protect(&unprotect(&raw)?)?));
        }
    }
    drop(query);
    let changed = !changes.is_empty();
    for (name, encrypted) in changes {
        tx.execute("UPDATE settings SET value = ?1 WHERE key = ?2", (encrypted, name))
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    if changed {
        // A second process can hold a reader on the old WAL. Checkpointing is
        // best-effort here, after the migration transaction is already durable.
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ciphertext_roundtrip_rejects_tampering() {
        let value = protect("测试密码").unwrap();
        assert_ne!(value, protect("测试密码").unwrap());
        assert_eq!(unprotect(&value).unwrap(), "测试密码");
        let mut bytes = STANDARD.decode(value.strip_prefix(APPLE_PREFIX).unwrap()).unwrap();
        bytes[12] ^= 1;
        assert!(unprotect(&format!("{APPLE_PREFIX}{}", STANDARD.encode(bytes))).is_err());
        assert!(unprotect("dpapi:opaque").is_err());
        assert!(unprotect("keychain:v2:opaque").is_err());
        assert_eq!(protect("").unwrap(), "");
    }

    #[test]
    fn migration_is_atomic_and_repeatable() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
            INSERT INTO settings VALUES ('uis_password','plain:plain:example'),
            ('server_token','b64:dG9rZW4='),('secret:bad','b64:?'),
            ('llm_profile_key_8','dpapi:existing'),('theme','plain:blue');").unwrap();
        fn read(conn: &Connection, name: &str) -> String {
            conn.query_row("SELECT value FROM settings WHERE key=?1", [name], |r| r.get(0)).unwrap()
        }
        assert!(migrate_settings(&mut conn).is_err());
        assert_eq!(read(&conn, "uis_password"), "plain:plain:example");
        conn.execute("DELETE FROM settings WHERE key='secret:bad'", []).unwrap();
        migrate_settings(&mut conn).unwrap();
        let saved = read(&conn, "uis_password");
        assert!(saved.starts_with(APPLE_PREFIX));
        assert_eq!(unprotect(&saved).unwrap(), "plain:example");
        assert_eq!(unprotect(&read(&conn, "server_token")).unwrap(), "token");
        assert_eq!(read(&conn, "llm_profile_key_8"), "dpapi:existing");
        assert_eq!(read(&conn, "theme"), "plain:blue");
        migrate_settings(&mut conn).unwrap();
        assert_eq!(read(&conn, "uis_password"), saved);
    }
}
