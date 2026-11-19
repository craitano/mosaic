//! Limits Mosaic to one running copy per session

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{Result, w};

/// Marks this process as the running Mosaic for as long as the value is alive
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// Returns `None` when another copy is already running in this session
    pub fn acquire() -> Result<Option<Self>> {
        // SAFETY: the name is a static string, and `mutex` is closed at most once
        unsafe {
            let mutex = CreateMutexW(None, false, w!("Local\\Mosaic.SingleInstance"))?;
            // Opening an existing mutex still succeeds and is only reported here
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(mutex)?;
                return Ok(None);
            }
            Ok(Some(Self(mutex)))
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: this value owns the open handle and is dropped only once
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
