//! Real Native `InteractiveDocument` adapter implementing `HmrHostPort`.
use meari::{
    application::{
        app_bundle::{AppBuildStamp, ApplicationDefinition},
        assets::VerifiedAssets,
        hmr::{
            HmrHostPort, HmrRevisionSource, HmrRollbackToken, HostFrameAck, HostRevisionPayload,
            NativeFrameAck, Target,
        },
        module_app_bundle::ModuleApplicationDefinition,
    },
    domain::build::ContentHash,
};
use meari_native::{
    application::Renderer,
    infrastructure::{
        CommittedApplicationReplacement, PreparedApplicationReplacement,
        document::InteractiveDocument,
    },
};
use std::collections::BTreeMap;

enum NativeStaged {
    Single {
        prepared: Box<PreparedApplicationReplacement>,
        css: String,
        css_hash: ContentHash,
    },
    Modules {
        definition: Box<ModuleApplicationDefinition>,
        css: String,
        css_hash: ContentHash,
    },
}

enum NativeRollbackState {
    Single {
        committed: CommittedApplicationReplacement,
        previous_css: String,
        previous_css_hash: ContentHash,
    },
    Modules {
        previous_definition: ModuleApplicationDefinition,
        previous_css: String,
        previous_css_hash: ContentHash,
    },
}

/// Real Native `InteractiveDocument` adapter implementing `HmrHostPort`.
pub struct NativeInteractiveHmrHost {
    document: InteractiveDocument,
    modules: Option<ModuleApplicationDefinition>,
    assets: Option<VerifiedAssets>,
    css: String,
    css_hash: ContentHash,
    staged: BTreeMap<u64, NativeStaged>,
    rollback_tokens: BTreeMap<u64, NativeRollbackState>,
    next_token_id: u64,
    fail_next_ack: Option<String>,
}

impl NativeInteractiveHmrHost {
    pub fn new_single(definition: &ApplicationDefinition, css: &str) -> Result<Self, String> {
        let document = InteractiveDocument::from_application(definition, css)?;
        Ok(Self {
            document,
            modules: None,
            assets: None,
            css: css.to_owned(),
            css_hash: ContentHash::of(css.as_bytes()),
            staged: BTreeMap::new(),
            rollback_tokens: BTreeMap::new(),
            next_token_id: 1,
            fail_next_ack: None,
        })
    }

    pub fn new_single_with_assets(
        definition: &ApplicationDefinition,
        css: &str,
        assets: VerifiedAssets,
    ) -> Result<Self, String> {
        let document =
            InteractiveDocument::from_application_with_assets(definition, css, assets.clone())?;
        Ok(Self {
            document,
            modules: None,
            assets: Some(assets),
            css: css.to_owned(),
            css_hash: ContentHash::of(css.as_bytes()),
            staged: BTreeMap::new(),
            rollback_tokens: BTreeMap::new(),
            next_token_id: 1,
            fail_next_ack: None,
        })
    }

    pub fn new_modules(
        definition: &ModuleApplicationDefinition,
        css: &str,
        assets: Option<VerifiedAssets>,
    ) -> Result<Self, String> {
        let document = match assets.clone() {
            Some(assets) => {
                InteractiveDocument::from_module_application_with_assets(definition, css, assets)?
            }
            None => InteractiveDocument::from_module_application(definition, css)?,
        };
        Ok(Self {
            document,
            modules: Some(definition.clone()),
            assets,
            css: css.to_owned(),
            css_hash: ContentHash::of(css.as_bytes()),
            staged: BTreeMap::new(),
            rollback_tokens: BTreeMap::new(),
            next_token_id: 1,
            fail_next_ack: None,
        })
    }

    pub fn document(&self) -> &InteractiveDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut InteractiveDocument {
        &mut self.document
    }

    pub fn css(&self) -> &str {
        &self.css
    }

    pub fn inject_ack_failure(&mut self, message: impl Into<String>) {
        self.fail_next_ack = Some(message.into());
    }

    fn issue_token_id(&mut self) -> u64 {
        let id = self.next_token_id;
        self.next_token_id = self.next_token_id.saturating_add(1);
        id
    }
}

impl HmrHostPort for NativeInteractiveHmrHost {
    fn target(&self) -> Target {
        Target::Native
    }

    fn current_stamp(&self) -> Option<AppBuildStamp> {
        self.document.application_stamp().cloned()
    }

    fn current_definition_revision(&self) -> u64 {
        if let Some(modules) = &self.modules {
            modules.application.stamp.generation
        } else {
            self.document
                .application_stamp()
                .map_or(0, |stamp| stamp.generation)
        }
    }

    fn current_css_hash(&self) -> ContentHash {
        self.css_hash.clone()
    }

    fn stage_revision(
        &mut self,
        revision: u64,
        payload: &HostRevisionPayload,
    ) -> Result<(), String> {
        payload.source.validate_target(Target::Native)?;
        let staged = match &payload.source {
            HmrRevisionSource::Single(app) => {
                if self.modules.is_some() {
                    return Err("cannot replace module document with single-source revision".into());
                }
                let prepared = self.document.prepare_application_replacement(app.clone())?;
                NativeStaged::Single {
                    prepared: Box::new(prepared),
                    css: payload.css.clone(),
                    css_hash: payload.css_hash.clone(),
                }
            }
            HmrRevisionSource::Modules(modules) => {
                let current = self
                    .modules
                    .as_ref()
                    .ok_or("cannot replace single-source document with module revision")?;
                modules.validate_successor(current)?;
                NativeStaged::Modules {
                    definition: Box::new(modules.clone()),
                    css: payload.css.clone(),
                    css_hash: payload.css_hash.clone(),
                }
            }
        };
        self.staged.insert(revision, staged);
        Ok(())
    }

