//! Portable Web-side HMR state host driving protocol verification and wire transcripts.
use super::HmrWireMessage;
use meari::{
    application::{
        app_bundle::AppBuildStamp,
        hmr::{
            HmrHostPort, HmrRevisionSource, HmrRollbackToken, HostFrameAck, HostRevisionPayload,
            Target, WebFrameAck,
        },
    },
    domain::build::ContentHash,
};
use std::collections::BTreeMap;

/// Portable Web-side HMR state host (drives protocol verification, DOM state preservation, and wire transcripts).
pub struct WebProtocolHmrHost {
    source: HmrRevisionSource,
    css: String,
    css_hash: ContentHash,
    definition_revision: u64,
    mounted_nodes: usize,
    staged: BTreeMap<u64, HostRevisionPayload>,
    rollback_tokens: BTreeMap<u64, (HmrRevisionSource, String, ContentHash, u64)>,
    next_token_id: u64,
    wire_log: Vec<HmrWireMessage>,
    fail_next_stage: Option<String>,
    fail_next_commit: Option<String>,
    fail_next_ack: Option<String>,
    fail_next_css_swap: Option<String>,
}

impl WebProtocolHmrHost {
    pub fn new(source: HmrRevisionSource, css: &str) -> Result<Self, String> {
        source.validate_target(Target::Web)?;
        let mounted_nodes = count_nodes(&source.application().component.root);
        Ok(Self {
            source,
            css: css.to_owned(),
            css_hash: ContentHash::of(css.as_bytes()),
            definition_revision: 1,
            mounted_nodes,
            staged: BTreeMap::new(),
            rollback_tokens: BTreeMap::new(),
            next_token_id: 1,
            wire_log: Vec::new(),
            fail_next_stage: None,
            fail_next_commit: None,
            fail_next_ack: None,
            fail_next_css_swap: None,
        })
    }

    pub fn css(&self) -> &str {
        &self.css
    }

    pub fn wire_log(&self) -> &[HmrWireMessage] {
        &self.wire_log
    }

    pub fn inject_stage_failure(&mut self, msg: impl Into<String>) {
        self.fail_next_stage = Some(msg.into());
    }

    pub fn inject_commit_failure(&mut self, msg: impl Into<String>) {
        self.fail_next_commit = Some(msg.into());
    }

    pub fn inject_ack_failure(&mut self, msg: impl Into<String>) {
        self.fail_next_ack = Some(msg.into());
    }

    pub fn inject_css_swap_failure(&mut self, msg: impl Into<String>) {
        self.fail_next_css_swap = Some(msg.into());
    }

    fn compute_dom_hash(&self) -> Result<ContentHash, String> {
        let bytes = serde_json::to_vec(&(
            self.source.application().stamp.clone(),
            &self.source.application().component,
            &self.css_hash,
            self.definition_revision,
        ))
        .map_err(|error| error.to_string())?;
        Ok(ContentHash::of(&bytes))
    }
}

impl HmrHostPort for WebProtocolHmrHost {
    fn target(&self) -> Target {
        Target::Web
    }

    fn current_stamp(&self) -> Option<AppBuildStamp> {
        Some(self.source.application().stamp.clone())
    }

    fn current_definition_revision(&self) -> u64 {
        self.definition_revision
    }

    fn current_css_hash(&self) -> ContentHash {
        self.css_hash.clone()
    }

    fn stage_revision(
        &mut self,
        revision: u64,
        payload: &HostRevisionPayload,
    ) -> Result<(), String> {
        if let Some(err) = self.fail_next_stage.take() {
            return Err(err);
        }
        payload.source.validate_target(Target::Web)?;
        let current_app = self.source.application();
        let next_app = payload.source.application();
        next_app.validate_successor(current_app)?;
        if self.source.state_schema_hash()? != payload.source.state_schema_hash()? {
            return Err("Web hook/props schema changed; remount required".into());
        }
        self.wire_log.push(HmrWireMessage::Stage {
            revision,
            payload: Box::new(payload.clone()),
        });
        self.staged.insert(revision, payload.clone());
        Ok(())
    }

