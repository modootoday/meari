//! WASM adapter for persistent browser DOM and shared source-state programs.
mod application_reload;
mod controls;
mod effects;
mod frame;
mod hooks;
mod host_observation;
mod listener;
mod overlays;
mod sources;
mod virtual_list;

use self::controls::{radio_group, range_commit, range_parts};
use self::sources::source_reload;
pub use application_reload::{CommittedApplicationReplacement, PreparedApplicationReplacement};
pub use controls::interactive_events::WebInteractiveEvent;
pub use hooks::WebHookFailure;
pub use overlays::OverlayDismissTrigger;
pub use source_reload::PreparedSourceReplacement;

use crate::{
    application::{
        binding,
        component_state::StateCommit,
        dom,
        hmr::WebFrameAck,
        state_program::{StateProgram, StateProjection},
    },
    domain::{
        Component, Value,
        build::ContentHash,
        input_event::InputStateBinding,
        interaction_events::{InteractiveEventBinding, InteractiveEventKind},
        state::effects::{EffectCleanupKind, EffectNode},
        state_program::StateEvent,
    },
};
use frame::{Frame, error};
use listener::Listener;
use std::fmt::Write;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use wasm_bindgen::JsCast;
use web_sys::Element;

struct Inner {
    range_commit: range_commit::State,
    hook_document: Option<crate::application::hook_document::HookDocument>,
    hook_failure: Option<WebHookFailure>,
    program: StateProgram,
    module_program: Option<crate::application::source_modules::ModuleProgram>,
    callbacks: Option<crate::application::host_callbacks::DocumentCallbacks>,
    frame: Frame,
    events: BTreeMap<String, StateEvent>,
    inputs: BTreeMap<String, InputStateBinding>,
    blur_inputs: BTreeMap<String, InputStateBinding>,
    blur_events: BTreeMap<String, StateEvent>,
    refs: BTreeMap<String, String>,
    contexts: BTreeMap<String, Value>,
    props: BTreeMap<String, Value>,
    effects_def: Vec<EffectNode>,
    effect_scheduler: effects::EffectScheduler,
    overlays: overlays::OverlayManager,
    virtual_lists: BTreeMap<String, virtual_list::VirtualListWindow>,
    virtual_scrolls: BTreeMap<String, u64>,
    interactive_events: BTreeMap<String, Vec<InteractiveEventBinding>>,
    interactive_state_events: BTreeMap<String, Vec<(InteractiveEventKind, StateEvent)>>,
    interactive_listeners: Vec<(u64, controls::interactive_events::WebInteractiveCallback)>,
    next_interactive_listener_id: u64,
    custom_surfaces: BTreeMap<String, u64>,
    shell: Element,
    style_element: Element,
    css_hash: ContentHash,
    closed: bool,
    poisoned: bool,
    last_error: Option<String>,
    scope: String,
    source_schema: crate::domain::source_schema::SourceSchema,
    application: Option<crate::application::app_bundle::ApplicationDefinition>,
    application_generation: u64,
    application_definition_revision: u64,
}

impl Inner {
    pub(super) fn prepare_parity_component(
        &mut self,
        component: &mut Component,
    ) -> Result<(), String> {
        overlays::normalize_declarative_overlays(component)?;
        let lists = virtual_list::lower_virtual_lists(component, &self.virtual_scrolls)?;
        for (id, window) in lists {
            self.virtual_lists.insert(id, window);
        }
        Ok(())
    }

    pub(super) fn run_effects_commit(&mut self) -> Result<(), String> {
        if self.effects_def.is_empty() {
            return Ok(());
        }
        let values = self.program.snapshot()?.values;
        self.effect_scheduler.commit(
            &self.effects_def,
            &self.props,
            &values,
            &self.contexts,
            &self.refs,
        )?;
        Ok(())
    }

    pub(super) fn apply_state_projection(
        &mut self,
        staged: StateProgram,
        mut projection: StateProjection,
    ) -> Result<(), String> {
        self.prepare_parity_component(&mut projection.component)?;
        let plan = dom::prepare(&projection.component)?;
        if let Err((error, poisoned)) = self.frame.patch(plan, &self.shell) {
            self.poisoned = poisoned;
            return Err(error);
        }
        self.program = staged;
        self.events = projection.events;
        self.inputs = projection.inputs;
        self.blur_inputs = projection.blur_inputs;
        self.blur_events = projection.blur_events;
        self.refs = projection.refs;
        self.interactive_events = projection.interactive_events;
        self.interactive_state_events = projection.interactive_state_events;
        controls::form_inputs::sync_controlled_controls(
            &self.frame,
            &self.controlled_input_paths(),
        )?;
        self.run_effects_commit()?;
        self.last_error = None;
        Ok(())
    }

