//! Saved accounts and the switch between them.
//!
//! Before every switch the login in use is captured back into its account: agents
//! rotate their tokens, and a login made outside the app must never be lost.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agents::{antigravity, claude, codex};
use crate::secret::{Creds, Vault};
use crate::util::{self, Paths, Res};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Antigravity];

    pub fn title(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Antigravity => "agy",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A personal or team login made in the browser.
    Account,
    /// A key from the vendor itself.
    Api,
    /// A key for a company proxy at `base_url`.
    Proxy,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthStyle {
    #[default]
    Bearer,
    ApiKey,
}

/// Everything about an account except its secret, which is in the vault under `id`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub agent: Agent,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub email: String,
    /// Tells two logins apart; empty when the agent does not say.
    #[serde(default)]
    pub identity: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub auth_style: AuthStyle,
    /// Extra variables for Claude Code while this account is in use.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Other settings of a Codex provider, as TOML.
    #[serde(default)]
    pub provider: String,
    /// The end of the key, to recognise it by.
    #[serde(default)]
    pub hint: String,
}

/// An account found in an agent's own configuration.
#[derive(Clone, Debug)]
pub struct Found {
    pub kind: Kind,
    pub name: String,
    pub email: String,
    pub identity: String,
    pub base_url: String,
    pub model: String,
    pub auth_style: AuthStyle,
    pub env: BTreeMap<String, String>,
    pub provider: String,
    pub secret: Value,
}

impl Found {
    pub fn new(kind: Kind, name: impl Into<String>, secret: Value) -> Self {
        Self {
            kind,
            name: name.into(),
            email: String::new(),
            identity: String::new(),
            base_url: String::new(),
            model: String::new(),
            auth_style: AuthStyle::Bearer,
            env: BTreeMap::new(),
            provider: String::new(),
            secret,
        }
    }
}

/// What an agent is set up with now. `active` is the one it uses; `others` are
/// logins that are present but unused.
#[derive(Default)]
pub struct Live {
    pub active: Option<Found>,
    pub others: Vec<Found>,
}

/// What the form in the window sends.
#[derive(Deserialize)]
pub struct Draft {
    pub id: Option<String>,
    pub agent: Agent,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    /// Empty keeps the saved key.
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub auth_style: AuthStyle,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct AgentView {
    pub agent: Agent,
    pub title: &'static str,
    pub installed: bool,
    pub active: Option<String>,
    pub profiles: Vec<Profile>,
    pub warning: Option<String>,
}

pub struct Core {
    pub paths: Paths,
    pub creds: Arc<dyn Creds>,
    pub profiles: Vec<Profile>,
    pub vault: Vault,
}

pub fn key_of(secret: &Value) -> &str {
    secret["key"].as_str().unwrap_or_default()
}

fn hint_of(secret: &Value) -> String {
    let key: Vec<char> = key_of(secret).chars().collect();
    if key.len() < 12 { String::new() } else { key[key.len() - 4..].iter().collect() }
}

impl Core {
    pub fn open(paths: Paths, creds: Arc<dyn Creds>) -> Res<Self> {
        let vault = Vault::open(paths.data.join("vault"), creds.clone())?;
        let list = util::read(&paths.data.join("profiles.json"))?;
        let first_run = list.is_none();
        let profiles = match list {
            Some(text) => serde_json::from_str(&text).map_err(|e| format!("profiles.json bị hỏng: {e}"))?,
            None => Vec::new(),
        };
        let mut core = Self { paths, creds, profiles, vault };
        core.settle_claude()?;
        if first_run {
            // Accounts already in use show up without any setup. An agent whose
            // configuration cannot be read reports it in `view`.
            for agent in Agent::ALL {
                let _ = core.capture(agent);
            }
            core.save()?;
        }
        Ok(core)
    }

