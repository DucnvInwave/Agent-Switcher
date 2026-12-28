use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::agents::{antigravity, claude, codex};
use crate::core::Found;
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
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("agent-switcher-{}", util::hex(&util::random::<6>().unwrap())));
        let paths = Paths {
            data: root.join("data"),
            claude_dir: root.join(".claude"),
            claude_json: root.join(".claude.json"),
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

    fn json_list(&self, path: &str) -> Vec<Value> {
        serde_json::from_str(&self.text(path)).unwrap()
    }

    fn text(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap()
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

/// A credential store that fails the test if Claude's login is so much as read.
struct NoClaude(Memory);

impl Creds for NoClaude {
    fn get(&self, service: &str, account: &str) -> Res<Option<String>> {
        assert!(!service.contains("Claude"), "read {service}");
        self.0.get(service, account)
    }
    fn set(&self, service: &str, account: &str, value: &str) -> Res<()> {
        assert!(!service.contains("Claude"), "wrote {service}");
        self.0.set(service, account, value)
    }
    fn delete(&self, service: &str, account: &str) -> Res<()> {
        assert!(!service.contains("Claude"), "deleted {service}");
        self.0.delete(service, account)
    }
}

#[test]
fn claude_switches_without_touching_its_login() {
    let m = Machine::new();
    let creds = Arc::new(NoClaude(Memory::default()));
    // Not JSON: reading it as a login would fail, writing it would change it.
    m.put(".claude/.credentials.json", "SECRET-LOGIN");
    m.put(".claude.json", r#"{"projects":{"keep":1},"oauthAccount":{"emailAddress":"me@example.com"}}"#);
    m.put(
        ".claude/settings.json",
        r#"{"theme":"dark","env":{"MINE":"1","CLAUDE_CODE_OAUTH_TOKEN":"SECRET-SETUP"},"hooks":{"Stop":[]}}"#,
    );
    let mut core = Core::open(m.paths.clone(), creds.clone()).unwrap();
    assert_eq!(active(&core, Agent::Claude).as_deref(), Some(claude::LOGIN));

    let mut work = draft(Agent::Claude, Kind::Proxy, "https://llm.example.com/v1/", "company-key-0001");
    work.model = "opus".into();
    work.env.insert("API_TIMEOUT_MS".into(), "9000".into());
    let work = core.save_draft(work).unwrap();
    let before = m.text(".claude.json");
    core.activate(&work).unwrap();
    assert_eq!(active(&core, Agent::Claude), Some(work));
    let env = m.json(".claude/settings.json")["env"].clone();
    assert_eq!(env["ANTHROPIC_BASE_URL"], "https://llm.example.com");
    assert_eq!((&env["ANTHROPIC_AUTH_TOKEN"], &env["ANTHROPIC_API_KEY"]), (&json!("company-key-0001"), &json!("")));
    assert_eq!((&env["ANTHROPIC_MODEL"], &env["API_TIMEOUT_MS"]), (&json!("opus"), &json!("9000")));
    assert_ne!(m.text(".claude.json"), before); // the key is approved there

    let before = m.text(".claude.json");
    core.activate(claude::LOGIN).unwrap();
    assert_eq!(active(&core, Agent::Claude).as_deref(), Some(claude::LOGIN));
    let settings = m.json(".claude/settings.json");
    let env = &settings["env"];
    assert_eq!((&env["ANTHROPIC_AUTH_TOKEN"], &env["ANTHROPIC_BASE_URL"]), (&json!(""), &json!("")));
    assert!(env.get("ANTHROPIC_MODEL").is_none() && env.get("API_TIMEOUT_MS").is_none());
    assert_eq!((&settings["theme"], &env["MINE"]), (&json!("dark"), &json!("1")));
    assert!(settings["hooks"]["Stop"].is_array());
    assert_eq!(env["CLAUDE_CODE_OAUTH_TOKEN"], "SECRET-SETUP");
    assert_eq!(m.text(".claude.json"), before);
    assert_eq!(m.json(".claude.json")["oauthAccount"]["emailAddress"], "me@example.com");
    assert_eq!(m.text(".claude/.credentials.json"), "SECRET-LOGIN");

    assert!(core.remove(claude::LOGIN).is_err());
    assert!(core.save_draft(draft(Agent::Claude, Kind::Account, "", "")).is_err());
    let saved = m.text("data/profiles.json");
    assert!(!saved.contains("SECRET") && !saved.contains("me@example.com"));
    assert!(core.vault.get(claude::LOGIN).is_none());
}

#[test]
fn claude_api_keys_are_approved() {
    let m = Machine::new();
    let mut core = m.open();
    let api = core.save_draft(draft(Agent::Claude, Kind::Api, "", "sk-ant-0123456789abcdefghijklmnop")).unwrap();
    core.activate(&api).unwrap();
    assert_eq!(m.json(".claude.json")["customApiKeyResponses"]["approved"], json!(["6789abcdefghijklmnop"]));
}

#[test]
fn claude_logins_saved_by_older_versions_are_deleted() {
    let m = Machine::new();
    let mut core = m.open();
    let proxy = core.save_draft(draft(Agent::Claude, Kind::Proxy, "https://a.example.com", "key-aaaaaaaaaaaa")).unwrap();
    let mut codex = Found::new(Kind::Account, "ChatGPT", json!({ "auth": {} }));
    codex.identity = "codex".into();
    let codex = core.keep(Agent::Codex, codex).unwrap();
    // The state 0.1.1 leaves: ordinary entries with tokens in the vault.
    let mut list = m.json_list("data/profiles.json");
    list.retain(|p| p["id"] != claude::LOGIN);
    for id in ["old1", "old2"] {
        core.vault.set(id, json!({ "oauth": { "accessToken": "t" }, "account": {} })).unwrap();
        let mut old = list[0].clone();
        for (name, value) in [("id", id), ("agent", "claude"), ("kind", "account"), ("name", "x"), ("email", "x@y.z")] {
            old[name] = value.into();
        }
        list.push(old);
    }
    m.put("data/profiles.json", &json!(list).to_string());

    for _ in 0..2 {
        let core = m.open();
        assert!(core.vault.get("old1").is_none() && core.vault.get("old2").is_none());
        assert!(core.vault.get(&proxy).is_some() && core.vault.get(&codex).is_some());
        assert_eq!(core.profiles.len(), 3);
        assert_eq!(core.profiles.iter().filter(|p| p.id == claude::LOGIN).count(), 1);
        assert!(!m.text("data/profiles.json").contains("x@y.z"));
    }
}

#[test]
fn claude_imports_an_existing_proxy() {
    let m = Machine::new();
    m.put(
        ".claude/settings.json",
        r#"{"env":{"ANTHROPIC_BASE_URL":"https://llm.example.com","ANTHROPIC_AUTH_TOKEN":"abcdefghijklmnop","API_TIMEOUT_MS":"5"}}"#,
    );
    let core = m.open();
    let profile = core.profiles.iter().find(|p| p.kind == Kind::Proxy).unwrap();
    assert_eq!((profile.kind, profile.name.as_str(), profile.hint.as_str()), (Kind::Proxy, "llm.example.com", "mnop"));
    assert_eq!(profile.env["API_TIMEOUT_MS"], "5");
    assert_eq!(active(&core, Agent::Claude), Some(profile.id.clone()));
    let saved = m.text("data/profiles.json") + &m.text("data/vault");
    assert!(!saved.contains("abcdefghijklmnop"));
    assert_eq!(m.open().profiles.len(), 2);
}

#[test]
fn codex_switches_and_keeps_the_rest_of_the_config() {
    let m = Machine::new();
    m.put(".codex/auth.json", &codex_login("acc", "me@example.com"));
    m.put(
        ".codex/config.toml",
        "# mine\nmodel = \"company-model\" # note\nmodel_provider = \"corp\"\n\n[model_providers.corp]\nname = \"Corp\"\nbase_url = \"https://llm.example.com/v1\"\nexperimental_bearer_token = \"corp-key-123456\"\nhttp_headers = { X-Team = \"a\" }\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n",
    );
    let mut core = m.open();
    let corp = active(&core, Agent::Codex).unwrap();
    assert_eq!(core.find(&corp).unwrap().name, "Corp");
    let me = core.profiles.iter().find(|p| p.agent == Agent::Codex && p.kind == Kind::Account).unwrap().id.clone();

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
    assert_eq!(core.profiles.len(), 3);

    let api = core.save_draft(draft(Agent::Codex, Kind::Api, "", "sk-openai-123456")).unwrap();
    core.activate(&api).unwrap();
    assert!(!m.text(".codex/config.toml").contains("agent-switcher"));
    core.activate(&me).unwrap();
    assert_eq!(codex::login(&m.paths).unwrap().unwrap().email, "me@example.com");
    assert_eq!(core.profiles.len(), 4);
}

#[test]
#[cfg(not(windows))] // the key is in the real user environment there
fn antigravity_switches_between_google_and_key() {
    let m = Machine::new();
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
    assert_eq!(core.profiles.len(), 3);
}

#[test]
fn antigravity_switches_between_unified_and_classic_logins() {
    use base64::engine::general_purpose::STANDARD;
    let m = Machine::new();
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
    assert_eq!(core.profiles.len(), 3);

    antigravity::clear_login(&m.paths, &*m.creds).unwrap();
    assert!(antigravity::login(&m.paths, &*m.creds).unwrap().is_none() && !marker.exists());
}

#[test]
fn a_malformed_file_is_never_overwritten() {
    let m = Machine::new();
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
    let m = Machine::new();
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
    assert_eq!(m.open().profiles.len(), 2);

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
