//! Antigravity CLI (`agy`). The Google login is an entry in the system credential
//! store. With `"modelProvider": "gemini"` it uses GEMINI_API_KEY instead, and
//! GOOGLE_GEMINI_BASE_URL for a proxy; both can only come from the environment.

use std::path::PathBuf;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::agents::claude::host;
use crate::agents::codex::email_of;
use crate::core::{Found, Kind, Live, Profile, key_of};
use crate::secret::Creds;
use crate::util::{self, Paths, Res};

const SERVICE: &str = "gemini";
const ACCOUNT: &str = "antigravity";
const UNIFIED: &str = "antigravity-unified";
const KEY: &str = "GEMINI_API_KEY";
const BASE_URL: &str = "GOOGLE_GEMINI_BASE_URL";

/// The first string called `name` anywhere in the value: the layout is undocumented.
fn search<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    match value {
        Value::Object(map) => map
            .get(name)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .or_else(|| map.values().find_map(|v| search(v, name))),
        Value::Array(list) => list.iter().find_map(|v| search(v, name)),
        _ => None,
    }
}

/// Newer versions sign in to a "unified" entry, and an empty file says to use it.
fn marker(paths: &Paths) -> PathBuf {
    paths.home.join(".gemini/antigravity-unified-session")
}

fn slot(unified: bool) -> &'static str {
    if unified { UNIFIED } else { ACCOUNT }
}

fn read_slot(creds: &dyn Creds, unified: bool) -> Res<Option<Found>> {
    let Some(raw) = creds.get(SERVICE, slot(unified))?.filter(|r| !r.trim().is_empty()) else { return Ok(None) };
    // The Go keyring library wraps values this way on macOS.
    let plain = raw.strip_prefix("go-keyring-base64:").and_then(|t| STANDARD.decode(t.trim()).ok());
    let parsed: Value = serde_json::from_slice(plain.as_deref().unwrap_or(raw.as_bytes())).unwrap_or(Value::Null);
    let email = ["id_token_email", "email"].iter().find_map(|n| search(&parsed, n)).map(String::from);
    let email = email.or_else(|| search(&parsed, "id_token").map(email_of)).unwrap_or_default();
    let identity = if email.is_empty() { search(&parsed, "refresh_token").map(fingerprint) } else { Some(email.clone()) };
    let name = if email.is_empty() { "Tài khoản Google".to_string() } else { email.clone() };
    let mut found = Found::new(Kind::Account, name, json!({ "raw": raw, "unified": unified }));
    found.identity = identity.unwrap_or_default();
    found.email = email;
    Ok(Some(found))
}

/// The login agy uses, then the one left in its other entry.
fn logins(paths: &Paths, creds: &dyn Creds) -> Res<(Option<Found>, Option<Found>)> {
    let unified = marker(paths).exists();
    let (current, other) = (read_slot(creds, unified)?, read_slot(creds, !unified)?);
    Ok(if current.is_some() { (current, other) } else { (other, None) })
}

pub fn login(paths: &Paths, creds: &dyn Creds) -> Res<Option<Found>> {
    Ok(logins(paths, creds)?.0)
}

/// Identities are saved in the clear, so a token is hashed first.
fn fingerprint(token: &str) -> String {
    use sha2::{Digest, Sha256};
    util::hex(&Sha256::digest(token.as_bytes())[..12])
}

fn remove_marker(paths: &Paths) -> Res<()> {
    match std::fs::remove_file(marker(paths)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("không chuyển được phiên Antigravity: {e}")),
        _ => Ok(()),
    }
}

pub fn clear_login(paths: &Paths, creds: &dyn Creds) -> Res<()> {
    creds.delete(SERVICE, UNIFIED)?;
    creds.delete(SERVICE, ACCOUNT)?;
    remove_marker(paths)
}

/// Puts a login back in the kind of entry it came from.
pub fn restore_login(paths: &Paths, creds: &dyn Creds, secret: &Value) -> Res<()> {
    let raw = secret["raw"].as_str().ok_or("thông tin đăng nhập đã lưu bị hỏng")?;
    let unified = secret["unified"].as_bool().unwrap_or(false);
    creds.set(SERVICE, slot(unified), raw)?;
    if unified {
        if marker(paths).exists() { Ok(()) } else { util::write(&marker(paths), b"") }
    } else {
        creds.delete(SERVICE, UNIFIED)?;
        remove_marker(paths)
    }
}

fn uses_key(paths: &Paths) -> Res<bool> {
    Ok(util::read_json(&paths.agy_settings)?.get("modelProvider").and_then(Value::as_str) == Some("gemini"))
}

pub fn live(paths: &Paths, creds: &dyn Creds) -> Res<Live> {
    let (login, other) = logins(paths, creds)?;
    if !uses_key(paths)? {
        return Ok(Live { active: login, others: other.into_iter().collect() });
    }
    let others = login.into_iter().chain(other).collect();
    let (key, base_url) = env::current(paths)?;
    if key.is_empty() {
        return Ok(Live { active: None, others });
    }
    let base_url = base_url.trim_end_matches('/').to_string();
    let (kind, name) =
        if base_url.is_empty() { (Kind::Api, "Gemini API".into()) } else { (Kind::Proxy, host(&base_url)) };
    let mut found = Found::new(kind, name, json!({ "key": key }));
    found.base_url = base_url;
    Ok(Live { active: Some(found), others })
}

