mod clipboard;
mod drag_watch;
mod feed;
mod login_item;
mod proxy;
mod settings;
mod shelf;
mod shortcut;
mod tray_icon;
mod update;

use std::path::PathBuf;

use settings::Settings;
use shelf::{Shelf, ShelfItem};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
    Wry,
};
use tauri_plugin_opener::OpenerExt;

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Lets the webview load image thumbnails through the asset protocol, one
/// shelved file at a time, instead of opening up the whole disk.
fn allow_thumbnails(app: &AppHandle, paths: impl IntoIterator<Item = PathBuf>) {
    let scope = app.asset_protocol_scope();
    for path in paths {
        if path.is_file() {
            let _ = scope.allow_file(&path);
        }
    }
}

#[tauri::command]
fn list_items(shelf: State<Shelf>) -> Vec<ShelfItem> {
    shelf.list()
}

/// Puts `paths` on the shelf. Returns the shelf's new contents, and whether
/// any of the paths could be added.
fn add_to_shelf(app: &AppHandle, paths: &[PathBuf]) -> CmdResult<(Vec<ShelfItem>, bool)> {
    let shelf = app.state::<Shelf>();
    let added = shelf.add(paths).map_err(err)?;
    let any = !added.is_empty();
    allow_thumbnails(app, added);
    // Files can also arrive from the edge strip or the shortcut; let the
    // shelf catch up.
    let _ = app.emit_to("main", "shelf-changed", ());
    Ok((shelf.list(), any))
}

#[tauri::command]
fn add_paths(app: AppHandle, paths: Vec<PathBuf>) -> CmdResult<Vec<ShelfItem>> {
    let (items, any) = add_to_shelf(&app, &paths)?;
    if any {
        drag_watch::note_drop();
    }
    Ok(items)
}

/// ⌘V / Ctrl+V on the shelf: puts the files copied in Finder / Explorer on it.
#[tauri::command]
fn add_clipboard_files(app: AppHandle) -> CmdResult<Vec<ShelfItem>> {
    Ok(add_to_shelf(&app, &clipboard::file_paths())?.0)
}

