use crate::{mark, Desktop};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, Win32WindowHandle, WindowHandle,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    num::NonZeroIsize,
    ptr::null_mut,
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

const DIALOG: usize = 201;
const PATH: i32 = 202;
const BROWSE: i32 = 203;
const LABEL: i32 = 204;
const WORKBENCH_READY: u32 = WM_APP + 1;
const REPOSITORY_READY: u32 = WM_APP + 2;
const INPUT_READY: u32 = WM_APP + 3;

struct Open {
    path: String,
    response: JoinHandle<Option<Value>>,
}

struct Picker {
    window: Option<isize>,
    thread: JoinHandle<Option<Open>>,
}

pub(crate) struct Startup(Mutex<Option<Picker>>);

impl Startup {
    pub(crate) fn launch(desktop: Arc<Desktop>) -> Self {
        let (shown, window) = mpsc::channel();
        let (interacted, interaction) = mpsc::channel();
        let thread = thread::spawn(move || {
            let dialog = Dialog {
                desktop,
                shown,
                interacted,
                ready: Cell::new(false),
                browsing: Cell::new(false),
                loaded: Cell::new(false),
                open: RefCell::new(None),
            };
            // A modeless picker has its own message pump while WebView2 starts.
            let outcome = unsafe {
                let hwnd = CreateDialogParamW(
                    GetModuleHandleW(std::ptr::null()),
                    DIALOG as _,
                    null_mut(),
                    Some(dialog_proc),
                    &dialog as *const _ as isize,
                );
                if hwnd.is_null() {
                    return None;
                }
                // Pump input and paint while Windows transfers foreground activation.
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                PostMessageW(hwnd, INPUT_READY, 0, 0);
                let mut message = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    if IsDialogMessageW(hwnd, &message) == 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                message.wParam as isize
            };
            if outcome == IDCANCEL as isize {
                // Only the startup picker has been exposed. No write can have started.
                std::process::exit(0);
            }
            dialog.open.into_inner()
        });
        let window = window.recv().ok();
        if let Some(hwnd) = window {
            unsafe { SetForegroundWindow(hwnd as HWND) };
            let _ = interaction.recv_timeout(std::time::Duration::from_millis(150));
        }
        Self(Mutex::new(Some(Picker { window, thread })))
    }

    pub(crate) fn handoff(&self, window: &tauri::WebviewWindow) -> Result<Option<Value>, String> {
        let picker = self.0.lock().map_err(|e| e.to_string())?.take();
        let Some(picker) = picker else {
            return Ok(None);
        };
        if let Some(hwnd) = picker.window {
            unsafe { PostMessageW(hwnd as HWND, WORKBENCH_READY, 0, 0) };
        }
        let open = picker.thread.join().map_err(|_| "仓库选择窗口意外关闭。")?;
        window.show().map_err(|e| e.to_string())?;
        let _ = window.set_focus();
        open.map(|open| {
            let response = open
                .response
                .join()
                .map_err(|_| "打开仓库的线程意外停止。")?
                .ok_or("没有收到仓库响应。")?;
            Ok(json!({"path": open.path, "response": response}))
        })
        .transpose()
    }
}

struct Dialog {
    desktop: Arc<Desktop>,
    shown: mpsc::Sender<isize>,
    interacted: mpsc::Sender<()>,
    ready: Cell<bool>,
    browsing: Cell<bool>,
    loaded: Cell<bool>,
    open: RefCell<Option<Open>>,
}

impl Dialog {
    unsafe fn submit(&self, hwnd: HWND, path: String) {
        if path.is_empty() || self.open.borrow().is_some() {
            return;
        }
        let _ = self.interacted.send(());
        let desktop = self.desktop.clone();
        let frame =
            json!({"jsonrpc":"2.0","id":0,"method":"repository.open","params":{"repoPath":path}});
        let handle = hwnd as isize;
        let response = thread::spawn(move || {
            let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                desktop.service.dispatch(&frame)
            }));
            PostMessageW(handle as HWND, REPOSITORY_READY, 0, 0);
            reply.unwrap_or_else(|_| Some(json!({"jsonrpc":"2.0","id":0,"error":{"code":-32603,"message":"打开仓库的线程意外停止。"}})))
        });
        self.open.replace(Some(Open { path, response }));
        for id in [PATH, BROWSE, IDOK] {
            EnableWindow(GetDlgItem(hwnd, id), 0);
        }
        SetDlgItemTextW(hwnd, LABEL, windows_sys::w!("正在打开仓库…"));
    }

    unsafe fn handoff_if_idle(&self, hwnd: HWND) {
        if self.ready.get()
            && !self.browsing.get()
            && (self.loaded.get()
                || (self.open.borrow().is_none()
                    && GetWindowTextLengthW(GetDlgItem(hwnd, PATH)) == 0))
        {
            DestroyWindow(hwnd);
            PostQuitMessage(IDOK);
        }
    }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        mark("native-dialog-init");
        // Present the working controls immediately, without the modal transition.
        let disabled = 1i32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as _,
            (&disabled as *const i32).cast(),
            4,
        );
        return 1;
    }
    // The Dialog lives on the picker thread's stack until the dialog's message loop exits.
    let Some(dialog) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return 0;
    };
    match msg {
        WM_COMMAND => match (w & 0xffff) as i32 {
            IDOK => {
                let mut text = vec![0; GetWindowTextLengthW(GetDlgItem(hwnd, PATH)) as usize + 1];
                let len = GetDlgItemTextW(hwnd, PATH, text.as_mut_ptr(), text.len() as i32);
                dialog.submit(
                    hwnd,
                    String::from_utf16_lossy(&text[..len as usize])
                        .trim()
                        .to_owned(),
                );
            }
            BROWSE => {
                dialog.browsing.set(true);
                let path = rfd::FileDialog::new()
                    .set_parent(&Owner(NonZeroIsize::new(hwnd as isize).unwrap()))
                    .set_title("选择 Git 仓库目录")
                    .pick_folder();
                dialog.browsing.set(false);
                if let Some(path) = path {
                    dialog.submit(hwnd, path.to_string_lossy().into_owned());
                } else {
                    dialog.handoff_if_idle(hwnd);
                }
            }
            IDCANCEL => {
                let _ = dialog.interacted.send(());
                DestroyWindow(hwnd);
                PostQuitMessage(IDCANCEL);
            }
            PATH if (w >> 16) as u32 == EN_CHANGE => {
                EnableWindow(
                    GetDlgItem(hwnd, IDOK),
                    (GetWindowTextLengthW(GetDlgItem(hwnd, PATH)) > 0) as i32,
                );
            }
            _ => return 0,
        },
        WM_CLOSE => {
            let _ = dialog.interacted.send(());
            DestroyWindow(hwnd);
            PostQuitMessage(IDCANCEL);
        }
        WM_SHOWWINDOW if w != 0 => {
            mark("native-dialog-shown");
            return 0;
        }
        INPUT_READY => {
            mark("native-input-ready");
            let _ = dialog.shown.send(hwnd as isize);
        }
        REPOSITORY_READY => {
            dialog.loaded.set(true);
            dialog.handoff_if_idle(hwnd);
        }
        WORKBENCH_READY => {
            dialog.ready.set(true);
            dialog.handoff_if_idle(hwnd);
        }
        _ => return 0,
    }
    1
}

// rfd borrows the picker HWND for the duration of the folder dialog.
struct Owner(NonZeroIsize);
impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(Win32WindowHandle::new(self.0).into()) })
    }
}
impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}