    /// Claude has one fixed entry for its own login. Versions up to 0.1.1 kept copies
    /// of Claude logins in the vault: delete them. Claude Code's login is not touched.
    fn settle_claude(&mut self) -> Res<()> {
        let is_login = |p: &Profile| p.agent == Agent::Claude && p.kind == Kind::Account;
        let old: Vec<Profile> =
            self.profiles.iter().filter(|p| is_login(p) && p.id != claude::LOGIN).cloned().collect();
        for profile in &old {
            self.vault.remove(&profile.id)?;
        }
        if old.is_empty() && self.profiles.iter().any(is_login) {
            return Ok(());
        }
        let mut found = Found::new(Kind::Account, claude::LOGIN_NAME, Value::Null);
        if let [only] = &old[..] {
            found.model = only.model.clone();
            found.env = only.env.clone();
            if only.name != only.email {
                found.name = only.name.clone();
            }
        }
        self.profiles.retain(|p| !is_login(p));
        self.profiles.insert(
            0,
            Profile {
                id: claude::LOGIN.into(),
                agent: Agent::Claude,
                kind: Kind::Account,
                name: found.name,
                email: String::new(),
                identity: claude::LOGIN.into(),
                base_url: String::new(),
                model: found.model,
                auth_style: AuthStyle::default(),
                env: found.env,
                provider: String::new(),
                hint: String::new(),
            },
        );
        self.save()
    }

    /// What `apply` writes for an account. Claude's own login has nothing saved.
    fn secret(&self, profile: &Profile) -> Res<&Value> {
        if profile.id == claude::LOGIN {
            return Ok(&Value::Null);
        }
        self.vault.get(&profile.id).ok_or_else(|| "tài khoản này chưa có thông tin đăng nhập".into())
    }

    fn save(&self) -> Res<()> {
        let text = serde_json::to_string_pretty(&self.profiles).map_err(|e| e.to_string())?;
        util::write(&self.paths.data.join("profiles.json"), text.as_bytes())
    }

    fn live(&self, agent: Agent) -> Res<Live> {
        match agent {
            Agent::Claude => claude::live(&self.paths),
            Agent::Codex => codex::live(&self.paths),
            Agent::Antigravity => antigravity::live(&self.paths, &*self.creds),
        }
    }

    fn position(&self, agent: Agent, found: &Found) -> Option<usize> {
        let candidates = || {
            let same = move |p: &&Profile| p.agent == agent && p.kind == found.kind;
            self.profiles.iter().filter(same)
        };
        let hit = match found.kind {
            Kind::Account => candidates()
                .find(|p| !found.identity.is_empty() && p.identity == found.identity)
                .or_else(|| candidates().find(|p| self.vault.get(&p.id) == Some(&found.secret))),
            _ => candidates().find(|p| {
                p.base_url == found.base_url
                    && self.vault.get(&p.id).is_some_and(|s| key_of(s) == key_of(&found.secret))
            }),
        }?;
        self.profiles.iter().position(|p| p.id == hit.id)
    }

    /// Adds a login, or refreshes the account it belongs to. Returns the account's id.
    pub fn keep(&mut self, agent: Agent, found: Found) -> Res<String> {
        if let Some(at) = self.position(agent, &found) {
            let id = self.profiles[at].id.clone();
            if found.kind == Kind::Account && agent != Agent::Claude {
                self.vault.set(&id, found.secret)?;
                if !found.email.is_empty() && self.profiles[at].email != found.email {
                    self.profiles[at].email = found.email;
                    self.save()?;
                }
            }
            return Ok(id);
        }
        let id = util::hex(&util::random::<8>()?);
        let hint = hint_of(&found.secret);
        self.vault.set(&id, found.secret)?;
        self.profiles.push(Profile {
            id: id.clone(),
            agent,
            kind: found.kind,
            name: found.name,
            email: found.email,
            identity: found.identity,
            base_url: found.base_url,
            model: found.model,
            auth_style: found.auth_style,
            env: found.env,
            provider: found.provider,
            hint,
        });
        self.save()?;
        Ok(id)
    }

    /// Saves every login the agent holds now; returns the id of the one in use.
    pub fn capture(&mut self, agent: Agent) -> Res<Option<String>> {
        let live = self.live(agent)?;
        for found in live.others {
            self.keep(agent, found)?;
        }
        live.active.map(|found| self.keep(agent, found)).transpose()
    }

    /// Keeps a login just made in the browser. When the agent still holds an older
    /// login of the same account, that one is replaced too: otherwise the next
    /// capture would put the older tokens back over the new ones.
    pub fn signed_in(&mut self, agent: Agent, found: Found) -> Res<String> {
        let live = self.live(agent)?;
        let at = self.position(agent, &found);
        let holds = |f: &Found| at.is_some() && self.position(agent, f) == at;
        let active = live.active.as_ref().is_some_and(holds);
        let unused = live.others.iter().any(holds);
        let id = self.keep(agent, found)?;
        if active {
            self.apply(&id, None)?;
        } else if unused {
            let secret = self.vault.get(&id).ok_or("không lưu được đăng nhập")?;
            match agent {
                Agent::Antigravity => antigravity::restore_login(&self.paths, &*self.creds, secret)?,
                Agent::Claude | Agent::Codex => {}
            }
        }
        Ok(id)
    }

