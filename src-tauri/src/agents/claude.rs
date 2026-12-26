//! Claude Code. Its login is in the Keychain (macOS) or `.credentials.json`, the
//! account it belongs to in `.claude.json`, and API access in the `env` block of
//! `settings.json`, which outranks both the login and the shell's variables.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::core::{AuthStyle, Found, Kind, Live, Profile, key_of};
use crate::secret::Creds;
use crate::util::{self, Paths, Res};

const BASE_URL: &str = "ANTHROPIC_BASE_URL";
const TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const API_KEY: &str = "ANTHROPIC_API_KEY";
const OAUTH: &str = "CLAUDE_CODE_OAUTH_TOKEN";
const MODEL: &str = "ANTHROPIC_MODEL";

/// Always written, empty when unused: an empty value here disables the same
/// variable exported by the shell, which would otherwise win over the login.
const CREDENTIALS: [&str; 4] = [BASE_URL, TOKEN, API_KEY, OAUTH];
pub const CORE_ENV: [&str; 5] = [BASE_URL, TOKEN, API_KEY, OAUTH, MODEL];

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

fn file(paths: &Paths) -> PathBuf {
    paths.claude_dir.join(".credentials.json")
}

pub fn user() -> String {
    std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "claude-code-user".into())
}

fn parse(text: &str) -> Res<Map<String, Value>> {
    serde_json::from_str(text).map_err(|_| "thông tin đăng nhập Claude có định dạng lạ".into())
}

/// The stored credentials. MCP logins sit next to the account's and must survive.
fn credentials(paths: &Paths, creds: &dyn Creds) -> Res<Map<String, Value>> {
    if let Some(service) = &paths.claude_service
        && let Some(text) = creds.get(service, &user())?
    {
        return parse(&text);
    }
    util::read_json(&file(paths))
}

fn text<'a>(map: &'a Map<String, Value>, name: &str) -> &'a str {
    map.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub fn login(paths: &Paths, creds: &dyn Creds) -> Res<Option<Found>> {
    let stored = credentials(paths, creds)?;
    let Some(oauth) = stored.get("claudeAiOauth").filter(|o| o["accessToken"].as_str().is_some_and(|t| !t.is_empty()))
    else {
        return Ok(None);
    };
    let account = util::read_json(&paths.claude_json)?.remove("oauthAccount").unwrap_or(Value::Null);
    let email = account["emailAddress"].as_str().unwrap_or_default().to_string();
    let name = if email.is_empty() { "Tài khoản Claude".to_string() } else { email.clone() };
    let mut found = Found::new(Kind::Account, name, json!({ "oauth": oauth, "account": account }));
    if let Some(user) = account["accountUuid"].as_str() {
        // One person can belong to a personal and a team organization.
        found.identity = format!("{user}/{}", account["organizationUuid"].as_str().unwrap_or_default());
    }
    found.email = email;
    Ok(Some(found))
}

pub fn live(paths: &Paths, creds: &dyn Creds) -> Res<Live> {
    let login = login(paths, creds)?;
    let settings = util::read_json(&settings(paths))?;
    let empty = Map::new();
    let env = settings.get("env").and_then(Value::as_object).unwrap_or(&empty);
    let (token, api_key, base_url) = (text(env, TOKEN), text(env, API_KEY), text(env, BASE_URL));
    if token.is_empty() && api_key.is_empty() {
        return Ok(Live { active: login, others: vec![] });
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
    Ok(Live { active: Some(found), others: login.into_iter().collect() })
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

pub fn apply(paths: &Paths, creds: &dyn Creds, profile: &Profile, secret: &Value, owned: &[&str]) -> Res<()> {
    // Read everything first, so a malformed file stops the switch before it starts.
    let mut settings_map = util::read_json(&settings(paths))?;
    util::read_json(&paths.claude_json)?;

    if profile.kind == Kind::Account {
        store_login(paths, creds, &secret["oauth"])?;
    }
    update_claude_json(paths, |state| {
        if profile.kind == Kind::Account {
            match &secret["account"] {
                Value::Null => drop(state.remove("oauthAccount")),
                account => drop(state.insert("oauthAccount".into(), account.clone())),
            }
        } else {
            approve(state, key_of(secret));
        }
        // Without it Claude Code opens its first-run setup and asks for a login.
        state.insert("hasCompletedOnboarding".into(), true.into());
    })?;

    let env = settings_map.entry("env").or_insert_with(|| json!({}));
    let env = env.as_object_mut().ok_or("mục env trong settings.json không hợp lệ")?;
    for name in PROXY_ENV.iter().chain(owned).chain([&MODEL]) {
        env.shift_remove(*name);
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

pub fn store_login(paths: &Paths, creds: &dyn Creds, oauth: &Value) -> Res<()> {
    let mut stored = credentials(paths, creds)?;
    stored.insert("claudeAiOauth".into(), oauth.clone());
    match &paths.claude_service {
        Some(service) => {
            let text = serde_json::to_string(&stored).map_err(|e| e.to_string())?;
            creds.set(service, &user(), &text)
        }
        None => util::write_json(&file(paths), &stored),
    }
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