    fn dispatch(&mut self, path: &str) -> Result<bool, String> {
        if self.closed || self.poisoned {
            return Err("Web document is closed or requires recovery".into());
        }
        if let Some(changed) = self.dispatch_radio(path, None)? {
            return Ok(changed);
        }
        let node = self
            .frame
            .nodes
            .get(path)
            .ok_or("Web event path is missing")?;
        let element = node
            .dyn_ref::<Element>()
            .ok_or("Web event target is not an element")?;
        if self.callbacks.as_ref().is_some_and(|callbacks| {
            matches!(
                callbacks.source(path),
                Some(
                    crate::domain::host_callbacks::CallbackSource::Action
                        | crate::domain::host_callbacks::CallbackSource::CapturedText
                )
            )
        }) {
            let element = element.clone();
            self.enqueue_callback(path, &element, None)?;
            return Ok(true);
        }
        if element.matches(":disabled").map_err(error)?
            || element
                .closest("[hidden],[inert],[aria-disabled='true']")
                .map_err(error)?
                .is_some()
        {
            return Ok(false);
        }
        if self.module_program.is_some() {
            return self.dispatch_module_state(path);
        }
        let event = self
            .events
            .get(path)
            .ok_or("Web event handler is missing")?
            .clone();
        let mut staged = self.program.clone();
        let projection = staged.dispatch(&event)?;
        self.apply_state_projection(staged, projection)?;
        Ok(true)
    }
}

/// One owned DOM mount. Dropping it detaches callbacks and removes only its wrapper.
pub struct WebDocument {
    inner: Rc<RefCell<Inner>>,
    listeners: Vec<Listener>,
    host_observer: Option<crate::infrastructure::web_host::observer::BrowserHostObserver>,
    host_responsive: Option<crate::application::responsive::ResponsiveSession>,
    pending_environment: Option<crate::domain::host::HostEnvironment>,
    media_bindings: Option<crate::application::component_state::media::MediaStateBindings>,
}

impl WebDocument {
    /// Issue a same-parent movable slot under the current document lease.
    pub fn movable_node_slot(
        &self,
        key: &str,
        reference: crate::domain::source_modules::ComponentReference,
        props: BTreeMap<String, Value>,
    ) -> Result<Value, String> {
        let inner = self
            .inner
            .try_borrow()
            .map_err(|_| "web document is borrowed")?;
        if inner.closed || inner.poisoned {
            return Err("web document is closed or poisoned".into());
        }
        inner
            .module_program
            .as_ref()
            .ok_or("Web module program missing")?
            .node_slots()
            .movable_component(key, reference, props)
    }

    pub fn node_slot(
        &self,
        key: &str,
        reference: crate::domain::source_modules::ComponentReference,
        props: BTreeMap<String, Value>,
    ) -> Result<Value, String> {
        let inner = self
            .inner
            .try_borrow()
            .map_err(|_| "web document is borrowed")?;
        if inner.closed || inner.poisoned {
            return Err("web document is closed or poisoned".into());
        }
        inner
            .module_program
            .as_ref()
            .ok_or("document has no module graph")?
            .node_slots()
            .component(key, reference, props)
    }

    pub fn mount_application(
        definition: &crate::application::app_bundle::ApplicationDefinition,
        css: &str,
    ) -> Result<Self, String> {
        definition.validate_target(crate::domain::build::TargetKind::Web)?;
        let document = web_sys::window()
            .ok_or("Window unavailable")?
            .document()
            .ok_or("Document unavailable")?;
        let body = document.body().ok_or("Body unavailable")?;
        let mut mounted = Self::mount(
            body.as_ref(),
            &definition.component,
            &definition.props,
            css,
            format!("meari-{}", definition.stamp.graph_hash.as_str()),
            definition.stamp.generation,
        )?;
        mounted.observe_host()?;
        if crate::infrastructure::web_host::snapshot()?.layout.dark {
            let html = document.document_element().ok_or("HTML root unavailable")?;
            let mut classes = html.get_attribute("class").unwrap_or_default();
            if !classes.split_whitespace().any(|class| class == "dark") {
                classes.push_str(" dark");
                html.set_attribute("class", classes.trim()).map_err(error)?;
            }
        }
        document.set_title(&definition.title);
        mounted
            .inner
            .borrow()
            .shell
            .set_attribute("data-meari-graph", definition.stamp.graph_hash.as_str())
            .map_err(error)?;
        mounted
            .inner
            .borrow()
            .shell
            .set_attribute(
                "data-meari-generation",
                &definition.stamp.generation.to_string(),
            )
            .map_err(error)?;
        mounted.inner.borrow_mut().application = Some(definition.clone());
        mounted.inner.borrow_mut().application_generation = definition.stamp.generation;
        mounted.inner.borrow_mut().application_definition_revision = 1;
        Ok(mounted)
    }

