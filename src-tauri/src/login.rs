//! Browser sign-in for a new account, without touching the login in use: Claude
//! and Codex run their own login command against a throwaway configuration folder.
//! Antigravity has a single slot, so it is emptied and put back if you cancel.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::agents::{antigravity, claude, codex};
use crate::core::{Agent, Core, Found, Kind};
use crate::util::{self, Paths, Res};

const LIMIT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Session {
    running: AtomicBool,
    cancelled: AtomicBool,
    stdin: Mutex<Option<ChildStdin>>,
}

/// What the window shows while a sign-in runs.
#[derive(Clone, Serialize)]
pub struct Progress {
    pub agent: Agent,
    /// The page to open by hand when the browser did not.
    pub url: Option<String>,
}

impl Session {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Hands Claude the code its page shows when it cannot return by itself.
    pub fn send_code(&self, code: &str) -> Res<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let stdin = stdin.as_mut().ok_or("không có đăng nhập nào đang chờ mã")?;
        let line: String = code.trim().chars().filter(|c| !c.is_control()).collect();
        writeln!(stdin, "{line}").map_err(|e| format!("không gửi được mã: {e}"))
    }

    /// Blocks until the sign-in ends. Returns the new account's id.
    pub fn run(&self, core: &Mutex<Core>, agent: Agent, report: impl Fn(Progress) + Send + 'static) -> Res<String> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err("đang có một đăng nhập khác, hãy hoàn tất hoặc huỷ trước".into());
        }
        self.cancelled.store(false, Ordering::SeqCst);
        let result = self.sign_in(core, agent, report);
        *self.stdin.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.running.store(false, Ordering::SeqCst);
        result
    }

    fn sign_in(&self, core: &Mutex<Core>, agent: Agent, report: impl Fn(Progress) + Send + 'static) -> Res<String> {
        let program = util::which(agent.program())
            .ok_or_else(|| format!("chưa cài {} (không tìm thấy lệnh `{}`)", agent.title(), agent.program()))?;
        report(Progress { agent, url: None });
        if agent == Agent::Antigravity {
            return self.antigravity(core, &program);
        }

        let paths = core.lock().unwrap_or_else(|e| e.into_inner()).paths.clone();
        let scratch = Scratch::new(&paths)?;
        let mut command = util::command(&program);
        command.envs(util::shell_env());
        for (name, _) in std::env::vars_os().chain(util::shell_env().iter().map(|(k, v)| (k.into(), v.into()))) {
            let text = name.to_string_lossy();
            if ["ANTHROPIC_", "CLAUDE", "OPENAI_", "CODEX_"].iter().any(|p| text.starts_with(p)) {
                command.env_remove(name);
            }
        }
        match agent {
            Agent::Claude => command.args(["auth", "login", "--claudeai"]).env("CLAUDE_CONFIG_DIR", &scratch.dir),
            _ => {
                util::write(&scratch.dir.join("config.toml"), b"cli_auth_credentials_store = \"file\"\n")?;
                command.arg("login").env("CODEX_HOME", &scratch.dir)
            }
        };
        self.wait(command, agent, report)?;
        let found = match agent {
            Agent::Claude => {
                let creds = core.lock().unwrap_or_else(|e| e.into_inner()).creds.clone();
                claude::login(&scratch.paths, &*creds)?
            }
            _ => codex::login(&scratch.paths)?,
        };
        let found = found.ok_or("đăng nhập chưa hoàn tất")?;
        core.lock().unwrap_or_else(|e| e.into_inner()).signed_in(agent, found)
    }

    fn wait(&self, mut command: Command, agent: Agent, report: impl Fn(Progress) + Send + 'static) -> Res<()> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().map_err(|e| format!("không chạy được lệnh đăng nhập: {e}"))?;
        *self.stdin.lock().unwrap_or_else(|e| e.into_inner()) = child.stdin.take();

        let report = Arc::new(Mutex::new(report));
        let watch = |stream: Box<dyn std::io::Read + Send>| {
            let report = report.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    // Codex also prints the local address it listens on.
                    let url = line.split_whitespace().find_map(|w| w.find("https://").map(|at| &w[at..]));
                    if let Some(url) = url {
                        let url = url.split('\u{1b}').next().unwrap_or(url).to_string();
                        report.lock().unwrap_or_else(|e| e.into_inner())(Progress { agent, url: Some(url) });
                    }
                }
            });
        };
        if let Some(out) = child.stdout.take() {
            watch(Box::new(out));
        }
        if let Some(err) = child.stderr.take() {
            watch(Box::new(err));
        }

        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return if status.success() { Ok(()) } else { Err("đăng nhập không thành công".into()) };
            }
            if let Err(error) = self.expired(start) {
                util::kill_tree(&mut child);
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn expired(&self, start: Instant) -> Res<()> {
        if self.cancelled.load(Ordering::SeqCst) {
            return Err("đã huỷ đăng nhập".into());
        }
        if start.elapsed() > LIMIT { Err("đăng nhập quá thời gian chờ".into()) } else { Ok(()) }
    }

    fn antigravity(&self, core: &Mutex<Core>, program: &std::path::Path) -> Res<String> {
        let lock = || core.lock().unwrap_or_else(|e| e.into_inner());
        let (creds, paths, before, settings) = {
            let mut core = lock();
            core.capture(Agent::Antigravity)?;
            let before = antigravity::login(&core.paths, &*core.creds)?;
            let settings = util::read(&core.paths.agy_settings)?;
            antigravity::clear_login(&core.paths, &*core.creds)?;
            (core.creds.clone(), core.paths.clone(), before, settings)
        };
        let result = (|| -> Res<Found> {
            antigravity::select_login(&paths, true)?;
            let script = open_terminal(&paths, program)?;
            let start = Instant::now();
            let found = loop {
                if let Some(found) = antigravity::login(&paths, &*creds)? {
                    break Ok(found);
                }
                if let Err(error) = self.expired(start) {
                    break Err(error);
                }
                std::thread::sleep(Duration::from_millis(1500));
            };
            if let Some(script) = script {
                let _ = fs::remove_file(script);
            }
            found
        })();
        match result {
            Ok(found) => lock().keep(Agent::Antigravity, found),
            Err(error) => {
                if let Some(Found { kind: Kind::Account, secret, .. }) = before {
                    antigravity::restore_login(&paths, &*creds, &secret)?;
                }
                if let Some(text) = settings {
                    util::write(&paths.agy_settings, text.as_bytes())?;
                }
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
fn open_terminal(_: &Paths, program: &std::path::Path) -> Res<Option<PathBuf>> {
    use std::os::windows::process::CommandExt;
    // CREATE_NEW_CONSOLE; agy is a terminal program and needs one.
    let child = Command::new(program).creation_flags(0x10).spawn();
    child.map(|_| None).map_err(|e| format!("không mở được Antigravity: {e}"))
}

#[cfg(not(windows))]
fn open_terminal(paths: &Paths, program: &std::path::Path) -> Res<Option<PathBuf>> {
    let script = paths.data.join("antigravity-login.command");
    let program = program.to_string_lossy().replace('\'', "'\\''");
    util::write(&script, format!("#!/bin/sh\ncd \"$HOME\"\nexec '{program}'\n").as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    let (code, _) =
        util::run(util::command("/usr/bin/open").args(["-a", "Terminal"]).arg(&script), "", Duration::from_secs(15))?;
    if code == Some(0) { Ok(Some(script)) } else { Err("không mở được Terminal".into()) }
}

/// A private configuration folder that disappears with the sign-in.
struct Scratch {
    dir: PathBuf,
    paths: Paths,
}

impl Scratch {
    fn new(base: &Paths) -> Res<Self> {
        let dir = base.data.join("login").join(util::hex(&util::random::<6>()?));
        fs::create_dir_all(&dir).map_err(|e| format!("không tạo được thư mục tạm: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
        let paths = Paths {
            claude_dir: dir.clone(),
            claude_json: dir.join(".claude.json"),
            claude_service: base.claude_service.as_ref().map(|_| util::claude_service_for(&dir)),
            codex_home: dir.clone(),
            ..base.clone()
        };
        Ok(Self { dir, paths })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Deleted, not signed out: signing out would revoke the login just saved.
        if let Some(service) = &self.paths.claude_service {
            use crate::secret::Creds;
            let _ = crate::secret::System.delete(service, &claude::user());
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}
