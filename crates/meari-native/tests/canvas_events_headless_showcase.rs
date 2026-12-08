//! End-to-end integration showcase exercising headless computed layout snapshots,
//! Wave 2 React/TSX hooks/forms, inline CustomPaintSurface compositing, pointer capture
//! pan/zoom, keyboard shortcut prevent_default, and Save-As via FileDialogPort/FileSaver.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use anyrender::PaintScene;
use blitz_dom::{ComputedNodeSnapshot, ComputedTreeSnapshot, Document};
use blitz_html::headless_computed_tree;
use blitz_paint::{
    CustomPaintCallback, CustomPaintCommand,
    custom_paint::{Affine, Rect, peniko},
};
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent, KeyState,
    MouseEventButton, MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
};
use keyboard_types::{Code, Key, Location, Modifiers};
use meari::{
    application::Language,
    domain::{
        component_state::StateValue,
        interaction_events::{CursorKind, PointerEventKind},
    },
};
use meari_native::{
    application::{
        Renderer,
        file_picker::{DialogFilePicker, FileSaver, SaveFileRequest},
    },
    domain::{Viewport, widgets::Action},
    infrastructure::document::{EventScope, InteractiveDocument, InteractiveEvent},
};
use meari_platform::{FileDialogOptions, FileDialogPort, FileFilter, PlatformPortError};

struct StageVectorSurface {
    accent_mode: Arc<AtomicU8>,
}

impl CustomPaintCallback for StageVectorSurface {
    fn paint(&self, scene: &mut impl PaintScene, _command: &CustomPaintCommand) {
        // Oversized backdrop verifies strict content-box clipping.
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            peniko::Color::from_rgb8(18, 24, 38),
            None,
            &Rect::new(-120.0, -120.0, 600.0, 600.0),
        );
        let accent = match self.accent_mode.load(Ordering::SeqCst) {
            0 => peniko::Color::from_rgb8(230, 55, 55),
            _ => peniko::Color::from_rgb8(40, 185, 95),
        };
        // Vector marker square at surface-local (10..34, 10..34).
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            accent,
            None,
            &Rect::new(10.0, 10.0, 34.0, 34.0),
        );
    }
}

#[derive(Default)]
struct CameraState {
    dragging: bool,
    last_x: f64,
    last_y: f64,
    pan_x: f64,
    pan_y: f64,
    zoom: f64,
    captured_moves: usize,
    wheel_zooms: usize,
}

impl CameraState {
    fn new() -> Self {
        Self {
            zoom: 1.0,
            ..Default::default()
        }
    }

    fn affine(&self) -> Affine {
        Affine::translate((self.pan_x, self.pan_y)) * Affine::scale(self.zoom)
    }
}

struct MockFileDialog {
    save_result: Result<PathBuf, PlatformPortError>,
    recorded_options: RefCell<Option<FileDialogOptions>>,
}

impl FileDialogPort for MockFileDialog {
    fn open_file(&self, _options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
        Err(PlatformPortError::Cancelled)
    }
    fn open_files(&self, _options: &FileDialogOptions) -> Result<Vec<PathBuf>, PlatformPortError> {
        Err(PlatformPortError::Cancelled)
    }
    fn save_file(&self, options: &FileDialogOptions) -> Result<PathBuf, PlatformPortError> {
        *self.recorded_options.borrow_mut() = Some(options.clone());
        self.save_result.clone()
    }
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

fn coords(x: f32, y: f32) -> PointerCoords {
    PointerCoords {
        page_x: x,
        page_y: y,
        screen_x: x,
        screen_y: y,
        client_x: x,
        client_y: y,
    }
}

fn pointer_event(x: f32, y: f32, buttons: MouseEventButtons) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::Mouse,
        is_primary: true,
        coords: coords(x, y),
        button: MouseEventButton::Main,
        buttons,
        mods: Modifiers::empty(),
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

fn wheel_event(x: f32, y: f32, delta_y: f64, mods: Modifiers) -> BlitzWheelEvent {
    BlitzWheelEvent {
        delta: BlitzWheelDelta::Lines(0.0, delta_y),
        coords: coords(x, y),
        buttons: MouseEventButtons::None,
        mods,
        element: Default::default(),
    }
}

fn key_event(key: Key, code: Code, modifiers: Modifiers) -> BlitzKeyEvent {
    let text = match &key {
        Key::Character(s) => Some(s.as_str().into()),
        _ => None,
    };
    BlitzKeyEvent {
        key,
        code,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: KeyState::Pressed,
        text,
    }
}

fn find_node<'a>(snapshot: &'a ComputedTreeSnapshot, id: &str) -> &'a ComputedNodeSnapshot {
    snapshot
        .nodes
        .iter()
        .find(|n| n.id_attr.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("missing snapshot node `{id}`"))
}

