//! Native `InteractiveDocument` and Web wire-protocol adapters for two-host synchronized HMR.
mod native_host;
mod web_host;

pub use native_host::NativeInteractiveHmrHost;
pub use web_host::WebProtocolHmrHost;

use meari::{
    application::hmr::{HmrRollbackToken, HostRevisionPayload},
    domain::build::ContentHash,
};
use serde::{Deserialize, Serialize};

/// Serialized two-host HMR message envelope exchanged with a browser preview host.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HmrWireMessage {
    Stage {
        revision: u64,
        payload: Box<HostRevisionPayload>,
    },
    Commit {
        revision: u64,
    },
    CssHotSwap {
        revision: u64,
        css: String,
        css_hash: ContentHash,
    },
    AcknowledgeFrame {
        revision: u64,
    },
    Rollback {
        token: HmrRollbackToken,
    },
    RestoreCss {
        css: String,
        css_hash: ContentHash,
    },
}