    pub fn view(&self) -> Vec<AgentView> {
        Agent::ALL
            .into_iter()
            .map(|agent| {
                let (active, mut warning) = match self.live(agent) {
                    Ok(live) => {
                        let at = live.active.and_then(|f| self.position(agent, &f));
                        (at.map(|i| self.profiles[i].id.clone()), None)
                    }
                    Err(error) => (None, Some(error)),
                };
                if warning.is_none() {
                    warning = (agent == Agent::Claude).then(|| claude::warning(&self.paths)).flatten();
                }
                AgentView {
                    agent,
                    title: agent.title(),
                    installed: util::which(agent.program()).is_some(),
                    active,
                    profiles: self.profiles.iter().filter(|p| p.agent == agent).cloned().collect(),
                    warning,
                }
            })
            .collect()
    }

    pub fn find(&self, id: &str) -> Res<&Profile> {
        self.profiles.iter().find(|p| p.id == id).ok_or_else(|| "không tìm thấy tài khoản".into())
    }

    pub fn activate(&mut self, id: &str) -> Res<()> {
        let agent = self.find(id)?.agent;
        let previous = self.capture(agent)?;
        self.apply(id, previous.as_deref())
    }

    fn apply(&self, id: &str, previous: Option<&str>) -> Res<()> {
        let profile = self.find(id)?;
        let previous = previous.and_then(|id| self.find(id).ok());
        let secret = self.secret(profile)?;
        if profile.kind != Kind::Account && key_of(secret).is_empty() {
            return Err("tài khoản này chưa có API key, hãy sửa và nhập key".into());
        }
        match profile.agent {
            Agent::Claude => {
                let owned: Vec<&str> = self
                    .profiles
                    .iter()
                    .filter(|p| p.agent == Agent::Claude)
                    .flat_map(|p| p.env.keys().map(String::as_str))
                    .collect();
                claude::apply(&self.paths, profile, secret, &owned)
            }
            Agent::Codex => codex::apply(&self.paths, profile, secret, previous),
            Agent::Antigravity => antigravity::apply(&self.paths, &*self.creds, profile, secret),
        }
    }

    /// Adds or edits an account from the form.
    pub fn save_draft(&mut self, draft: Draft) -> Res<String> {
        let name = draft.name.trim().to_string();
        if name.is_empty() {
            return Err("hãy nhập tên tài khoản".into());
        }
        let key = draft.key.trim().to_string();
        let model = draft.model.trim().to_string();
        if [&key, &model, &name].iter().any(|t| t.chars().any(char::is_control)) {
            return Err("nội dung có ký tự không hợp lệ".into());
        }
        let base_url = match draft.kind {
            Kind::Proxy => clean_url(draft.agent, &draft.base_url)?,
            _ => String::new(),
        };
        for (name, value) in &draft.env {
            let valid = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !valid || name.is_empty() || name.as_bytes()[0].is_ascii_digit() || value.contains('\0') {
                return Err(format!("biến môi trường không hợp lệ: {name}"));
            }
            if claude::CORE_ENV.contains(&name.as_str()) {
                return Err(format!("{name} do ứng dụng quản lý, hãy nhập ở ô tương ứng"));
            }
        }

        let Some(id) = draft.id else {
            if draft.kind == Kind::Account {
                return Err("hãy đăng nhập qua trình duyệt".into());
            }
            if key.is_empty() {
                return Err("hãy nhập API key".into());
            }
            let id = util::hex(&util::random::<8>()?);
            let secret = json!({ "key": key });
            let hint = hint_of(&secret);
            self.vault.set(&id, secret)?;
            self.profiles.push(Profile {
                id: id.clone(),
                agent: draft.agent,
                kind: draft.kind,
                name,
                email: String::new(),
                identity: String::new(),
                base_url,
                model,
                auth_style: draft.auth_style,
                env: draft.env,
                provider: String::new(),
                hint,
            });
            self.save()?;
            return Ok(id);
        };

        let agent = self.find(&id)?.agent;
        let active = self.capture(agent)?;
        let in_use = active.as_deref() == Some(&id);
        let old = self.find(&id)?.clone();
        // Variables this edit removes must also leave Claude's settings.
        if in_use && agent == Agent::Claude {
            claude::forget_env(&self.paths, old.env.keys().map(String::as_str))?;
        }
        if old.kind != Kind::Account && !key.is_empty() {
            self.vault.set(&id, json!({ "key": key }))?;
        }
        let hint = self.vault.get(&id).map(hint_of).unwrap_or_default();
        let at = self.profiles.iter().position(|p| p.id == id).ok_or("không tìm thấy tài khoản")?;
        let profile = &mut self.profiles[at];
        profile.name = name;
        profile.hint = hint;
        profile.model = model;
        profile.env = draft.env;
        if profile.kind == Kind::Proxy {
            profile.base_url = base_url;
            profile.auth_style = draft.auth_style;
        }
        self.save()?;
        if in_use {
            // Codex compares against the outgoing model, so hand it the old values.
            if agent == Agent::Codex {
                let profile = self.find(&id)?;
                codex::apply(&self.paths, profile, self.secret(profile)?, Some(&old))?;
            } else {
                self.apply(&id, None)?;
            }
        }
        Ok(id)
    }

