//! Test hosts for `studio_hooks_css_hmr_e2e` (`MultiWindowPort` + Native/Web `HmrHostPort`).
use meari::{
    application::{
        app_bundle::{AppBuildStamp, ApplicationDefinition},
        dom,
        hmr::{
            HmrHostPort, HmrRevisionSource, HmrRollbackToken, HostFrameAck, HostRevisionPayload,
            NativeFrameAck, Target, WebFrameAck,
        },
        state_program::{ReloadPolicy, StateProgram},
    },
    domain::build::ContentHash,
};
use meari_native::infrastructure::{
    CommittedApplicationReplacement, PreparedApplicationReplacement, document::InteractiveDocument,
};
use meari_platform::{
    MultiWindowEvent, MultiWindowPort, PlatformPortError, SecondaryWindowDescriptor,
    WindowOwnership,
};
use std::collections::{BTreeMap, VecDeque};

pub struct StudioWindows {
    next_id: u64,
    windows: BTreeMap<u64, WindowOwnership>,
    pub events: VecDeque<MultiWindowEvent>,
}

impl StudioWindows {
    pub fn new(root_id: u64) -> Self {
        Self {
            next_id: root_id + 1,
            windows: BTreeMap::from([(root_id, WindowOwnership::Root)]),
            events: VecDeque::new(),
        }
    }
}

impl MultiWindowPort for StudioWindows {
    fn create_window(
        &mut self,
        desc: &SecondaryWindowDescriptor,
    ) -> Result<u64, PlatformPortError> {
        let id = self.next_id;
        self.next_id += 1;
        self.windows.insert(id, desc.ownership);
        self.events
            .push_back(MultiWindowEvent::Opened { window_id: id });
        Ok(id)
    }

    fn focus_window(&mut self, id: u64) -> Result<(), PlatformPortError> {
        self.windows
            .contains_key(&id)
            .then_some(())
            .ok_or_else(|| PlatformPortError::Unavailable("missing".into()))?;
        self.events
            .push_back(MultiWindowEvent::Focused { window_id: id });
        Ok(())
    }

    fn close_window(&mut self, id: u64) -> Result<(), PlatformPortError> {
        let children: Vec<u64> = self
            .windows
            .iter()
            .filter_map(|(k, v)| (*v == WindowOwnership::OwnedBy(id)).then_some(*k))
            .collect();
        for child in children {
            self.windows.remove(&child);
            self.events
                .push_back(MultiWindowEvent::Closed { window_id: child });
        }
        if self.windows.remove(&id).is_some() {
            self.events
                .push_back(MultiWindowEvent::Closed { window_id: id });
        }
        Ok(())
    }

    fn list_windows(&self) -> Result<Vec<(u64, WindowOwnership)>, PlatformPortError> {
        Ok(self.windows.iter().map(|(k, v)| (*k, *v)).collect())
    }
}

pub struct NativeDocHost {
    pub doc: InteractiveDocument,
    css: String,
    css_hash: ContentHash,
    staged: BTreeMap<u64, (PreparedApplicationReplacement, String, ContentHash)>,
    tokens: BTreeMap<u64, (CommittedApplicationReplacement, String, ContentHash)>,
    next_token: u64,
}

impl NativeDocHost {
    pub fn new(app: &ApplicationDefinition, css: &str) -> Self {
        Self {
            doc: InteractiveDocument::from_application(app, css).unwrap(),
            css: css.into(),
            css_hash: ContentHash::of(css.as_bytes()),
            staged: BTreeMap::new(),
            tokens: BTreeMap::new(),
            next_token: 1,
        }
    }
}

impl HmrHostPort for NativeDocHost {
    fn target(&self) -> Target {
        Target::Native
    }

    fn current_stamp(&self) -> Option<AppBuildStamp> {
        self.doc.application_stamp().cloned()
    }

    fn current_definition_revision(&self) -> u64 {
        self.doc.application_stamp().map_or(0, |s| s.generation)
    }

    fn current_css_hash(&self) -> ContentHash {
        self.css_hash.clone()
    }

    fn stage_revision(&mut self, rev: u64, p: &HostRevisionPayload) -> Result<(), String> {
        let HmrRevisionSource::Single(app) = &p.source else {
            return Err("single".into());
        };
        self.staged.insert(
            rev,
            (
                self.doc.prepare_application_replacement(app.clone())?,
                p.css.clone(),
                p.css_hash.clone(),
            ),
        );
        Ok(())
    }

    fn commit_revision(&mut self, rev: u64) -> Result<HmrRollbackToken, String> {
        let (prep, css, css_hash) = self.staged.remove(&rev).ok_or("staged")?;
        let prev = (
            self.current_stamp().unwrap(),
            self.css.clone(),
            self.css_hash.clone(),
        );
        let committed = self.doc.commit_reversible_application_replacement(prep)?;
        if css_hash != self.css_hash {
            self.doc.replace_stylesheet(&css)?;
            self.css = css;
            self.css_hash = css_hash;
        }
        let id = self.next_token;
        self.next_token += 1;
        self.tokens.insert(id, (committed, prev.1, prev.2.clone()));
        Ok(HmrRollbackToken {
            revision: rev,
            target: Target::Native,
            previous_stamp: prev.0,
            previous_css_hash: prev.2,
            token_id: id,
        })
    }

