#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod startup;

use loomgit_daemon::{mutates, Service};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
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
}

struct ActiveWrite(Arc<Desktop>);

impl Drop for ActiveWrite {
    fn drop(&mut self) {
        self.0.active_writes.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tauri::command]
async fn rpc(state: State<'_, Arc<Desktop>>, frame: Value) -> Result<Option<Value>, String> {
    let desktop = Arc::clone(state.inner());
    let write = mutates(&frame).then(|| {
        desktop.active_writes.fetch_add(1, Ordering::SeqCst);
        ActiveWrite(desktop.clone())
    });
    tauri::async_runtime::spawn_blocking(move || {
        let _write = write;
        let mut reply = desktop.service.dispatch(&frame);
        if frame["method"] == "host.openWorktree" {
            if let Some(response) = reply.as_mut() {
                if let Some(path) = response["result"]["path"].as_str() {
                    if let Err(err) = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(path).spawn()) {
                        *response = serde_json::json!({"jsonrpc":"2.0","id":frame["id"],"error":{"code":-32000,"message":err.to_string()}});
                    }
                }
            }
        }
        reply
    })
    .await
    .map_err(|_| "Git 工作线程意外停止。".to_owned())
}

#[tauri::command]
async fn workbench_ready(window: tauri::WebviewWindow) -> Result<Option<Value>, String> {
    mark("react-ready");
    if let Some(path) = std::env::args_os().nth(1) {
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        window.show().map_err(|e| e.to_string())?;
        return Ok(Some(serde_json::json!({"path":path})));
    }
    #[cfg(windows)]
    return tauri::async_runtime::spawn_blocking(move || {
        window.state::<startup::Startup>().handoff(&window)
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
    });
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = if std::env::args_os().nth(1).is_none() {
        builder.manage(startup::Startup::launch(desktop.clone()))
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
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window
                    .state::<Arc<Desktop>>()
                    .active_writes
                    .load(Ordering::SeqCst)
                    > 0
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
