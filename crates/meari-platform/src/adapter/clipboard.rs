//! Portable desktop clipboard adapter backed by `arboard` for UTF-8 text.
//! Custom MIME byte transfers return [`PlatformPortError::Unsupported`] on hosts without a
//! native MIME clipboard adapter.
use crate::port::{ClipboardPort, PlatformPortError};

#[derive(Debug, Default, Clone, Copy)]
pub struct PortableClipboard;

#[cfg(any(windows, unix))]
pub(crate) fn read_text_arboard() -> Result<String, PlatformPortError> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| PlatformPortError::Unavailable(err.to_string()))?;
    clipboard.get_text().map_err(map_arboard_error)
}

#[cfg(any(windows, unix))]
pub(crate) fn write_text_arboard(text: &str) -> Result<(), PlatformPortError> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|err| PlatformPortError::Unavailable(err.to_string()))?;
    clipboard
        .set_text(text.to_owned())
        .map_err(map_arboard_error)
}

#[cfg(any(windows, unix))]
fn map_arboard_error(err: arboard::Error) -> PlatformPortError {
    match err {
        arboard::Error::ContentNotAvailable => {
            PlatformPortError::Unavailable("clipboard has no text content".into())
        }
        arboard::Error::ClipboardNotSupported => PlatformPortError::Unsupported,
        arboard::Error::ClipboardOccupied => {
            PlatformPortError::Unavailable("clipboard is currently occupied".into())
        }
        other => PlatformPortError::Io(other.to_string()),
    }
}

impl ClipboardPort for PortableClipboard {
    fn read_text(&self) -> Result<String, PlatformPortError> {
        #[cfg(any(windows, unix))]
        {
            read_text_arboard()
        }
        #[cfg(not(any(windows, unix)))]
        {
            Err(PlatformPortError::Unsupported)
        }
    }

    fn write_text(&self, text: &str) -> Result<(), PlatformPortError> {
        #[cfg(any(windows, unix))]
        {
            write_text_arboard(text)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = text;
            Err(PlatformPortError::Unsupported)
        }
    }

    fn read_mime(&self, _mime: &str) -> Result<Vec<u8>, PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }

    fn write_mime(&self, _mime: &str, _bytes: &[u8]) -> Result<(), PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }

    fn available_mimes(&self) -> Result<Vec<String>, PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_clipboard_reports_unsupported_for_custom_mimes() {
        let clipboard = PortableClipboard;
        assert_eq!(
            clipboard.read_mime("application/octet-stream"),
            Err(PlatformPortError::Unsupported)
        );
        assert_eq!(
            clipboard.write_mime("application/octet-stream", b"data"),
            Err(PlatformPortError::Unsupported)
        );
        assert_eq!(
            clipboard.available_mimes(),
            Err(PlatformPortError::Unsupported)
        );
    }
}