    pub fn mount(
        container: &Element,
        source: &Component,
        props: &BTreeMap<String, Value>,
        css: &str,
        document_id: String,
        epoch: u64,
    ) -> Result<Self, String> {
        Self::mount_internal(container, source, props, css, (document_id, epoch), false)
    }

    fn mount_internal(
        container: &Element,
        source: &Component,
        props: &BTreeMap<String, Value>,
        css: &str,
        identity: (String, u64),
        callbacks: bool,
    ) -> Result<Self, String> {
        let (document_id, epoch) = identity;
        sources::source_validation::validate(source, callbacks)?;
        let source_schema = crate::domain::source_schema::SourceSchema::from_component(source)?;
        let effects_def = source.effects.clone();
        let contexts = source
            .contexts
            .iter()
            .map(|ctx| (ctx.binding.clone(), ctx.default_value.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut scope = String::new();
        for byte in format!("{}:{document_id}:{epoch}", document_id.len()).bytes() {
            write!(scope, "{byte:02x}").expect("writing to String");
        }
        let source = binding::bind_with_scope(source, props, Some(&scope))?;
        let program = StateProgram::mount(source, document_id, epoch)?;
        let mut projection = program.project()?;
        let virtual_scrolls = BTreeMap::new();
        overlays::normalize_declarative_overlays(&mut projection.component)?;
        let virtual_lists =
            virtual_list::lower_virtual_lists(&mut projection.component, &virtual_scrolls)?;
        let document = container
            .owner_document()
            .ok_or("Web mount container has no document")?;
        if document
            .query_selector(&format!("[data-meari-scope='{scope}']"))
            .map_err(error)?
            .is_some()
        {
            return Err("Web document scope/epoch is already mounted".into());
        }
        let frame = Frame::build(&document, dom::prepare(&projection.component)?)?;
        let shell = document.create_element("div").map_err(error)?;
        shell
            .set_attribute("data-meari-document", "")
            .map_err(error)?;
        shell
            .set_attribute("data-meari-scope", &scope)
            .map_err(error)?;
        let style = document.create_element("style").map_err(error)?;
        style
            .set_attribute("data-meari-stylesheet", "")
            .map_err(error)?;
        style.set_text_content(Some(css));
        shell.append_child(&style).map_err(error)?;
        shell.append_child(&frame.root).map_err(error)?;
        range_parts::sync_frame(&frame, &shell)?;

        let initial_values = program.snapshot()?.values;
        let mut effect_scheduler = effects::EffectScheduler::default();
        effect_scheduler.mount(
            &effects_def,
            props,
            &initial_values,
            &contexts,
            &projection.refs,
        )?;

        let controlled_paths = projection
            .inputs
            .keys()
            .chain(projection.blur_inputs.keys())
            .cloned()
            .collect();
        controls::form_inputs::sync_controlled_controls(&frame, &controlled_paths)?;

        let inner = Rc::new(RefCell::new(Inner {
            range_commit: Default::default(),
            program,
            module_program: None,
            hook_document: None,
            hook_failure: None,
            callbacks: None,
            frame,
            events: projection.events,
            inputs: projection.inputs,
            blur_inputs: projection.blur_inputs,
            blur_events: projection.blur_events,
            refs: projection.refs,
            contexts,
            props: props.clone(),
            effects_def,
            effect_scheduler,
            overlays: overlays::OverlayManager::default(),
            virtual_lists,
            virtual_scrolls,
            interactive_events: projection.interactive_events,
            interactive_state_events: projection.interactive_state_events,
            interactive_listeners: Vec::new(),
            next_interactive_listener_id: 0,
            custom_surfaces: BTreeMap::new(),
            shell: shell.clone(),
            style_element: style,
            css_hash: ContentHash::of(css.as_bytes()),
            closed: false,
            poisoned: false,
            last_error: None,
            scope,
            source_schema,
            application: None,
            application_generation: 0,
            application_definition_revision: 0,
        }));
        container.append_child(&shell).map_err(error)?;
        let mut result = Self {
            inner,
            listeners: Vec::new(),
            host_observer: None,
            host_responsive: None,
            pending_environment: None,
            media_bindings: None,
        };
        result.install_click_dispatcher()?;
        result.install_controlled_input_dispatchers()?;
        result.install_interactive_dispatchers()?;
        result.install_overlay_dismiss_dispatcher()?;
        result.install_range_parts_dispatcher()?;
        result.install_radio_keyboard()?;
        result.install_radio_focus()?;
        Ok(result)
    }

    pub fn snapshot(&self) -> Result<StateCommit, String> {
        let inner = self.inner.borrow();
        if inner.hook_document.is_some() {
            return Err("hook roots require the borrowed hook-state reader".into());
        }
        if inner.module_program.is_some() {
            return Err("module graph requires module_snapshot".into());
        }
        inner.program.snapshot()
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.borrow().last_error.clone()
    }

    pub fn element(&self, path: &str) -> Result<Element, String> {
        self.inner
            .borrow()
            .frame
            .nodes
            .get(path)
            .ok_or("Web element path is missing")?
            .clone()
            .dyn_into()
            .map_err(|_| "Web path is not an element".to_owned())
    }

    pub fn refs(&self) -> BTreeMap<String, String> {
        self.inner.borrow().refs.clone()
    }

    pub fn ref_path(&self, name: &str) -> Option<String> {
        self.inner.borrow().refs.get(name).cloned()
    }

    pub fn ref_element(&self, name: &str) -> Result<Element, String> {
        let path = self
            .ref_path(name)
            .ok_or_else(|| format!("missing Web ref `{name}`"))?;
        self.element(&path)
    }

    pub fn register_custom_surface_for_ref(&mut self, name: &str) -> Result<u64, String> {
        let path = self
            .ref_path(name)
            .ok_or_else(|| format!("missing Web custom surface ref `{name}`"))?;
        let element = self.element(&path)?;
        if element.local_name() != "canvas" {
            return Err("custom paint surface ref must target a <canvas> element".into());
        }
        let mut inner = self.inner.borrow_mut();
        let tick = inner.custom_surfaces.entry(path).or_insert(0);
        *tick = tick.saturating_add(1);
        Ok(*tick)
    }

    pub fn invalidate_custom_surface(&mut self, name: &str) -> Result<u64, String> {
        let path = self
            .ref_path(name)
            .ok_or_else(|| format!("missing Web custom surface ref `{name}`"))?;
        let mut inner = self.inner.borrow_mut();
        let tick = inner
            .custom_surfaces
            .get_mut(&path)
            .ok_or("custom paint surface is not registered")?;
        *tick = tick.saturating_add(1);
        Ok(*tick)
    }

    pub fn effect_run_count(&self, id: &str) -> Option<u64> {
        self.inner.borrow().effect_scheduler.run_count(id)
    }

    pub fn effect_cleanup_count(&self, id: &str) -> Option<u64> {
        self.inner.borrow().effect_scheduler.cleanup_count(id)
    }

    pub fn effect_cleanup_log(&self) -> Vec<(String, EffectCleanupKind)> {
        self.inner.borrow().effect_scheduler.cleanup_log().to_vec()
    }

    /// Hot-swap CSS in place without remounting DOM nodes or losing state, input drafts, or focus.
    pub fn replace_stylesheet(&mut self, css: &str) -> Result<ContentHash, String> {
        let mut inner = self.inner.borrow_mut();
        if inner.closed || inner.poisoned {
            return Err("Web document is closed or requires recovery".into());
        }
        let next_hash = ContentHash::of(css.as_bytes());
        inner.style_element.set_text_content(Some(css));
        inner.css_hash = next_hash.clone();
        Ok(next_hash)
    }

    /// Issue a canonical Web DOM/stylesheet frame acknowledgement for synchronized two-host HMR.
    pub fn dom_receipt(&self, revision: u64) -> Result<WebFrameAck, String> {
        let inner = self.inner.borrow();
        if inner.closed || inner.poisoned {
            return Err("Web document is closed or requires recovery".into());
        }
        let stamp = inner
            .application
            .as_ref()
            .map(|app| app.stamp.clone())
            .ok_or("Web document has no application build identity")?;
        let source_schema = inner.source_schema.fingerprint()?;
        let dom_bytes = serde_json::to_vec(&(
            &stamp,
            inner.application_definition_revision,
            &inner.css_hash,
            inner.frame.nodes.len(),
        ))
        .map_err(|err| err.to_string())?;
        Ok(WebFrameAck {
            revision,
            stamp,
            definition_revision: inner.application_definition_revision,
            source_schema,
            dom_hash: ContentHash::of(&dom_bytes),
            css_hash: inner.css_hash.clone(),
            mounted_nodes: inner.frame.nodes.len(),
        })
    }

    pub fn dispatch(&mut self, path: &str) -> Result<bool, String> {
        self.inner.borrow_mut().dispatch(path)
    }

    pub fn close(&mut self) {
        self.stop_observing_host();
        self.host_responsive = None;
        self.media_bindings = None;
        self.listeners.clear();
        let mut inner = self.inner.borrow_mut();
        if !inner.closed {
            inner.closed = true;
            inner.effect_scheduler.unmount();
            inner.overlays.clear();
            inner.interactive_listeners.clear();
            inner.range_commit = Default::default();
            inner.callbacks = None;
            inner.hook_failure = None;
            if let Some(hooks) = inner.hook_document.as_mut() {
                hooks.close();
            }
            inner.shell.remove();
        }
    }
}

impl Drop for WebDocument {
    fn drop(&mut self) {
        self.close();
    }
}
