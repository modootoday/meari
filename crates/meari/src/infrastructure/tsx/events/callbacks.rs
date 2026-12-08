use super::super::err;
use crate::domain::{Diagnostic, host_callbacks::CallbackSignature};
use oxc_ast::ast::{BindingPattern, TSFunctionType, TSType};

pub(in super::super) fn signature(
    function: &TSFunctionType<'_>,
) -> Result<CallbackSignature, Diagnostic> {
    if function.type_parameters.is_some()
        || function.this_param.is_some()
        || function.params.rest.is_some()
        || !matches!(
            function.return_type.type_annotation,
            TSType::TSVoidKeyword(_)
        )
    {
        return Err(err(
            function,
            "callback requires a plain void-returning signature",
        ));
    }
    if function.params.items.is_empty() {
        return Ok(CallbackSignature::Action);
    }
    let [parameter] = function.params.items.as_slice() else {
        return Err(err(
            function,
            "callback supports zero arguments or one string/boolean argument",
        ));
    };
    if !matches!(&parameter.pattern, BindingPattern::BindingIdentifier(_))
        || parameter.optional
        || parameter.accessibility.is_some()
        || parameter.readonly
        || parameter.r#override
        || parameter.initializer.is_some()
        || !parameter.decorators.is_empty()
        || !parameter
            .type_annotation
            .as_ref()
            .is_some_and(|annotation| {
                matches!(
                    annotation.type_annotation,
                    TSType::TSStringKeyword(_) | TSType::TSBooleanKeyword(_)
                )
            })
    {
        return Err(err(
            parameter,
            "callback requires one required plain string/boolean parameter",
        ));
    }
    Ok(
        if parameter
            .type_annotation
            .as_ref()
            .is_some_and(|annotation| {
                matches!(annotation.type_annotation, TSType::TSBooleanKeyword(_))
            })
        {
            CallbackSignature::Boolean
        } else {
            CallbackSignature::Text
        },
    )
}

pub(in super::super) fn normalize_attribute(
    tag: &str,
    name: &str,
    span: crate::domain::Span,
    mut value: crate::domain::Value,
) -> crate::domain::Value {
    use crate::domain::Value;
    use crate::domain::host_callbacks::{CallbackHandler, CallbackSource};
    let callback_source = match (name, tag) {
        ("onClick", "button" | "Button") => Some(CallbackSource::Action),
        ("onOpenChange", "Dialog" | "AlertDialog") | ("onCheckedChange", "Switch" | "Checkbox") => {
            Some(CallbackSource::BooleanValue)
        }
        ("onValueChange", "RadioGroup") => Some(CallbackSource::SelectionValue),
        ("onValueCommit", "input" | "Input") => Some(CallbackSource::CurrentTargetText),
        _ => None,
    };
    if let (Some(source), Value::Prop(prop)) = (callback_source, &value) {
        value = Value::Callback(CallbackHandler {
            prop: prop.clone(),
            source,
            capture_prop: None,
            capture_path: Vec::new(),
            span,
        });
    }
    if callback_source == Some(CallbackSource::SelectionValue)
        && let Value::Callback(handler) = &mut value
        && handler.source == CallbackSource::BooleanValue
    {
        handler.source = CallbackSource::SelectionValue;
    }
    if name == "onValueCommit"
        && callback_source == Some(CallbackSource::CurrentTargetText)
        && let Value::Callback(handler) = &mut value
        && handler.source == CallbackSource::BooleanValue
    {
        handler.source = CallbackSource::CurrentTargetText;
    }
    value
}
