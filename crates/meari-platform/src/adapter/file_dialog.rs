//! Native file open/save dialog adapter backed by `rfd`.
use crate::port::{FileDialogOptions, FileDialogPort, FileFilter, PlatformPortError};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Copy)]
pub struct NativeFileDialog;

/// Normalizes a [`FileFilter`] into `(name, extensions)` with leading dots stripped and empty
/// entries removed.
pub(crate) fn sanitize_filter(filter: &FileFilter) -> Option<(String, Vec<String>)> {
    let name = filter.name.trim();
    if name.is_empty() {
        return None;
    }
    let extensions: Vec<String> = filter
        .extensions
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.'))
        .filter(|ext| !ext.is_empty() && !ext.chars().any(char::is_control))
        .map(str::to_owned)
        .collect();
    if extensions.is_empty() {
        return None;
    }
    Some((name.to_owned(), extensions))
}

#[cfg(any(windows, unix))]
fn build_dialog(options: &FileDialogOptions) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new();
    if let Some(title) = options.title.as_deref().map(str::trim)
        && !title.is_empty()
    {
        dialog = dialog.set_title(title);
    }
    if let Some(dir) = &options.default_directory
        && !dir.as_os_str().is_empty()
    {
        dialog = dialog.set_directory(dir);
    }
    if let Some(file_name) = options.default_file_name.as_deref().map(str::trim)
        && !file_name.is_empty()
    {
        dialog = dialog.set_file_name(file_name);
    }
    for filter in &options.filters {
        if let Some((name, extensions)) = sanitize_filter(filter) {
            let ext_refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&name, &ext_refs);
        }
    }
    dialog
}

impl FileDialogPort for NativeFileDialog {
    fn open_file(&self, options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
        #[cfg(any(windows, unix))]
        {
            build_dialog(options)
                .pick_file()
                .ok_or(PlatformPortError::Cancelled)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = options;
            Err(PlatformPortError::Unsupported)
        }
    }

    fn open_files(&self, options: &FileDialogOptions) -> Result<Vec<PathBuf>, PlatformPortError> {
        #[cfg(any(windows, unix))]
        {
            build_dialog(options)
                .pick_files()
                .ok_or(PlatformPortError::Cancelled)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = options;
            Err(PlatformPortError::Unsupported)
        }
    }

    fn save_file(&self, options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
        #[cfg(any(windows, unix))]
        {
            build_dialog(options)
                .save_file()
                .ok_or(PlatformPortError::Cancelled)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = options;
            Err(PlatformPortError::Unsupported)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filter_strips_dots_and_skips_empty_entries() {
        let filter = FileFilter {
            name: "Vector documents".into(),
            extensions: vec![".svg".into(), " json ".into(), "".into(), ".".into()],
        };
        assert_eq!(
            sanitize_filter(&filter),
            Some(("Vector documents".into(), vec!["svg".into(), "json".into()]))
        );
        assert_eq!(
            sanitize_filter(&FileFilter {
                name: "   ".into(),
                extensions: vec!["png".into()],
            }),
            None
        );
        assert_eq!(
            sanitize_filter(&FileFilter {
                name: "Empty".into(),
                extensions: vec![".".into()],
            }),
            None
        );
    }
}
