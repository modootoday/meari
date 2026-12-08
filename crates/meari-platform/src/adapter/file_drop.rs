//! OS drag-and-drop file path capability and path normalization adapter.
use crate::port::{FileDropSupport, PlatformPortError};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Default, Clone, Copy)]
pub struct NativeFileDrop;

/// Strips Windows extended-length verbatim path prefixes (`\\?\` and `\\?\UNC\`) for portable
/// display and domain forwarding.
pub(crate) fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

fn clean_lexical_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

impl FileDropSupport for NativeFileDrop {
    fn supports_file_drop(&self) -> bool {
        cfg!(any(windows, unix))
    }

    fn normalize_dropped_path(&self, path: &Path) -> Result<PathBuf, PlatformPortError> {
        #[cfg(not(any(windows, unix)))]
        {
            let _ = path;
            Err(PlatformPortError::Unsupported)
        }
        #[cfg(any(windows, unix))]
        {
            if path.as_os_str().is_empty() {
                return Err(PlatformPortError::Io("dropped file path is empty".into()));
            }
            let candidate = if path.exists() {
                std::fs::canonicalize(path).unwrap_or_else(|_| clean_lexical_path(path))
            } else {
                clean_lexical_path(path)
            };
            #[cfg(windows)]
            {
                let raw = candidate.to_string_lossy();
                let stripped = strip_windows_verbatim_prefix(&raw);
                Ok(PathBuf::from(stripped))
            }
            #[cfg(not(windows))]
            {
                Ok(candidate)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_windows_verbatim_and_unc_prefixes() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Users\demo\file.png"),
            r"C:\Users\demo\file.png"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\file.png"),
            r"\\server\share\file.png"
        );
        assert_eq!(
            strip_windows_verbatim_prefix("/tmp/demo/file.png"),
            "/tmp/demo/file.png"
        );
    }

    #[test]
    fn normalize_dropped_path_rejects_empty_and_cleans_curdir() {
        let drop_support = NativeFileDrop;
        assert_eq!(drop_support.supports_file_drop(), cfg!(any(windows, unix)));
        assert!(matches!(
            drop_support.normalize_dropped_path(Path::new("")),
            Err(PlatformPortError::Io(_))
        ));
        let cleaned = drop_support
            .normalize_dropped_path(Path::new("./assets/./sample.svg"))
            .unwrap();
        assert_eq!(cleaned, PathBuf::from("assets").join("sample.svg"));
    }
}
