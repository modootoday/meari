//! Deterministic animation/transition timeline timestamp: `time_ms=<u64>` in `<name>.timeline`.
//! Applied identically to Native (`NativeRenderer::layout(..., time_seconds)`) and Web
//! (`document.getAnimations()` pause + seek) before capture.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timeline {
    pub time_ms: u64,
}

impl Timeline {
    pub fn time_seconds(&self) -> f64 {
        self.time_ms as f64 / 1000.0
    }
}

/// Parses `<name>.timeline` (`time_ms=<u64>`, ignoring empty lines and `//` comments).
pub fn parse(text: &str) -> Result<Timeline, String> {
    let mut time_ms = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let Some(value) = line.strip_prefix("time_ms=") else {
            return Err(format!("timeline line `{line}`: expected `time_ms=<u64>`"));
        };
        if time_ms.is_some() {
            return Err("timeline file must specify `time_ms=` at most once".into());
        }
        let parsed = value
            .trim()
            .parse::<u64>()
            .map_err(|e| format!("timeline `time_ms`: {e}"))?;
        time_ms = Some(parsed);
    }
    match time_ms {
        Some(time_ms) => Ok(Timeline { time_ms }),
        None => Err("timeline file needs `time_ms=<u64>`".into()),
    }
}

/// Seeks and pauses all Web Animations (CSS `@keyframes` and transitions) at `time_ms`.
pub fn script(timeline: Option<&Timeline>) -> String {
    match timeline {
        Some(t) => format!(
            "document.body.offsetHeight;for(const a of document.getAnimations()){{a.pause();a.currentTime={};}}",
            t.time_ms
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timeline_and_builds_web_script() {
        let tl = parse("// midpoint frame\ntime_ms=500\n").unwrap();
        assert_eq!(tl, Timeline { time_ms: 500 });
        assert!((tl.time_seconds() - 0.5).abs() < f64::EPSILON);
        let js = script(Some(&tl));
        assert!(js.contains("document.getAnimations()"));
        assert!(js.contains("a.pause();a.currentTime=500;"));
        assert!(script(None).is_empty());
    }

    #[test]
    fn rejects_invalid_timeline_directives() {
        assert!(parse("// empty\n").is_err());
        assert!(parse("time_ms=abc").is_err());
        assert!(parse("time_ms=100\ntime_ms=200").is_err());
        assert!(parse("delay_ms=100").is_err());
    }
}
