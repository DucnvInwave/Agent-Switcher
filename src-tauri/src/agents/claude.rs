//! Claude Code. Only the `env` block of `settings.json` is switched: a key there
//! outranks Claude Code's own login, and clearing it brings that login back.
//!
//! The login itself is off limits. Anthropic does not let other apps collect, store
//! or pass on Claude.ai credentials, or offer that sign-in, so nothing here may read
//! or write the `Claude Code-credentials` Keychain entry, `.credentials.json` or
//! CLAUDE_CODE_OAUTH_TOKEN. https://code.claude.com/docs/en/legal-and-compliance

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::core::{AuthStyle, Found, Kind, Live, Profile, key_of};
use crate::util::{self, Paths, Res};

const BASE_URL: &str = "ANTHROPIC_BASE_URL";
const TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const API_KEY: &str = "ANTHROPIC_API_KEY";
const OAUTH: &str = "CLAUDE_CODE_OAUTH_TOKEN";
const MODEL: &str = "ANTHROPIC_MODEL";

/// Always written, empty when unused: an empty value here disables the same
/// variable exported by the shell, which would otherwise win over the login.
const CREDENTIALS: [&str; 3] = [BASE_URL, TOKEN, API_KEY];
pub const CORE_ENV: [&str; 5] = [BASE_URL, TOKEN, API_KEY, OAUTH, MODEL];

/// The one entry that stands for whatever Claude Code itself is signed in to.
pub const LOGIN: &str = "claude-login";
pub const LOGIN_NAME: &str = "Đăng nhập của Claude Code";

/// Variables that usually belong to a proxy, imported and removed along with it.
const PROXY_ENV: [&str; 8] = [
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "API_TIMEOUT_MS",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS",
];

fn settings(paths: &Paths) -> PathBuf {
    paths.claude_dir.join("settings.json")
}

fn text<'a>(map: &'a Map<String, Value>, name: &str) -> &'a str {
    map.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub fn live(paths: &Paths) -> Res<Live> {
    let settings = util::read_json(&settings(paths))?;
    let empty = Map::new();
    let env = settings.get("env").and_then(Value::as_object).unwrap_or(&empty);
    let (token, api_key, base_url) = (text(env, TOKEN), text(env, API_KEY), text(env, BASE_URL));
    if token.is_empty() && api_key.is_empty() {
        let mut login = Found::new(Kind::Account, LOGIN_NAME, Value::Null);
        login.identity = LOGIN.into();
        return Ok(Live { active: Some(login), others: vec![] });
    }
    let (key, style) = if token.is_empty() { (api_key, AuthStyle::ApiKey) } else { (token, AuthStyle::Bearer) };
    let base_url = base_url.trim_end_matches('/');
    let direct = base_url.is_empty() && style == AuthStyle::ApiKey;
    let kind = if direct { Kind::Api } else { Kind::Proxy };
    let name = if direct { "Claude API".to_string() } else { host(base_url) };
    let mut found = Found::new(kind, name, json!({ "key": key }));
    found.base_url = if base_url.is_empty() { "https://api.anthropic.com".into() } else { base_url.into() };
    if direct {
        found.base_url.clear();
    }
    found.auth_style = style;
    found.model = text(env, MODEL).into();
    found.env = PROXY_ENV
        .iter()
        .filter_map(|n| Some((n.to_string(), env.get(*n)?.as_str()?.to_string())))
        .collect();
    Ok(Live { active: Some(found), others: vec![] })
}

pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or_default();
    // Never put `user:password@` in a name.
    let host = host.rsplit('@').next().unwrap_or_default();
    if host.is_empty() { "Proxy".into() } else { host.into() }
}

pub fn warning(paths: &Paths) -> Option<String> {
    let settings = util::read_json(&settings(paths)).ok()?;
    settings.contains_key("apiKeyHelper").then(|| {
        "settings.json có apiKeyHelper: Claude sẽ dùng nó thay cho tài khoản cá nhân. Hãy xoá mục này nếu bạn không cần.".into()
    })
}

pub fn apply(paths: &Paths, profile: &Profile, secret: &Value, owned: &[&str]) -> Res<()> {
    // Read everything first, so a malformed file stops the switch before it starts.
    let mut settings_map = util::read_json(&settings(paths))?;
    util::read_json(&paths.claude_json)?;

    if profile.kind != Kind::Account {
        update_claude_json(paths, |state| {
            approve(state, key_of(secret));
            // Without it Claude Code opens its first-run setup and asks for a login.
            state.insert("hasCompletedOnboarding".into(), true.into());
        })?;
    }

    let env = settings_map.entry("env").or_insert_with(|| json!({}));
    let env = env.as_object_mut().ok_or("mục env trong settings.json không hợp lệ")?;
    for name in PROXY_ENV.iter().chain(owned).chain([&MODEL]) {
        env.shift_remove(*name);
    }
    // Left empty by earlier versions, which would disable the user's own token.
    if env.get(OAUTH).and_then(Value::as_str) == Some("") {
        env.shift_remove(OAUTH);
    }
    for name in CREDENTIALS {
        env.insert(name.into(), "".into());
    }
    match profile.kind {
        Kind::Account => {}
        Kind::Api => drop(env.insert(API_KEY.into(), key_of(secret).into())),
        Kind::Proxy => {
            let name = if profile.auth_style == AuthStyle::Bearer { TOKEN } else { API_KEY };
            env.insert(name.into(), key_of(secret).into());
            env.insert(BASE_URL.into(), profile.base_url.clone().into());
        }
    }
    if !profile.model.is_empty() {
        env.insert(MODEL.into(), profile.model.clone().into());
    }
    for (name, value) in &profile.env {
        env.insert(name.clone(), value.clone().into());
    }
    util::write_json(&settings(paths), &settings_map)
}

pub fn forget_env<'a>(paths: &Paths, names: impl Iterator<Item = &'a str>) -> Res<()> {
    let mut map = util::read_json(&settings(paths))?;
    if let Some(env) = map.get_mut("env").and_then(Value::as_object_mut) {
        for name in names {
            env.shift_remove(name);
        }
    }
    util::write_json(&settings(paths), &map)
}

/// Claude Code asks once whether to use a key it has not seen; answer it here.
fn approve(state: &mut Map<String, Value>, key: &str) {
    let chars: Vec<char> = key.chars().collect();
    let tail = Value::from(chars[chars.len().saturating_sub(20)..].iter().collect::<String>());
    let answers = state.entry("customApiKeyResponses").or_insert_with(|| json!({}));
    if !answers.is_object() {
        *answers = json!({});
    }
    if let Some(list) = answers["rejected"].as_array_mut() {
        list.retain(|v| *v != tail);
    }
    match answers["approved"].as_array_mut() {
        Some(list) if list.contains(&tail) => {}
        Some(list) => list.push(tail),
        None => answers["approved"] = json!([tail]),
    }
}

/// Running sessions rewrite `.claude.json` often; take the lock they use.
fn update_claude_json(paths: &Paths, change: impl FnOnce(&mut Map<String, Value>)) -> Res<()> {
    struct Lock(PathBuf);
    impl Drop for Lock {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let lock = lock_path(&paths.claude_json);
    let mut held = None;
    for _ in 0..40 {
        match std::fs::create_dir(&lock) {
            Ok(()) => {
                held = Some(Lock(lock.clone()));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    // After two seconds the lock was left behind by a crash; go ahead without it.
    let mut state = util::read_json(&paths.claude_json)?;
    change(&mut state);
    let result = util::write_json(&paths.claude_json, &state);
    drop(held);
    result
}

fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    name.into()
}
