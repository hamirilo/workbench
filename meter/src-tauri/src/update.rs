//! In-app updates via tauri-plugin-updater.
//!
//! The installers are not Apple / Windows code-signed, so a freshly downloaded
//! .dmg / -setup.exe meets Gatekeeper / SmartScreen. Files written by the app
//! itself carry no quarantine attribute, so an update applied from here starts
//! without that warning; only the first install still shows it.
//!
//! The check runs a few seconds after launch and then once a day while the
//! app keeps running (release builds only), and from the tray menu. The tray
//! menu item also shows the download's progress, and an update put off with
//! "あとで" (its version, to install it from there).
//!
//! Results are shown in the app's own small window (`update.html`, label
//! [`WINDOW`]) rather than the OS's message box, so it looks like the rest of
//! the app and carries its icon. The window names the app, and what changed
//! is on the GitHub release page ("更新内容を見る"), not in the window
//! (Platform Distribution §4).

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, SystemTime},
};

use serde::Serialize;
use tauri::{async_runtime::block_on, menu::MenuItem, AppHandle, Emitter, LogicalSize, Manager, Url, Wry};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::{feed, proxy};

pub const MENU_LABEL: &str = "アップデートを確認…";

/// The label of the update window (tauri.conf.json).
pub const WINDOW: &str = "update";

/// The update window's width; its height follows what it shows.
const WINDOW_WIDTH: f64 = 440.0;

/// How often the app checks while it keeps running. Meter lives in the menu
/// bar and is rarely quit, so a check at launch alone could go stale for
/// days. An update put off with "あとで" is offered again on the next one.
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Set while a check or a download is running.
static BUSY: AtomicBool = AtomicBool::new(false);

/// The tray menu item that starts a manual check.
pub struct MenuEntry(pub MenuItem<Wry>);

/// What the update window shows.
static STATE: Mutex<UpdateState> = Mutex::new(UpdateState::Idle);

/// The version the last check found, to install from the update window or
/// the tray menu without asking GitHub again.
static FOUND: Mutex<Option<Update>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum UpdateState {
    /// Not checked yet since launch.
    Idle,
    Checking,
    Latest,
    Available {
        version: String,
    },
    /// Downloading (`percent` once the size is known), then installing
    /// (`percent` is `None` again).
    Installing {
        percent: Option<u64>,
    },
    /// The check failed.
    Error {
        message: String,
    },
    /// Installing `version` failed; it can be tried again.
    Failed {
        version: String,
        message: String,
    },
}

/// Checks a few seconds after launch and then every [`INTERVAL`], in release
/// builds.
pub fn check_periodically(app: &AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(4));
        let mut last = SystemTime::now();
        check(&app, false);
        loop {
            // Measured on the wall clock, checked hourly: `thread::sleep` can
            // stand still while the computer sleeps, so sleeping a whole day
            // at once could take several days of laptop use to run out.
            thread::sleep(Duration::from_secs(60 * 60));
            if last.elapsed().map_or(true, |e| e >= INTERVAL) {
                last = SystemTime::now();
                check(&app, false);
            }
        }
    });
}

/// Checks GitHub Releases for a newer version. `manual` reports "up to date"
/// and errors; the automatic check stays silent unless an update exists.
pub fn check(app: &AppHandle, manual: bool) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        set_state(&app, UpdateState::Checking);
        if manual {
            set_menu(&app, "アップデートを確認しています…", false);
        }
        match find(&app) {
            Ok(Some(update)) => {
                set_state(&app, UpdateState::Available { version: update.version.clone() });
                *FOUND.lock().unwrap() = Some(update);
                open_window(&app);
            }
            Ok(None) => {
                set_state(&app, UpdateState::Latest);
                *FOUND.lock().unwrap() = None;
                if manual {
                    open_window(&app);
                }
            }
            Err(e) => {
                log::warn!("update check failed: {e}");
                // The automatic check keeps a version found earlier on offer.
                let last = FOUND.lock().unwrap().as_ref().map(|u| u.version.clone());
                set_state(
                    &app,
                    match last {
                        Some(version) if !manual => UpdateState::Available { version },
                        _ => UpdateState::Error { message: e.to_string() },
                    },
                );
                if manual {
                    open_window(&app);
                }
            }
        }
        sync_menu(&app);
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// "更新して再起動" in the update window: installs the version the last
/// check found.
pub fn install_found(app: &AppHandle) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        let update = FOUND.lock().unwrap().clone();
        if let Some(update) = update {
            install(&app, update);
        }
        sync_menu(&app);
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// The update window's state, for when it opens.
pub fn state() -> UpdateState {
    STATE.lock().unwrap().clone()
}

