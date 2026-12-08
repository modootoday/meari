use super::*;
use std::cell::RefCell;

type RecordedCall = (String, Vec<String>, Option<Vec<u8>>);

struct FakeRunner {
    tools: Vec<&'static str>,
    env_keys: Vec<&'static str>,
    capture_responses: RefCell<Vec<Result<CommandResult, PlatformPortError>>>,
    calls: RefCell<Vec<RecordedCall>>,
}

impl FakeRunner {
    fn new(tools: Vec<&'static str>, env_keys: Vec<&'static str>) -> Self {
        Self {
            tools,
            env_keys,
            capture_responses: RefCell::new(Vec::new()),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn push_capture(&self, res: Result<CommandResult, PlatformPortError>) {
        self.capture_responses.borrow_mut().push(res);
    }
}

impl ClipboardCommandRunner for FakeRunner {
    fn has_tool(&self, program: &str) -> bool {
        self.tools.contains(&program)
    }

    fn env_non_empty(&self, key: &str) -> bool {
        self.env_keys.contains(&key)
    }

    fn run_capture(
        &self,
        program: &str,
        args: &[&str],
    ) -> Result<CommandResult, PlatformPortError> {
        self.calls.borrow_mut().push((
            program.to_owned(),
            args.iter().map(|s| (*s).to_owned()).collect(),
            None,
        ));
        self.capture_responses.borrow_mut().remove(0)
    }

    fn run_feed(
        &self,
        program: &str,
        args: &[&str],
        stdin: &[u8],
    ) -> Result<CommandResult, PlatformPortError> {
        self.calls.borrow_mut().push((
            program.to_owned(),
            args.iter().map(|s| (*s).to_owned()).collect(),
            Some(stdin.to_vec()),
        ));
        Ok(CommandResult {
            success: true,
            stdout: Vec::new(),
            stderr: String::new(),
        })
    }
}

#[test]
fn portable_clipboard_reports_unsupported_for_custom_mimes_without_unix_host() {
    let clipboard = PortableClipboard;
    if !cfg!(unix) {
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
    assert!(matches!(validate_mime(""), Err(PlatformPortError::Io(_))));
    assert!(matches!(
        validate_mime("text/plain\0bad"),
        Err(PlatformPortError::Io(_))
    ));
    let _ = SystemCommandRunner.has_tool("nonexistent-meari-probe");
    let _ = SystemCommandRunner.env_non_empty("MEARI_NONEXISTENT_ENV");
}

#[test]
fn unix_wayland_and_x11_mime_bridges_route_commands_and_fallback_to_unsupported() {
    let empty = FakeRunner::new(vec![], vec![]);
    assert_eq!(
        unix_available_mimes(&empty),
        Err(PlatformPortError::Unsupported)
    );
    assert_eq!(
        unix_read_mime(&empty, "text/html"),
        Err(PlatformPortError::Unsupported)
    );
    assert_eq!(
        unix_write_mime(&empty, "text/html", b"<b>hi</b>"),
        Err(PlatformPortError::Unsupported)
    );

    let wayland = FakeRunner::new(vec!["wl-copy", "wl-paste"], vec!["WAYLAND_DISPLAY"]);
    wayland.push_capture(Ok(CommandResult {
        success: true,
        stdout: b"text/html\ntext/plain\ntext/html\n".to_vec(),
        stderr: String::new(),
    }));
    wayland.push_capture(Ok(CommandResult {
        success: true,
        stdout: b"<b>ok</b>".to_vec(),
        stderr: String::new(),
    }));
    assert_eq!(
        unix_available_mimes(&wayland).unwrap(),
        vec!["text/html".to_owned(), "text/plain".to_owned()]
    );
    assert_eq!(unix_read_mime(&wayland, "text/html").unwrap(), b"<b>ok</b>");
    unix_write_mime(&wayland, "application/x-meari", b"payload").unwrap();
    assert_eq!(wayland.calls.borrow()[2].0, "wl-copy");
    assert_eq!(
        wayland.calls.borrow()[2].1,
        vec!["--type", "application/x-meari"]
    );
    assert_eq!(
        wayland.calls.borrow()[2].2.as_deref(),
        Some(&b"payload"[..])
    );

    let x11 = FakeRunner::new(vec!["xclip"], vec!["DISPLAY"]);
    x11.push_capture(Ok(CommandResult {
        success: true,
        stdout: b"TARGETS\nimage/png\nUTF8_STRING\n".to_vec(),
        stderr: String::new(),
    }));
    assert_eq!(
        unix_available_mimes(&x11).unwrap(),
        vec!["image/png".to_owned(), "UTF8_STRING".to_owned()]
    );
    unix_write_mime(&x11, "image/png", &[1, 2, 3]).unwrap();
    assert_eq!(x11.calls.borrow()[1].0, "xclip");
    assert_eq!(
        x11.calls.borrow()[1].1,
        vec!["-selection", "clipboard", "-t", "image/png", "-i"]
    );
}

#[test]
fn macos_uti_bridge_roundtrips_base64_and_falls_back_cleanly() {
    let raw = b"hello\x00meari\xff";
    let encoded = base64_encode(raw);
    assert_eq!(base64_decode(&encoded).unwrap(), raw);
    assert_eq!(mime_to_macos_uti("text/html"), "public.html");
    assert_eq!(macos_uti_to_mime("public.png"), "image/png");

    let no_tools = FakeRunner::new(vec![], vec![]);
    assert_eq!(
        macos_available_mimes(&no_tools),
        Err(PlatformPortError::Unsupported)
    );
    assert_eq!(
        macos_read_mime(&no_tools, "text/plain"),
        Err(PlatformPortError::Unsupported)
    );
    assert_eq!(
        macos_write_mime(&no_tools, "text/plain", b"x"),
        Err(PlatformPortError::Unsupported)
    );

    let mac = FakeRunner::new(vec!["osascript", "pbpaste"], vec![]);
    mac.push_capture(Ok(CommandResult {
        success: true,
        stdout: b"public.utf8-plain-text\npublic.png\n".to_vec(),
        stderr: String::new(),
    }));
    mac.push_capture(Ok(CommandResult {
        success: true,
        stdout: encoded.into_bytes(),
        stderr: String::new(),
    }));
    mac.push_capture(Ok(CommandResult {
        success: true,
        stdout: Vec::new(),
        stderr: String::new(),
    }));
    assert_eq!(
        macos_available_mimes(&mac).unwrap(),
        vec!["text/plain".to_owned(), "image/png".to_owned()]
    );
    assert_eq!(macos_read_mime(&mac, "image/png").unwrap(), raw);
    macos_write_mime(&mac, "text/html", b"<em>ok</em>").unwrap();
    assert_eq!(mac.calls.borrow()[2].0, "osascript");
    assert_eq!(mac.calls.borrow()[2].1[4], "public.html");
}
