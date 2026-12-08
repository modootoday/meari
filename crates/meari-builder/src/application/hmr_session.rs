//! Project-level two-host HMR compiler and synchronized revision driver.
use super::{
    graph_resolver::{self, BundleManifest},
    project::{AppConfiguration, ProjectRequest},
};
use crate::infrastructure::{
    compiler,
    hmr_transport::{NativeInteractiveHmrHost, WebProtocolHmrHost},
};
use meari::{
    application::{
        Language,
        app_bundle::{AppBuildStamp, ApplicationDefinition},
        assets::VerifiedAssets,
        builder::*,
        hmr::{
            HmrRevisionSource, HostRevisionPayload, SynchronizedCommitReceipt,
            SynchronizedCssSwapReceipt, SynchronizedHmrSession,
        },
        module_app_bundle::ModuleApplicationDefinition,
    },
    domain::{
        build::*,
        design::stylesheet::{StylesheetMode, StylesheetProject},
    },
};
use meari_native::infrastructure::stylesheet_assets;
use std::collections::BTreeMap;

/// Compiled Native + Web HMR payloads produced from a project without invoking Cargo/Trunk binaries.
pub struct PreparedProjectRevision {
    pub native_payload: HostRevisionPayload,
    pub web_payload: HostRevisionPayload,
    pub compiled_css: String,
    pub verified_assets: Option<VerifiedAssets>,
    pub bundle_manifest: BundleManifest,
}

/// Compile project TSX/Rust, CSS/Tailwind, and declared assets into synchronized Native + Web payloads.
pub fn prepare_project_revision(
    request: &ProjectRequest,
    inputs: &dyn BuildInputs,
    session: ContentHash,
    generation: u64,
    native_triple: &str,
) -> Result<PreparedProjectRevision, BuildFailure> {
    if generation == 0 {
        return Err("HMR generation must be positive".into());
    }
    let resolved = graph_resolver::resolve_project_graph(request, inputs)?;
    let graph_hash = resolved.loaded.graph.fingerprint()?;
    let config = &resolved.config;

    let (native_source, web_source, bound_for_css) = compile_sources(
        &resolved.loaded.graph,
        &resolved.loaded.bytes,
        config,
        &resolved.asset_manifest,
        &session,
        generation,
        &graph_hash,
        native_triple,
    )?;

    let rewritten =
        stylesheet_assets::rewrite(&resolved.stylesheet_project, &resolved.asset_manifest)
            .map_err(|err| match BuildPath::try_from(err.file.clone()) {
                Ok(path) => BuildFailure::source(path, err.diagnostic),
                Err(_) => BuildFailure::from(err.to_string()),
            })?;
    let compiled_css = compile_css(&rewritten.project, &bound_for_css, config)?;
    let bundle_manifest = resolved.bundle_manifest(&compiled_css)?;
    let asset_manifest_hash = bundle_manifest.asset_manifest_hash.clone();

    let native_payload = HostRevisionPayload::new(
        native_source,
        compiled_css.clone(),
        asset_manifest_hash.clone(),
    )?;
    let web_payload =
        HostRevisionPayload::new(web_source, compiled_css.clone(), asset_manifest_hash)?;

    Ok(PreparedProjectRevision {
        native_payload,
        web_payload,
        compiled_css,
        verified_assets: resolved.verified_assets,
        bundle_manifest,
    })
}

/// Compile only the project stylesheet & asset references for zero-remount CSS hot-swap.
pub fn compile_project_css(
    request: &ProjectRequest,
    inputs: &dyn BuildInputs,
) -> Result<(String, BundleManifest), BuildFailure> {
    let resolved = graph_resolver::resolve_project_graph(request, inputs)?;
    let rewritten =
        stylesheet_assets::rewrite(&resolved.stylesheet_project, &resolved.asset_manifest)
            .map_err(|err| match BuildPath::try_from(err.file.clone()) {
                Ok(path) => BuildFailure::source(path, err.diagnostic),
                Err(_) => BuildFailure::from(err.to_string()),
            })?;
    let component = parse_entry_component(
        &resolved.loaded.graph,
        &resolved.loaded.bytes,
        &resolved.config,
    )?;
    let css = compile_css(&rewritten.project, &component, &resolved.config)?;
    let manifest = resolved.bundle_manifest(&css)?;
    Ok((css, manifest))
}

/// End-to-end two-host HMR driver owning synchronized session + Native & Web host adapters.
pub struct TwoHostHmrDriver {
    session_id: ContentHash,
    native_triple: String,
    hmr: SynchronizedHmrSession,
    pub native: NativeInteractiveHmrHost,
    pub web: WebProtocolHmrHost,
}

