//! Two-host Native + Web synchronized HMR session, frame acknowledgement, CSS hot-swap, and atomic rollback.
use super::app_bundle::{AppBuildStamp, ApplicationDefinition};
use super::hmr::{Artifact, Coordinator, Publication, Target};
use crate::application::module_app_bundle::ModuleApplicationDefinition;
use crate::domain::build::{ContentHash, TargetKind};
use serde::{Deserialize, Serialize};

/// Offscreen or presented Native frame receipt bound to build identity, schema, and CSS hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeFrameAck {
    pub revision: u64,
    pub stamp: AppBuildStamp,
    pub definition_revision: u64,
    pub source_schema: ContentHash,
    pub frame_hash: ContentHash,
    pub css_hash: ContentHash,
    pub width: u32,
    pub height: u32,
    pub rgba_bytes: usize,
}

/// Web DOM + stylesheet receipt bound to build identity, schema, DOM hash, and CSS hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebFrameAck {
    pub revision: u64,
    pub stamp: AppBuildStamp,
    pub definition_revision: u64,
    pub source_schema: ContentHash,
    pub dom_hash: ContentHash,
    pub css_hash: ContentHash,
    pub mounted_nodes: usize,
}

/// Target-tagged frame acknowledgement delivered by either runtime host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum HostFrameAck {
    Native(NativeFrameAck),
    Web(WebFrameAck),
}

impl HostFrameAck {
    pub fn target(&self) -> Target {
        match self {
            Self::Native(_) => Target::Native,
            Self::Web(_) => Target::Web,
        }
    }

    pub fn revision(&self) -> u64 {
        match self {
            Self::Native(ack) => ack.revision,
            Self::Web(ack) => ack.revision,
        }
    }

    pub fn stamp(&self) -> &AppBuildStamp {
        match self {
            Self::Native(ack) => &ack.stamp,
            Self::Web(ack) => &ack.stamp,
        }
    }

    pub fn definition_revision(&self) -> u64 {
        match self {
            Self::Native(ack) => ack.definition_revision,
            Self::Web(ack) => ack.definition_revision,
        }
    }

    pub fn source_schema(&self) -> &ContentHash {
        match self {
            Self::Native(ack) => &ack.source_schema,
            Self::Web(ack) => &ack.source_schema,
        }
    }

    pub fn css_hash(&self) -> &ContentHash {
        match self {
            Self::Native(ack) => &ack.css_hash,
            Self::Web(ack) => &ack.css_hash,
        }
    }
}

/// Opaque per-host rollback token issued on a reversible commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HmrRollbackToken {
    pub revision: u64,
    pub target: Target,
    pub previous_stamp: AppBuildStamp,
    pub previous_css_hash: ContentHash,
    pub token_id: u64,
}

/// Application source payload carried in a staged HMR revision.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HmrRevisionSource {
    Single(ApplicationDefinition),
    Modules(ModuleApplicationDefinition),
}

impl HmrRevisionSource {
    pub fn application(&self) -> &ApplicationDefinition {
        match self {
            Self::Single(app) => app,
            Self::Modules(modules) => &modules.application,
        }
    }

    pub fn validate_target(&self, target: Target) -> Result<(), String> {
        let expected = match target {
            Target::Native => TargetKind::Native,
            Target::Web => TargetKind::Web,
        };
        match self {
            Self::Single(app) => app.validate_target(expected),
            Self::Modules(modules) => {
                modules.validate()?;
                modules.application.validate_target(expected)
            }
        }
    }

    pub fn state_schema_hash(&self) -> Result<ContentHash, String> {
        match self {
            Self::Single(app) => app.source_schema()?.fingerprint(),
            Self::Modules(modules) => modules.state_schema_fingerprint(),
        }
    }
}

/// Complete revision payload staged on a runtime host before commit.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostRevisionPayload {
    pub source: HmrRevisionSource,
    pub css: String,
    pub css_hash: ContentHash,
    pub asset_manifest_hash: Option<ContentHash>,
}

impl HostRevisionPayload {
    pub fn new(
        source: HmrRevisionSource,
        css: String,
        asset_manifest_hash: Option<ContentHash>,
    ) -> Result<Self, String> {
        let css_hash = ContentHash::of(css.as_bytes());
        Ok(Self {
            source,
            css,
            css_hash,
            asset_manifest_hash,
        })
    }

    pub fn artifact(&self) -> Result<Artifact, String> {
        let app = self.source.application();
        let target_label = match app.stamp.target.kind {
            TargetKind::Native => "native",
            TargetKind::Web => "web",
        };
        Ok(Artifact {
            source_hash: app.stamp.graph_hash.as_str().into(),
            artifact_id: format!(
                "{target_label}:{}:{}",
                app.stamp.generation,
                app.stamp.graph_hash.as_str()
            ),
            state_schema: self.source.state_schema_hash()?.as_str().into(),
        })
    }
}