/// Puts the copied files on the shelf and brings it up.
fn paste_and_show(app: &AppHandle) {
    if let Err(e) = add_to_shelf(app, &clipboard::file_paths()) {
        eprintln!("paste: {e}");
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn remove_items(app: AppHandle, shelf: State<Shelf>, paths: Vec<String>) -> CmdResult<Vec<ShelfItem>> {
    shelf.remove(&paths).map_err(err)?;
    Ok(hide_if_empty(&app, shelf.list()))
}

#[tauri::command]
fn prune_missing(app: AppHandle, shelf: State<Shelf>, paths: Vec<String>) -> CmdResult<Vec<ShelfItem>> {
    shelf.prune_missing(&paths).map_err(err)?;
    Ok(hide_if_empty(&app, shelf.list()))
}

/// Items were dragged out and dropped somewhere: takes them off the shelf
/// and hides it, as far as the settings say to.
#[tauri::command]
fn used_items(
    app: AppHandle,
    shelf: State<Shelf>,
    settings: State<Settings>,
    paths: Vec<String>,
) -> CmdResult<Vec<ShelfItem>> {
    let values = settings.get();
    if values.remove_after_use {
        shelf.remove(&paths).map_err(err)?;
    }
    if values.hide_after_use {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    Ok(hide_if_empty(&app, shelf.list()))
}

#[tauri::command]
fn unstack_items(shelf: State<Shelf>, paths: Vec<String>) -> CmdResult<Vec<ShelfItem>> {
    shelf.unstack(&paths).map_err(err)?;
    Ok(shelf.list())
}

#[tauri::command]
fn clear_items(app: AppHandle, shelf: State<Shelf>) -> CmdResult<Vec<ShelfItem>> {
    shelf.clear().map_err(err)?;
    Ok(hide_if_empty(&app, shelf.list()))
}

#[tauri::command]
fn edge_drag_enter(app: AppHandle) {
    drag_watch::drag_reached_edge(&app);
}

/// The shelf gets out of the way once its last item has been taken out; the
/// next drag brings it back.
fn hide_if_empty(app: &AppHandle, items: Vec<ShelfItem>) -> Vec<ShelfItem> {
    if items.is_empty() {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    items
}

#[tauri::command]
fn reveal_item(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().reveal_item_in_dir(path).map_err(err)
}

#[tauri::command]
fn open_item(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().open_path(path, None::<&str>).map_err(err)
}

fn toggle_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
    } else {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Parks the window at the right edge of the primary screen, vertically centred.
fn dock_to_right_edge(window: &WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = window.primary_monitor()? else {
        return Ok(());
    };
    let area = monitor.work_area();
    let mut size = window.outer_size()?;
    if size.width == 0 {
        // GTK reports no outer size until a window manager has framed the window.
        size = window.inner_size()?;
    }
    let margin = (16.0 * monitor.scale_factor()) as i32;
    let x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
    let y = area.position.y + (area.size.height as i32 - size.height as i32) / 2;
    window.set_position(PhysicalPosition::new(x, y))
}

/// macOS: clips a (transparent, tauri.macos.conf.json) window to rounded
/// corners. The window shadow follows what is drawn, so clipping the window
/// itself keeps it from being worked out from a square frame before the page
/// has drawn its own rounded corners. `radius` is the one the page draws
/// (`--window-radius` in styles.css, 18px in update.css).
#[cfg(target_os = "macos")]
fn round_corners(window: &WebviewWindow, radius: f64) {
    use objc2::{msg_send, runtime::AnyObject};

    let Ok(view) = window.ns_view() else {
        return;
    };
    let view = view.cast::<AnyObject>();
    // SAFETY: `view` is the window's live NSView, used on the main thread
    // during setup; the messages are plain AppKit / Core Animation setters.
    unsafe {
        let _: () = msg_send![view, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMasksToBounds: true];
        }
        let ns_window: *mut AnyObject = msg_send![view, window];
        if !ns_window.is_null() {
            let _: () = msg_send![ns_window, invalidateShadow];
        }
    }
}

/// Creates the thin strip along the right edge of the primary screen that
/// brings up the shelf when a drag touches it.
fn create_edge_strip(app: &AppHandle) -> tauri::Result<()> {
    const WIDTH: f64 = 4.0;
    let Some(monitor) = app.primary_monitor()? else {
        return Ok(());
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (x, y) = (area.position.x as f64 / scale, area.position.y as f64 / scale);
    let (w, h) = (area.size.width as f64 / scale, area.size.height as f64 / scale);
    // Middle half of the edge: easy to hit, leaves the corners alone.
    let height = (h / 2.0).round();

    WebviewWindowBuilder::new(app, "edge", WebviewUrl::App("edge.html".into()))
        .title("Shelf edge")
        .inner_size(WIDTH, height)
        .position(x + w - WIDTH, y + (h - height) / 2.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .build()?;
    Ok(())
}

/// Flips one of the settings from its tray menu item, then shows the saved state.
fn toggle_setting(app: &AppHandle, item: &CheckMenuItem<Wry>, field: fn(&mut settings::Values) -> &mut bool) {
    let settings = app.state::<Settings>();
    if let Err(e) = settings.update(|v| {
        let value = field(v);
        *value = !*value;
    }) {
        eprintln!("settings: {e}");
    }
    let _ = item.set_checked(*field(&mut settings.get()));
}

/// `has_shortcut`: whether the global shortcut could be registered, and so
/// can be shown next to the item it stands for.
fn setup_tray(app: &AppHandle, has_shortcut: bool) -> tauri::Result<()> {
    let toggle =
        MenuItem::with_id(app, "toggle", "表示 / 非表示", true, has_shortcut.then_some(shortcut::ACCELERATOR))?;
    let paste = MenuItem::with_id(app, "paste", "コピーしたファイルを置く", true, None::<&str>)?;
    let values = app.state::<Settings>().get();
    let remove =
        CheckMenuItem::with_id(app, "remove", settings::REMOVE_LABEL, true, values.remove_after_use, None::<&str>)?;
    let hide = CheckMenuItem::with_id(app, "hide", settings::HIDE_LABEL, true, values.hide_after_use, None::<&str>)?;
    let login =
        CheckMenuItem::with_id(app, "login", login_item::MENU_LABEL, true, login_item::is_enabled(app), None::<&str>)?;
    let update = MenuItem::with_id(app, "update", update::MENU_LABEL, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "終了", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &paste,
            &PredefinedMenuItem::separator(app)?,
            &remove,
            &hide,
            &PredefinedMenuItem::separator(app)?,
            &login,
            &update,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    app.manage(update::MenuEntry(update));

    let tray = TrayIconBuilder::with_id(tray_icon::ID)
        .tooltip(format!("Shelf v{}", app.package_info().version))
        .menu(&menu)
        // Any click opens the menu; showing / hiding the shelf is one of its items.
        .show_menu_on_left_click(true)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "toggle" => toggle_main_window(app),
            "paste" => paste_and_show(app),
            "remove" => toggle_setting(app, &remove, |v| &mut v.remove_after_use),
            "hide" => toggle_setting(app, &hide, |v| &mut v.hide_after_use),
            "login" => login_item::toggle(app, &login),
            "update" => update::check(app, true),
            "quit" => app.exit(0),
            _ => {}
        });
    tray_icon::apply(tray)?.build(app)?;
    Ok(())
}

/// The update window: what the last check found.
#[tauri::command]
fn update_state() -> update::UpdateState {
    update::state()
}

/// "更新して再起動" in the update window.
#[tauri::command]
fn install_update(app: AppHandle) {
    update::install_found(&app);
}

/// "もう一度確認" in the update window: the result shows there again.
#[tauri::command]
fn retry_update_check(app: AppHandle) {
    update::check(&app, true);
}

/// The update window has laid out what it shows: size it to `height`, and
/// with `show`, bring it up.
#[tauri::command]
fn fit_update_window(app: AppHandle, height: f64, show: bool) {
    update::fit_window(&app, height, show);
}

#[tauri::command]
fn close_update_window(app: AppHandle) {
    update::close_window(&app);
}

/// A version's GitHub release page (this one's without `version`). The URL is
/// made here, so the window can't open any other.
#[tauri::command]
fn open_release_page(app: AppHandle, version: Option<String>) {
    update::open_release_page(&app, &version.unwrap_or_else(|| app.package_info().version.to_string()));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // First, so a second launch exits before setting anything else up.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(login_item::plugin())
        .plugin(shortcut::plugin())
        .setup(|app| {
            // Menu-bar utility on macOS: no Dock icon, just the tray.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let store = app.path().app_data_dir()?.join("shelf.json");
            let first_run = !store.exists();
            let shelf = Shelf::load(store);
            let has_items = !shelf.list().is_empty();
            allow_thumbnails(app.handle(), shelf.list().into_iter().map(|item| PathBuf::from(item.path)));
            app.manage(shelf);
            app.manage(Settings::load(app.path().app_config_dir()?.join("settings.json")));

            login_item::enable_once(app.handle());
            let has_shortcut = shortcut::register(app.handle());
            setup_tray(app.handle(), has_shortcut)?;
            create_edge_strip(app.handle())?;
            update::check_periodically(app.handle());
            #[cfg(target_os = "macos")]
            if let Some(window) = app.get_webview_window(update::WINDOW) {
                round_corners(&window, 18.0);
            }
            #[cfg(target_os = "macos")]
            drag_watch::macos::install(app.handle().clone());

            if let Some(window) = app.get_webview_window("main") {
                let _ = dock_to_right_edge(&window);
                #[cfg(target_os = "macos")]
                round_corners(&window, 20.0);
                // Otherwise the shelf waits, hidden, for the next drag. It is
                // shown on the very first launch so people see it exists.
                if has_items || first_run {
                    window.show()?;
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // Closing the shelf only hides it; quit from the tray menu.
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            // Windows: the taskbar may have switched between light and dark.
            WindowEvent::ThemeChanged(_) => tray_icon::refresh(window.app_handle()),
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            list_items,
            add_paths,
            add_clipboard_files,
            remove_items,
            prune_missing,
            used_items,
            unstack_items,
            clear_items,
            reveal_item,
            open_item,
            edge_drag_enter,
            update_state,
            install_update,
            retry_update_check,
            fit_update_window,
            close_update_window,
            open_release_page,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