const SHELL_TSX: &str = r#"
"use client";
import { createContext, useContext, useReducer, useRef, useState } from "react";
const ModeContext = createContext("compact");
function ModeBadge() {
  const mode = useContext(ModeContext);
  return <span id="mode-badge" className="badge">{mode}</span>;
}
type Props = {};
function selectReducer(state: string, action: { type: string; id?: string }) {
  switch (action.type) { case "select": return action.id; }
  return state;
}
export function SplitShell(props: Props) {
  const stageRef = useRef<HTMLDivElement>(null);
  const [selected, dispatch] = useReducer(selectReducer, "layer-a");
  const [layers, setLayers] = useState([
    { id: "layer-a", label: "Header", order: 1 },
    { id: "layer-b", label: "Canvas", order: 2 },
  ]);
  const [zoomPct, setZoomPct] = useState(100);
  const [tool, setTool] = useState("pan");
  return (
    <ModeContext.Provider value="workspace">
      <div id="shell-root" className="shell">
        <div id="left-panel" className="sidebar">
          <ModeBadge />
          <div id="layer-list" className="layers">
            {layers.map(item => (
              <button key={item.id} className={selected === item.id ? "row active" : "row"} onClick={() => dispatch({ type: "select", id: item.id })}>
                {item.label}
              </button>
            ))}
          </div>
          <div id="inspector" className="inspector">
            <input id="zoom-input" type="number" min="25" max="400" step="25" value={zoomPct} onChange={e => setZoomPct(Number(e.target.value))} />
            <select id="tool-select" value={tool} onChange={e => setTool(e.target.value)}>
              <option value="pan">Pan</option>
              <option value="draw">Draw</option>
            </select>
          </div>
        </div>
        <div id="stage-host" className="stage-host">
          <div id="stage-surface" ref={stageRef} data-meari-surface="stage" className="stage-surface"></div>
          <div id="overlay-hud" className="overlay-hud"></div>
        </div>
      </div>
    </ModeContext.Provider>
  );
}
"#;

const SHELL_CSS: &str = r#"
body { margin: 0; background: rgb(255, 255, 255); }
.shell { position: relative; width: 320px; height: 200px; background: rgb(255, 255, 255); }
.sidebar { position: absolute; left: 0px; top: 0px; width: 120px; height: 200px; background: rgb(245, 245, 245); }
.badge { display: block; height: 20px; font-size: 12px; }
.row { display: block; width: 100px; height: 24px; }
.row.active { background: rgb(37, 99, 235); color: rgb(255, 255, 255); }
.stage-host { position: absolute; left: 120px; top: 0px; width: 200px; height: 200px; }
.stage-surface { position: absolute; left: 20px; top: 20px; width: 160px; height: 160px; box-sizing: border-box; border: 4px solid rgb(59, 130, 246); background: rgb(255, 255, 255); }
.overlay-hud { position: absolute; left: 110px; top: 110px; width: 48px; height: 36px; background: rgb(250, 204, 21); }
"#;

