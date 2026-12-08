//! Explicit user-mediated selection and Save-As dialogs; no filesystem reads or writes are implied.
use meari_platform::{FileDialogOptions, FileDialogPort, FileFilter, PlatformPortError};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedFile {
    pub path: PathBuf,
    pub name: String,
}

impl SelectedFile {
    pub fn from_path(path: PathBuf) -> Result<Self, String> {
        let name = path
            .file_name()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "selected file path has no file name".to_owned())?
            .to_string_lossy()
            .into_owned();
        Ok(Self { path, name })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRequest {
    pub multiple: bool,
    pub accept: String,
}

impl FileRequest {
    pub fn to_dialog_options(&self) -> FileDialogOptions {
        let mut options = FileDialogOptions {
            title: Some("Choose files".into()),
            ..Default::default()
        };
        let parts: Vec<&str> = self
            .accept
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() && parts.iter().all(|part| part.starts_with('.')) {
            let extensions: Vec<String> = parts
                .into_iter()
                .filter_map(|part| part.strip_prefix('.'))
                .filter(|ext| !ext.is_empty())
                .map(str::to_owned)
                .collect();
            if !extensions.is_empty() {
                options.filters.push(FileFilter {
                    name: "Accepted extensions".into(),
                    extensions,
                });
            }
        }
        options
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveFileRequest {
    pub title: Option<String>,
    pub default_directory: Option<PathBuf>,
    pub default_file_name: Option<String>,
    pub filters: Vec<FileFilter>,
}

impl SaveFileRequest {
    pub fn to_dialog_options(&self) -> FileDialogOptions {
        FileDialogOptions {
            title: self.title.clone(),
            default_directory: self.default_directory.clone(),
            default_file_name: self.default_file_name.clone(),
            filters: self.filters.clone(),
        }
    }
}

pub trait FilePicker {
    /// None is cancellation; an empty selection explicitly clears the value.
    fn select(&mut self, request: &FileRequest) -> Result<Option<Vec<SelectedFile>>, String>;
}

pub trait FileSaver {
    /// None is cancellation; returns the chosen destination path without performing writes.
    fn save_as(&mut self, request: &SaveFileRequest) -> Result<Option<SelectedFile>, String>;
}

pub fn open_with_dialog(
    dialog: &dyn FileDialogPort,
    request: &FileRequest,
) -> Result<Option<Vec<SelectedFile>>, String> {
    let options = request.to_dialog_options();
    let result = if request.multiple {
        dialog.open_files(&options)
    } else {
        dialog.open_file(&options).map(|path| vec![path])
    };
    match result {
        Ok(paths) => paths
            .into_iter()
            .map(SelectedFile::from_path)
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Err(PlatformPortError::Cancelled) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

pub fn save_as(
    dialog: &dyn FileDialogPort,
    request: &SaveFileRequest,
) -> Result<Option<SelectedFile>, String> {
    let options = request.to_dialog_options();
    match dialog.save_file(&options) {
        Ok(path) => SelectedFile::from_path(path).map(Some),
        Err(PlatformPortError::Cancelled) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

/// Bridges a [`FileDialogPort`] implementation to both [`FilePicker`] and [`FileSaver`].
#[derive(Clone, Debug)]
pub struct DialogFilePicker<P: FileDialogPort> {
    dialog: P,
}

impl<P: FileDialogPort> DialogFilePicker<P> {
    pub fn new(dialog: P) -> Self {
        Self { dialog }
    }

    pub fn port(&self) -> &P {
        &self.dialog
    }
}

pub fn native_dialog_picker() -> DialogFilePicker<meari_platform::CurrentFileDialog> {
    DialogFilePicker::new(meari_platform::file_dialog())
}

impl<P: FileDialogPort> FilePicker for DialogFilePicker<P> {
    fn select(&mut self, request: &FileRequest) -> Result<Option<Vec<SelectedFile>>, String> {
        open_with_dialog(&self.dialog, request)
    }
}

impl<P: FileDialogPort> FileSaver for DialogFilePicker<P> {
    fn save_as(&mut self, request: &SaveFileRequest) -> Result<Option<SelectedFile>, String> {
        save_as(&self.dialog, request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct MockDialog {
        open_file_result: Result<PathBuf, PlatformPortError>,
        open_files_result: Result<Vec<PathBuf>, PlatformPortError>,
        save_file_result: Result<PathBuf, PlatformPortError>,
        last_options: RefCell<Option<FileDialogOptions>>,
    }

    impl FileDialogPort for MockDialog {
        fn open_file(&self, options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
            *self.last_options.borrow_mut() = Some(options.clone());
            self.open_file_result.clone()
        }

        fn open_files(
            &self,
            options: &FileDialogOptions,
        ) -> Result<Vec<PathBuf>, PlatformPortError> {
            *self.last_options.borrow_mut() = Some(options.clone());
            self.open_files_result.clone()
        }

        fn save_file(&self, options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
            *self.last_options.borrow_mut() = Some(options.clone());
            self.save_file_result.clone()
        }
    }

    #[test]
    fn dialog_file_picker_handles_open_multiple_save_as_and_cancel() {
        let mut picker = DialogFilePicker::new(MockDialog {
            open_file_result: Ok(PathBuf::from("/workspace/canvas.svg")),
            open_files_result: Ok(vec![
                PathBuf::from("/workspace/a.png"),
                PathBuf::from("/workspace/b.png"),
            ]),
            save_file_result: Ok(PathBuf::from("/workspace/export.json")),
            last_options: RefCell::new(None),
        });

        let single = picker
            .select(&FileRequest {
                multiple: false,
                accept: ".svg, .json".into(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].name, "canvas.svg");
        assert_eq!(
            picker
                .port()
                .last_options
                .borrow()
                .as_ref()
                .unwrap()
                .filters,
            vec![FileFilter {
                name: "Accepted extensions".into(),
                extensions: vec!["svg".into(), "json".into()],
            }]
        );

        let multi = picker
            .select(&FileRequest {
                multiple: true,
                accept: ".png".into(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(multi.len(), 2);
        assert_eq!(multi[1].name, "b.png");

        let saved = picker
            .save_as(&SaveFileRequest {
                title: Some("Save document".into()),
                default_directory: Some(PathBuf::from("/workspace")),
                default_file_name: Some("export.json".into()),
                filters: vec![FileFilter {
                    name: "JSON".into(),
                    extensions: vec!["json".into()],
                }],
            })
            .unwrap()
            .unwrap();
        assert_eq!(saved.name, "export.json");
        assert_eq!(saved.path, PathBuf::from("/workspace/export.json"));

        let mut cancelled = DialogFilePicker::new(MockDialog {
            open_file_result: Err(PlatformPortError::Cancelled),
            open_files_result: Err(PlatformPortError::Cancelled),
            save_file_result: Err(PlatformPortError::Cancelled),
            last_options: RefCell::new(None),
        });
        assert_eq!(
            cancelled
                .select(&FileRequest {
                    multiple: false,
                    accept: String::new(),
                })
                .unwrap(),
            None
        );
        assert_eq!(
            cancelled.save_as(&SaveFileRequest::default()).unwrap(),
            None
        );
    }
}
