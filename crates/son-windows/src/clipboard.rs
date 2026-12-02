use thiserror::Error;
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("Clipboard open failed: {0}")]
    OpenFailed(String),

    #[error("Clipboard operation failed: {0}")]
    OperationFailed(String),
}

/// Native Win32 UTF-16 clipboard controller (`OpenClipboard` / `GetClipboardData` / `SetClipboardData`).
#[derive(Debug, Clone)]
pub struct ClipboardController;

impl ClipboardController {
    pub fn get_text() -> Result<String, ClipboardError> {
        // SAFETY: Opens clipboard, locks valid global UTF-16 handle, unlocks and closes before returning.
        unsafe {
            OpenClipboard(None).map_err(|e| ClipboardError::OpenFailed(e.to_string()))?;
            let result = (|| {
                let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
                    return Ok(String::new());
                };
                if handle.is_invalid() {
                    return Ok(String::new());
                }
                let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u16;
                if ptr.is_null() {
                    return Ok(String::new());
                }
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 1_000_000 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(HGLOBAL(handle.0));
                Ok(text)
            })();
            let _ = CloseClipboard();
            result
        }
    }

    pub fn set_text(text: &str) -> Result<(), ClipboardError> {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        // SAFETY: Allocates movable HGLOBAL memory owned by clipboard upon successful SetClipboardData.
        unsafe {
            OpenClipboard(None).map_err(|e| ClipboardError::OpenFailed(e.to_string()))?;
            let res = (|| {
                EmptyClipboard().map_err(|e| ClipboardError::OperationFailed(e.to_string()))?;
                let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
                    .map_err(|e| ClipboardError::OperationFailed(e.to_string()))?;
                let ptr = GlobalLock(hmem) as *mut u16;
                if ptr.is_null() {
                    return Err(ClipboardError::OperationFailed(
                        "GlobalLock returned null".to_string(),
                    ));
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0)))
                    .map_err(|e| ClipboardError::OperationFailed(e.to_string()))?;
                Ok(())
            })();
            let _ = CloseClipboard();
            res
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reads_clipboard_without_panicking() {
        // Note: headless CI desktops might deny OpenClipboard temporarily if locked; ensure clean Result.
        let _ = ClipboardController::get_text();
    }
}
