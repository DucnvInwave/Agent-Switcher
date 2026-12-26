//! Paths, safe file writes and child processes.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

pub type Res<T> = Result<T, String>;

/// Where each agent keeps its files. Tests and isolated sign-ins point it elsewhere.
#[derive(Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub claude_dir: PathBuf,
    pub claude_json: PathBuf,
    /// Keychain service of the Claude login; `None` where Claude uses a file.
    pub claude_service: Option<String>,
    pub codex_home: PathBuf,
    pub agy_settings: PathBuf,
    pub home: PathBuf,
}

impl Paths {
    pub fn system(home: PathBuf, data: PathBuf) -> Self {
        let dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let service = "Claude Code-credentials";
        let (claude_dir, claude_json, service) = match dir("CLAUDE_CONFIG_DIR") {
            Some(d) => (d.clone(), d.join(".claude.json"), claude_service_for(&d)),
            None => (home.join(".claude"), home.join(".claude.json"), service.to_string()),
        };
        Self {
            data,
            claude_dir,
            claude_json,
            claude_service: cfg!(target_os = "macos").then_some(service),
            codex_home: dir("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            agy_settings: home.join(".gemini/antigravity-cli/settings.json"),
            home,
        }
    }
}

/// Claude Code keys its Keychain entry to a custom `CLAUDE_CONFIG_DIR`.
pub fn claude_service_for(dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(dir.to_string_lossy().as_bytes());
    format!("Claude Code-credentials-{}", &hex(&hash)[..8])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(target_os = "macos")]
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

pub fn random<const N: usize>() -> Res<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| format!("không tạo được số ngẫu nhiên: {e}"))?;
    Ok(bytes)
}

/// `None` when the file does not exist.
pub fn read(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("không đọc được {}: {e}", path.display())),
    }
}

/// Replaces the file in one step, keeping its permissions and any symlink to it.
/// New files are readable by the user only.
pub fn write(path: &Path, content: &[u8]) -> Res<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let fail = |e: std::io::Error| format!("không ghi được {}: {e}", path.display());
    let dir = target.parent().ok_or("đường dẫn không hợp lệ")?;
    fs::create_dir_all(dir).map_err(fail)?;
    let temp = dir.join(format!(".agent-switcher-{}", hex(&random::<6>()?)));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        #[cfg(unix)]
        if let Ok(meta) = fs::metadata(&target) {
            fs::set_permissions(&temp, meta.permissions())?;
        }
        fs::rename(&temp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(fail)
}

/// A JSON object; empty when the file is missing. A malformed file is an error,
/// so it is never overwritten.
pub fn read_json(path: &Path) -> Res<Map<String, Value>> {
    let Some(text) = read(path)? else { return Ok(Map::new()) };
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    serde_json::from_str(text).map_err(|e| format!("{} không phải JSON hợp lệ: {e}", path.display()))
}

pub fn write_json(path: &Path, value: &Map<String, Value>) -> Res<()> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    write(path, text.as_bytes())
}

pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// Runs a command with `input` on stdin and gives up after `timeout`.
pub fn run(command: &mut Command, input: &str, timeout: Duration) -> Res<(Option<i32>, Vec<u8>)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        // A child that exits early closes the pipe; its exit code tells the story.
        let _ = stdin.write_all(input.as_bytes());
    }
    let mut stdout = child.stdout.take().ok_or("không đọc được đầu ra")?;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = send.send(out);
    });
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            let out = receive.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
            return Ok((status.code(), out));
        }
        if start.elapsed() > timeout {
            kill_tree(&mut child);
            return Err("quá thời gian chờ".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Stops a child and, when it leads its own group (or on Windows), its children.
pub fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    let _ = command("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).output();
    #[cfg(unix)]
    let _ = command("/bin/kill").args(["-TERM", "--", &format!("-{}", child.id())]).output();
    let _ = child.kill();
    let _ = child.wait();
}

/// The environment a terminal has. Apps opened from the Finder get a bare one,
/// without the PATH the agents are installed in.
pub fn shell_env() -> &'static HashMap<String, String> {
    static ENV: OnceLock<HashMap<String, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        #[allow(unused_mut)]
        let mut env: HashMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        #[cfg(target_os = "macos")]
        {
            let shell = env.get("SHELL").cloned().unwrap_or_else(|| "/bin/zsh".into());
            let mark = "__AGENT_SWITCHER__";
            let script = format!("printf {mark}; /usr/bin/env -0");
            let mut cmd = command(shell);
            cmd.args(["-ilc", &script]);
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
            if let Ok((_, out)) = run(&mut cmd, "", Duration::from_secs(8)) {
                let text = String::from_utf8_lossy(&out);
                if let Some((_, vars)) = text.split_once(mark) {
                    env.extend(
                        vars.split('\0')
                            .filter_map(|v| v.split_once('='))
                            .map(|(k, v)| (k.to_string(), v.to_string())),
                    );
                }
            }
            let home = env.get("HOME").cloned().unwrap_or_default();
            let path = env.entry("PATH".into()).or_default();
            path.push_str(&format!(":{home}/.local/bin:/opt/homebrew/bin:/usr/local/bin"));
        }
        env
    })
}

/// Finds an agent's command the way a terminal would.
pub fn which(name: &str) -> Option<PathBuf> {
    let env = shell_env();
    let path = env.iter().find(|(k, _)| k.eq_ignore_ascii_case("PATH"))?.1;
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
    } else {
        vec![name.into()]
    };
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
}
