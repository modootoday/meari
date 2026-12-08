//! Portable desktop clipboard adapter backed by `arboard` for UTF-8 text and native
//! CLI/pasteboard bridges on Unix (Wayland `wl-copy`/`wl-paste`, X11 `xclip`) and macOS
//! (`osascript` `NSPasteboard` / `pbpaste`). Returns [`PlatformPortError::Unsupported`] cleanly
//! when no native multi-MIME bridge is available on the host.
use crate::port::{ClipboardPort, PlatformPortError};
#[cfg(any(unix, test))]
use std::collections::BTreeSet;
#[cfg(any(unix, test))]
use std::io::Write;
#[cfg(any(unix, test))]
use std::process::{Command, Stdio};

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

/// Validates a MIME type string before passing it to an OS clipboard backend.
pub fn validate_mime(mime: &str) -> Result<&str, PlatformPortError> {
    let trimmed = mime.trim();
    if trimmed.is_empty()
        || trimmed.len() > 256
        || trimmed.chars().any(char::is_control)
        || trimmed.contains('\0')
    {
        return Err(PlatformPortError::Io(
            "invalid clipboard MIME format name".into(),
        ));
    }
    Ok(trimmed)
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnixMimeBackend {
    Wayland,
    X11,
}

#[cfg(any(unix, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandResult {
    success: bool,
    stdout: Vec<u8>,
    stderr: String,
}

#[cfg(any(unix, test))]
trait ClipboardCommandRunner {
    fn has_tool(&self, program: &str) -> bool;
    fn env_non_empty(&self, key: &str) -> bool;
    fn run_capture(&self, program: &str, args: &[&str])
    -> Result<CommandResult, PlatformPortError>;
    fn run_feed(
        &self,
        program: &str,
        args: &[&str],
        stdin: &[u8],
    ) -> Result<CommandResult, PlatformPortError>;
}

#[cfg(any(unix, test))]
struct SystemCommandRunner;

#[cfg(any(unix, test))]
impl ClipboardCommandRunner for SystemCommandRunner {
    fn has_tool(&self, program: &str) -> bool {
        tool_exists_in_path(program)
    }

    fn env_non_empty(&self, key: &str) -> bool {
        std::env::var_os(key).is_some_and(|val| !val.is_empty())
    }

    fn run_capture(
        &self,
        program: &str,
        args: &[&str],
    ) -> Result<CommandResult, PlatformPortError> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    PlatformPortError::Unsupported
                } else {
                    PlatformPortError::Io(err.to_string())
                }
            })?;
        Ok(CommandResult {
            success: output.status.success(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        })
    }

    fn run_feed(
        &self,
        program: &str,
        args: &[&str],
        stdin_bytes: &[u8],
    ) -> Result<CommandResult, PlatformPortError> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            // Detach stdout/stderr so background clipboard owners (`xclip`, `wl-copy`) do not block pipes.
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    PlatformPortError::Unsupported
                } else {
                    PlatformPortError::Io(err.to_string())
                }
            })?;

        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(stdin_bytes)
                .map_err(|err| PlatformPortError::Io(err.to_string()))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|err| PlatformPortError::Io(err.to_string()))?;
        Ok(CommandResult {
            success: output.status.success(),
            stdout: Vec::new(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        })
    }
}

#[cfg(any(unix, test))]
fn tool_exists_in_path(program: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(program).is_file())
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn select_unix_backend(runner: &dyn ClipboardCommandRunner) -> Option<UnixMimeBackend> {
    if runner.env_non_empty("WAYLAND_DISPLAY")
        && runner.has_tool("wl-copy")
        && runner.has_tool("wl-paste")
    {
        return Some(UnixMimeBackend::Wayland);
    }
    if runner.env_non_empty("DISPLAY") && runner.has_tool("xclip") {
        return Some(UnixMimeBackend::X11);
    }
    None
}

