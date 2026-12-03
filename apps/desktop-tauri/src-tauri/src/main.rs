#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod startup;

use loomgit_daemon::{mutates, Service};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tauri::{Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;

static APPLICATION: OnceLock<tauri::AppHandle> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();

fn mark(stage: &str) {
    if let Some(start) = START.get() {
        eprintln!("loomgit.startup {stage} {} us", start.elapsed().as_micros());
    }
}

#[derive(Default)]
struct Desktop {
    service: Service,
    active_writes: AtomicUsize,
    window_paths: Mutex<HashMap<String, PathBuf>>,
    next_window: AtomicUsize,
    opening: Mutex<()>,
}

impl Desktop {
    fn open_worktree(&self, source: &tauri::WebviewWindow, path: &Path) -> Result<(), String> {
        // Serialize open requests, without holding the path map during a native UI call.
        let _opening = self.opening.lock().map_err(|e| e.to_string())?;
        let app = APPLICATION.get().ok_or("桌面尚未就绪。")?;
        let existing = self
            .window_paths
            .lock()
            .map_err(|e| e.to_string())?
            .iter()
            .find_map(|(label, p)| (p == path).then(|| label.clone()));
        if let Some(window) = existing.and_then(|label| app.get_webview_window(&label)) {
            window
                .unminimize()
                .and_then(|_| window.show())
                .and_then(|_| window.set_focus())
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        let label = format!(
            "worktree-{}",
            self.next_window.fetch_add(1, Ordering::Relaxed)
        );
        let builder = tauri::WebviewWindowBuilder::new(
            app,
            &label,
            tauri::WebviewUrl::App("index.html".into()),
        )
        .title("LoomGit 织仓")
        .inner_size(1240., 800.)
        .min_inner_size(360., 520.)
        .background_color(tauri::window::Color(20, 22, 21, 255))
        .visible(true)
        .focused(true);
        #[cfg(windows)]
        let builder = {
            let (send, recv) = std::sync::mpsc::channel();
            source
                .with_webview(move |webview| {
                    let _ = send.send(builder.with_environment(webview.environment()));
                })
                .map_err(|e| e.to_string())?;
            recv.recv().map_err(|e| e.to_string())?
        };
        #[cfg(not(windows))]
        let _ = source;
        self.window_paths
            .lock()
            .map_err(|e| e.to_string())?
            .insert(label.clone(), path.into());
        if let Err(e) = builder.build() {
            self.window_paths
                .lock()
                .map_err(|e| e.to_string())?
                .remove(&label);
            return Err(e.to_string());
        }
        Ok(())
    }
}

struct ActiveWrite(Arc<Desktop>);

impl Drop for ActiveWrite {
    fn drop(&mut self) {
        self.0.active_writes.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tauri::command]
async fn rpc(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
    frame: Value,
) -> Result<Option<Value>, String> {
    let desktop = Arc::clone(state.inner());
    let write = mutates(&frame).then(|| {
        desktop.active_writes.fetch_add(1, Ordering::SeqCst);
        ActiveWrite(desktop.clone())
    });
    tauri::async_runtime::spawn_blocking(move || {
        let _write = write;
        let mut reply = desktop.service.dispatch(&frame);
        if let Some(response) = reply.as_mut() {
            if let Some(path) = response["result"]["path"].as_str() {
                match frame["method"].as_str() {
                    Some("host.openWorktree") => {
                        if let Err(err) = desktop.open_worktree(&window, Path::new(path)) {
                            *response = serde_json::json!({"jsonrpc":"2.0","id":frame["id"],"error":{"code":-32000,"message":err}});
                        }
                    }
                    Some("repository.open") => {
                        if let Ok(mut paths) = desktop.window_paths.lock() {
                            paths.insert(window.label().to_owned(), path.into());
                        }
                    }
                    _ => {}
                }
            }
        }
        reply
    })
    .await
    .map_err(|_| "Git 工作线程意外停止。".to_owned())
}

#[tauri::command]
async fn workbench_ready(
    window: tauri::WebviewWindow,
    state: State<'_, Arc<Desktop>>,
) -> Result<Option<Value>, String> {
    mark("react-ready");
    let path = state
        .window_paths
        .lock()
        .map_err(|e| e.to_string())?
        .get(window.label())
        .cloned();
    if let Some(path) = path {
        window.show().map_err(|e| e.to_string())?;
        return Ok(Some(serde_json::json!({"path":path})));
    }
    if window.label() != "main" {
        return Ok(None);
    }
    if let Some(path) = std::env::args_os().nth(1) {
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        window.show().map_err(|e| e.to_string())?;
        return Ok(Some(serde_json::json!({"path":path})));
    }
    #[cfg(windows)]
    return tauri::async_runtime::spawn_blocking(move || {
        let result = window.state::<startup::Startup>().handoff(&window)?;
        if let Some(path) = result
            .as_ref()
            .and_then(|r| r["response"]["result"]["path"].as_str())
        {
            window
                .state::<Arc<Desktop>>()
                .window_paths
                .lock()
                .map_err(|e| e.to_string())?
                .insert(window.label().to_owned(), path.into());
        }
        Ok(result)
    })
    .await
    .map_err(|_| "桌面启动线程意外停止。".to_owned())?;
    #[cfg(not(windows))]
    {
        let _ = window;
        Ok(None)
    }
}

fn main() {
    if let Some(result) = loomgit_daemon::editor_entry() {
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    if let Some(result) = loomgit_daemon::askpass::entry() {
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    if std::env::var_os("LOOMGIT_TRACE_STARTUP").is_some() {
        START.set(Instant::now()).unwrap();
        mark("entry");
    }
    let desktop = Arc::new(Desktop {
        service: Service::with_notifications(Arc::new(|frame| {
            if let Some(app) = APPLICATION.get() {
                let _ = app.emit("loomgit-notification", frame);
            }
        })),
        active_writes: AtomicUsize::new(0),
        window_paths: Mutex::new(HashMap::new()),
        next_window: AtomicUsize::new(1),
        opening: Mutex::new(()),
    });
    #[cfg(windows)]
    let picker = std::env::args_os()
        .nth(1)
        .is_none()
        .then(|| startup::Startup::launch(desktop.clone()));
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = if let Some(picker) = picker {
        builder.manage(picker)
    } else {
        builder
    };
    let context = tauri::generate_context!();
    #[cfg(windows)]
    let context = {
        let mut context = context;
        for window in &mut context.config_mut().app.windows {
            if window.label == "main" {
                window.visible = false;
                window.focus = false;
            }
        }
        context
    };
    mark("tauri-run");
    builder
        .plugin(tauri_plugin_dialog::init())
        .manage(desktop)
        .setup(|app| {
            let _ = APPLICATION.set(app.handle().clone());
            mark("webview-created");
            Ok(())
        })
        .on_page_load(|_, payload| match payload.event() {
            tauri::webview::PageLoadEvent::Started => mark("navigation-start"),
            tauri::webview::PageLoadEvent::Finished => mark("navigation-end"),
        })
        .invoke_handler(tauri::generate_handler![rpc, workbench_ready])
        .on_window_event(|window, event| {
            let desktop = window.state::<Arc<Desktop>>();
            if let WindowEvent::Destroyed = event {
                if let Ok(mut paths) = desktop.window_paths.lock() {
                    paths.remove(window.label());
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if desktop.active_writes.load(Ordering::SeqCst) > 0
                    && !window.webview_windows().values().any(|other| {
                        other.label() != window.label() && other.is_visible().unwrap_or(false)
                    })
                {
                    api.prevent_close();
                    window
                        .dialog()
                        .message("Git 操作正在执行，写入恢复记录后可关闭窗口。")
                        .title("LoomGit 织仓")
                        .show(|_| {});
                }
            }
        })
        .run(context)
        .expect("无法启动 LoomGit 桌面端");
}
