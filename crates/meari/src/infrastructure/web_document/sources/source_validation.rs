//! WebDocument parity source validation admitting typed inputs, forms, and interactive bindings.
use crate::domain::{
    Component, Node, NodeKind, Value, host_callbacks::CallbackSource, node_slots::NodeSlot,
};

pub(in super::super) fn validate(component: &Component, callbacks: bool) -> Result<(), String> {
    fn visit(node: &Node, callbacks: bool) -> Result<(), String> {
        if let NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) = &node.kind {
            for child in nodes {
                visit(child, callbacks)?;
            }
        }
        if let NodeKind::Text(Value::Repeat(repeat)) = &node.kind {
            return visit(&repeat.template, callbacks);
        }
        if let NodeKind::Element {
            attributes,
            children,
            ..
        } = &node.kind
        {
            for attribute in attributes {
                let callback_source = match &attribute.value {
                    Value::Callback(handler) => Some(handler.source),
                    Value::BoundCallback(handler) => Some(handler.source),
                    _ => None,
                };
                if callback_source == Some(CallbackSource::BooleanValue) {
                    return Err(
                        "Web Boolean callbacks require the controlled widget adapter".into(),
                    );
                }
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &attribute.value {
                    for child in nodes {
                        visit(child, callbacks)?;
                    }
                }
                if matches!(
                    attribute.value,
                    Value::Callback(_) | Value::BoundCallback(_)
                ) && !callbacks
                {
                    return Err(
                        "Web host callback events require the scoped callback listener adapter"
                            .into(),
                    );
                }
            }
            for child in children {
                visit(child, callbacks)?;
            }
        }
        Ok(())
    }
    visit(&component.root, callbacks)
}
