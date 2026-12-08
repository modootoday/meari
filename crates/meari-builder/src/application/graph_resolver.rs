//! Resolve component module, stylesheet, and asset dependency edges into a verified bundle manifest.
use super::project::{self, AppConfiguration, LoadedProject, ProjectRequest};
use meari::{
    application::{Language, assets::VerifiedAssets, builder::*},
    domain::{
        Node, NodeKind, Value,
        assets::{AssetDescriptor, AssetManifest},
        build::*,
        design::stylesheet::{StylesheetMode, StylesheetProject},
    },
};
use meari_native::infrastructure::stylesheet_assets;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Resolved dependency graph, verified asset inventory, and compiled stylesheet metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub schema_version: u32,
    pub graph_hash: ContentHash,
    pub entry: BuildPath,
    pub modules: Vec<BuildPath>,
    pub stylesheets: Vec<BuildPath>,
    pub css_hash: ContentHash,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_manifest_hash: Option<ContentHash>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_url_map: BTreeMap<BuildPath, String>,
}

impl BundleManifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("unsupported bundle manifest schema version".into());
        }
        if self.modules.is_empty() {
            return Err("bundle manifest requires at least the entry module".into());
        }
        Ok(())
    }
}

/// Complete resolved project graph with verified asset blobs and per-file dependency edges.
pub struct ResolvedProjectGraph {
    pub loaded: LoadedProject,
    pub config: AppConfiguration,
    pub verified_assets: Option<VerifiedAssets>,
    pub asset_manifest: AssetManifest,
    pub stylesheet_project: StylesheetProject,
}