impl TwoHostHmrDriver {
    pub fn mount_project(
        request: &ProjectRequest,
        inputs: &dyn BuildInputs,
        session_id: ContentHash,
        native_triple: impl Into<String>,
    ) -> Result<Self, BuildFailure> {
        let native_triple = native_triple.into();
        let initial =
            prepare_project_revision(request, inputs, session_id.clone(), 1, &native_triple)?;
        let native = match (&initial.native_payload.source, initial.verified_assets) {
            (HmrRevisionSource::Single(app), None) => {
                NativeInteractiveHmrHost::new_single(app, &initial.compiled_css)?
            }
            (HmrRevisionSource::Single(app), Some(assets)) => {
                NativeInteractiveHmrHost::new_single_with_assets(
                    app,
                    &initial.compiled_css,
                    assets,
                )?
            }
            (HmrRevisionSource::Modules(modules), assets) => {
                NativeInteractiveHmrHost::new_modules(modules, &initial.compiled_css, assets)?
            }
        };
        let web = WebProtocolHmrHost::new(initial.web_payload.source, &initial.compiled_css)?;
        let hmr = SynchronizedHmrSession::new(1, initial.compiled_css)?;
        Ok(Self {
            session_id,
            native_triple,
            hmr,
            native,
            web,
        })
    }

    pub fn published_generation(&self) -> u64 {
        self.hmr.published_generation()
    }

    pub fn css_revision(&self) -> u64 {
        self.hmr.css_revision()
    }

    pub fn session(&self) -> &SynchronizedHmrSession {
        &self.hmr
    }

    /// Stage, commit, and verify dual-host frame ACKs for an updated project revision.
    pub fn update_project(
        &mut self,
        request: &ProjectRequest,
        inputs: &dyn BuildInputs,
    ) -> Result<SynchronizedCommitReceipt, BuildFailure> {
        let next_generation = self
            .hmr
            .high_water_generation()
            .checked_add(1)
            .ok_or("HMR generation exhausted")?;
        let prepared = prepare_project_revision(
            request,
            inputs,
            self.session_id.clone(),
            next_generation,
            &self.native_triple,
        )?;
        self.hmr
            .publish_revision(
                &mut self.native,
                &mut self.web,
                &prepared.native_payload,
                &prepared.web_payload,
            )
            .map_err(Into::into)
    }

