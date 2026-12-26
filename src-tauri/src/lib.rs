mod agents;
mod core;
mod login;
mod secret;
#[cfg(test)]
mod tests;
mod tray;
mod update;
mod util;

use std::sync::{Arc, Mutex, MutexGuard};

use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;

use crate::core::{Agent, AgentView, Core, Draft};
use crate::util::Res;

/// Passed when the system starts the app at login: stay in the tray.
const BACKGROUND: &str = "--background";

struct App {
    /// The error is why the saved accounts could not be opened.
    core: Result<Mutex<Core>, String>,
    login: login::Session,
}

impl App {
    fn mutex(&self) -> Res<&Mutex<Core>> {
        self.core.as_ref().map_err(Clone::clone)
    }

    fn core(&self) -> Res<MutexGuard<'_, Core>> {
        Ok(self.mutex()?.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The new state, which also goes to the tray and to the window.
fn publish(app: &AppHandle, core: &Core) -> Vec<AgentView> {
    let view = core.view();
    tray::refresh(app, &view);
    let _ = app.emit("changed", ());
    view
}

// `async` runs these off the main thread: the Keychain may ask for a password.

#[tauri::command(async)]
fn state(app: AppHandle, state: State<App>) -> Res<Vec<AgentView>> {
    let view = state.core()?.view();
    tray::refresh(&app, &view);
    Ok(view)
}

#[tauri::command(async)]
fn activate(app: AppHandle, state: State<App>, id: String) -> Res<Vec<AgentView>> {
    let mut core = state.core()?;
    core.activate(&id)?;
    Ok(publish(&app, &core))
}

#[tauri::command(async)]
fn save_profile(app: AppHandle, state: State<App>, draft: Draft) -> Res<Vec<AgentView>> {
    let mut core = state.core()?;
    core.save_draft(draft)?;
    Ok(publish(&app, &core))
}

#[tauri::command(async)]
fn remove_profile(app: AppHandle, state: State<App>, id: String) -> Res<Vec<AgentView>> {
    let mut core = state.core()?;
    core.remove(&id)?;
    Ok(publish(&app, &core))
}

#[tauri::command(async)]
fn import_current(app: AppHandle, state: State<App>, agent: Agent) -> Res<Vec<AgentView>> {
    let mut core = state.core()?;
    if core.capture(agent)?.is_none() {
        return Err(format!("{} chưa đăng nhập tài khoản nào", agent.title()));
    }
    Ok(publish(&app, &core))
}

#[tauri::command(async)]
fn check_profile(state: State<App>, id: String) -> Res<String> {
    let (profile, secret) = {
        let core = state.core()?;
        let secret = core.vault.get(&id).cloned().ok_or("tài khoản này chưa có thông tin đăng nhập")?;
        (core.find(&id)?.clone(), secret)
    };
    core::check(&profile, &secret)
}

#[tauri::command(async)]
fn sign_in(app: AppHandle, state: State<App>, agent: Agent) -> Res<Vec<AgentView>> {
    let events = app.clone();
    state.login.run(state.mutex()?, agent, move |progress| drop(events.emit("login", progress)))?;
    let core = state.core()?;
    Ok(publish(&app, &core))
}

#[tauri::command]
fn update_version(app: AppHandle) -> Option<String> {
    app.state::<update::Updates>().version()
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Res<Option<String>> {
    let version = update::check(&app).await?;
    let handle = app.clone();
    std::thread::spawn(move || refresh_tray(&handle));
    Ok(version)
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Res<()> {
    update::install(&app).await
}

#[tauri::command]
fn cancel_sign_in(state: State<App>) {
    state.login.cancel();
}

#[tauri::command]
fn sign_in_code(state: State<App>, code: String) -> Res<()> {
    state.login.send_code(&code)
}

#[tauri::command]
fn open_url(app: AppHandle, url: String) -> Res<()> {
    if !url.starts_with("https://") {
        return Err("liên kết không hợp lệ".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Res<()> {
    let launch = app.autolaunch();
    if on { launch.enable() } else { launch.disable() }.map_err(|e| e.to_string())
}

fn theme_file(app: &AppHandle) -> Res<std::path::PathBuf> {
    app.path().app_data_dir().map(|dir| dir.join("theme")).map_err(|e| e.to_string())
}

/// `None` follows the system.
fn saved_theme(app: &AppHandle) -> Option<tauri::Theme> {
    match std::fs::read_to_string(theme_file(app).ok()?).ok()?.trim() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

#[tauri::command]
fn theme(app: AppHandle) -> &'static str {
    match saved_theme(&app) {
        Some(tauri::Theme::Light) => "light",
        Some(_) => "dark",
        None => "system",
    }
}

/// The glass follows the window's theme, so the page alone cannot change it.
#[tauri::command]
fn set_theme(app: AppHandle, theme: String) -> Res<()> {
    util::write(&theme_file(&app)?, theme.as_bytes())?;
    if let Some(window) = app.get_webview_window("main") {
        window.set_theme(saved_theme(&app)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Whether the system draws glass behind the window: macOS, and Windows 11.
#[tauri::command]
fn glass() -> bool {
    #[cfg(windows)]
    {
        let (code, out) =
            util::run(util::command("cmd").args(["/C", "ver"]), "", std::time::Duration::from_secs(3)).unwrap_or_default();
        let text = String::from_utf8_lossy(&out);
        let build = text.split('.').nth(2).and_then(|b| b.parse::<u32>().ok());
        code == Some(0) && build.is_some_and(|b| b >= 22000)
    }
    #[cfg(not(windows))]
    true
}

fn refresh_tray(app: &AppHandle) {
    if let Ok(core) = app.state::<App>().core() {
        tray::refresh(app, &core.view());
    }
}

/// Opens the window, which shows the progress, and starts the update there.
fn update_from_tray(app: &AppHandle) {
    show_window(app);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        let _ = app.emit("start-update", ());
    });
}

fn activate_from_tray(app: &AppHandle, id: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<App>();
        let Ok(mut core) = state.core() else { return };
        let result = core.activate(&id);
        // Also undoes the check mark the menu sets by itself.
        publish(&app, &core);
        drop(core);
        if let Err(error) = result {
            show_window(&app);
            std::thread::sleep(std::time::Duration::from_millis(600));
            let _ = app.emit("failed", error);
        }
    });
}

/// The window exists only while it is open, so in the tray the app has no web view.
pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let app = app.clone();
    // Building a window inside an event handler deadlocks on Windows.
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        let effects = EffectsBuilder::new()
            .effect(Effect::LiquidGlassRegular)
            .effect(Effect::UnderWindowBackground)
            .state(EffectState::FollowsWindowActiveState)
            .build();
        #[cfg(not(target_os = "macos"))]
        let effects = EffectsBuilder::new().effect(Effect::Mica).state(EffectState::Active).build();
        let builder = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
            .title("Agent Switcher")
            .inner_size(880.0, 600.0)
            .min_inner_size(720.0, 480.0)
            .center()
            .transparent(true)
            .theme(saved_theme(&app))
            .effects(effects);
        #[cfg(target_os = "macos")]
        let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
        match builder.build() {
            Ok(window) => drop(window.set_focus()),
            Err(error) => eprintln!("could not open the window: {error}"),
        }
    });
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(tauri_plugin_autostart::Builder::new().arg(BACKGROUND).build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Updates::default())
        .setup(|app| {
            let paths = util::Paths::system(app.path().home_dir()?, app.path().app_data_dir()?);
            // Sign-ins cut short by a crash leave their folder behind.
            let _ = std::fs::remove_dir_all(paths.data.join("login"));
            let core = Core::open(paths, Arc::new(secret::System));
            let view = core.as_ref().map(Core::view).unwrap_or_default();
            app.manage(App { core: core.map(Mutex::new), login: login::Session::default() });
            tray::install(app.handle(), &view)?;
            update::watch(app.handle().clone(), refresh_tray);
            let updated = update::just_updated(app.handle());
            if !updated && std::env::args().any(|a| a == BACKGROUND) {
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            } else {
                show_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                window.state::<App>().login.cancel();
                #[cfg(target_os = "macos")]
                let _ = window.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
        })
        .invoke_handler(tauri::generate_handler![
            state,
            activate,
            save_profile,
            remove_profile,
            import_current,
            check_profile,
            sign_in,
            update_version,
            check_update,
            install_update,
            cancel_sign_in,
            sign_in_code,
            open_url,
            autostart,
            set_autostart,
            theme,
            set_theme,
            glass,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Agent Switcher")
        .run(|app, event| match event {
            // Closing the last window keeps the app in the tray; Quit has a code.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => show_window(app),
            _ => {
                let _ = app;
            }
        });
}
