use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::agents::{antigravity, claude, codex};
use crate::core::{Agent, AuthStyle, Core, Draft, Kind};
use crate::secret::Creds;
use crate::util::{self, Paths, Res};

#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl Creds for Memory {
    fn get(&self, service: &str, account: &str) -> Res<Option<String>> {
        Ok(self.0.lock().unwrap().get(&format!("{service}:{account}")).cloned())
    }
    fn set(&self, service: &str, account: &str, value: &str) -> Res<()> {
        self.0.lock().unwrap().insert(format!("{service}:{account}"), value.into());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Res<()> {
        self.0.lock().unwrap().remove(&format!("{service}:{account}"));
        Ok(())
    }
}

struct Machine {
    root: PathBuf,
    paths: Paths,
    creds: Arc<Memory>,
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Machine {
    /// `keychain`: Claude's login is in the system store (macOS) or a file (Windows).
    fn new(keychain: bool) -> Self {
        let root = std::env::temp_dir().join(format!("agent-switcher-{}", util::hex(&util::random::<6>().unwrap())));
        let paths = Paths {
            data: root.join("data"),
            claude_dir: root.join(".claude"),
            claude_json: root.join(".claude.json"),
            claude_service: keychain.then(|| "Claude Code-credentials".into()),
            codex_home: root.join(".codex"),
            agy_settings: root.join(".gemini/antigravity-cli/settings.json"),
            home: root.clone(),
        };
        fs::create_dir_all(&root).unwrap();
        Self { root, paths, creds: Arc::default() }
    }

    fn open(&self) -> Core {
        Core::open(self.paths.clone(), self.creds.clone()).unwrap()
    }

    fn put(&self, path: &str, text: &str) {
        util::write(&self.root.join(path), text.as_bytes()).unwrap();
    }

    fn json(&self, path: &str) -> Value {
        Value::Object(util::read_json(&self.root.join(path)).unwrap())
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
    }

    fn claude_login(&self, user: &str, token: &str) {
        let stored = json!({
            "claudeAiOauth": { "accessToken": token, "refreshToken": format!("r-{token}") },
            "mcpOAuth": { "server": "keep" },
        });
        match &self.paths.claude_service {
            Some(service) => self.creds.set(service, &claude::user(), &stored.to_string()).unwrap(),
            None => self.put(".claude/.credentials.json", &stored.to_string()),
        }
        let state = json!({
            "projects": { "keep": 1 },
            "oauthAccount": { "accountUuid": user, "organizationUuid": "org", "emailAddress": format!("{user}@example.com") },
        });
        self.put(".claude.json", &state.to_string());
    }

    fn claude_stored(&self) -> Value {
        match &self.paths.claude_service {
            Some(service) => serde_json::from_str(&self.creds.get(service, &claude::user()).unwrap().unwrap()).unwrap(),
            None => self.json(".claude/.credentials.json"),
        }
    }
}

fn draft(agent: Agent, kind: Kind, base_url: &str, key: &str) -> Draft {
    Draft {
        id: None,
        agent,
        kind,
        name: "Test".into(),
        base_url: base_url.into(),
        key: key.into(),
        model: String::new(),
        auth_style: AuthStyle::Bearer,
        env: Default::default(),
    }
}

fn active(core: &Core, agent: Agent) -> Option<String> {
    core.view().into_iter().find(|v| v.agent == agent).unwrap().active
}

fn jwt(email: &str) -> String {
    format!("h.{}.s", URL_SAFE_NO_PAD.encode(json!({ "email": email }).to_string()))
}

fn codex_login(account: &str, email: &str) -> String {
    json!({ "auth_mode": "chatgpt", "tokens": { "id_token": jwt(email), "refresh_token": "r", "account_id": account } })
        .to_string()
}

#[test]
fn claude_switches_between_personal_and_proxy() {
    for keychain in [true, false] {
        let m = Machine::new(keychain);
        m.claude_login("me", "t1");
        m.put(".claude/settings.json", r#"{"theme":"dark","env":{"MINE":"1"},"hooks":{"Stop":[]}}"#);
        let mut core = m.open();
        let personal = active(&core, Agent::Claude).unwrap();

        let mut work = draft(Agent::Claude, Kind::Proxy, "https://llm.example.com/v1/", "company-key-0001");
        work.model = "opus".into();
        work.env.insert("API_TIMEOUT_MS".into(), "9000".into());
        let work = core.save_draft(work).unwrap();
        core.activate(&work).unwrap();
        assert_eq!(active(&core, Agent::Claude), Some(work.clone()));
        let settings = m.json(".claude/settings.json");
        assert_eq!(settings["env"]["ANTHROPIC_BASE_URL"], "https://llm.example.com");
        assert_eq!(settings["env"]["ANTHROPIC_AUTH_TOKEN"], "company-key-0001");
        assert_eq!(settings["env"]["ANTHROPIC_API_KEY"], "");
        assert_eq!(settings["env"]["ANTHROPIC_MODEL"], "opus");
        assert_eq!(settings["env"]["API_TIMEOUT_MS"], "9000");

        core.activate(&personal).unwrap();
        assert_eq!(active(&core, Agent::Claude), Some(personal));
        let settings = m.json(".claude/settings.json");
        assert_eq!(settings["env"]["ANTHROPIC_AUTH_TOKEN"], "");
        assert_eq!(settings["env"]["ANTHROPIC_BASE_URL"], "");
        assert!(settings["env"].get("ANTHROPIC_MODEL").is_none() && settings["env"].get("API_TIMEOUT_MS").is_none());
        assert_eq!((&settings["theme"], &settings["env"]["MINE"]), (&json!("dark"), &json!("1")));
        assert!(settings["hooks"]["Stop"].is_array());
        assert_eq!(m.claude_stored()["mcpOAuth"]["server"], "keep");
        assert_eq!(m.json(".claude.json")["projects"]["keep"], 1);
    }
}

#[test]
fn claude_keeps_rotated_tokens_and_unknown_logins() {
    let m = Machine::new(true);
    m.claude_login("me", "t1");
    let mut core = m.open();
    let me = active(&core, Agent::Claude).unwrap();
    m.claude_login("other", "o1"); // `/login` made outside the app
    let api = core.save_draft(draft(Agent::Claude, Kind::Api, "", "sk-ant-0123456789abcdefghijklmnop")).unwrap();
    core.activate(&api).unwrap();
    assert_eq!(core.profiles.len(), 3);
    let approved = &m.json(".claude.json")["customApiKeyResponses"]["approved"];
    assert_eq!(approved, &json!(["6789abcdefghijklmnop"]));

    core.activate(&me).unwrap();
    assert_eq!(m.claude_stored()["claudeAiOauth"]["accessToken"], "t1");
    assert_eq!(m.json(".claude.json")["oauthAccount"]["accountUuid"], "me");
    m.claude_login("me", "t2"); // rotated by Claude Code
    core.activate(&api).unwrap();
    core.activate(&me).unwrap();
    assert_eq!(m.claude_stored()["claudeAiOauth"]["accessToken"], "t2");
    assert_eq!(core.profiles.len(), 3);

    // Signing in again replaces the older login, in use or not.
    for before in [&me, &api] {
        core.activate(before).unwrap();
        let live = claude::live(&m.paths, &*m.creds).unwrap();
        let mut again = live.active.into_iter().chain(live.others).find(|f| f.kind == Kind::Account).unwrap();
        let token = format!("fresh-{before}");
        again.secret["oauth"]["accessToken"] = token.clone().into();
        assert_eq!(core.signed_in(Agent::Claude, again).unwrap(), me);
        core.activate(&me).unwrap();
        assert_eq!(m.claude_stored()["claudeAiOauth"]["accessToken"], token);
    }
}

#[test]
fn claude_imports_an_existing_proxy() {
    let m = Machine::new(true);
    m.put(
        ".claude/settings.json",
        r#"{"env":{"ANTHROPIC_BASE_URL":"https://llm.example.com","ANTHROPIC_AUTH_TOKEN":"abcdefghijklmnop","API_TIMEOUT_MS":"5"}}"#,
    );
    let core = m.open();
    let profile = &core.profiles[0];
    assert_eq!((profile.kind, profile.name.as_str(), profile.hint.as_str()), (Kind::Proxy, "llm.example.com", "mnop"));
    assert_eq!(profile.env["API_TIMEOUT_MS"], "5");
    assert_eq!(active(&core, Agent::Claude), Some(profile.id.clone()));
    let saved = m.text("data/profiles.json") + &m.text("data/vault");
    assert!(!saved.contains("abcdefghijklmnop"));
    assert_eq!(m.open().profiles.len(), 1);
}

#[test]
fn codex_switches_and_keeps_the_rest_of_the_config() {
    let m = Machine::new(true);
    m.put(".codex/auth.json", &codex_login("acc", "me@example.com"));
    m.put(
        ".codex/config.toml",
        "# mine\nmodel = \"company-model\" # note\nmodel_provider = \"corp\"\n\n[model_providers.corp]\nname = \"Corp\"\nbase_url = \"https://llm.example.com/v1\"\nexperimental_bearer_token = \"corp-key-123456\"\nhttp_headers = { X-Team = \"a\" }\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n",
    );
    let mut core = m.open();
    let corp = active(&core, Agent::Codex).unwrap();
    assert_eq!(core.find(&corp).unwrap().name, "Corp");
    let me = core.profiles.iter().find(|p| p.kind == Kind::Account).unwrap().id.clone();

    core.activate(&me).unwrap();
    let config = m.text(".codex/config.toml");
    assert!(!config.contains("model_provider =") && !config.contains("company-model"), "{config}");
    assert!(config.contains("trust_level = \"trusted\"") && config.contains("[model_providers.corp]"));
    assert_eq!(m.json(".codex/auth.json")["tokens"]["account_id"], "acc");
    assert_eq!(active(&core, Agent::Codex), Some(me.clone()));

    core.activate(&corp).unwrap();
    let config = m.text(".codex/config.toml");
    assert!(config.contains("model_provider = \"agent-switcher\"") && config.contains("model = \"company-model\""));
    assert!(config.contains("X-Team") && config.contains("requires_openai_auth = true"), "{config}");
    assert_eq!(m.json(".codex/auth.json")["OPENAI_API_KEY"], "corp-key-123456");
    assert_eq!(active(&core, Agent::Codex), Some(corp.clone()));
    assert_eq!(core.profiles.len(), 2);

    let api = core.save_draft(draft(Agent::Codex, Kind::Api, "", "sk-openai-123456")).unwrap();
    core.activate(&api).unwrap();
    assert!(!m.text(".codex/config.toml").contains("agent-switcher"));
    core.activate(&me).unwrap();
    assert_eq!(codex::login(&m.paths).unwrap().unwrap().email, "me@example.com");
    assert_eq!(core.profiles.len(), 3);
}

#[test]
#[cfg(not(windows))] // the key is in the real user environment there
fn antigravity_switches_between_google_and_key() {
    let m = Machine::new(true);
    m.creds.set("gemini", "antigravity", r#"{"token":{"refresh_token":"g1"},"email":"g@example.com"}"#).unwrap();
    m.put(".gemini/antigravity-cli/settings.json", r#"{"theme":"x"}"#);
    m.put(".zshrc", "export A=1");
    let mut core = m.open();
    let google = active(&core, Agent::Antigravity).unwrap();
    let work = draft(Agent::Antigravity, Kind::Proxy, "https://llm.example.com/v1beta", "it's-a-key-1234");
    let work = core.save_draft(work).unwrap();
    core.activate(&work).unwrap();
    core.activate(&work).unwrap();
    assert_eq!(m.json(".gemini/antigravity-cli/settings.json"), json!({ "theme": "x", "modelProvider": "gemini" }));
    let rc = m.text(".zshrc");
    assert!(rc.starts_with("export A=1\n") && rc.matches("Agent Switcher").count() == 1);
    let script = m.root.join(".agent-switcher/env.sh");
    let out = std::process::Command::new("sh")
        .args(["-c", ". \"$0\"; printf '%s %s' \"$GEMINI_API_KEY\" \"$GOOGLE_GEMINI_BASE_URL\""])
        .arg(&script)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "it's-a-key-1234 https://llm.example.com");
    assert_eq!(active(&core, Agent::Antigravity), Some(work));
    core.activate(&google).unwrap();
    assert_eq!(m.json(".gemini/antigravity-cli/settings.json"), json!({ "theme": "x" }));
    assert!(!fs::read_to_string(script).unwrap().contains("GEMINI"));
    assert_eq!(active(&core, Agent::Antigravity), Some(google));
    assert_eq!(core.profiles.len(), 2);
}

#[test]
fn antigravity_switches_between_unified_and_classic_logins() {
    use base64::engine::general_purpose::STANDARD;
    let m = Machine::new(true);
    let unified = |mail: &str, token: &str| {
        let login = json!({ "token": { "refresh_token": token }, "unified": true, "id_token_email": mail });
        format!("go-keyring-base64:{}", STANDARD.encode(login.to_string()))
    };
    let slot = |name: &str| m.creds.get("gemini", name).unwrap();
    let marker = m.root.join(".gemini/antigravity-unified-session");
    m.creds.set("gemini", "antigravity-unified", &unified("new@example.com", "a")).unwrap();
    m.creds.set("gemini", "antigravity", r#"{"refresh_token":"old","email":"old@example.com"}"#).unwrap();
    m.put(".gemini/antigravity-unified-session", "");
    let mut core = m.open();
    let new = active(&core, Agent::Antigravity).unwrap();
    assert_eq!(core.find(&new).unwrap().email, "new@example.com");
    let old = core.profiles.iter().find(|p| p.email == "old@example.com").unwrap().id.clone();

    m.creds.set("gemini", "antigravity-unified", &unified("new@example.com", "rotated")).unwrap();
    core.activate(&old).unwrap();
    assert_eq!(active(&core, Agent::Antigravity), Some(old));
    assert!(!marker.exists() && slot("antigravity-unified").is_none());
    core.activate(&new).unwrap();
    assert_eq!(active(&core, Agent::Antigravity), Some(new));
    assert!(marker.exists());
    assert_eq!(slot("antigravity-unified"), Some(unified("new@example.com", "rotated")));
    assert_eq!(core.profiles.len(), 2);

    antigravity::clear_login(&m.paths, &*m.creds).unwrap();
    assert!(antigravity::login(&m.paths, &*m.creds).unwrap().is_none() && !marker.exists());
}

#[test]
fn a_malformed_file_is_never_overwritten() {
    let m = Machine::new(true);
    m.put(".claude/settings.json", "{ broken");
    m.put(".codex/config.toml", "= broken");
    let mut core = m.open();
    for (agent, file, text) in
        [(Agent::Claude, ".claude/settings.json", "{ broken"), (Agent::Codex, ".codex/config.toml", "= broken")]
    {
        let id = core.save_draft(draft(agent, Kind::Api, "", "sk-0123456789abcdef")).unwrap();
        assert!(core.activate(&id).is_err());
        assert_eq!(m.text(file), text);
    }
}

#[test]
fn editing_and_removing() {
    let m = Machine::new(true);
    let mut core = m.open();
    let mut first = draft(Agent::Claude, Kind::Proxy, "https://a.example.com", "key-aaaaaaaaaaaa");
    first.env.insert("FOO".into(), "1".into());
    let id = core.save_draft(first).unwrap();
    core.activate(&id).unwrap();
    let mut edit = draft(Agent::Claude, Kind::Proxy, "https://b.example.com", "");
    edit.id = Some(id.clone());
    edit.auth_style = AuthStyle::ApiKey;
    core.save_draft(edit).unwrap();
    let env = m.json(".claude/settings.json")["env"].clone();
    assert_eq!(env["ANTHROPIC_BASE_URL"], "https://b.example.com");
    assert_eq!((&env["ANTHROPIC_API_KEY"], &env["ANTHROPIC_AUTH_TOKEN"]), (&json!("key-aaaaaaaaaaaa"), &json!("")));
    assert!(env.get("FOO").is_none());
    assert_eq!(active(&core, Agent::Claude), Some(id.clone()));
    assert!(core.remove(&id).is_err());
    let other = core.save_draft(draft(Agent::Claude, Kind::Api, "", "sk-bbbbbbbbbbbbb")).unwrap();
    core.activate(&other).unwrap();
    core.remove(&id).unwrap();
    assert_eq!(m.open().profiles.len(), 1);

    for url in ["", "ftp://x", "https://", "https://a b", "https://a\"b"] {
        assert!(core.save_draft(draft(Agent::Claude, Kind::Proxy, url, "k")).is_err(), "{url}");
    }
}

/// Uses the real Keychain or Credential Manager, under a name of its own.
#[test]
fn the_system_store_round_trips() {
    use crate::secret::System;
    let service = format!("Agent Switcher test {}", util::hex(&util::random::<4>().unwrap()));
    assert_eq!(System.get(&service, "a").unwrap(), None);
    let long = "x".repeat(2400);
    for value in ["{\"a\":\"b c\"}", "tiếng Việt", &long] {
        System.set(&service, "a", value).unwrap();
        assert_eq!(System.get(&service, "a").unwrap().as_deref(), Some(value));
    }
    System.delete(&service, "a").unwrap();
    assert_eq!(System.get(&service, "a").unwrap(), None);
}