    /// Forgets a saved account. The agent itself is left as it is.
    pub fn remove(&mut self, id: &str) -> Res<()> {
        if id == claude::LOGIN {
            return Err("đây là đăng nhập của Claude Code, hãy đăng xuất trong Claude Code nếu cần".into());
        }
        let agent = self.find(id)?.agent;
        let active = self.live(agent)?.active.and_then(|f| self.position(agent, &f));
        if active.is_some_and(|i| self.profiles[i].id == id) {
            return Err("tài khoản đang được dùng, hãy chuyển sang tài khoản khác trước khi xoá".into());
        }
        self.profiles.retain(|p| p.id != id);
        self.save()?;
        self.vault.remove(id)
    }
}

fn clean_url(agent: Agent, text: &str) -> Res<String> {
    let url = text.trim().trim_end_matches('/');
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    let valid = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\' | '`' | '<' | '>');
    if rest.is_none_or(|r| r.is_empty() || r.starts_with('/')) || !url.chars().all(valid) {
        return Err("URL proxy phải có dạng https://…".into());
    }
    // Claude Code and Antigravity add the version to the path themselves.
    Ok(match agent {
        Agent::Claude => url.trim_end_matches("/v1"),
        Agent::Antigravity => url.trim_end_matches("/v1beta").trim_end_matches("/v1"),
        Agent::Codex => url,
    }
    .to_string())
}

/// Asks the server for its models: the cheapest request that needs a valid key.
pub fn check(profile: &Profile, secret: &Value) -> Res<String> {
    let base = |default: &str| match profile.kind {
        Kind::Proxy => profile.base_url.clone(),
        _ => default.to_string(),
    };
    let key = key_of(secret);
    let (url, header) = match profile.agent {
        Agent::Claude if profile.kind == Kind::Proxy && profile.auth_style == AuthStyle::Bearer => {
            (format!("{}/v1/models", base("")), format!("Authorization: Bearer {key}"))
        }
        Agent::Claude => (format!("{}/v1/models", base("https://api.anthropic.com")), format!("x-api-key: {key}")),
        Agent::Codex => (format!("{}/models", base("https://api.openai.com/v1")), format!("Authorization: Bearer {key}")),
        Agent::Antigravity => (
            format!("{}/v1beta/models", base("https://generativelanguage.googleapis.com")),
            format!("x-goog-api-key: {key}"),
        ),
    };
    // The key goes through stdin, never the process list.
    let quote = |t: &str| t.replace('\\', "\\\\").replace('"', "\\\"");
    let config = format!(
        "url = \"{}\"\nheader = \"{}\"\nheader = \"anthropic-version: 2023-06-01\"\n",
        quote(&url),
        quote(&header)
    );
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let args = ["-q", "-sS", "-m", "12", "--proto", "=http,https", "-o", null, "-w", "%{http_code}", "-K", "-"];
    let (_, out) = util::run(util::command("curl").args(args), &config, std::time::Duration::from_secs(15))?;
    match String::from_utf8_lossy(&out).trim() {
        "200" => Ok("Kết nối tốt, key hợp lệ".into()),
        "401" | "403" => Err("máy chủ từ chối key này".into()),
        "404" | "405" => Ok("Máy chủ có phản hồi nhưng không hỗ trợ kiểm tra key".into()),
        "000" | "" => Err("không kết nối được tới máy chủ".into()),
        code => Err(format!("máy chủ trả về mã {code}")),
    }
}