/// Port implemented by Native and Web host adapters for two-host synchronized HMR.
pub trait HmrHostPort {
    fn target(&self) -> Target;
    fn current_stamp(&self) -> Option<AppBuildStamp>;
    fn current_definition_revision(&self) -> u64;
    fn current_css_hash(&self) -> ContentHash;
    fn stage_revision(
        &mut self,
        revision: u64,
        payload: &HostRevisionPayload,
    ) -> Result<(), String>;
    fn commit_revision(&mut self, revision: u64) -> Result<HmrRollbackToken, String>;
    fn acknowledge_frame(&mut self, revision: u64) -> Result<HostFrameAck, String>;
    fn hot_swap_css(
        &mut self,
        revision: u64,
        css: &str,
        css_hash: &ContentHash,
    ) -> Result<HostFrameAck, String>;
    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String>;
    fn restore_css(&mut self, css: &str, css_hash: &ContentHash) -> Result<(), String>;
}

/// Receipt emitted only after both Native and Web hosts commit and acknowledge a revision.
#[derive(Clone, Debug, Serialize)]
pub struct SynchronizedCommitReceipt {
    pub revision: u64,
    pub published_generation: u64,
    pub publication: Publication,
    pub native_ack: NativeFrameAck,
    pub web_ack: WebFrameAck,
}

/// Receipt emitted after both Native and Web hosts hot-swap CSS without remounting components.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SynchronizedCssSwapReceipt {
    pub css_revision: u64,
    pub published_generation: u64,
    pub css_hash: ContentHash,
    pub native_ack: NativeFrameAck,
    pub web_ack: WebFrameAck,
}

/// Coordinates Native + Web HMR staging, CSS hot-swap, dual frame ACKs, and atomic rollback.
pub struct SynchronizedHmrSession {
    coordinator: Coordinator,
    published_generation: u64,
    high_water_generation: u64,
    css_revision: u64,
    last_good_css: String,
    last_good_css_hash: ContentHash,
    last_native_ack: Option<NativeFrameAck>,
    last_web_ack: Option<WebFrameAck>,
    rollback_count: u64,
}

impl SynchronizedHmrSession {
    pub fn new(initial_generation: u64, initial_css: String) -> Result<Self, String> {
        if initial_generation == 0 {
            return Err("synchronized HMR requires a positive initial generation".into());
        }
        let last_good_css_hash = ContentHash::of(initial_css.as_bytes());
        Ok(Self {
            coordinator: Coordinator::default(),
            published_generation: initial_generation,
            high_water_generation: initial_generation,
            css_revision: 0,
            last_good_css: initial_css,
            last_good_css_hash,
            last_native_ack: None,
            last_web_ack: None,
            rollback_count: 0,
        })
    }

    pub fn published_generation(&self) -> u64 {
        self.published_generation
    }

    pub fn high_water_generation(&self) -> u64 {
        self.high_water_generation
    }

    pub fn css_revision(&self) -> u64 {
        self.css_revision
    }

    pub fn last_good_css_hash(&self) -> &ContentHash {
        &self.last_good_css_hash
    }

    pub fn last_native_ack(&self) -> Option<&NativeFrameAck> {
        self.last_native_ack.as_ref()
    }

    pub fn last_web_ack(&self) -> Option<&WebFrameAck> {
        self.last_web_ack.as_ref()
    }

    pub fn rollback_count(&self) -> u64 {
        self.rollback_count
    }

    pub fn last_good(&self) -> Option<&Publication> {
        self.coordinator.last_good()
    }

