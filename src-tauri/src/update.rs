//! In-app updates from GitHub Releases. The updater plugin installs only packages
//! signed with the key whose public half is in `tauri.conf.json`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::util::Res;

const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    installing: AtomicBool,
}

impl Updates {
    pub fn version(&self) -> Option<String> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|u| u.version.clone())
    }
}

fn explain(error: Error) -> String {
    match error {
        Error::ReleaseNotFound => "chưa có bản phát hành nào để cập nhật".into(),
        Error::Reqwest(_) | Error::Network(_) => "không kết nối được tới máy chủ cập nhật".into(),
        Error::Minisign(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => {
            "bản cập nhật có chữ ký không hợp lệ nên không được cài".into()
        }
        other => format!("không cập nhật được: {other}"),
    }
}

/// Looks for a newer release; returns its version.
pub async fn check(app: &AppHandle) -> Res<Option<String>> {
    let updater = app.updater_builder().timeout(Duration::from_secs(20)).build().map_err(explain)?;
    let found = updater.check().await.map_err(explain)?;
    let version = found.as_ref().map(|u| u.version.clone());
    let updates = app.state::<Updates>();
    let changed = updates.version() != version;
    *updates.found.lock().unwrap_or_else(|e| e.into_inner()) = found;
    if changed {
        let _ = app.emit("update", &version);
    }
    Ok(version)
}

/// Downloads and installs the release found by `check`, then restarts.
pub async fn install(app: &AppHandle) -> Res<()> {
    let updates = app.state::<Updates>();
    let update = updates.found.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // `check` limits its request to seconds; a download may take minutes.
    let mut update = update.ok_or("chưa có bản mới để cài")?;
    update.timeout = Some(Duration::from_secs(15 * 60));
    if updates.installing.swap(true, Ordering::SeqCst) {
        return Err("đang cập nhật".into());
    }
    let result = async {
        let mut done = 0;
        let mut shown = 0;
        let package = update
            .download(
                |chunk, total| {
                    done += chunk as u64;
                    let percent = total.filter(|t| *t > 0).map_or(0, |t| done * 100 / t);
                    if percent != shown {
                        shown = percent;
                        let _ = app.emit("update-progress", percent);
                    }
                },
                || {},
            )
            .await
            .map_err(explain)?;
        // Written first: on Windows the installer ends this process.
        if let Some(marker) = marker(app) {
            let _ = std::fs::write(marker, b"");
        }
        update.install(package).map_err(explain)
    }
    .await;
    updates.installing.store(false, Ordering::SeqCst);
    if let Err(error) = result {
        if let Some(marker) = marker(app) {
            let _ = std::fs::remove_file(marker);
        }
        return Err(error);
    }
    app.request_restart();
    Ok(())
}

fn marker(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("updated"))
}

/// Whether an update has just restarted the app. It then opens its window, even
/// when it was first started into the tray.
pub fn just_updated(app: &AppHandle) -> bool {
    marker(app).is_some_and(|marker| std::fs::remove_file(marker).is_ok())
}

/// The app can stay in the tray for weeks, so it keeps checking.
pub fn watch(app: AppHandle, found: impl Fn(&AppHandle) + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        loop {
            let before = app.state::<Updates>().version();
            // Offline, or no release yet: the next round tries again.
            let _ = tauri::async_runtime::block_on(check(&app));
            if app.state::<Updates>().version() != before {
                found(&app);
            }
            std::thread::sleep(EVERY);
        }
    });
}
