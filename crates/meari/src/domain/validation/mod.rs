use crate::domain::*;
use std::collections::HashSet;

mod node;

pub(crate) fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && ![
            "type",
            "fn",
            "pub",
            "struct",
            "return",
            "self",
            "Self",
            "true",
            "false",
            "let",
            "const",
            "default",
            "class",
            "new",
            "in",
            "ref",
            "match",
            "async",
            "await",
            "move",
            "use",
            "mod",
            "crate",
            "super",
            "loop",
            "while",
            "for",
            "if",
            "else",
            "impl",
            "trait",
            "enum",
            "dyn",
            "as",
            "break",
            "continue",
            "where",
            "static",
            "unsafe",
            "extern",
            "yield",
            "try",
            "do",
            "var",
            "function",
            "export",
            "import",
            "delete",
            "void",
            "switch",
            "case",
            "throw",
            "catch",
            "finally",
            "with",
            "extends",
            "instanceof",
            "typeof",
            "this",
            "null",
            "mut",
            "gen",
            "abstract",
            "become",
            "box",
            "final",
            "macro",
            "override",
            "priv",
            "unsized",
            "virtual",
            "implements",
            "interface",
            "package",
            "private",
            "protected",
            "public",
            "eval",
            "arguments",
        ]
        .contains(&name)
}

pub fn validate(component: &Component) -> Result<(), Diagnostic> {
    crate::domain::node_slots::validate_tree(&component.root)
        .map_err(|message| Diagnostic::unsupported(component.root.span, message))?;
    let err = |message| Diagnostic::unsupported(component.root.span, message);
    if !matches!(component.root.kind, NodeKind::Element { .. }) {
        return Err(err("element root required"));
    }
    if !identifier(&component.name)
        || !component.name.starts_with(|c: char| c.is_ascii_uppercase())
        || component.name == "Props"
        || (component.client && component.name == "BRIDGE_USE_CLIENT")
    {
        return Err(err(
            "component requires a portable PascalCase identifier other than Props",
        ));
    }
    let mut names = HashSet::new();
    let mut state_names = HashSet::new();
    for binding in &component.states {
        for name in [&binding.name, &binding.setter] {
            if !identifier(name)
                || ["props", "useState", "useId", "Props"].contains(&name.as_str())
                || name == &component.name
                || !state_names.insert(name)
            {
                return Err(Diagnostic::unsupported(
                    binding.span,
                    "invalid or duplicate state binding/setter",
                ));
            }
        }
        if let component_state::StateValue::Structured(expression) = &binding.initial {
            expression.validate_literal()?;
        } else if matches!(binding.initial, component_state::StateValue::Json(_)) {
            // JSON state is admitted only as a dense string list for a keyed `.map`.
            if crate::domain::state_program::string_items(&binding.initial)
                .is_none_or(|items| items.is_empty())
            {
                return Err(Diagnostic::unsupported(
                    binding.span,
                    "JSON state requires a non-empty string array list source",
                ));
            }
        } else {
            crate::domain::state_program::render_value(&binding.initial)
                .map_err(|message| Diagnostic::unsupported(binding.span, message))?;
        }
    }
    let mut hook_names = HashSet::new();
    for binding in &component.refs {
        binding
            .validate()
            .map_err(|message| Diagnostic::unsupported(binding.span, message))?;
        if ["props", "useRef", "useState", "useId", "Props"].contains(&binding.name.as_str())
            || binding.name == component.name
            || state_names.contains(&binding.name)
            || !hook_names.insert(&binding.name)
        {
            return Err(Diagnostic::unsupported(
                binding.span,
                "invalid or colliding ref binding",
            ));
        }
    }
    for consumer in &component.contexts {
        consumer
            .validate()
            .map_err(|message| Diagnostic::unsupported(consumer.span, message))?;
        if ["props", "useContext", "useState", "useId", "Props"]
            .contains(&consumer.binding.as_str())
            || consumer.binding == component.name
            || state_names.contains(&consumer.binding)
            || !hook_names.insert(&consumer.binding)
        {
            return Err(Diagnostic::unsupported(
                consumer.span,
                "invalid or colliding context consumer binding",
            ));
        }
    }
    for reducer in &component.reducers {
        reducer.validate()?;
        for name in [&reducer.name, &reducer.dispatch] {
            if ["props", "useReducer", "useState", "useId", "Props"].contains(&name.as_str())
                || name == &component.name
                || state_names.contains(name)
                || !hook_names.insert(name)
            {
                return Err(Diagnostic::unsupported(
                    reducer.span,
                    "invalid or colliding reducer binding",
                ));
            }
        }
    }
    let ids = crate::domain::hooks::ids(&component.root);
    let has_other_hooks = !component.states.is_empty()
        || !component.refs.is_empty()
        || !component.contexts.is_empty();
    if !component.hook_order.is_empty()
        && component.refs.is_empty()
        && component.contexts.is_empty()
        && (component.states.is_empty() || ids.is_empty())
    {
        return Err(err(
            "explicit hook order is reserved for mixed ID/state layouts",
        ));
    }
    if !component.hook_order.is_empty() || (has_other_hooks && !ids.is_empty()) {
        let mut ordered_ids = std::collections::BTreeSet::new();
        let mut ordered_states = Vec::new();
        let mut ordered_refs = Vec::new();
        let mut ordered_contexts = Vec::new();
        for hook in &component.hook_order {
            match hook {
                crate::domain::hooks::HookSlot::Id(name) => {
                    if !ordered_ids.insert(name.clone()) {
                        return Err(err("duplicate ID hook slot"));
                    }
                }
                crate::domain::hooks::HookSlot::State(name) => ordered_states.push(name),
                crate::domain::hooks::HookSlot::Ref(name) => ordered_refs.push(name),
                crate::domain::hooks::HookSlot::Context(name) => ordered_contexts.push(name),
            }
        }
        let expected_states: Vec<_> = component.states.iter().map(|s| &s.name).collect();
        let expected_refs: Vec<_> = component.refs.iter().map(|r| &r.name).collect();
        let expected_contexts: Vec<_> = component.contexts.iter().map(|c| &c.binding).collect();
        if ordered_ids != ids
            || ordered_states != expected_states
            || ordered_refs != expected_refs
            || ordered_contexts != expected_contexts
        {
            return Err(err(
                "hook order must cover each ID and state declaration exactly once",
            ));
        }
    }
    for name in crate::domain::hooks::ids(&component.root) {
        if !identifier(&name)
            || ["props", "useId", "Props"].contains(&name.as_str())
            || name == component.name
            || state_names.contains(&name)
            || hook_names.contains(&name)
            || crate::domain::design::components::module(&name).is_some()
        {
            return Err(err("invalid or shadowing useId binding"));
        }
    }
    for prop in &component.props {
        prop.kind
            .validate()
            .map_err(|message| Diagnostic::unsupported(component.root.span, message))?;
        if !identifier(&prop.name) || !names.insert(&prop.name) {
            return Err(err("invalid or duplicate prop"));
        }
    }
    node::validate_node(&component.root, component)
}