impl ResolvedProjectGraph {
    /// Build a deterministic `BundleManifest` from the resolved graph and compiled CSS.
    pub fn bundle_manifest(&self, compiled_css: &str) -> Result<BundleManifest, String> {
        let mut modules = BTreeSet::new();
        let mut stylesheets = BTreeSet::new();
        for (path, file) in &self.loaded.graph.files {
            match file.role {
                InputRole::Component => {
                    modules.insert(path.clone());
                }
                InputRole::Stylesheet => {
                    stylesheets.insert(path.clone());
                }
                _ => {}
            }
        }
        let asset_manifest_hash = if self.asset_manifest.files.is_empty() {
            None
        } else {
            Some(self.asset_manifest.fingerprint()?)
        };
        let mut asset_url_map = BTreeMap::new();
        for (source, descriptor) in &self.asset_manifest.files {
            let output = descriptor.output_path()?;
            asset_url_map.insert(source.clone(), format!("/{}", output.as_str()));
        }
        let manifest = BundleManifest {
            schema_version: 1,
            graph_hash: self.loaded.graph.fingerprint()?,
            entry: self.loaded.graph.entry.clone(),
            modules: modules.into_iter().collect(),
            stylesheets: stylesheets.into_iter().collect(),
            css_hash: ContentHash::of(compiled_css.as_bytes()),
            asset_manifest_hash,
            asset_url_map,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

/// Resolve component module imports, stylesheet `@import` chains, and markup/CSS asset edges.
pub fn resolve_project_graph(
    request: &ProjectRequest,
    inputs: &dyn BuildInputs,
) -> Result<ResolvedProjectGraph, BuildFailure> {
    let mut loaded = request.load(inputs)?;
    let config = project::configuration(&loaded.configuration, &loaded.bytes)?;
    let (asset_manifest, blobs) = collect_declared_assets(&loaded.graph, &loaded.bytes)?;
    let verified_assets = if asset_manifest.files.is_empty() {
        None
    } else {
        Some(VerifiedAssets::new(asset_manifest.clone(), blobs)?)
    };

    let mut dependencies: BTreeMap<BuildPath, BTreeSet<BuildPath>> = loaded
        .graph
        .files
        .keys()
        .map(|path| (path.clone(), BTreeSet::new()))
        .collect();

    resolve_component_dependencies(&loaded, &config, &asset_manifest, &mut dependencies)?;
    let stylesheet_project = project::stylesheet(&loaded.graph, &loaded.bytes, &config.stylesheet)?;
    resolve_stylesheet_dependencies(
        &loaded,
        &config.stylesheet.entry,
        &stylesheet_project,
        &asset_manifest,
        &mut dependencies,
    )?;

    if let Some(entry_deps) = dependencies.get_mut(&loaded.graph.entry) {
        entry_deps.insert(loaded.configuration.clone());
        entry_deps.insert(config.stylesheet.entry.clone());
    }

    for (path, file) in &mut loaded.graph.files {
        if let Some(resolved) = dependencies.get(path) {
            file.dependencies.extend(resolved.iter().cloned());
        }
    }
    loaded.graph.validate()?;

    Ok(ResolvedProjectGraph {
        loaded,
        config,
        verified_assets,
        asset_manifest,
        stylesheet_project,
    })
}

fn collect_declared_assets(
    graph: &BuildGraph,
    bytes: &BTreeMap<BuildPath, Vec<u8>>,
) -> Result<(AssetManifest, BTreeMap<ContentHash, Vec<u8>>), BuildFailure> {
    let mut manifest = AssetManifest {
        schema_version: 1,
        files: BTreeMap::new(),
    };
    let mut blobs = BTreeMap::new();
    for (path, input) in &graph.files {
        if !matches!(
            input.role,
            InputRole::Icon | InputRole::Font | InputRole::Image
        ) {
            continue;
        }
        let data = bytes
            .get(path)
            .ok_or_else(|| BuildFailure::file(path.clone(), "asset bytes missing".into()))?;
        let media_type =
            asset_media_type(path).map_err(|msg| BuildFailure::file(path.clone(), msg))?;
        let descriptor = AssetDescriptor {
            role: input.role.clone(),
            content: input.content.clone(),
            length: input.length,
            media_type: media_type.into(),
            license: input.license.clone(),
        };
        descriptor
            .validate()
            .map_err(|msg| BuildFailure::file(path.clone(), msg))?;
        manifest.files.insert(path.clone(), descriptor);
        blobs
            .entry(input.content.clone())
            .or_insert_with(|| data.clone());
    }
    Ok((manifest, blobs))
}

fn resolve_component_dependencies(
    loaded: &LoadedProject,
    config: &AppConfiguration,
    assets: &AssetManifest,
    dependencies: &mut BTreeMap<BuildPath, BTreeSet<BuildPath>>,
) -> Result<(), BuildFailure> {
    let mut sources = BTreeMap::new();
    for (path, file) in &loaded.graph.files {
        if file.role == InputRole::Component {
            let text = std::str::from_utf8(&loaded.bytes[path])
                .map_err(|error| BuildFailure::file(path.clone(), error.to_string()))?;
            sources.insert(path.clone(), text.to_owned());
        }
    }
    match config.language {
        Language::Tsx => {
            let graph = meari::parse_module_graph(&loaded.graph.entry, &sources)
                .map_err(|error| BuildFailure::source(error.file, error.diagnostic))?;
            for (path, module) in &graph.modules {
                let deps = dependencies.entry(path.clone()).or_default();
                for import in module.imports.values() {
                    deps.insert(import.target.module.clone());
                }
                collect_markup_asset_deps(path, &module.component.root, assets, deps)?;
            }
        }
        Language::Rust => {
            let source = sources
                .get(&loaded.graph.entry)
                .ok_or("component entry missing")?;
            let component = meari::parse(source, Language::Rust)
                .map_err(|error| BuildFailure::source(loaded.graph.entry.clone(), error))?;
            let deps = dependencies.entry(loaded.graph.entry.clone()).or_default();
            collect_markup_asset_deps(&loaded.graph.entry, &component.root, assets, deps)?;
        }
    }
    Ok(())
}

fn collect_markup_asset_deps(
    file: &BuildPath,
    node: &Node,
    assets: &AssetManifest,
    deps: &mut BTreeSet<BuildPath>,
) -> Result<(), BuildFailure> {
    if let NodeKind::Text(Value::Repeat(repeat)) = &node.kind {
        collect_markup_asset_deps(file, &repeat.template, assets, deps)?;
    }
    if let NodeKind::Element {
        tag,
        attributes,
        children,
    } = &node.kind
    {
        if tag.starts_with(|ch: char| ch.is_ascii_lowercase()) {
            for attr in attributes {
                if matches!(attr.name.as_str(), "src" | "poster")
                    && let Value::String(url) = &attr.value
                    && let Some(resolved) = resolve_local_ref(file, url, assets)
                {
                    deps.insert(resolved);
                }
            }
        }
        for child in children {
            collect_markup_asset_deps(file, child, assets, deps)?;
        }
    }
    Ok(())
}

fn resolve_stylesheet_dependencies(
    loaded: &LoadedProject,
    entry_style: &BuildPath,
    project: &StylesheetProject,
    assets: &AssetManifest,
    dependencies: &mut BTreeMap<BuildPath, BTreeSet<BuildPath>>,
) -> Result<(), BuildFailure> {
    if !loaded.graph.files.contains_key(entry_style) {
        return Err(BuildFailure::file(
            entry_style.clone(),
            "configured stylesheet entry is missing from project graph".into(),
        ));
    }
    let rewritten = stylesheet_assets::rewrite(project, assets).map_err(|err| {
        match BuildPath::try_from(err.file.clone()) {
            Ok(path) => BuildFailure::source(path, err.diagnostic),
            Err(_) => BuildFailure::from(err.to_string()),
        }
    })?;
    for reference in &rewritten.references {
        dependencies
            .entry(reference.file.clone())
            .or_default()
            .insert(reference.source.clone());
    }
    for (file_str, css) in &project.files {
        let file = BuildPath::try_from(file_str.clone())?;
        let deps = dependencies.entry(file.clone()).or_default();
        for imported in scan_css_imports(&file, css, project.mode)? {
            if !loaded.graph.files.contains_key(&imported) {
                return Err(BuildFailure::file(
                    imported,
                    format!("stylesheet imported by {} is not declared", file.as_str()),
                ));
            }
            deps.insert(imported);
        }
    }
    Ok(())
}

fn scan_css_imports(
    file: &BuildPath,
    css: &str,
    mode: StylesheetMode,
) -> Result<Vec<BuildPath>, BuildFailure> {
    let mut found = Vec::new();
    let stripped = strip_css_comments(css);
    for line in stripped.split(';') {
        let trimmed = line.trim_start();
        let rest = if let Some(after) = trimmed.strip_prefix("@import") {
            after
        } else if let Some(after) = trimmed.strip_prefix("@reference") {
            after
        } else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) && !rest.starts_with(['"', '\'']) {
            continue;
        }
        let target = extract_import_target(rest.trim_start()).ok_or_else(|| {
            BuildFailure::file(
                file.clone(),
                "CSS @import requires a string or url()".into(),
            )
        })?;
        if mode == StylesheetMode::Tailwind
            && matches!(
                target.as_str(),
                "tailwindcss"
                    | "tailwindcss/index.css"
                    | "tailwindcss/theme.css"
                    | "tailwindcss/preflight.css"
                    | "tailwindcss/utilities.css"
            )
        {
            continue;
        }
        let resolved = resolve_relative_path(file, &target)
            .map_err(|msg| BuildFailure::file(file.clone(), msg))?;
        found.push(resolved);
    }
    Ok(found)
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn extract_import_target(input: &str) -> Option<String> {
    let inner = if let Some(after_url) = input.strip_prefix("url(") {
        let end = after_url.find(')')?;
        after_url[..end].trim()
    } else {
        input
    };
    let quote = inner
        .chars()
        .next()
        .filter(|ch| *ch == '"' || *ch == '\'')?;
    let tail = &inner[quote.len_utf8()..];
    let close = tail.find(quote)?;
    Some(tail[..close].to_owned())
}

fn resolve_local_ref(file: &BuildPath, url: &str, assets: &AssetManifest) -> Option<BuildPath> {
    let resource = url.split('?').next().unwrap_or(url);
    if let Some((source, _)) = assets.files.iter().find(|(_, desc)| {
        desc.output_path()
            .is_ok_and(|out| resource.trim_start_matches('/') == out.as_str())
    }) {
        return Some(source.clone());
    }
    resolve_relative_path(file, resource)
        .ok()
        .filter(|path| assets.files.contains_key(path))
}

fn resolve_relative_path(file: &BuildPath, target: &str) -> Result<BuildPath, String> {
    if target.is_empty()
        || target.contains(['\\', '%', '#', ':'])
        || target.starts_with('/')
        || target.chars().any(char::is_control)
    {
        return Err(format!("non-portable relative path: {target}"));
    }
    let mut parts: Vec<&str> = file.as_str().split('/').collect();
    parts.pop();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts
                    .pop()
                    .ok_or_else(|| format!("relative path escapes root: {target}"))?;
            }
            part => parts.push(part),
        }
    }
    BuildPath::try_from(parts.join("/"))
}

pub(crate) fn asset_media_type(path: &BuildPath) -> Result<&'static str, String> {
    match path
        .as_str()
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("svg") => Ok("image/svg+xml"),
        Some("png") => Ok("image/png"),
        Some("jpg" | "jpeg") => Ok("image/jpeg"),
        Some("webp") => Ok("image/webp"),
        Some("gif") => Ok("image/gif"),
        Some("ttf") => Ok("font/ttf"),
        Some("otf") => Ok("font/otf"),
        Some("woff") => Ok("font/woff"),
        Some("woff2") => Ok("font/woff2"),
        _ => Err("asset extension has no registered media type".into()),
    }
}
