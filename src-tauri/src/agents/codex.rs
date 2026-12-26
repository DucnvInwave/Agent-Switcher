//! Codex. The login or key is `auth.json`; a proxy is a provider in `config.toml`
//! that takes its key from `auth.json` (`requires_openai_auth`), so nothing has to
//! be exported in a shell.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::agents::claude::host;
use crate::core::{Found, Kind, Live, Profile, key_of};
use crate::util::{self, Paths, Res};

const PROVIDER: &str = "agent-switcher";
/// Provider settings the app writes itself.
const OWN: [&str; 6] =
    ["name", "base_url", "env_key", "env_key_instructions", "experimental_bearer_token", "requires_openai_auth"];

fn config(paths: &Paths) -> Res<DocumentMut> {
    let text = util::read(&paths.codex_home.join("config.toml"))?.unwrap_or_default();
    text.parse().map_err(|e| format!("config.toml của Codex không hợp lệ: {e}"))
}

/// The claims inside a login token. It is only read for the e-mail to show.
fn claims(token: &str) -> Option<Value> {
    let body = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&body).ok()
}

pub fn email_of(token: &str) -> String {
    claims(token).and_then(|c| Some(c["email"].as_str()?.to_string())).unwrap_or_default()
}

pub fn login(paths: &Paths) -> Res<Option<Found>> {
    let auth = Value::Object(util::read_json(&paths.codex_home.join("auth.json"))?);
    let tokens = &auth["tokens"];
    if tokens["refresh_token"].as_str().is_none_or(str::is_empty) {
        return Ok(None);
    }
    let email = email_of(tokens["id_token"].as_str().unwrap_or_default());
    let account = tokens["account_id"].as_str().unwrap_or_default();
    let name = if email.is_empty() { "Tài khoản ChatGPT".to_string() } else { email.clone() };
    let mut found = Found::new(Kind::Account, name, json!({ "auth": auth }));
    if !account.is_empty() || !email.is_empty() {
        // A team workspace shares its account id between members.
        found.identity = format!("{account}/{email}");
    }
    found.email = email;
    Ok(Some(found))
}

pub fn live(paths: &Paths) -> Res<Live> {
    let doc = config(paths)?;
    let auth = Value::Object(util::read_json(&paths.codex_home.join("auth.json"))?);
    let saved_key = auth["OPENAI_API_KEY"].as_str().unwrap_or_default();
    let login = login(paths)?;
    let saved = match login {
        Some(login) => Some(login),
        None if saved_key.is_empty() => None,
        None => Some(Found::new(Kind::Api, "OpenAI API", json!({ "key": saved_key }))),
    };

    let id = doc.get("model_provider").and_then(Item::as_str).unwrap_or("openai");
    let provider = doc.get("model_providers").and_then(|p| p.get(id)).and_then(Item::as_table_like);
    let Some((provider, base_url)) =
        provider.and_then(|p| Some((p, p.get("base_url")?.as_str()?.trim_end_matches('/'))))
    else {
        return Ok(Live { active: saved, others: vec![] });
    };

    let field = |name: &str| provider.get(name).and_then(Item::as_str).unwrap_or_default();
    let key = if !field("env_key").is_empty() {
        util::shell_env().get(field("env_key")).cloned().unwrap_or_default()
    } else if !field("experimental_bearer_token").is_empty() {
        field("experimental_bearer_token").to_string()
    } else {
        saved_key.to_string()
    };
    let name = Some(field("name")).filter(|n| !n.is_empty() && *n != "Agent Switcher");
    let mut found = Found::new(Kind::Proxy, name.map_or_else(|| host(base_url), String::from), json!({ "key": key }));
    found.base_url = base_url.into();
    found.model = doc.get("model").and_then(Item::as_str).unwrap_or_default().into();
    let mut rest = DocumentMut::new();
    for (name, item) in provider.iter().filter(|(name, _)| !OWN.contains(name)) {
        rest.insert(name, item.clone());
    }
    found.provider = rest.to_string();
    // A key equal to the proxy's is the proxy's, not an OpenAI one.
    let others = saved.filter(|s| s.kind == Kind::Account || key_of(&s.secret) != key).into_iter().collect();
    Ok(Live { active: Some(found), others })
}

pub fn apply(paths: &Paths, profile: &Profile, secret: &Value, previous: Option<&Profile>) -> Res<()> {
    let mut doc = config(paths)?;
    if doc.get("cli_auth_credentials_store").and_then(Item::as_str).is_some_and(|s| s != "file") {
        // Codex would ignore auth.json.
        doc["cli_auth_credentials_store"] = value("file");
    }
    if let Some(providers) = doc.get_mut("model_providers").and_then(Item::as_table_like_mut) {
        providers.remove(PROVIDER);
    }
    if profile.kind == Kind::Proxy {
        let mut table = Table::new();
        table["name"] = value("Agent Switcher");
        table["base_url"] = value(&profile.base_url);
        table["requires_openai_auth"] = value(true);
        let rest: DocumentMut = profile.provider.parse().map_err(|_| "cấu hình provider đã lưu bị hỏng")?;
        for (name, item) in rest.iter() {
            table.insert(name, item.clone());
        }
        if !table.contains_key("wire_api") {
            table["wire_api"] = value("responses");
        }
        let providers = doc.entry("model_providers").or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        });
        let providers = providers.as_table_like_mut().ok_or("mục model_providers trong config.toml không hợp lệ")?;
        providers.insert(PROVIDER, Item::Table(table));
        set_root(&mut doc, "model_provider", PROVIDER);
    } else {
        doc.remove("model_provider");
    }
    if !profile.model.is_empty() {
        set_root(&mut doc, "model", &profile.model);
    } else if let Some(previous) = previous.filter(|p| !p.model.is_empty())
        && doc.get("model").and_then(Item::as_str) == Some(&previous.model)
    {
        // A model name from the proxy may not exist elsewhere; use Codex's default.
        doc.remove("model");
    }

    let auth = match profile.kind {
        Kind::Account => secret["auth"].clone(),
        _ => json!({ "auth_mode": "apikey", "OPENAI_API_KEY": key_of(secret) }),
    };
    let auth = auth.as_object().ok_or("thông tin đăng nhập Codex đã lưu bị hỏng")?;
    util::write_json(&paths.codex_home.join("auth.json"), auth)?;
    util::write(&paths.codex_home.join("config.toml"), doc.to_string().as_bytes())
}

/// Sets a top-level key, keeping the comment beside an existing one.
fn set_root(doc: &mut DocumentMut, name: &str, text: &str) {
    if let Some(old) = doc.get_mut(name).and_then(Item::as_value_mut) {
        let decor = old.decor().clone();
        *old = text.into();
        *old.decor_mut() = decor;
    } else {
        doc.insert(name, value(text));
    }
}
