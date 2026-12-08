//! Windows multi-MIME clipboard adapter using `arboard` for UTF-8 text and Win32
//! `RegisterClipboardFormatW` / `OpenClipboard` / `GetClipboardData` / `SetClipboardData`
//! for arbitrary custom MIME byte payloads.
use crate::adapter::clipboard::{read_text_arboard, write_text_arboard};
use crate::port::{ClipboardPort, PlatformPortError};
use std::time::Duration;
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
                GetClipboardFormatNameW, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        },
    },
    core::PCWSTR,
};

const CF_TEXT_FORMAT: u32 = 1;
const CF_UNICODETEXT_FORMAT: u32 = 13;
const FIRST_REGISTERED_FORMAT: u32 = 0xC000;
const OPEN_CLIPBOARD_RETRIES: usize = 8;

#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsClipboard;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, PlatformPortError> {
        let mut last_error = String::new();
        for attempt in 0..OPEN_CLIPBOARD_RETRIES {
            // SAFETY: Win32 OpenClipboard with NULL associates with the current task.
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(Self),
                Err(err) => {
                    last_error = err.to_string();
                    if attempt + 1 < OPEN_CLIPBOARD_RETRIES {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
        }
        Err(PlatformPortError::Unavailable(format!(
            "failed to open Windows clipboard: {last_error}"
        )))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Always paired with a successful OpenClipboard in ClipboardGuard::open.
        let _ = unsafe { CloseClipboard() };
    }
}

fn encode_mime_wide(mime: &str) -> Result<Vec<u16>, PlatformPortError> {
    let trimmed = mime.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || trimmed.contains('\0') {
        return Err(PlatformPortError::Io(
            "invalid clipboard MIME format name".into(),
        ));
    }
    let mut wide: Vec<u16> = trimmed.encode_utf16().collect();
    wide.push(0);
    Ok(wide)
}

fn register_mime_format(mime: &str) -> Result<u32, PlatformPortError> {
    let wide = encode_mime_wide(mime)?;
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
    let format = unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) };
    if format == 0 {
        return Err(PlatformPortError::Io(format!(
            "RegisterClipboardFormatW failed for `{mime}`"
        )));
    }
    Ok(format)
}

impl ClipboardPort for WindowsClipboard {
    fn read_text(&self) -> Result<String, PlatformPortError> {
        read_text_arboard()
    }

    fn write_text(&self, text: &str) -> Result<(), PlatformPortError> {
        write_text_arboard(text)
    }

    fn read_mime(&self, mime: &str) -> Result<Vec<u8>, PlatformPortError> {
        let format = register_mime_format(mime)?;
        {
            let _guard = ClipboardGuard::open()?;
            // SAFETY: Clipboard is open and `format` is a valid registered format id.
            let available = unsafe { IsClipboardFormatAvailable(format).is_ok() };
            if available {
                // SAFETY: Format is available while clipboard lock is held.
                let handle = unsafe { GetClipboardData(format) }
                    .map_err(|err| PlatformPortError::Unavailable(err.to_string()))?;
                let hglobal = HGLOBAL(handle.0);
                // SAFETY: `hglobal` is owned by the clipboard while open.
                let size = unsafe { GlobalSize(hglobal) };
                if size == 0 {
                    return Ok(Vec::new());
                }
                // SAFETY: Locking clipboard global memory while clipboard is open.
                let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
                if ptr.is_null() {
                    return Err(PlatformPortError::Io(
                        "GlobalLock returned null while reading clipboard MIME data".into(),
                    ));
                }
                // SAFETY: `ptr` points to `size` readable bytes until GlobalUnlock.
                let data = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
                // SAFETY: Paired with GlobalLock above.
                let _ = unsafe { GlobalUnlock(hglobal) };
                return Ok(data);
            }
        }
        if mime.eq_ignore_ascii_case("text/plain")
            || mime.eq_ignore_ascii_case("text/plain;charset=utf-8")
        {
            return self.read_text().map(String::into_bytes);
        }
        Err(PlatformPortError::Unavailable(format!(
            "clipboard format not available: {mime}"
        )))
    }

    fn write_mime(&self, mime: &str, bytes: &[u8]) -> Result<(), PlatformPortError> {
        let format = register_mime_format(mime)?;
        let _guard = ClipboardGuard::open()?;
        // SAFETY: Clipboard is open; emptying takes ownership before setting formats.
        unsafe { EmptyClipboard() }.map_err(|err| PlatformPortError::Io(err.to_string()))?;

        // SAFETY: Allocate movable global memory for SetClipboardData transfer.
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
            .map_err(|err| PlatformPortError::Io(err.to_string()))?;

        if !bytes.is_empty() {
            // SAFETY: Locking freshly allocated movable HGLOBAL of size `bytes.len()`.
            let ptr = unsafe { GlobalLock(hglobal) } as *mut u8;
            if ptr.is_null() {
                // SAFETY: Allocation has not been transferred to the clipboard yet.
                let _ = unsafe { GlobalFree(Some(hglobal)) };
                return Err(PlatformPortError::Io(
                    "GlobalLock returned null while writing clipboard MIME data".into(),
                ));
            }
            // SAFETY: `ptr` is valid for `bytes.len()` non-overlapping bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
                let _ = GlobalUnlock(hglobal);
            }
        }

        // SAFETY: Transfers ownership of `hglobal` to the Windows clipboard on success.
        if let Err(err) = unsafe { SetClipboardData(format, Some(HANDLE(hglobal.0))) } {
            // SAFETY: On failure ownership remains with us, so free to avoid leaking memory.
            let _ = unsafe { GlobalFree(Some(hglobal)) };
            return Err(PlatformPortError::Io(err.to_string()));
        }
        Ok(())
    }

    fn available_mimes(&self) -> Result<Vec<String>, PlatformPortError> {
        let _guard = ClipboardGuard::open()?;
        let mut mimes = Vec::new();
        let mut saw_plain_text = false;
        let mut format = 0u32;
        loop {
            // SAFETY: EnumClipboardFormats iterates while clipboard is open.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            if format == CF_UNICODETEXT_FORMAT || format == CF_TEXT_FORMAT {
                if !saw_plain_text {
                    saw_plain_text = true;
                    mimes.push("text/plain".into());
                }
                continue;
            }
            if format >= FIRST_REGISTERED_FORMAT {
                let mut buf = [0u16; 256];
                // SAFETY: `buf` is a writable UTF-16 buffer for registered format names.
                let len = unsafe { GetClipboardFormatNameW(format, &mut buf) };
                if len > 0 {
                    let name = String::from_utf16_lossy(&buf[..len as usize]);
                    if !name.is_empty() && !mimes.contains(&name) {
                        mimes.push(name);
                    }
                }
            }
        }
        Ok(mimes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_encoding_rejects_empty_and_nul_names() {
        assert!(encode_mime_wide("").is_err());
        assert!(encode_mime_wide("   ").is_err());
        assert!(encode_mime_wide("application/x-test\0bad").is_err());
        let encoded = encode_mime_wide("application/x-meari-vector").unwrap();
        assert_eq!(encoded.last(), Some(&0));
    }

    #[test]
    fn register_mime_format_is_deterministic_and_registered() {
        let first = register_mime_format("application/x-meari-canvas-nodes").unwrap();
        let second = register_mime_format("application/x-meari-canvas-nodes").unwrap();
        assert_eq!(first, second);
        assert!(first >= FIRST_REGISTERED_FORMAT);
    }
}