#[test]
fn headless_computed_tree_snapshot_resolves_split_panel_layout_and_styles() {
    let html = r#"<!doctype html><html><body style="margin:0"><div id="shell" class="shell"><aside id="sidebar" class="sidebar">Layers</aside><main id="stage" class="stage">Stage</main></div></body></html>"#;
    let css = r#"
.shell { display: flex; flex-direction: row; width: 480px; height: 240px; column-gap: 16px; }
.sidebar { width: 140px; height: 240px; background-color: rgb(240, 244, 248); border-radius: 8px; font-size: 14px; }
.stage { flex-grow: 1; height: 240px; background-color: rgb(18, 24, 38); border: 2px solid rgb(59, 130, 246); transform: translate(4px, 6px); }
"#;

    let snapshot = headless_computed_tree(html, Some(css), 480, 240, 1.0);
    assert_eq!(
        (snapshot.viewport_width, snapshot.viewport_height),
        (480, 240)
    );

    let shell = find_node(&snapshot, "shell");
    let shell_fg = shell.flex_grid.as_ref().expect("shell flex_grid");
    assert_eq!(shell_fg.display, "flex");
    assert_eq!(shell_fg.column_gap, Some(16.0));
    assert_eq!(shell.bounds.width, 480.0);

    let sidebar = find_node(&snapshot, "sidebar");
    assert_eq!((sidebar.bounds.x, sidebar.bounds.width), (0.0, 140.0));
    assert_eq!(sidebar.border_radius.top_left, 8.0);
    assert_eq!(sidebar.typography.as_ref().unwrap().font_size, 14.0);
    let bg = sidebar.background_color.expect("sidebar background");
    assert!((bg.r - 240.0 / 255.0).abs() < 0.02);

    let stage = find_node(&snapshot, "stage");
    assert_eq!((stage.bounds.x, stage.bounds.width), (156.0, 324.0));
    assert_eq!(stage.border.left, 2.0);
    let transform = stage.transform.expect("stage transform");
    assert!((transform.e - 4.0).abs() < 0.01 && (transform.f - 6.0).abs() < 0.01);
}