    /// Stage, commit, and verify dual-host frame ACKs before advancing `published_generation`.
    pub fn publish_revision(
        &mut self,
        native_host: &mut dyn HmrHostPort,
        web_host: &mut dyn HmrHostPort,
        native_payload: &HostRevisionPayload,
        web_payload: &HostRevisionPayload,
    ) -> Result<SynchronizedCommitReceipt, String> {
        if native_host.target() != Target::Native || web_host.target() != Target::Web {
            return Err("synchronized HMR requires distinct Native and Web host ports".into());
        }
        native_payload.source.validate_target(Target::Native)?;
        web_payload.source.validate_target(Target::Web)?;
        let native_app = native_payload.source.application();
        let web_app = web_payload.source.application();
        if native_app.stamp.session != web_app.stamp.session
            || native_app.stamp.generation != web_app.stamp.generation
            || native_app.stamp.graph_hash != web_app.stamp.graph_hash
        {
            return Err(
                "Native and Web revisions must share session, generation, and graph".into(),
            );
        }
        if native_payload.css_hash != ContentHash::of(native_payload.css.as_bytes())
            || web_payload.css_hash != ContentHash::of(web_payload.css.as_bytes())
            || native_payload.css_hash != web_payload.css_hash
            || native_payload.asset_manifest_hash != web_payload.asset_manifest_hash
        {
            return Err("Native and Web CSS/asset manifests must match".into());
        }
        let target_generation = native_app.stamp.generation;
        if target_generation <= self.high_water_generation {
            return Err(format!(
                "HMR generation {target_generation} is not newer than high-water generation {}",
                self.high_water_generation
            ));
        }

        let revision = self
            .coordinator
            .request(native_app.stamp.graph_hash.as_str().into())?;
        let native_artifact = native_payload.artifact()?;
        let web_artifact = web_payload.artifact()?;
        if let Err(err) = self
            .coordinator
            .prepare(revision, Target::Native, native_artifact)
            .and_then(|()| {
                self.coordinator
                    .prepare(revision, Target::Web, web_artifact)
            })
            .and_then(|()| native_host.stage_revision(revision, native_payload))
            .and_then(|()| web_host.stage_revision(revision, web_payload))
        {
            let _ = self.coordinator.fail(revision);
            return Err(err);
        }

        let publication = self.coordinator.publish(revision)?;
        self.high_water_generation = self.high_water_generation.max(target_generation);
        let native_token = match native_host.commit_revision(revision) {
            Ok(token) => token,
            Err(err) => {
                let _ = self.coordinator.fail(revision);
                let _ = self
                    .coordinator
                    .acknowledge_rollback(revision, Target::Native);
                let _ = self.coordinator.acknowledge_rollback(revision, Target::Web);
                self.rollback_count += 1;
                return Err(format!("Native commit failed before Web commit: {err}"));
            }
        };
        let web_token = match web_host.commit_revision(revision) {
            Ok(token) => token,
            Err(err) => {
                let rollback_err = native_host.rollback(native_token);
                let _ = self.coordinator.fail(revision);
                let _ = self
                    .coordinator
                    .acknowledge_rollback(revision, Target::Native);
                let _ = self.coordinator.acknowledge_rollback(revision, Target::Web);
                self.rollback_count += 1;
                return Err(match rollback_err {
                    Ok(()) => format!("Web commit failed; Native rolled back atomically: {err}"),
                    Err(rb) => format!("Web commit failed ({err}); Native rollback failed ({rb})"),
                });
            }
        };

        let ack_result = (|| -> Result<(NativeFrameAck, WebFrameAck), String> {
            let native_ack = match native_host.acknowledge_frame(revision)? {
                HostFrameAck::Native(ack) => ack,
                HostFrameAck::Web(_) => {
                    return Err("Native host returned a Web frame acknowledgement".into());
                }
            };
            let web_ack = match web_host.acknowledge_frame(revision)? {
                HostFrameAck::Web(ack) => ack,
                HostFrameAck::Native(_) => {
                    return Err("Web host returned a Native frame acknowledgement".into());
                }
            };
            validate_native_ack(revision, native_payload, &native_ack)?;
            validate_web_ack(revision, web_payload, &web_ack)?;
            if native_ack.source_schema != web_ack.source_schema {
                return Err("Native and Web frame acknowledgements disagree on schema".into());
            }
            Ok((native_ack, web_ack))
        })();

        match ack_result {
            Ok((native_ack, web_ack)) => {
                let first_ack = self.coordinator.acknowledge(revision, Target::Native)?;
                if first_ack {
                    return Err("Native ACK unexpectedly completed before Web ACK".into());
                }
                let both_acked = self.coordinator.acknowledge(revision, Target::Web)?;
                if !both_acked {
                    return Err("dual-host ACK barrier did not complete".into());
                }
                self.published_generation = target_generation;
                self.last_good_css = native_payload.css.clone();
                self.last_good_css_hash = native_payload.css_hash.clone();
                self.last_native_ack = Some(native_ack.clone());
                self.last_web_ack = Some(web_ack.clone());
                Ok(SynchronizedCommitReceipt {
                    revision,
                    published_generation: self.published_generation,
                    publication,
                    native_ack,
                    web_ack,
                })
            }
            Err(err) => self.rollback_both(
                revision,
                native_host,
                web_host,
                native_token,
                web_token,
                err,
            ),
        }
    }

