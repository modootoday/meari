//! Fixture discovery.
//!
//! `fixtures/supported/<name>.tsx` must match; `fixtures/gaps/<name>.tsx` records known Native gaps
//! (reported, never hidden, but not counted as regressions). Styling comes from `<name>.css` when
//! present, otherwise the component's Tailwind classes are compiled with the pinned standalone
//! Tailwind v4.3.3 binary. An optional `<name>.tolerance` holds `max_ratio=<f64>` plus a reason;
//! an optional `<name>.scroll` pins scroll offsets (`<selector> <x> <y>` per line);
//! an optional `<name>.timeline` pins animation time (`time_ms=<u64>`).
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Supported,
    Gap,
}

pub struct Fixture {
    pub name: String,
    pub kind: Kind,
    pub source: String,
    pub css: Option<String>,
    pub dark: bool,
    pub tolerance: Option<(f64, String)>,
    /// Fixed scroll offsets from `<name>.scroll`, applied identically to both renderers.
    pub scroll: Vec<crate::scroll::Offset>,
    /// Fixed animation timestamp from `<name>.timeline`, applied identically to both renderers.
    pub timeline: Option<crate::timeline::Timeline>,
}

pub fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

pub fn load() -> Result<Vec<Fixture>, String> {
    let mut all = load_kind(&dir().join("supported"), Kind::Supported)?;
    // git does not track empty directories: no gaps left means no `gaps/` dir.
    let gaps = dir().join("gaps");
    if gaps.is_dir() {
        all.extend(load_kind(&gaps, Kind::Gap)?);
    }
    Ok(all)
}

fn load_kind(dir: &Path, kind: Kind) -> Result<Vec<Fixture>, String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.extension()? == "tsx").then(|| path.file_stem()?.to_str().map(str::to_owned))?
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let read = |ext: &str| std::fs::read_to_string(dir.join(format!("{name}.{ext}")));
            let tolerance = read("tolerance").ok().map(parse_tolerance).transpose()?;
            Ok(Fixture {
                dark: name.starts_with("dark-"),
                source: read("tsx").map_err(|e| format!("{name}.tsx: {e}"))?,
                css: read("css").ok(),
                kind,
                tolerance,
                scroll: read("scroll")
                    .ok()
                    .map(|t| crate::scroll::parse(&t))
                    .transpose()?
                    .unwrap_or_default(),
                timeline: read("timeline")
                    .ok()
                    .map(|t| crate::timeline::parse(&t))
                    .transpose()?,
                name,
            })
        })
        .collect()
}

fn parse_tolerance(text: String) -> Result<(f64, String), String> {
    let mut ratio = None;
    let mut reason = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("max_ratio=") {
            ratio = Some(v.trim().parse::<f64>().map_err(|e| e.to_string())?);
        } else if let Some(v) = line.strip_prefix("reason=") {
            reason = v.trim().to_owned();
        }
    }
    match ratio {
        Some(r) if !reason.is_empty() => Ok((r, reason)),
        _ => Err("tolerance file needs max_ratio= and reason=".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_wave2_supported_fixtures_with_default_tolerance() {
        let loaded = load().expect("load fixtures");
        let expected = [
            "inline-canvas-container",
            "react-controlled-form-inputs",
            "react-object-list-map",
            "react-use-context",
            "react-use-reducer-payload",
        ];
        for name in expected {
            let fixture = loaded
                .iter()
                .find(|fixture| fixture.name == name)
                .unwrap_or_else(|| panic!("missing supported fixture {name}"));
            assert!(fixture.kind == Kind::Supported, "{name} must be supported");
            assert!(
                fixture.tolerance.is_none(),
                "{name} must start with default tolerance"
            );
            assert!(!fixture.source.trim().is_empty(), "{name} source is empty");
        }
        let chrome_gap = loaded
            .iter()
            .find(|fixture| fixture.name == "react-native-form-chrome")
            .expect("missing react-native-form-chrome gap fixture");
        assert!(chrome_gap.kind == Kind::Gap);
        assert!(chrome_gap.tolerance.is_none());
        assert!(!chrome_gap.source.trim().is_empty());
    }

    #[test]
    fn inline_canvas_container_parses_cleanly() {
        let loaded = load().expect("load fixtures");
        let fixture = loaded
            .iter()
            .find(|fixture| fixture.name == "inline-canvas-container")
            .expect("inline-canvas-container fixture");
        let component = meari::parse(&fixture.source, meari::application::Language::Tsx)
            .expect("inline-canvas-container should parse cleanly");
        assert_eq!(component.name, "Fixture");
    }

    #[test]
    fn loads_wave_b_supported_fixtures_with_default_tolerance() {
        let loaded = load().expect("load fixtures");
        let expected = [
            "portal-popover-modal",
            "virtual-list-slice",
            "react-effect-custom-hook",
            "tw-container-query",
            "tw-backdrop-animation",
        ];
        for name in expected {
            let fixture = loaded
                .iter()
                .find(|fixture| fixture.name == name)
                .unwrap_or_else(|| panic!("missing Wave B supported fixture {name}"));
            assert!(fixture.kind == Kind::Supported, "{name} must be supported");
            assert!(
                fixture.tolerance.is_none(),
                "{name} must start with default tolerance"
            );
            assert!(!fixture.source.trim().is_empty(), "{name} source is empty");
            if name == "tw-backdrop-animation" {
                assert_eq!(
                    fixture.timeline,
                    Some(crate::timeline::Timeline { time_ms: 600 })
                );
            } else {
                assert!(fixture.timeline.is_none(), "{name} should not pin timeline");
            }
        }
        for name in [
            "portal-popover-modal",
            "virtual-list-slice",
            "tw-container-query",
            "tw-backdrop-animation",
        ] {
            let fixture = loaded.iter().find(|f| f.name == name).unwrap();
            let component = meari::parse(&fixture.source, meari::application::Language::Tsx)
                .unwrap_or_else(|d| panic!("{name} failed parse: {}", d.message));
            assert_eq!(component.name, "Fixture");
            let html = crate::render::web::html(&fixture.source, "", fixture.dark)
                .unwrap_or_else(|e| panic!("{name} failed web::html: {e}"));
            assert!(html.contains("<!doctype html>"), "{name} missing doctype");
        }
    }
}
