extern crate webview2_com_sys;
pub use webview2_com_sys::Microsoft;

#[macro_use]
extern crate webview2_com_macros;

mod callback;
mod options;
mod pwstr;

use std::{fmt, sync::mpsc, time::{Duration, Instant}};

use windows::{
    core::{HRESULT, Owned},
    Win32::{
        Foundation::{ERROR_TIMEOUT, RPC_S_CALLPENDING},
        System::{
            Com::{CoWaitForMultipleHandles, COWAIT_DISPATCH_CALLS, COWAIT_DISPATCH_WINDOW_MESSAGES, COWAIT_INPUTAVAILABLE},
            Threading::CreateEventW,
        },
    },
};

pub use callback::*;
pub use options::*;
pub use pwstr::*;

#[derive(Debug)]
pub enum Error {
    WindowsError(windows::core::Error),
    CallbackError(String),
    TaskCanceled,
    SendError,
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl From<windows::core::Error> for Error {
    fn from(err: windows::core::Error) -> Self {
        Self::WindowsError(err)
    }
}

impl From<HRESULT> for Error {
    fn from(err: HRESULT) -> Self {
        Self::WindowsError(windows::core::Error::from(err))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Wait for an asynchronous WebView2 result while dispatching STA COM calls and window messages.
/// A thirty-second deadline prevents a missing callback from hanging the desktop indefinitely.
pub fn wait_with_pump<T>(rx: mpsc::Receiver<T>) -> Result<T> {
    wait_with_pump_for(rx, Duration::from_secs(30))
}

fn wait_with_pump_for<T>(rx: mpsc::Receiver<T>, timeout: Duration) -> Result<T> {
    let event = unsafe { Owned::new(CreateEventW(None, false, false, None)?) };
    let deadline = Instant::now() + timeout;
    loop {
        match rx.try_recv() {
            Ok(result) => return Ok(result),
            Err(mpsc::TryRecvError::Disconnected) => return Err(Error::TaskCanceled),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(ERROR_TIMEOUT.to_hresult().into());
        };
        // Channel senders are unchanged upstream; bounded COM waits also observe cross-thread replies.
        let flags = COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES | COWAIT_INPUTAVAILABLE;
        if let Err(error) = unsafe {
            CoWaitForMultipleHandles(flags.0 as u32, remaining.as_millis().clamp(1, 25) as u32, &[*event])
        } {
            if error.code() != RPC_S_CALLPENDING {
                return Err(error.into());
            }
        }
    }
}

#[cfg(test)]
mod pump_tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    #[test]
    fn ready_and_disconnected_channels_do_not_block() {
        let (tx, rx) = mpsc::channel();
        tx.send(42).unwrap();
        assert_eq!(wait_with_pump(rx).unwrap(), 42);
        let (tx, rx) = mpsc::channel::<()>();
        drop(tx);
        assert!(matches!(wait_with_pump(rx), Err(Error::TaskCanceled)));
    }

    #[test]
    fn sta_wait_observes_cross_thread_replies_and_enforces_its_deadline() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap(); }
        let (tx, rx) = mpsc::channel();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            tx.send(7).unwrap();
        });
        assert_eq!(wait_with_pump_for(rx, Duration::from_secs(1)).unwrap(), 7);
        sender.join().unwrap();
        let (_tx, rx) = mpsc::channel::<()>();
        let start = Instant::now();
        assert!(matches!(wait_with_pump_for(rx, Duration::from_millis(20)), Err(Error::WindowsError(e)) if e.code() == ERROR_TIMEOUT.to_hresult()));
        assert!(start.elapsed() < Duration::from_secs(1));
        unsafe { CoUninitialize(); }
    }
}