    fn commit_revision(&mut self, revision: u64) -> Result<HmrRollbackToken, String> {
        let staged = self
            .staged
            .remove(&revision)
            .ok_or("missing staged Native HMR revision")?;
        let previous_stamp = self
            .current_stamp()
            .ok_or("Native document missing baseline build stamp")?;
        let previous_css = self.css.clone();
        let previous_css_hash = self.css_hash.clone();
        let token_id = self.issue_token_id();

        match staged {
            NativeStaged::Single {
                prepared,
                css,
                css_hash,
            } => {
                let committed = self
                    .document
                    .commit_reversible_application_replacement(*prepared)?;
                if css_hash != self.css_hash {
                    if let Err(err) = self.document.replace_stylesheet(&css) {
                        let _ = self.document.rollback_application_replacement(committed);
                        return Err(err);
                    }
                    self.css = css;
                    self.css_hash = css_hash;
                }
                self.rollback_tokens.insert(
                    token_id,
                    NativeRollbackState::Single {
                        committed,
                        previous_css,
                        previous_css_hash: previous_css_hash.clone(),
                    },
                );
            }
            NativeStaged::Modules {
                definition,
                css,
                css_hash,
            } => {
                let previous_definition = self
                    .modules
                    .clone()
                    .ok_or("Native module baseline missing")?;
                let next_doc = match self.assets.clone() {
                    Some(assets) => InteractiveDocument::from_module_application_with_assets(
                        &definition,
                        &css,
                        assets,
                    )?,
                    None => InteractiveDocument::from_module_application(&definition, &css)?,
                };
                self.document = next_doc;
                self.modules = Some(*definition);
                self.css = css;
                self.css_hash = css_hash;
                self.rollback_tokens.insert(
                    token_id,
                    NativeRollbackState::Modules {
                        previous_definition,
                        previous_css,
                        previous_css_hash: previous_css_hash.clone(),
                    },
                );
            }
        }

        Ok(HmrRollbackToken {
            revision,
            target: Target::Native,
            previous_stamp,
            previous_css_hash,
            token_id,
        })
    }

    fn acknowledge_frame(&mut self, revision: u64) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_next_ack.take() {
            return Err(err);
        }
        if let Some(modules) = &self.modules {
            let viewport = self.document.viewport.clone();
            self.document.renderer.layout(&viewport, 0.0)?;
            let pixels = self.document.renderer.rasterize(&viewport)?;
            let schema = modules.state_schema_fingerprint()?;
            return Ok(HostFrameAck::Native(NativeFrameAck {
                revision,
                stamp: modules.application.stamp.clone(),
                definition_revision: modules.application.stamp.generation,
                source_schema: schema,
                frame_hash: ContentHash::of(&pixels),
                css_hash: self.css_hash.clone(),
                width: viewport.width,
                height: viewport.height,
                rgba_bytes: pixels.len(),
            }));
        }
        let receipt = self.document.render_application_frame()?;
        Ok(HostFrameAck::Native(NativeFrameAck {
            revision,
            stamp: receipt.stamp,
            definition_revision: receipt.definition_revision,
            source_schema: receipt.source_schema,
            frame_hash: receipt.frame_hash,
            css_hash: self.css_hash.clone(),
            width: receipt.width,
            height: receipt.height,
            rgba_bytes: receipt.rgba_bytes,
        }))
    }

    fn hot_swap_css(
        &mut self,
        revision: u64,
        css: &str,
        css_hash: &ContentHash,
    ) -> Result<HostFrameAck, String> {
        if ContentHash::of(css.as_bytes()) != *css_hash {
            return Err("CSS hash mismatch during Native hot-swap".into());
        }
        self.document.replace_stylesheet(css)?;
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        self.acknowledge_frame(revision)
    }

    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String> {
        if token.target != Target::Native {
            return Err("foreign rollback token target".into());
        }
        let state = self
            .rollback_tokens
            .remove(&token.token_id)
            .ok_or("unknown or already consumed Native rollback token")?;
        match state {
            NativeRollbackState::Single {
                committed,
                previous_css,
                previous_css_hash,
            } => {
                self.document.rollback_application_replacement(committed)?;
                if self.css_hash != previous_css_hash {
                    self.document.replace_stylesheet(&previous_css)?;
                    self.css = previous_css;
                    self.css_hash = previous_css_hash;
                }
            }
            NativeRollbackState::Modules {
                previous_definition,
                previous_css,
                previous_css_hash,
            } => {
                let restored = match self.assets.clone() {
                    Some(assets) => InteractiveDocument::from_module_application_with_assets(
                        &previous_definition,
                        &previous_css,
                        assets,
                    )?,
                    None => InteractiveDocument::from_module_application(
                        &previous_definition,
                        &previous_css,
                    )?,
                };
                self.document = restored;
                self.modules = Some(previous_definition);
                self.css = previous_css;
                self.css_hash = previous_css_hash;
            }
        }
        Ok(())
    }

    fn restore_css(&mut self, css: &str, css_hash: &ContentHash) -> Result<(), String> {
        if ContentHash::of(css.as_bytes()) != *css_hash {
            return Err("restored CSS hash mismatch".into());
        }
        self.document.replace_stylesheet(css)?;
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        Ok(())
    }
}