    fn acknowledge_frame(&mut self, rev: u64) -> Result<HostFrameAck, String> {
        let r = self.doc.render_application_frame()?;
        Ok(HostFrameAck::Native(NativeFrameAck {
            revision: rev,
            stamp: r.stamp,
            definition_revision: r.definition_revision,
            source_schema: r.source_schema,
            frame_hash: r.frame_hash,
            css_hash: self.css_hash.clone(),
            width: r.width,
            height: r.height,
            rgba_bytes: r.rgba_bytes,
        }))
    }

    fn hot_swap_css(
        &mut self,
        rev: u64,
        css: &str,
        hash: &ContentHash,
    ) -> Result<HostFrameAck, String> {
        self.restore_css(css, hash)?;
        self.acknowledge_frame(rev)
    }

    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String> {
        let (committed, css, hash) = self.tokens.remove(&token.token_id).ok_or("token")?;
        self.doc.rollback_application_replacement(committed)?;
        if self.css_hash != hash {
            self.restore_css(&css, &hash)?;
        }
        Ok(())
    }

    fn restore_css(&mut self, css: &str, hash: &ContentHash) -> Result<(), String> {
        self.doc.replace_stylesheet(css)?;
        self.css = css.into();
        self.css_hash = hash.clone();
        Ok(())
    }
}

pub struct WebDocHost {
    app: ApplicationDefinition,
    program: StateProgram,
    css: String,
    css_hash: ContentHash,
    staged: BTreeMap<u64, HostRevisionPayload>,
    tokens: BTreeMap<u64, (ApplicationDefinition, StateProgram, String, ContentHash)>,
    next_token: u64,
    pub fail_ack: Option<String>,
}

impl WebDocHost {
    pub fn new(app: ApplicationDefinition, css: &str) -> Self {
        let program =
            StateProgram::mount(app.component.clone(), "web".into(), app.stamp.generation).unwrap();
        Self {
            app,
            program,
            css: css.into(),
            css_hash: ContentHash::of(css.as_bytes()),
            staged: BTreeMap::new(),
            tokens: BTreeMap::new(),
            next_token: 1,
            fail_ack: None,
        }
    }
}

impl HmrHostPort for WebDocHost {
    fn target(&self) -> Target {
        Target::Web
    }

    fn current_stamp(&self) -> Option<AppBuildStamp> {
        Some(self.app.stamp.clone())
    }

    fn current_definition_revision(&self) -> u64 {
        self.app.stamp.generation
    }

    fn current_css_hash(&self) -> ContentHash {
        self.css_hash.clone()
    }

    fn stage_revision(&mut self, rev: u64, p: &HostRevisionPayload) -> Result<(), String> {
        let HmrRevisionSource::Single(next) = &p.source else {
            return Err("single".into());
        };
        next.validate_successor(&self.app)?;
        self.staged.insert(rev, p.clone());
        Ok(())
    }

    fn commit_revision(&mut self, rev: u64) -> Result<HmrRollbackToken, String> {
        let p = self.staged.remove(&rev).ok_or("staged")?;
        let HmrRevisionSource::Single(next) = p.source else {
            return Err("single".into());
        };
        let prev = (
            self.app.clone(),
            self.program.clone(),
            self.css.clone(),
            self.css_hash.clone(),
        );
        let prep = self
            .program
            .prepare_replacement(next.component.clone(), ReloadPolicy::PreserveCompatible)?;
        self.program.commit_replacement(prep)?;
        self.app = next;
        self.css = p.css;
        self.css_hash = p.css_hash;
        let id = self.next_token;
        self.next_token += 1;
        self.tokens.insert(id, prev.clone());
        Ok(HmrRollbackToken {
            revision: rev,
            target: Target::Web,
            previous_stamp: prev.0.stamp,
            previous_css_hash: prev.3,
            token_id: id,
        })
    }

    fn acknowledge_frame(&mut self, rev: u64) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_ack.take() {
            return Err(err);
        }
        let proj = self.program.project()?;
        let dom_hash = ContentHash::of(format!("{:?}", dom::prepare(&proj.component)?).as_bytes());
        Ok(HostFrameAck::Web(WebFrameAck {
            revision: rev,
            stamp: self.app.stamp.clone(),
            definition_revision: self.app.stamp.generation,
            source_schema: HmrRevisionSource::Single(self.app.clone()).state_schema_hash()?,
            dom_hash,
            css_hash: self.css_hash.clone(),
            mounted_nodes: 1,
        }))
    }

    fn hot_swap_css(
        &mut self,
        rev: u64,
        css: &str,
        hash: &ContentHash,
    ) -> Result<HostFrameAck, String> {
        self.restore_css(css, hash)?;
        self.acknowledge_frame(rev)
    }

    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String> {
        let (prev_app, prev_prog, css, hash) =
            self.tokens.remove(&token.token_id).ok_or("token")?;
        self.program = prev_prog;
        self.app = prev_app;
        self.restore_css(&css, &hash)
    }

    fn restore_css(&mut self, css: &str, hash: &ContentHash) -> Result<(), String> {
        self.css = css.into();
        self.css_hash = hash.clone();
        Ok(())
    }
}