#[cfg(any(unix, test))]
fn parse_mime_list(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let mut seen = BTreeSet::new();
    let mut mimes = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || matches!(
                trimmed,
                "TARGETS" | "MULTIPLE" | "TIMESTAMP" | "SAVE_TARGETS"
            )
        {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            mimes.push(trimmed.to_owned());
        }
    }
    mimes
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn unix_read_mime(
    runner: &dyn ClipboardCommandRunner,
    mime: &str,
) -> Result<Vec<u8>, PlatformPortError> {
    let mime = validate_mime(mime)?;
    let backend = select_unix_backend(runner).ok_or(PlatformPortError::Unsupported)?;
    let (program, args): (&str, Vec<&str>) = match backend {
        UnixMimeBackend::Wayland => ("wl-paste", vec!["--no-newline", "--type", mime]),
        UnixMimeBackend::X11 => ("xclip", vec!["-selection", "clipboard", "-t", mime, "-o"]),
    };
    let result = runner.run_capture(program, &args)?;
    if result.success {
        return Ok(result.stdout);
    }
    if result.stderr.is_empty()
        || result.stderr.contains("No selection")
        || result.stderr.contains("not available")
        || result.stderr.contains("cannot convert")
    {
        Err(PlatformPortError::Unavailable(format!(
            "clipboard format not available: {mime}"
        )))
    } else {
        Err(PlatformPortError::Io(result.stderr))
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn unix_write_mime(
    runner: &dyn ClipboardCommandRunner,
    mime: &str,
    bytes: &[u8],
) -> Result<(), PlatformPortError> {
    let mime = validate_mime(mime)?;
    let backend = select_unix_backend(runner).ok_or(PlatformPortError::Unsupported)?;
    let (program, args): (&str, Vec<&str>) = match backend {
        UnixMimeBackend::Wayland => ("wl-copy", vec!["--type", mime]),
        UnixMimeBackend::X11 => ("xclip", vec!["-selection", "clipboard", "-t", mime, "-i"]),
    };
    let result = runner.run_feed(program, &args, bytes)?;
    if result.success {
        Ok(())
    } else {
        Err(PlatformPortError::Io(if result.stderr.is_empty() {
            format!("{program} failed for `{mime}`")
        } else {
            result.stderr
        }))
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn unix_available_mimes(
    runner: &dyn ClipboardCommandRunner,
) -> Result<Vec<String>, PlatformPortError> {
    let backend = select_unix_backend(runner).ok_or(PlatformPortError::Unsupported)?;
    let (program, args): (&str, Vec<&str>) = match backend {
        UnixMimeBackend::Wayland => ("wl-paste", vec!["--list-types"]),
        UnixMimeBackend::X11 => (
            "xclip",
            vec!["-selection", "clipboard", "-t", "TARGETS", "-o"],
        ),
    };
    let result = runner.run_capture(program, &args)?;
    if result.success {
        Ok(parse_mime_list(&result.stdout))
    } else if result.stderr.contains("No selection") || result.stderr.contains("empty") {
        Ok(Vec::new())
    } else {
        Err(PlatformPortError::Unavailable(result.stderr))
    }
}

#[cfg(any(target_os = "macos", test))]
fn mime_to_macos_uti(mime: &str) -> String {
    let lower = mime.trim().to_ascii_lowercase();
    match lower.as_str() {
        "text/plain" | "text/plain;charset=utf-8" => "public.utf8-plain-text".into(),
        "text/html" => "public.html".into(),
        "text/rtf" | "application/rtf" => "public.rtf".into(),
        "image/png" => "public.png".into(),
        "image/tiff" => "public.tiff".into(),
        "text/uri-list" => "public.file-url".into(),
        _ => lower,
    }
}

#[cfg(any(target_os = "macos", test))]
fn macos_uti_to_mime(uti: &str) -> String {
    match uti.trim() {
        "public.utf8-plain-text" | "NSStringPboardType" => "text/plain".into(),
        "public.html" | "NSHTMLPboardType" => "text/html".into(),
        "public.rtf" | "NSRTFPboardType" => "text/rtf".into(),
        "public.png" => "image/png".into(),
        "public.tiff" | "NSTIFFPboardType" => "image/tiff".into(),
        "public.file-url" => "text/uri-list".into(),
        other => other.to_owned(),
    }
}

#[cfg(any(target_os = "macos", test))]
const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[cfg(any(target_os = "macos", test))]
fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(B64_ALPHABET[(b0 >> 2) as usize] as char);
        out.push(B64_ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn decode_b64_char(byte: u8) -> Result<u8, PlatformPortError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(PlatformPortError::Io(
            "invalid base64 pasteboard payload".into(),
        )),
    }
}

#[cfg(any(target_os = "macos", test))]
fn base64_decode(input: &str) -> Result<Vec<u8>, PlatformPortError> {
    let compact: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if compact.is_empty() {
        return Ok(Vec::new());
    }
    if !compact.len().is_multiple_of(4) {
        return Err(PlatformPortError::Io(
            "invalid base64 pasteboard payload length".into(),
        ));
    }
    let mut out = Vec::with_capacity((compact.len() / 4) * 3);
    for chunk in compact.as_chunks::<4>().0 {
        let v0 = decode_b64_char(chunk[0])?;
        let v1 = decode_b64_char(chunk[1])?;
        out.push((v0 << 2) | (v1 >> 4));
        if chunk[2] != b'=' {
            let v2 = decode_b64_char(chunk[2])?;
            out.push((v1 << 4) | (v2 >> 2));
            if chunk[3] != b'=' {
                let v3 = decode_b64_char(chunk[3])?;
                out.push((v2 << 6) | v3);
            }
        }
    }
    Ok(out)
}

#[cfg(any(target_os = "macos", test))]
const MACOS_READ_JXA: &str = r#"ObjC.import('AppKit');function run(argv){var pb=$.NSPasteboard.generalPasteboard;var d=pb.dataForType($(argv[0]));if(d.isNil()){return '';}return ObjC.unwrap(d.base64EncodedStringWithOptions(0));}"#;
#[cfg(any(target_os = "macos", test))]
const MACOS_WRITE_JXA: &str = r#"ObjC.import('Foundation');ObjC.import('AppKit');function run(argv){var pb=$.NSPasteboard.generalPasteboard;pb.clearContents;var d=$.NSData.alloc.initWithBase64Encoding($(argv[1]));if(!pb.setDataForType(d,$(argv[0]))){throw new Error('setDataForType failed');}}"#;
#[cfg(any(target_os = "macos", test))]
const MACOS_LIST_JXA: &str = r#"ObjC.import('AppKit');function run(){var pb=$.NSPasteboard.generalPasteboard;var types=pb.types;var out=[];for(var i=0;i<types.count;i++){out.push(ObjC.unwrap(types.objectAtIndex(i)));}return out.join('\n');}"#;

#[cfg(any(target_os = "macos", test))]
fn macos_read_mime(
    runner: &dyn ClipboardCommandRunner,
    mime: &str,
) -> Result<Vec<u8>, PlatformPortError> {
    let mime = validate_mime(mime)?;
    if runner.has_tool("osascript") {
        let uti = mime_to_macos_uti(mime);
        let result = runner.run_capture(
            "osascript",
            &["-l", "JavaScript", "-e", MACOS_READ_JXA, &uti],
        )?;
        if result.success {
            let b64 = String::from_utf8_lossy(&result.stdout);
            if !b64.trim().is_empty() {
                return base64_decode(&b64);
            }
        } else if !result.stderr.is_empty() {
            return Err(PlatformPortError::Io(result.stderr));
        }
    }
    if (mime.eq_ignore_ascii_case("text/plain")
        || mime.eq_ignore_ascii_case("text/plain;charset=utf-8"))
        && runner.has_tool("pbpaste")
    {
        let result = runner.run_capture("pbpaste", &[])?;
        if result.success {
            return Ok(result.stdout);
        }
    }
    if !runner.has_tool("osascript") && !runner.has_tool("pbpaste") {
        return Err(PlatformPortError::Unsupported);
    }
    Err(PlatformPortError::Unavailable(format!(
        "clipboard format not available: {mime}"
    )))
}

#[cfg(any(target_os = "macos", test))]
fn macos_write_mime(
    runner: &dyn ClipboardCommandRunner,
    mime: &str,
    bytes: &[u8],
) -> Result<(), PlatformPortError> {
    let mime = validate_mime(mime)?;
    if !runner.has_tool("osascript") {
        return Err(PlatformPortError::Unsupported);
    }
    let uti = mime_to_macos_uti(mime);
    let b64 = base64_encode(bytes);
    let result = runner.run_capture(
        "osascript",
        &["-l", "JavaScript", "-e", MACOS_WRITE_JXA, &uti, &b64],
    )?;
    if result.success {
        Ok(())
    } else {
        Err(PlatformPortError::Io(result.stderr))
    }
}

#[cfg(any(target_os = "macos", test))]
fn macos_available_mimes(
    runner: &dyn ClipboardCommandRunner,
) -> Result<Vec<String>, PlatformPortError> {
    if !runner.has_tool("osascript") {
        return Err(PlatformPortError::Unsupported);
    }
    let result = runner.run_capture("osascript", &["-l", "JavaScript", "-e", MACOS_LIST_JXA])?;
    if !result.success {
        return Err(PlatformPortError::Unavailable(result.stderr));
    }
    let mut seen = BTreeSet::new();
    let mut mimes = Vec::new();
    for raw_uti in parse_mime_list(&result.stdout) {
        let mapped = macos_uti_to_mime(&raw_uti);
        if seen.insert(mapped.clone()) {
            mimes.push(mapped);
        }
    }
    Ok(mimes)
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

    fn read_mime(&self, mime: &str) -> Result<Vec<u8>, PlatformPortError> {
        #[cfg(target_os = "macos")]
        {
            macos_read_mime(&SystemCommandRunner, mime)
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            unix_read_mime(&SystemCommandRunner, mime)
        }
        #[cfg(not(unix))]
        {
            let _ = validate_mime(mime)?;
            Err(PlatformPortError::Unsupported)
        }
    }

    fn write_mime(&self, mime: &str, bytes: &[u8]) -> Result<(), PlatformPortError> {
        #[cfg(target_os = "macos")]
        {
            macos_write_mime(&SystemCommandRunner, mime, bytes)
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            unix_write_mime(&SystemCommandRunner, mime, bytes)
        }
        #[cfg(not(unix))]
        {
            let _ = (validate_mime(mime)?, bytes);
            Err(PlatformPortError::Unsupported)
        }
    }

    fn available_mimes(&self) -> Result<Vec<String>, PlatformPortError> {
        #[cfg(target_os = "macos")]
        {
            macos_available_mimes(&SystemCommandRunner)
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            unix_available_mimes(&SystemCommandRunner)
        }
        #[cfg(not(unix))]
        {
            Err(PlatformPortError::Unsupported)
        }
    }
}

#[cfg(test)]
#[path = "clipboard_tests.rs"]
mod tests;
