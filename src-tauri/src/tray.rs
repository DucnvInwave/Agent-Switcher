//! The tray menu: every account one click away, without opening the window.

use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

use crate::core::AgentView;

const ID: &str = "tray";

fn menu(app: &AppHandle, agents: &[AgentView]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for view in agents.iter().filter(|v| !v.profiles.is_empty()) {
        let mut items = Vec::new();
        for profile in &view.profiles {
            let active = view.active.as_ref() == Some(&profile.id);
            let id = format!("use:{}", profile.id);
            items.push(CheckMenuItem::with_id(app, id, &profile.name, true, active, None::<&str>)?);
        }
        let current = view.profiles.iter().find(|p| view.active.as_ref() == Some(&p.id));
        let title = match current {
            Some(profile) => format!("{}: {}", view.title, profile.name),
            None => view.title.to_string(),
        };
        let items: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|i| i as &dyn IsMenuItem<Wry>).collect();
        menu.append(&Submenu::with_items(app, title, true, &items)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if let Some(version) = app.state::<crate::update::Updates>().version() {
        menu.append(&MenuItem::with_id(app, "update", format!("Cập nhật lên {version}"), true, None::<&str>)?)?;
    }
    menu.append(&MenuItem::with_id(app, "open", "Mở Agent Switcher", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?)?;
    Ok(menu)
}

pub fn install(app: &AppHandle, agents: &[AgentView]) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    let icon = tauri::include_image!("icons/tray.png");
    #[cfg(not(target_os = "macos"))]
    let icon = tauri::include_image!("icons/32x32.png");
    let builder = TrayIconBuilder::with_id(ID);
    #[cfg(target_os = "macos")]
    let builder = builder.icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.icon(icon);
    builder
        .tooltip("Agent Switcher")
        .menu(&menu(app, agents)?)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => crate::show_window(app),
            "update" => crate::update_from_tray(app),
            "quit" => app.exit(0),
            id => {
                if let Some(id) = id.strip_prefix("use:") {
                    crate::activate_from_tray(app, id.to_string());
                }
            }
        })
        .build(app)?;
    Ok(())
}

pub fn refresh(app: &AppHandle, agents: &[AgentView]) {
    if let Some(tray) = app.tray_by_id(ID)
        && let Ok(menu) = menu(app, agents)
    {
        let _ = tray.set_menu(Some(menu));
    }
}