    /// Hot-swap CSS across Native and Web without remounting components or losing state.
    pub fn hot_swap_project_css(
        &mut self,
        request: &ProjectRequest,
        inputs: &dyn BuildInputs,
    ) -> Result<SynchronizedCssSwapReceipt, BuildFailure> {
        let (css, _) = compile_project_css(request, inputs)?;
        self.hmr
            .hot_swap_css(&mut self.native, &mut self.web, &css)
            .map_err(Into::into)
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_sources(
    graph: &BuildGraph,
    bytes: &BTreeMap<BuildPath, Vec<u8>>,
    config: &AppConfiguration,
    assets: &meari::domain::assets::AssetManifest,
    session: &ContentHash,
    generation: u64,
    graph_hash: &ContentHash,
    native_triple: &str,
) -> Result<
    (
        HmrRevisionSource,
        HmrRevisionSource,
        meari::domain::Component,
    ),
    BuildFailure,
> {
    let mut sources = BTreeMap::new();
    for (path, file) in &graph.files {
        if file.role == InputRole::Component {
            let text = std::str::from_utf8(&bytes[path])
                .map_err(|error| BuildFailure::file(path.clone(), error.to_string()))?;
            sources.insert(path.clone(), text.to_owned());
        }
    }
    let make_stamp = |kind: TargetKind, triple: &str| AppBuildStamp {
        session: session.clone(),
        generation,
        graph_hash: graph_hash.clone(),
        target: BuildTarget {
            kind,
            triple: triple.to_owned(),
        },
    };
    let native_stamp = make_stamp(TargetKind::Native, native_triple);
    let web_stamp = make_stamp(TargetKind::Web, "wasm32-unknown-unknown");

    let (native_source, web_source, bound_for_css) = match config.language {
        Language::Tsx => {
            let mut module_graph = meari::parse_module_graph(&graph.entry, &sources)
                .map_err(|error| BuildFailure::source(error.file, error.diagnostic))?;
            for (file, module) in &mut module_graph.modules {
                compiler::rewrite_node_asset_urls(&mut module.component.root, file, assets)?;
            }
            let entry_component = module_graph
                .definition(&module_graph.entry)?
                .component
                .clone();
            let native_app = ApplicationDefinition {
                component: entry_component.clone(),
                props: config.props.clone(),
                title: config.title.clone(),
                native_viewport: config.native_viewport.clone(),
                stamp: native_stamp,
            };
            let mut web_app = native_app.clone();
            web_app.stamp = web_stamp;

            let is_multi_module = module_graph.modules.len() > 1
                || module_graph.modules.values().any(|m| !m.imports.is_empty());
            if is_multi_module {
                let native_mods = ModuleApplicationDefinition {
                    schema_version: 1,
                    application: native_app,
                    modules: module_graph.clone(),
                };
                let web_mods = ModuleApplicationDefinition {
                    schema_version: 1,
                    application: web_app,
                    modules: module_graph,
                };
                native_mods.validate()?;
                web_mods.validate()?;
                let projected = native_mods
                    .program("hmr-css-preflight".into(), 1)?
                    .project()
                    .map_err(|e| BuildFailure::source(e.file, e.diagnostic))?
                    .component
                    .clone();
                (
                    HmrRevisionSource::Modules(native_mods),
                    HmrRevisionSource::Modules(web_mods),
                    projected,
                )
            } else {
                native_app.validate()?;
                web_app.validate()?;
                let bound = native_app.bound_component()?;
                (
                    HmrRevisionSource::Single(native_app),
                    HmrRevisionSource::Single(web_app),
                    bound,
                )
            }
        }
        Language::Rust => {
            let mut component = meari::parse(&sources[&graph.entry], Language::Rust)
                .map_err(|error| BuildFailure::source(graph.entry.clone(), error))?;
            compiler::rewrite_node_asset_urls(&mut component.root, &graph.entry, assets)?;
            let native_app = ApplicationDefinition {
                component,
                props: config.props.clone(),
                title: config.title.clone(),
                native_viewport: config.native_viewport.clone(),
                stamp: native_stamp,
            };
            let mut web_app = native_app.clone();
            web_app.stamp = web_stamp;
            native_app.validate()?;
            web_app.validate()?;
            let bound = native_app.bound_component()?;
            (
                HmrRevisionSource::Single(native_app),
                HmrRevisionSource::Single(web_app),
                bound,
            )
        }
    };
    Ok((native_source, web_source, bound_for_css))
}

fn parse_entry_component(
    graph: &BuildGraph,
    bytes: &BTreeMap<BuildPath, Vec<u8>>,
    config: &AppConfiguration,
) -> Result<meari::domain::Component, BuildFailure> {
    let mut sources = BTreeMap::new();
    for (path, file) in &graph.files {
        if file.role == InputRole::Component {
            let text = std::str::from_utf8(&bytes[path])
                .map_err(|error| BuildFailure::file(path.clone(), error.to_string()))?;
            sources.insert(path.clone(), text.to_owned());
        }
    }
    match config.language {
        Language::Tsx => {
            let module_graph = meari::parse_module_graph(&graph.entry, &sources)
                .map_err(|error| BuildFailure::source(error.file, error.diagnostic))?;
            let program = meari::application::source_modules::ModuleProgram::mount(
                module_graph,
                config.props.clone(),
                "hmr-css-compile".into(),
                1,
            )
            .map_err(|e| BuildFailure::source(e.file, e.diagnostic))?;
            Ok(program
                .project()
                .map_err(|e| BuildFailure::source(e.file, e.diagnostic))?
                .component
                .clone())
        }
        Language::Rust => {
            let source = sources.get(&graph.entry).ok_or("component entry missing")?;
            let component = meari::parse(source, Language::Rust)
                .map_err(|error| BuildFailure::source(graph.entry.clone(), error))?;
            meari::application::binding::bind(&component, &config.props).map_err(Into::into)
        }
    }
}

fn compile_css(
    project: &StylesheetProject,
    bound_component: &meari::domain::Component,
    config: &AppConfiguration,
) -> Result<String, BuildFailure> {
    match project.mode {
        StylesheetMode::Css => meari_native::application::stylesheet_project(
            bound_component,
            project,
            &config.theme,
            &meari_native::infrastructure::stylesheet::DirectCssCompiler,
        )
        .map(|compiled| compiled.css)
        .map_err(|msg| BuildFailure::file(config.stylesheet.entry.clone(), msg)),
        StylesheetMode::Tailwind => Err(BuildFailure::file(
            config.stylesheet.entry.clone(),
            "in-memory CSS HMR requires CSS mode or an explicit Tailwind tool path".into(),
        )),
    }
}
