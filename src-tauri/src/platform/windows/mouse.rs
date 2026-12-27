use super::keyboard::VOICE_MOUSE_EVENT;
#[cfg(feature = "desktop")]
use anyhow::{Context, Result};
#[cfg(feature = "desktop")]
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
#[cfg(feature = "desktop")]
use tokio::sync::mpsc as async_mpsc;
#[cfg(feature = "desktop")]
use windows_sys::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[cfg(feature = "desktop")]
thread_local! {
    static PRESSES: RefCell<Option<async_mpsc::Sender<u8>>> = const { RefCell::new(None) };
}

#[cfg(feature = "desktop")]
pub struct Mouse {
    thread_id: u32,
    worker: Option<thread::JoinHandle<()>>,
}

#[cfg(feature = "desktop")]
impl Mouse {
    pub fn open() -> Result<(Self, async_mpsc::Receiver<u8>)> {
        let (ready, startup) = mpsc::sync_channel(1);
        let (tx, rx) = async_mpsc::channel(32);
        let worker = thread::Builder::new()
            .name("jmicrofonator-win-mouse".into())
            .spawn(move || {
                PRESSES.with(|presses| presses.replace(Some(tx)));
                let mut message = MSG::default();
                // The hook runs on this thread. Create its queue before publishing
                // the thread ID so it can always receive WM_QUIT.
                unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE) };
                let module = unsafe { GetModuleHandleW(null()) };
                let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) };
                if hook.is_null() {
                    let _ = ready.send(Err(std::io::Error::last_os_error()));
                    return;
                }
                if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok() {
                    // GetMessage dispatches the sent messages used by WH_MOUSE_LL.
                    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {}
                }
                unsafe { UnhookWindowsHookEx(hook) };
            })?;
        let thread_id = startup
            .recv()
            .context("O serviço de mouse não respondeu")?
            .context("Não foi possível capturar os botões do mouse no Windows")?;
        Ok((
            Self {
                thread_id,
                worker: Some(worker),
            },
            rx,
        ))
    }
}

#[cfg(feature = "desktop")]
impl Drop for Mouse {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(feature = "desktop")]
unsafe extern "system" fn on_mouse(code: i32, message: usize, data: isize) -> isize {
    if code == HC_ACTION as i32 {
        // Windows supplies a valid MSLLHOOKSTRUCT for the duration of HC_ACTION.
        let event = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        if let Some(button) = pressed_button(
            message as u32,
            event.mouseData,
            event.flags,
            event.dwExtraInfo,
        ) {
            PRESSES.with(|presses| {
                if let Some(tx) = presses.borrow().as_ref() {
                    let _ = tx.try_send(button);
                }
            });
        }
    }
    // Never consume a click or wait on application work inside this callback.
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

fn pressed_button(message: u32, data: u32, flags: u32, extra: usize) -> Option<u8> {
    if flags & LLMHF_INJECTED != 0 && extra == VOICE_MOUSE_EVENT {
        return None;
    }
    match message {
        WM_LBUTTONDOWN => Some(1),
        WM_RBUTTONDOWN => Some(2),
        WM_MBUTTONDOWN => Some(3),
        WM_XBUTTONDOWN => match data >> 16 {
            1 => Some(4),
            2 => Some(5),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_physical_presses_without_retriggering_injected_voice() {
        assert_eq!(pressed_button(WM_LBUTTONDOWN, 0, 0, 0), Some(1));
        assert_eq!(pressed_button(WM_RBUTTONDOWN, 0, 0, 0), Some(2));
        assert_eq!(pressed_button(WM_MBUTTONDOWN, 0, 0, 0), Some(3));
        assert_eq!(pressed_button(WM_XBUTTONDOWN, 1 << 16, 0, 0), Some(4));
        assert_eq!(pressed_button(WM_XBUTTONDOWN, 2 << 16, 0, 0), Some(5));
        assert_eq!(pressed_button(WM_XBUTTONUP, 2 << 16, 0, 0), None);
        assert_eq!(
            pressed_button(WM_XBUTTONDOWN, 1 << 16, LLMHF_INJECTED, 0),
            Some(4)
        );
        assert_eq!(
            pressed_button(WM_XBUTTONDOWN, 1 << 16, LLMHF_INJECTED, VOICE_MOUSE_EVENT),
            None
        );
    }
}
