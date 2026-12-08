//! React and component import parsing for TSX modules.
use super::err;
use crate::domain::Diagnostic;
use oxc_ast::ast::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Imports {
    pub(super) components: BTreeSet<String>,
    pub(super) use_id: bool,
    pub(super) use_state: bool,
    pub(super) use_effect: bool,
    pub(super) use_reducer: bool,
    pub(super) use_ref: bool,
    pub(super) create_context: bool,
    pub(super) use_context: bool,
}

impl Imports {
    pub(super) fn parse(
        &mut self,
        import: &ImportDeclaration<'_>,
        local_modules: bool,
    ) -> Result<(), Diagnostic> {
        if import.source.value == "react"
            && import.import_kind == ImportOrExportKind::Type
            && import.phase.is_none()
            && import.with_clause.is_none()
            && import.specifiers.as_ref().is_some_and(|specifiers| {
                specifiers.len() == 1
                    && matches!(
                        &specifiers[0],
                        ImportDeclarationSpecifier::ImportSpecifier(specifier)
                            if matches!(
                                &specifier.imported,
                                ModuleExportName::IdentifierName(name) if name.name == "ReactNode"
                            ) && specifier.local.name == "ReactNode"
                    )
            })
        {
            return Ok(());
        }
        if import.phase.is_some()
            || import.with_clause.is_some()
            || import.import_kind != ImportOrExportKind::Value
        {
            return Err(err(import, "plain source-owned component imports required"));
        }
        let Some(specifiers) = &import.specifiers else {
            return Err(err(import, "side-effect imports unsupported"));
        };
        if specifiers.is_empty() {
            return Err(err(import, "empty imports unsupported"));
        }
        for specifier in specifiers {
            let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier else {
                return Err(err(import, "only named component imports supported"));
            };
            let ModuleExportName::IdentifierName(name) = &specifier.imported else {
                return Err(err(import, "component identifier import required"));
            };
            if import.source.value == "react"
                && specifier.import_kind == ImportOrExportKind::Value
                && name.name == specifier.local.name
            {
                let slot = match name.name.as_str() {
                    "useState" => Some(&mut self.use_state),
                    "useEffect" => Some(&mut self.use_effect),
                    "useReducer" => Some(&mut self.use_reducer),
                    "useId" => Some(&mut self.use_id),
                    "useRef" => Some(&mut self.use_ref),
                    "createContext" => Some(&mut self.create_context),
                    "useContext" => Some(&mut self.use_context),
                    _ => None,
                };
                if let Some(flag) = slot {
                    if *flag {
                        return Err(err(import, "duplicate React hook import"));
                    }
                    *flag = true;
                    continue;
                }
            }
            let module = crate::domain::design::components::module(name.name.as_str());
            if local_modules
                && (import.source.value.starts_with("./") || import.source.value.starts_with("../"))
            {
                if !self.components.insert(specifier.local.name.to_string()) {
                    return Err(err(import, "duplicate local component binding"));
                }
                continue;
            }
            if specifier.import_kind != ImportOrExportKind::Value
                || name.name != specifier.local.name
                || module
                    .is_none_or(|module| import.source.value != format!("@/components/ui/{module}"))
                || !self.components.insert(name.name.to_string())
            {
                return Err(err(
                    import,
                    "unregistered, aliased, type-only or duplicate component import",
                ));
            }
        }
        Ok(())
    }
}