    /// Hot-swap CSS across Native and Web without full component remount or state loss.
    pub fn hot_swap_css(
        &mut self,
        native_host: &mut dyn HmrHostPort,
        web_host: &mut dyn HmrHostPort,
        css: &str,
    ) -> Result<SynchronizedCssSwapReceipt, String> {
        if native_host.target() != Target::Native || web_host.target() != Target::Web {
            return Err("CSS hot-swap requires distinct Native and Web host ports".into());
        }
        let css_hash = ContentHash::of(css.as_bytes());
        let next_css_revision = self
            .css_revision
            .checked_add(1)
            .ok_or("CSS HMR revision exhausted")?;
        let native_before_rev = native_host.current_definition_revision();
        let web_before_rev = web_host.current_definition_revision();
        let native_before_stamp = native_host.current_stamp();
        let web_before_stamp = web_host.current_stamp();

        let native_ack = match native_host.hot_swap_css(next_css_revision, css, &css_hash) {
            Ok(HostFrameAck::Native(ack)) => ack,
            Ok(HostFrameAck::Web(_)) => {
                let _ = native_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                return Err("Native host returned invalid CSS ACK kind".into());
            }
            Err(err) => {
                let _ = native_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                return Err(format!("Native CSS hot-swap rejected: {err}"));
            }
        };

        if native_ack.css_hash != css_hash
            || native_host.current_definition_revision() != native_before_rev
            || native_host.current_stamp() != native_before_stamp
        {
            let _ = native_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
            self.rollback_count += 1;
            return Err("Native CSS hot-swap mutated component revision or CSS hash".into());
        }

        let web_ack = match web_host.hot_swap_css(next_css_revision, css, &css_hash) {
            Ok(HostFrameAck::Web(ack))
                if ack.css_hash == css_hash
                    && web_host.current_definition_revision() == web_before_rev
                    && web_host.current_stamp() == web_before_stamp =>
            {
                ack
            }
            Ok(_) => {
                let _ = native_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                let _ = web_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                self.rollback_count += 1;
                return Err("Web CSS hot-swap caused component remount or hash mismatch".into());
            }
            Err(err) => {
                let _ = native_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                let _ = web_host.restore_css(&self.last_good_css, &self.last_good_css_hash);
                self.rollback_count += 1;
                return Err(format!(
                    "Web CSS hot-swap failed; both hosts restored last-good CSS: {err}"
                ));
            }
        };

        self.css_revision = next_css_revision;
        self.last_good_css = css.to_owned();
        self.last_good_css_hash = css_hash.clone();
        self.last_native_ack = Some(native_ack.clone());
        self.last_web_ack = Some(web_ack.clone());
        Ok(SynchronizedCssSwapReceipt {
            css_revision: next_css_revision,
            published_generation: self.published_generation,
            css_hash,
            native_ack,
            web_ack,
        })
    }

    fn rollback_both(
        &mut self,
        revision: u64,
        native_host: &mut dyn HmrHostPort,
        web_host: &mut dyn HmrHostPort,
        native_token: HmrRollbackToken,
        web_token: HmrRollbackToken,
        cause: String,
    ) -> Result<SynchronizedCommitReceipt, String> {
        let _ = self.coordinator.fail(revision)?;
        let native_rb = native_host.rollback(native_token);
        let web_rb = web_host.rollback(web_token);
        if native_rb.is_ok() {
            let _ = self
                .coordinator
                .acknowledge_rollback(revision, Target::Native);
        }
        if web_rb.is_ok() {
            let _ = self.coordinator.acknowledge_rollback(revision, Target::Web);
        }
        self.rollback_count += 1;
        match (native_rb, web_rb) {
            (Ok(()), Ok(())) => Err(format!(
                "HMR frame acknowledgement failed; both hosts rolled back to generation {}: {cause}",
                self.published_generation
            )),
            (n, w) => Err(format!(
                "HMR frame acknowledgement failed ({cause}); rollback errors: native={n:?}, web={w:?}"
            )),
        }
    }
}

fn validate_native_ack(
    revision: u64,
    payload: &HostRevisionPayload,
    ack: &NativeFrameAck,
) -> Result<(), String> {
    let expected = payload.source.application();
    if ack.revision != revision
        || ack.stamp != expected.stamp
        || ack.css_hash != payload.css_hash
        || ack.rgba_bytes == 0
        || ack.width == 0
        || ack.height == 0
    {
        return Err("NativeFrameAck failed revision/stamp/CSS/pixel validation".into());
    }
    Ok(())
}

fn validate_web_ack(
    revision: u64,
    payload: &HostRevisionPayload,
    ack: &WebFrameAck,
) -> Result<(), String> {
    let expected = payload.source.application();
    if ack.revision != revision
        || ack.stamp != expected.stamp
        || ack.css_hash != payload.css_hash
        || ack.mounted_nodes == 0
    {
        return Err("WebFrameAck failed revision/stamp/CSS/DOM validation".into());
    }
    Ok(())
}