fn set_state(app: &AppHandle, state: UpdateState) {
    *STATE.lock().unwrap() = state.clone();
    let _ = app.emit("update-state", state);
}

/// Put off with "あとで": the menu item offers that version until the next
/// check.
fn sync_menu(app: &AppHandle) {
    match FOUND.lock().unwrap().as_ref() {
        Some(update) => set_menu(app, &format!("v{} に更新…", update.version), true),
        None => set_menu(app, MENU_LABEL, true),
    }
}

fn find(app: &AppHandle) -> tauri_plugin_updater::Result<Option<Update>> {
    let mut builder = app.updater_builder().timeout(Duration::from_secs(15));
    // The updater's HTTP client can't evaluate PAC scripts, so behind a
    // company proxy it would try to connect directly and fail. The proxy also
    // applies to the download (the Update keeps it).
    if let Some(proxy) = feed::update_feed(app).and_then(|feed| proxy::for_url(&feed)).and_then(|p| Url::parse(&p).ok())
    {
        builder = builder.proxy(proxy);
    }
    block_on(builder.build()?.check())
}

/// Downloads and installs `update`, then restarts into it. Returns only when
/// it failed. The update window follows along (`update-state`).
fn install(app: &AppHandle, update: Update) {
    let mut done = 0u64;
    let mut shown = None;
    set_state(app, UpdateState::Installing { percent: None });
    set_menu(app, "アップデートをダウンロードしています…", false);
    let result = block_on(update.download_and_install(
        |chunk, total| {
            done += chunk as u64;
            if let Some(total) = total.filter(|&t| t > 0) {
                let percent = (done * 100 / total).min(100);
                // Chunks arrive hundreds of times a second.
                if shown != Some(percent) {
                    shown = Some(percent);
                    set_state(app, UpdateState::Installing { percent: Some(percent) });
                    set_menu(app, &format!("アップデートをダウンロードしています… {percent}%"), false);
                }
            }
        },
        || {
            set_state(app, UpdateState::Installing { percent: None });
            set_menu(app, "アップデートをインストールしています…", false);
        },
    ));
    if let Err(e) = result {
        set_state(app, UpdateState::Failed { version: update.version.clone(), message: e.to_string() });
        open_window(app);
        return;
    }
    // Windows: the installer has already been started and this process asked
    // to exit by now. macOS: the .app was swapped in place; restart into it.
    app.restart();
}

/// The version's release page (what changed) in the browser.
pub fn open_release_page(app: &AppHandle, version: &str) {
    let page = feed::release_page(&feed::update_feed(app).unwrap_or_default(), version);
    if let Err(e) = page.and_then(|page| tauri_plugin_opener::open_url(page, None::<&str>).map_err(|e| e.to_string())) {
        log::warn!("release page: {e}");
    }
}

/// Asks the update window to show the current state. The page lays it out,
/// then calls [`fit_window`] to size and show the window.
fn open_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.emit("update-window", ());
    }
}

/// Sizes the update window to the page's `height` and, with `show`, brings it
/// up in the middle of the screen.
pub fn fit_window(app: &AppHandle, height: f64, show: bool) {
    let Some(window) = app.get_webview_window(WINDOW) else {
        return;
    };
    let _ = window.set_size(LogicalSize::new(WINDOW_WIDTH, height.clamp(120.0, 600.0)));
    if show {
        let _ = window.center();
        let _ = window.show();
        let _ = window.set_focus();
        bring_to_front(app);
    }
}

pub fn close_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.hide();
    }
}

fn set_menu(app: &AppHandle, text: &str, enabled: bool) {
    if let Some(entry) = app.try_state::<MenuEntry>() {
        let _ = entry.0.set_text(text);
        let _ = entry.0.set_enabled(enabled);
    }
}

/// A menu-bar app isn't active on its own, so its windows would open behind
/// other apps' windows.
pub fn bring_to_front(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(|| {
        use objc2_app_kit::NSApplication;
        use objc2_foundation::MainThreadMarker;
        if let Some(mtm) = MainThreadMarker::new() {
            #[allow(deprecated)] // `activate` needs macOS 14.
            NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}