    fn commit_revision(&mut self, revision: u64) -> Result<HmrRollbackToken, String> {
        if let Some(err) = self.fail_next_commit.take() {
            return Err(err);
        }
        let payload = self
            .staged
            .remove(&revision)
            .ok_or("missing staged Web HMR revision")?;
        let token_id = self.next_token_id;
        self.next_token_id = self.next_token_id.saturating_add(1);
        let previous_stamp = self.source.application().stamp.clone();
        let previous_css_hash = self.css_hash.clone();
        self.rollback_tokens.insert(
            token_id,
            (
                self.source.clone(),
                self.css.clone(),
                previous_css_hash.clone(),
                self.definition_revision,
            ),
        );
        self.source = payload.source;
        self.css = payload.css;
        self.css_hash = payload.css_hash;
        self.definition_revision = self
            .definition_revision
            .checked_add(1)
            .ok_or("Web definition revision exhausted")?;
        self.mounted_nodes = count_nodes(&self.source.application().component.root);
        self.wire_log.push(HmrWireMessage::Commit { revision });
        Ok(HmrRollbackToken {
            revision,
            target: Target::Web,
            previous_stamp,
            previous_css_hash,
            token_id,
        })
    }

    fn acknowledge_frame(&mut self, revision: u64) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_next_ack.take() {
            return Err(err);
        }
        self.wire_log
            .push(HmrWireMessage::AcknowledgeFrame { revision });
        Ok(HostFrameAck::Web(WebFrameAck {
            revision,
            stamp: self.source.application().stamp.clone(),
            definition_revision: self.definition_revision,
            source_schema: self.source.state_schema_hash()?,
            dom_hash: self.compute_dom_hash()?,
            css_hash: self.css_hash.clone(),
            mounted_nodes: self.mounted_nodes,
        }))
    }

    fn hot_swap_css(
        &mut self,
        revision: u64,
        css: &str,
        css_hash: &ContentHash,
    ) -> Result<HostFrameAck, String> {
        if let Some(err) = self.fail_next_css_swap.take() {
            return Err(err);
        }
        if ContentHash::of(css.as_bytes()) != *css_hash {
            return Err("Web CSS hash mismatch".into());
        }
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        self.wire_log.push(HmrWireMessage::CssHotSwap {
            revision,
            css: self.css.clone(),
            css_hash: self.css_hash.clone(),
        });
        self.acknowledge_frame(revision)
    }

    fn rollback(&mut self, token: HmrRollbackToken) -> Result<(), String> {
        if token.target != Target::Web {
            return Err("foreign Web rollback token".into());
        }
        let (prev_source, prev_css, prev_css_hash, prev_rev) = self
            .rollback_tokens
            .remove(&token.token_id)
            .ok_or("unknown Web rollback token")?;
        self.source = prev_source;
        self.css = prev_css;
        self.css_hash = prev_css_hash;
        self.definition_revision = prev_rev;
        self.mounted_nodes = count_nodes(&self.source.application().component.root);
        self.wire_log.push(HmrWireMessage::Rollback { token });
        Ok(())
    }

    fn restore_css(&mut self, css: &str, css_hash: &ContentHash) -> Result<(), String> {
        if ContentHash::of(css.as_bytes()) != *css_hash {
            return Err("Web restored CSS hash mismatch".into());
        }
        self.css = css.to_owned();
        self.css_hash = css_hash.clone();
        self.wire_log.push(HmrWireMessage::RestoreCss {
            css: self.css.clone(),
            css_hash: self.css_hash.clone(),
        });
        Ok(())
    }
}

fn count_nodes(node: &meari::domain::Node) -> usize {
    match &node.kind {
        meari::domain::NodeKind::Text(_) => 1,
        meari::domain::NodeKind::Element { children, .. } => {
            1 + children.iter().map(count_nodes).sum::<usize>()
        }
    }
}