/// Selects the Google login (`true`) or the API key in agy's settings.
pub fn select_login(paths: &Paths, login: bool) -> Res<()> {
    let mut settings = util::read_json(&paths.agy_settings)?;
    if login {
        if settings.get("modelProvider").and_then(Value::as_str) != Some("gemini") {
            return Ok(());
        }
        settings.shift_remove("modelProvider");
    } else {
        settings.insert("modelProvider".into(), "gemini".into());
    }
    util::write_json(&paths.agy_settings, &settings)
}

pub fn apply(paths: &Paths, creds: &dyn Creds, profile: &Profile, secret: &Value) -> Res<()> {
    util::read_json(&paths.agy_settings)?;
    if profile.kind == Kind::Account {
        restore_login(paths, creds, secret)?;
        select_login(paths, true)?;
        return env::set(paths, "", "");
    }
    env::set(paths, key_of(secret), &profile.base_url)?;
    select_login(paths, false)
}

/// macOS: a private script that the shell profiles source.
#[cfg(not(windows))]
mod env {
    use super::*;

    const LINE: &str = "[ -f \"$HOME/.agent-switcher/env.sh\" ] && . \"$HOME/.agent-switcher/env.sh\" # Agent Switcher";

    fn unquote(text: &str) -> String {
        text.trim_matches('\'').replace("'\\''", "'")
    }

    pub fn current(paths: &Paths) -> Res<(String, String)> {
        let script = util::read(&paths.home.join(".agent-switcher/env.sh"))?.unwrap_or_default();
        let ours = |name: &str| {
            script.lines().find_map(|l| l.strip_prefix(&format!("export {name}="))).map(unquote).unwrap_or_default()
        };
        if !ours(KEY).is_empty() {
            return Ok((ours(KEY), ours(BASE_URL)));
        }
        let shell = |name: &str| util::shell_env().get(name).cloned().unwrap_or_default();
        Ok((shell(KEY), shell(BASE_URL)))
    }

    pub fn set(paths: &Paths, key: &str, base_url: &str) -> Res<()> {
        let file = paths.home.join(".agent-switcher/env.sh");
        if key.is_empty() && !file.exists() {
            return Ok(());
        }
        let mut script = String::from("# Agent Switcher\n");
        for (name, value) in [(KEY, key), (BASE_URL, base_url)] {
            if !value.is_empty() {
                script.push_str(&format!("export {name}='{}'\n", value.replace('\'', "'\\''")));
            }
        }
        util::write(&file, script.as_bytes())?;
        if key.is_empty() {
            return Ok(());
        }
        for name in [".zshrc", ".bash_profile"] {
            let profile = paths.home.join(name);
            // zsh is the default shell; only touch bash's profile when there is one.
            let Some(mut text) = util::read(&profile)?.or_else(|| (name == ".zshrc").then(String::new)) else {
                continue;
            };
            if text.contains(LINE) {
                continue;
            }
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(LINE);
            text.push('\n');
            util::write(&profile, text.as_bytes())?;
        }
        Ok(())
    }
}

/// Windows: the user's environment, which new terminals pick up.
#[cfg(windows)]
mod env {
    use super::*;
    use crate::secret::wide;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };

    fn get(name: &str) -> String {
        let (path, name) = (wide("Environment"), wide(name));
        let mut size = 0u32;
        // SAFETY: the first call asks for the size in bytes, the second fills a buffer of it.
        unsafe {
            let (root, null) = (HKEY_CURRENT_USER, std::ptr::null_mut());
            if RegGetValueW(root, path.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null, std::ptr::null_mut(), &mut size)
                != ERROR_SUCCESS
            {
                return String::new();
            }
            let mut buffer = vec![0u16; size as usize / 2 + 1];
            let data = buffer.as_mut_ptr().cast();
            if RegGetValueW(root, path.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null, data, &mut size) != ERROR_SUCCESS {
                return String::new();
            }
            let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
            String::from_utf16_lossy(&buffer[..end])
        }
    }

    pub fn current(_: &Paths) -> Res<(String, String)> {
        Ok((get(KEY), get(BASE_URL)))
    }

    pub fn set(paths: &Paths, key: &str, base_url: &str) -> Res<()> {
        // Only clear a key while agy was using it: it may belong to another tool.
        if key.is_empty() && !uses_key(paths)? && !paths.data.join("agy-env").exists() {
            return Ok(());
        }
        let path = wide("Environment");
        for (name, value) in [(KEY, key), (BASE_URL, base_url)] {
            let name = wide(name);
            let data = wide(value);
            // SAFETY: strings are NUL-terminated and the size is in bytes.
            let code = unsafe {
                if value.is_empty() {
                    RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr())
                } else {
                    let size = (data.len() * 2) as u32;
                    RegSetKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), size)
                }
            };
            if code != ERROR_SUCCESS && code != ERROR_FILE_NOT_FOUND {
                return Err(format!("không ghi được biến môi trường (lỗi {code})"));
            }
        }
        let marker = paths.data.join("agy-env");
        if key.is_empty() {
            let _ = std::fs::remove_file(marker);
        } else {
            util::write(&marker, b"")?;
        }
        // SAFETY: tells Explorer to reload the environment; `path` outlives the call.
        unsafe {
            let area = path.as_ptr() as isize;
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, area, SMTO_ABORTIFHUNG, 2000, std::ptr::null_mut());
        }
        Ok(())
    }
}