#[test]
fn end_to_end_split_panel_shell_custom_paint_events_and_save_as() {
    let viewport = Viewport {
        width: 320,
        height: 200,
        dark: false,
    };
    let component = meari::parse(SHELL_TSX, Language::Tsx).expect("parse showcase TSX");
    let mut doc =
        InteractiveDocument::new(component, SHELL_CSS, viewport.clone()).expect("mount shell");

    // 1) createContext/useContext & useRef DOM handle resolution.
    let snap = doc.computed_tree_snapshot();
    assert_eq!(find_node(&snap, "mode-badge").bounds.height, 20.0);
    let stage_node_id = doc.ref_node_id("stageRef").expect("stageRef DOM NodeId");
    assert_eq!(
        doc.renderer.document.get_element_by_id("stage-surface"),
        Some(stage_node_id)
    );

    // 2) Keyed object-array .map() + payload useReducer selection.
    let second_layer_path = doc
        .elements()
        .iter()
        .find(|el| {
            el.dom_tag == "button"
                && el.attributes.get("class").is_some_and(|c| {
                    let tokens: Vec<_> = c.split_whitespace().collect();
                    tokens.contains(&"row") && !tokens.contains(&"active")
                })
        })
        .expect("second unselected layer row")
        .path
        .clone();
    assert!(
        doc.dispatch(Action::Activate {
            path: second_layer_path.clone()
        })
        .expect("dispatch layer select")
    );
    assert_eq!(
        doc.component_state().unwrap().values.get("selected"),
        Some(&StateValue::String("layer-b".into()))
    );
    assert!(
        doc.elements()
            .iter()
            .find(|el| el.path == second_layer_path)
            .unwrap()
            .attributes["class"]
            .contains("active")
    );

    // 3) Controlled <input type="number"> & <select> inspector updates.
    let zoom_path = doc
        .elements()
        .iter()
        .find(|el| el.id == "zoom-input")
        .expect("zoom input")
        .path
        .clone();
    doc.set_input_value(&zoom_path, "162")
        .expect("update controlled number input");
    assert_eq!(
        doc.component_state().unwrap().values.get("zoomPct"),
        Some(&StateValue::Number(
            serde_json::Number::from_f64(150.0).unwrap()
        ))
    );

    let select_path = doc
        .elements()
        .iter()
        .find(|el| el.id == "tool-select")
        .expect("tool select")
        .path
        .clone();
    doc.set_input_value(&select_path, "draw")
        .expect("update controlled select");
    assert_eq!(
        doc.component_state().unwrap().values.get("tool"),
        Some(&StateValue::String("draw".into()))
    );

    // 4) Inline CustomPaintSurface via useRef in same offscreen CPU frame + HTML HUD overlay.
    let accent_mode = Arc::new(AtomicU8::new(0));
    doc.register_custom_surface_for_ref(
        1,
        "stageRef",
        StageVectorSurface {
            accent_mode: Arc::clone(&accent_mode),
        },
    )
    .expect("register custom paint surface via stageRef");

    let frame1 = doc
        .renderer
        .rasterize(&viewport)
        .expect("initial rasterize");
    let resolves_after_layout = doc.renderer.resolve_pass_count();

    // Stage content box origin: stage-host(120,0) + stage-surface(20,20) + border(4,4) = (144, 24).
    assert_eq!(pixel(&frame1, 320, 128, 10), [255, 255, 255, 255]); // clipped outside stage
    assert_eq!(pixel(&frame1, 320, 141, 40), [59, 130, 246, 255]); // stage border
    assert_eq!(pixel(&frame1, 320, 162, 42), [230, 55, 55, 255]); // red marker (154..178, 34..58)
    assert_eq!(pixel(&frame1, 320, 200, 60), [18, 24, 38, 255]); // dark backdrop
    assert_eq!(pixel(&frame1, 320, 250, 128), [250, 204, 21, 255]); // overlying HTML HUD

    // 5) Pointer capture pan + Ctrl+Wheel zoom updating viewport_transform without restyle.
    let camera = Rc::new(RefCell::new(CameraState::new()));
    let cam_handler = Rc::clone(&camera);
    doc.add_target_interactive_handler("stage-surface", move |event, ctx| match event {
        InteractiveEvent::Pointer(data) => {
            let mut cam = cam_handler.borrow_mut();
            match data.kind {
                PointerEventKind::Down => {
                    cam.dragging = true;
                    cam.last_x = data.x;
                    cam.last_y = data.y;
                    ctx.set_pointer_capture(data.pointer_id, stage_node_id);
                    ctx.set_cursor(CursorKind::Grabbing);
                    ctx.prevent_default();
                }
                PointerEventKind::Move if cam.dragging => {
                    if ctx.scope() == EventScope::Captured {
                        cam.captured_moves += 1;
                    }
                    let (x, y) = (data.x, data.y);
                    cam.pan_x += x - cam.last_x;
                    cam.pan_y += y - cam.last_y;
                    cam.last_x = x;
                    cam.last_y = y;
                }
                PointerEventKind::Up => {
                    cam.dragging = false;
                    ctx.release_pointer_capture(data.pointer_id);
                    ctx.set_cursor(CursorKind::Default);
                }
                _ => {}
            }
        }
        InteractiveEvent::Wheel(wheel) if wheel.modifiers.ctrl => {
            ctx.prevent_default();
            let mut cam = cam_handler.borrow_mut();
            cam.wheel_zooms += 1;
            if wheel.delta_y < 0.0 {
                cam.zoom *= 2.0;
            }
        }
        _ => {}
    });

    // Drag from (160,40) -> outside stage (50,80) -> (200,80) => net pan (+40, +40), then Ctrl+Wheel.
    for ev in [
        UiEvent::PointerDown(pointer_event(160.0, 40.0, MouseEventButtons::Primary)),
        UiEvent::PointerMove(pointer_event(50.0, 80.0, MouseEventButtons::Primary)),
        UiEvent::PointerMove(pointer_event(200.0, 80.0, MouseEventButtons::Primary)),
        UiEvent::PointerUp(pointer_event(200.0, 80.0, MouseEventButtons::None)),
        UiEvent::Wheel(wheel_event(180.0, 80.0, -1.0, Modifiers::CONTROL)),
    ] {
        Document::handle_ui_event(&mut doc, ev);
    }
    assert_eq!(doc.cursor(), CursorKind::Default);

    let transform = {
        let cam = camera.borrow();
        assert_eq!((cam.captured_moves, cam.wheel_zooms), (2, 1));
        assert!((cam.pan_x - 40.0).abs() < 0.01 && (cam.pan_y - 40.0).abs() < 0.01);
        assert!((cam.zoom - 2.0).abs() < 0.01);
        cam.affine()
    };

    accent_mode.store(1, Ordering::SeqCst);
    doc.set_custom_surface_transform(1, transform)
        .expect("set surface transform");
    doc.invalidate_custom_surface(1)
        .expect("invalidate surface");
    let frame2 = doc
        .rasterize_custom_surface_update()
        .expect("canvas-only repaint");
    assert_eq!(doc.renderer.resolve_pass_count(), resolves_after_layout);

    assert_eq!(pixel(&frame2, 320, 162, 42), [18, 24, 38, 255]); // old marker spot now dark
    assert_eq!(pixel(&frame2, 320, 215, 95), [40, 185, 95, 255]); // transformed green marker
    assert_eq!(pixel(&frame2, 320, 250, 128), [250, 204, 21, 255]); // HUD still on top

    // 6) Global keyboard shortcut (Ctrl+S) with prevent_default + Save-As via FileDialogPort/FileSaver.
    let save_triggered = Rc::new(RefCell::new(false));
    let save_flag = Rc::clone(&save_triggered);
    doc.add_global_key_handler(move |key, is_down, ctx| {
        if is_down && key.modifiers.ctrl && key.key.eq_ignore_ascii_case("s") {
            ctx.prevent_default();
            *save_flag.borrow_mut() = true;
        }
    });
    Document::handle_ui_event(
        &mut doc,
        UiEvent::KeyDown(key_event(
            Key::Character("s".into()),
            Code::KeyS,
            Modifiers::CONTROL,
        )),
    );
    assert!(*save_triggered.borrow() && doc.last_key_default_prevented());

    let mut saver = DialogFilePicker::new(MockFileDialog {
        save_result: Ok(PathBuf::from("/workspace/exports/scene-snapshot.json")),
        recorded_options: RefCell::new(None),
    });
    let saved = saver
        .save_as(&SaveFileRequest {
            title: Some("Save Scene".into()),
            default_directory: Some(PathBuf::from("/workspace/exports")),
            default_file_name: Some("scene-snapshot.json".into()),
            filters: vec![FileFilter {
                name: "JSON".into(),
                extensions: vec!["json".into()],
            }],
        })
        .expect("save_as call")
        .expect("selected save target");
    assert_eq!(saved.name, "scene-snapshot.json");
    assert_eq!(
        saved.path,
        PathBuf::from("/workspace/exports/scene-snapshot.json")
    );
    assert_eq!(
        saver
            .port()
            .recorded_options
            .borrow()
            .as_ref()
            .and_then(|o| o.default_file_name.as_deref()),
        Some("scene-snapshot.json")
    );

    let mut cancelled = DialogFilePicker::new(MockFileDialog {
        save_result: Err(PlatformPortError::Cancelled),
        recorded_options: RefCell::new(None),
    });
    assert_eq!(
        cancelled
            .save_as(&SaveFileRequest::default())
            .expect("cancelled save_as"),
        None
    );
}
