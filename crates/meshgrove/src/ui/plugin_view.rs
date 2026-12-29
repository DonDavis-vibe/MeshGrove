//! A plugin panel's widget tree ([`View`]) drawn with Meshgrove's widgets; what the user does
//! comes back as [`Event`]s for the plugin, which answers with a new tree. What is being typed
//! or dragged stays on screen until the plugin rendered anew; then the plugin's values count.
//!
//! The widgets are SolidCraft's UI kit's: the panel is one of its forms ([`sc::scope`]: the
//! height of its controls, its fields' fills, its label font), and buttons, checkboxes, lists,
//! sliders, fields, sections and notices are the kit's own. A number stays egui's `DragValue`
//! in the form's look: it can be dragged, and what is typed counts when the user is done.
//!
//! The grid editor and the canvas are host widgets of their own ([`super::grid_editor`],
//! [`super::canvas`]).

use std::collections::HashMap;

use base64::Engine as _;
use egui::{Align, Color32, Layout, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use meshgrove_core::config::{DisplayUnits, display_units};
use meshgrove_plugin_api::ui::{
    Choice, Event, FormRow, Level, Node, Tab, TableColumn, TableRow, TextStyle, Unit, View,
};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as sc;

use super::settings_kit;

/// What a panel keeps between frames.
#[derive(Default)]
pub struct PanelUiState {
    /// Values edited here and not rendered by the plugin yet, by input id.
    pending: HashMap<String, Value>,
    /// The text input with the keyboard focus (its text survives a new view).
    typing: Option<String>,
    /// The number field whose typing Escape just dropped.
    escaped: Option<String>,
    /// Decoded pictures, by a hash of their data.
    textures: HashMap<u64, egui::TextureHandle>,
    /// The pictures of the plugin's meshes ([`Node::MeshPicture`]), by key, as the host
    /// rendered them.
    pub pictures: HashMap<String, egui::TextureId>,
    markdown: CommonMarkCache,
}

impl PanelUiState {
    /// The plugin rendered anew: its values count again, except for the text being typed.
    pub fn new_view(&mut self) {
        let typing = self.typing.clone();
        self.pending.retain(|id, _| Some(id) == typing.as_ref());
    }
}

/// A 3D view the panel wants: drawn by the caller, who has the meshes and the renderer.
pub struct MeshViewArgs<'a> {
    /// The mesh view's id, which its events name.
    pub id: &'a str,
    pub key: &'a str,
    pub height: f32,
    /// A printer bed (x, y in mm) to show under the model.
    pub bed: Option<[f32; 2]>,
    /// The space the model is meant to fit (minimum and maximum corner, in the coordinates of
    /// the plugin's triangles).
    pub frame: Option<[[f32; 3]; 2]>,
    /// Painting on the model instead of turning it with the left button.
    pub paint: Option<&'a meshgrove_plugin_api::ui::MeshPaint>,
    /// The plugin brings tools of its own over the view's top-left corner: Meshgrove's buttons
    /// go to the top right.
    pub tools_right: bool,
    /// The camera fits the model alone, not the frame.
    pub fit_model: bool,
    /// Sizes drawn on the model.
    pub dimensions: &'a [meshgrove_plugin_api::ui::MeshDimension],
}

/// Draws `view`; `meshes` draws the panel's 3D views. Returns what the user did.
pub fn show(
    ui: &mut Ui,
    view: &View,
    state: &mut PanelUiState,
    meshes: &mut dyn FnMut(&mut Ui, MeshViewArgs),
) -> Vec<Event> {
    let mut draw = Draw { state, meshes, events: Vec::new(), units: display_units(), labels: 0.0, field: None };
    sc::scope(ui, |ui| {
        // The kit's forms cut their texts short; a panel's texts wrap, as they did.
        ui.style_mut().wrap_mode = None;
        draw.labels = part_labels(ui, &view.root);
        draw.node(ui, &view.root);
    });
    draw.events
}

/// Space between a form's labels and its values.
const FORM_GAP: f32 = 12.0;
/// The label column takes at most this share of a form's width; longer labels wrap.
const LABEL_SHARE: f32 = 0.4;
/// Inputs that share a form's field width in a row get at least this much each; with less they
/// keep their own widths and the row wraps.
const SHARE_MIN: f32 = 44.0;

struct Draw<'a> {
    state: &'a mut PanelUiState,
    meshes: &'a mut dyn FnMut(&mut Ui, MeshViewArgs),
    events: Vec<Event>,
    units: DisplayUnits,
    /// The label column of the forms in the part being drawn: its longest form label.
    labels: f32,
    /// The width a field takes while a form's value is drawn; `None` outside forms, where
    /// fields keep their own widths.
    field: Option<f32>,
}

/// A form label's width as it is drawn.
fn label_width(ui: &Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE).size().x)
}

/// The longest label of all forms in one part of a panel (a split's part is a part of its own),
/// hidden tabs included, so switching tabs moves no field.
fn part_labels(ui: &Ui, node: &Node) -> f32 {
    let all = |children: &[Node]| children.iter().map(|c| part_labels(ui, c)).fold(0.0, f32::max);
    match node {
        Node::Form { rows, .. } => rows.iter().map(|r| label_width(ui, &r.label)).fold(0.0, f32::max),
        Node::Column { children } | Node::Row { children } | Node::Scroll { children, .. } => all(children),
        Node::Group { children, .. } => all(children),
        Node::Tabs { tabs, .. } => tabs.iter().map(|tab| all(&tab.children)).fold(0.0, f32::max),
        _ => 0.0,
    }
}

/// How a picture is drawn: at most `width` wide, `alt` on hover, clicked as `id`, framed when
/// `selected`, with `caption` under it.
struct Picture<'a> {
    width: Option<f32>,
    alt: Option<&'a str>,
    id: Option<&'a str>,
    selected: bool,
    caption: Option<&'a str>,
}

/// A mesh picture's side when the plugin gives none.
pub const MESH_PICTURE: f32 = 96.0;

/// How wide Meshgrove's own buttons over a 3D view are, as signs, in the top right corner.
const VIEW_BUTTONS: f32 = 200.0;

/// Whether `node` takes all the room left below it: a split, a scroll or a 3D view without a
/// height (also inside a column, a group or a tab).
fn fills(node: &Node) -> bool {
    match node {
        Node::Split { .. } | Node::Scroll { max_height: None, .. } | Node::MeshView { height: None, .. } => true,
        Node::Column { children } | Node::Group { children, .. } => children.iter().any(fills),
        Node::Tabs { tabs, .. } => tabs.iter().any(|tab| tab.children.iter().any(fills)),
        _ => false,
    }
}

/// An input that takes a form's field width.
fn is_field(node: &Node) -> bool {
    matches!(
        node,
        Node::TextInput { multiline: false, .. }
            | Node::NumberInput { .. }
            | Node::Select { .. }
            | Node::Slider { .. }
            | Node::Radio { .. }
    )
}

/// Nodes holding others (they keep a scope of their own in a row, for stable ids).
fn is_container(node: &Node) -> bool {
    matches!(
        node,
        Node::Column { .. }
            | Node::Row { .. }
            | Node::Group { .. }
            | Node::Tabs { .. }
            | Node::Split { .. }
            | Node::Scroll { .. }
            | Node::Form { .. }
            | Node::Table { .. }
            | Node::Radio { .. }
            | Node::GridEditor(_)
            | Node::Canvas(_)
            | Node::MeshView { .. }
    )
}

fn changed(id: &str, value: Value) -> Event {
    Event::Changed { id: id.to_owned(), value }
}

/// `#rrggbb` or `#rrggbbaa`.
pub fn parse_color(text: &str) -> Option<Color32> {
    let hex = text.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color32::from_rgb(byte(0)?, byte(2)?, byte(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
        _ => None,
    }
}

fn hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

/// The ink of a notice's sign and the kit's band it stands in.
fn level_look(level: Level) -> (Color32, sc::AssistantTone, &'static str) {
    let t = Tokens::get();
    match level {
        Level::Info => (t.form_primary, sc::AssistantTone::Neutral, "ℹ"),
        Level::Success => (t.form_success, sc::AssistantTone::Success, "✔"),
        Level::Warn => (t.warning, sc::AssistantTone::Warning, "⚠"),
        Level::Error => (t.error, sc::AssistantTone::Error, "✖"),
    }
}

/// A slider's value as text: as many decimals as its step has, or as its range asks for.
fn slider_format(min: f64, max: f64, step: Option<f64>) -> fn(f64) -> String {
    let finest = step.filter(|s| *s > 0.0).unwrap_or((max - min).abs() / 100.0);
    if finest >= 1.0 {
        |v| format!("{v:.0}")
    } else if finest >= 0.1 {
        |v| format!("{v:.1}")
    } else if finest >= 0.01 {
        |v| format!("{v:.2}")
    } else {
        |v| format!("{v:.3}")
    }
}

/// A button of a panel, as high as the kit's fields; `primary` is the one the panel is about.
/// `key` names it among the buttons of its row (two may carry the same label).
fn action_button(ui: &mut Ui, key: &str, label: &str, enabled: bool, primary: bool) -> egui::Response {
    let t = Tokens::get();
    // Whole on the next line when the rest of this one is too short, cut short only when a
    // whole line is.
    let line = ui.max_rect().width();
    let room = if line.is_finite() && line > 0.0 { line } else { f32::INFINITY };
    let size = vec2(settings_kit::bar_button_width(ui, label).min(room), t.control_height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let look = if primary { sc::Button::Primary } else { sc::Button::Normal };
    ui.add_enabled_ui(enabled, |ui| sc::button_at(ui, key, rect, label, look)).inner
}

/// The kit's checkbox with a label that is never cut short ([`settings_kit::checkbox`]). In a
/// row that wraps, a checkbox that does not fit what is left of the line goes to the next one
/// first. What is left of the line is measured in `ui` itself (a wrapping layout's
/// `available_width` is the whole line): a greyed-out checkbox is drawn in a child of it, which
/// starts where the cursor is and so always seems to stand at the start of its line.
fn checkbox(ui: &mut Ui, label: &str, on: &mut bool, enabled: bool) -> egui::Response {
    if ui.layout().main_wrap {
        let t = Tokens::get();
        let font = egui::FontId::proportional(t.font_label);
        let text = ui.painter().layout_no_wrap(label.to_owned(), font, t.form_ink).size().x;
        let needed = t.space_14 + t.space_6 + text;
        if needed > ui.available_size_before_wrap().x && ui.cursor().left() > ui.max_rect().left() + 1.0 {
            ui.end_row();
        }
    }
    if enabled {
        settings_kit::checkbox(ui, label, on)
    } else {
        ui.add_enabled_ui(false, |ui| settings_kit::checkbox(ui, label, on)).inner
    }
}

/// One of a few as the kit's joined buttons, `field` wide in a form; as single buttons that
/// wrap where they are too wide for one line. The one the user picked, when it is another one.
fn one_of(ui: &mut Ui, labels: &[&str], current: usize, field: Option<f32>) -> Option<usize> {
    let t = Tokens::get();
    let widest = labels.iter().map(|label| sc::ContentWidth::name(ui, label)).fold(0.0, f32::max);
    let needed = (widest + t.space_16) * labels.len() as f32;
    // In a form the segments share its field width equally, when the widest label fits one.
    let width = field.filter(|w| *w >= needed).unwrap_or(needed);
    if width <= ui.available_width() {
        // None chosen (a value that is none of them) shows none chosen.
        let mut index = current;
        let config = sc::Segments { compact: true, ..Default::default() };
        let size = vec2(width, t.control_height);
        let picked = ui
            .allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                sc::segmented(ui, &mut index, labels, config)
            })
            .inner;
        return (picked && index != current).then_some(index);
    }
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_4;
        for (i, label) in labels.iter().enumerate() {
            let size = vec2(settings_kit::bar_button_width(ui, label), t.control_height);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let look = if i == current { sc::Button::SmallSelected } else { sc::Button::Normal };
            if sc::button_at(ui, &format!("one-of-{i}"), rect, *label, look).clicked() && i != current {
                picked = Some(i);
            }
        }
    });
    picked
}

/// A number `width` wide in a form, its value at the left as in a text field: egui centres a
/// number in its button, so the field's frame is drawn here across the whole width and the
/// number sits in it without a frame of its own. A click on the rest of the field starts typing,
/// as a click on the number does.
fn number_in_field(ui: &mut Ui, drag: egui::DragValue<'_>, width: f32, enabled: bool) -> egui::Response {
    let height = Tokens::get().control_height;
    let (rect, back) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let frame = ui.painter().add(egui::Shape::Noop);
    let look = ui.visuals().widgets.clone();
    let mut inner = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
    let widgets = &mut inner.visuals_mut().widgets;
    for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        w.bg_fill = Color32::TRANSPARENT;
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.bg_stroke = egui::Stroke::NONE;
        w.expansion = 0.0;
    }
    // While it is typed in, the number's text field takes the whole field (it lines its text up
    // at the left of its layout); otherwise the number is as wide as its text.
    let editing = ui.memory(|m| m.has_focus(inner.next_auto_id()));
    let r = inner.add_enabled(enabled, drag.min_size(vec2(if editing { width } else { 0.0 }, height)));
    if enabled && back.clicked() {
        // Selected whole, as egui does for a click on the number: what is typed replaces it. (The
        // selection is cut to the text's length when the text is drawn.)
        let mut text = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(usize::MAX));
        text.cursor.set_char_range(Some(all));
        text.store(ui.ctx(), r.id);
        ui.memory_mut(|m| m.request_focus(r.id));
    }
    let state = if !enabled {
        &look.noninteractive
    } else if r.has_focus() || r.dragged() {
        &look.active
    } else if r.hovered() || back.hovered() {
        &look.hovered
    } else {
        &look.inactive
    };
    let shape = egui::epaint::RectShape::new(
        rect,
        state.corner_radius,
        state.weak_bg_fill,
        state.bg_stroke,
        egui::StrokeKind::Inside,
    );
    ui.painter().set(frame, shape);
    if enabled && back.hovered() && !r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    r
}

/// The kit's thin bar of something under way ([`settings_kit::progress`]).
pub fn progress_bar(ui: &mut Ui, fraction: Option<f32>) {
    settings_kit::progress(ui, fraction);
}

impl Draw<'_> {
    fn children(&mut self, ui: &mut Ui, children: &[Node]) {
        for (i, child) in children.iter().enumerate() {
            let rest = &children[i + 1..];
            if rest.is_empty() || !fills(child) {
                ui.push_id(i, |ui| self.node(ui, child));
                continue;
            }
            // A part that takes the room left (a split, a scroll without a height) leaves room
            // for what follows it in the column: as high as that was in the last frame, so a
            // bar below a scrolling page stays in sight.
            let key = ui.scope_id().with(("rest", i));
            let reserved: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(0.0);
            let spacing = ui.spacing().item_spacing.y;
            let size = vec2(ui.available_width(), (ui.available_height() - reserved - spacing).max(0.0));
            ui.push_id(i, |ui| {
                ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                    ui.set_min_size(size);
                    self.node(ui, child);
                });
            });
            let top = ui.cursor().top();
            for (j, sibling) in rest.iter().enumerate() {
                ui.push_id(i + 1 + j, |ui| self.node(ui, sibling));
            }
            let height = (ui.min_rect().bottom() - top).max(0.0);
            if (height - reserved).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(key, height));
                ui.ctx().request_repaint();
            }
            return;
        }
    }

    fn node(&mut self, ui: &mut Ui, node: &Node) {
        // A form's field width reaches its value's own inputs, through rows and columns; what
        // lies in a group, a table or a form of its own keeps its widths.
        let keeps_field = matches!(node, Node::Column { .. } | Node::Row { .. } | Node::Radio { .. });
        let outer = if is_container(node) && !keeps_field { self.field.take() } else { self.field };
        self.draw_node(ui, node);
        self.field = outer;
    }

    fn draw_node(&mut self, ui: &mut Ui, node: &Node) {
        match node {
            Node::Column { children } => {
                ui.vertical(|ui| self.children(ui, children));
            }
            Node::Row { children } if children.iter().any(|c| matches!(c, Node::Spacer)) => {
                // What comes before the spacer from the left, the rest at the right edge.
                let at = children.iter().position(|c| matches!(c, Node::Spacer)).unwrap_or(children.len());
                let field = self.field.take();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = Tokens::get().space_6;
                    for (i, child) in children[..at].iter().enumerate() {
                        ui.push_id(i, |ui| self.node(ui, child));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (i, child) in children.iter().enumerate().skip(at + 1).rev() {
                            ui.push_id(i, |ui| self.node(ui, child));
                        }
                    });
                });
                self.field = field;
            }
            Node::Row { children }
                if self.field.is_some_and(|width| self.row_shares(ui, children, width).is_some()) =>
            {
                let width = self.field.unwrap_or_default();
                let share = self.row_shares(ui, children, width).unwrap_or(width);
                // The inputs of a form's row share its field width, so a size in three fields
                // ends where the fields above it end; texts between them keep their widths.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = Tokens::get().space_4;
                    for (i, child) in children.iter().enumerate() {
                        self.field = is_field(child).then_some(share);
                        // Ids as in a row that wraps: a field keeps its focus if the row does.
                        if is_container(child) {
                            ui.push_id(i, |ui| self.node(ui, child));
                        } else {
                            self.node(ui, child);
                        }
                    }
                });
            }
            Node::Row { children } => {
                // A row that does not share a form's field width wraps. Its one input (a select
                // beside a checkbox) still is as wide as the form's fields; several keep their
                // own widths.
                let in_form = self.field.is_some();
                let single = self.field.filter(|_| children.iter().filter(|c| is_field(c)).count() == 1);
                self.field = None;
                ui.horizontal_wrapped(|ui| {
                    // A button too wide for the rest of the line goes to the next one whole. Only
                    // what lies in the row itself wraps: plain widgets go in without a scope of
                    // their own (containers keep theirs, for their ids).
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.spacing_mut().item_spacing.x = Tokens::get().space_6;
                    for (i, child) in children.iter().enumerate() {
                        // In a form each checkbox has a line of its own: under the field it
                        // stands beside, and under the checkbox before it.
                        if in_form && i > 0 && matches!(child, Node::Checkbox { .. }) {
                            ui.end_row();
                        }
                        self.field = if is_field(child) { single } else { None };
                        if is_container(child) {
                            ui.push_id(i, |ui| self.node(ui, child));
                        } else {
                            self.node(ui, child);
                        }
                    }
                });
            }
            Node::Group { title, collapsible, children } => match title {
                Some(title) if *collapsible => {
                    sc::section(ui, "group", title, true, |ui| self.children(ui, children));
                }
                _ => {
                    let t = Tokens::get();
                    egui::Frame::new()
                        .stroke(t.tertiary_border(t.dialog_rule))
                        .corner_radius(t.radius_md)
                        .inner_margin(t.space_8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(title) = title {
                                // Whole and wrapping: a title here may be a sentence.
                                let face = sc::type_face::semibold(t.font_label);
                                ui.label(RichText::new(title).font(face).color(t.form_ink));
                            }
                            self.children(ui, children);
                        });
                }
            },
            Node::Tabs { id, selected, tabs } => self.tabs(ui, id, *selected, tabs),
            Node::Split { vertical, ratio, first, second } => self.split(ui, *vertical, *ratio, first, second),
            Node::Scroll { max_height, children } => {
                let area = egui::ScrollArea::vertical().id_salt("scroll");
                let area = match max_height {
                    Some(h) => area.max_height(*h).auto_shrink([false, true]),
                    None => area.auto_shrink([false, false]),
                };
                area.show(ui, |ui| self.children(ui, children));
            }
            Node::Label { text, style } => {
                let t = Tokens::get();
                let text = RichText::new(text).color(t.form_ink);
                ui.label(match style {
                    TextStyle::Body => text,
                    TextStyle::Heading => text.font(sc::type_face::semibold(t.font_body + t.space_2)),
                    TextStyle::Strong => text.font(sc::type_face::semibold(t.font_label)),
                    TextStyle::Small => text.size(t.font_small).color(t.form_dim),
                    TextStyle::Weak => text.color(t.form_dim),
                    TextStyle::Mono => text.monospace(),
                });
            }
            Node::Markdown { text } => {
                CommonMarkViewer::new().show(ui, &mut self.state.markdown, text);
            }
            // Only a row gives it a meaning (above); alone it takes no room.
            Node::Spacer => {}
            Node::Separator => {
                ui.separator();
            }
            Node::Image { data, width, alt, id, selected, caption, .. } => {
                let picture = Picture {
                    width: *width,
                    alt: alt.as_deref(),
                    id: id.as_deref(),
                    selected: *selected,
                    caption: caption.as_deref(),
                };
                self.image(ui, data, picture);
            }
            Node::MeshPicture { key, width, id, selected, caption, detail, .. } => {
                let picture = Picture {
                    width: *width,
                    alt: None,
                    id: id.as_deref(),
                    selected: *selected,
                    caption: caption.as_deref(),
                };
                self.mesh_picture(ui, key, picture, detail.as_deref());
            }
            Node::Notice { level, text } => {
                let (ink, tone, sign) = level_look(*level);
                sc::banner(ui, tone, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.colored_label(ink, sign);
                        ui.label(RichText::new(text).color(Tokens::get().form_ink));
                    });
                });
            }
            Node::Progress { fraction, text } => {
                // What is being done over the bar; how far, where only that is known.
                let t = Tokens::get();
                let percent = fraction.map(|f| format!("{:.0} %", f.clamp(0.0, 1.0) * 100.0));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = t.space_3;
                    if let Some(text) = text.clone().or(percent) {
                        ui.label(RichText::new(text).size(t.font_small).color(t.form_dim));
                    }
                    progress_bar(ui, *fraction);
                });
            }
            Node::Button { id, label, primary, enabled } => {
                if action_button(ui, id, label, *enabled, *primary).clicked() {
                    self.events.push(Event::Click { id: id.clone() });
                }
            }
            Node::TextInput { id, value, hint, multiline, enabled, live } => {
                self.text_input(ui, id, value, hint.as_deref(), (*multiline, *enabled, *live));
            }
            Node::NumberInput { id, value, min, max, step, unit, decimals, enabled } => {
                self.number(ui, id, *value, (*min, *max, *step), *unit, *decimals, *enabled);
            }
            Node::Slider { id, value, min, max, step, enabled } => {
                let mut v = self.pending_f64(id).unwrap_or(*value);
                let look = sc::Slider {
                    step: *step,
                    show_value: true,
                    format: slider_format(*min, *max, *step),
                    ..Default::default()
                };
                let width = self.field.unwrap_or_else(|| ui.available_width().clamp(120.0, 260.0));
                let r = settings_kit::fixed_width(ui, width, |ui| {
                    ui.add_enabled_ui(*enabled, |ui| sc::slider(ui, &mut v, *min..=*max, look)).inner
                });
                self.after_drag(id, v, &r);
            }
            Node::Checkbox { id, label, checked, enabled } => {
                let mut on = self.state.pending.get(id).and_then(Value::as_bool).unwrap_or(*checked);
                if checkbox(ui, label, &mut on, *enabled).changed() {
                    self.state.pending.insert(id.clone(), json!(on));
                    self.events.push(changed(id, json!(on)));
                }
            }
            Node::Select { id, options, selected, enabled } => self.select(ui, id, options, selected, *enabled),
            Node::Radio { id, options, selected } => {
                let current = self.pending_str(id).unwrap_or_else(|| selected.clone());
                let labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
                let at = options.iter().position(|o| o.value == current).unwrap_or(usize::MAX);
                if let Some(o) = one_of(ui, &labels, at, self.field).and_then(|i| options.get(i)) {
                    self.state.pending.insert(id.clone(), json!(o.value));
                    self.events.push(changed(id, json!(o.value)));
                }
            }
            Node::Color { id, value } => {
                let current = self.pending_str(id).unwrap_or_else(|| value.clone());
                let [r, g, b, a] = parse_color(&current).unwrap_or(Color32::GRAY).to_srgba_unmultiplied();
                let (mut rgb, mut opacity) = ([r, g, b], f64::from(a) / 255.0);
                if sc::color_field_with_opacity(ui, &mut rgb, &mut opacity).changed() {
                    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let color = hex(Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha));
                    self.state.pending.insert(id.clone(), json!(color));
                    self.events.push(changed(id, json!(color)));
                }
            }
            Node::Form { id, rows, submit } => self.form(ui, id, rows, submit.as_deref()),
            Node::Table { id, columns, rows, selected, max_height } => {
                self.table(ui, id, columns, rows, selected.as_deref(), *max_height);
            }
            Node::GridEditor(grid) => {
                // The selection made here, until the plugin renders it.
                let mut selection =
                    self.state.pending.get(&grid.id).and_then(|v| serde_json::from_value(v.clone()).ok());
                let changes = super::grid_editor::show(ui, grid, &mut selection);
                if let Some(selection) = selection {
                    self.state.pending.insert(grid.id.clone(), json!(selection));
                }
                self.events.extend(changes.into_iter().map(|change| Event::Grid { id: grid.id.clone(), change }));
            }
            Node::Canvas(canvas) => {
                let changes = super::canvas::show(ui, canvas);
                self.events.extend(changes.into_iter().map(|change| Event::Canvas { id: canvas.id.clone(), change }));
            }
            Node::MeshView { id, key, height, bed, frame, paint, tools, caption, fit_model, dimensions, .. } => {
                let height = height.unwrap_or_else(|| ui.available_height().max(200.0));
                let top_left = ui.cursor().min;
                let tools_right = !tools.is_empty();
                (self.meshes)(
                    ui,
                    MeshViewArgs {
                        id,
                        key,
                        height,
                        bed: *bed,
                        frame: *frame,
                        paint: paint.as_ref(),
                        tools_right,
                        fit_model: *fit_model,
                        dimensions,
                    },
                );
                let rect = Rect::from_min_size(top_left, vec2(ui.available_width().max(ui.min_rect().width()), height));
                self.over_view(ui, rect, tools, caption.as_deref());
            }
            Node::Unknown => {
                ui.label(RichText::new(t!("plugins.unknown_widget")).color(Tokens::get().form_dim).italics());
            }
        }
    }

    /// The width each input of a form's row gets when its inputs share the field `width`: what
    /// the texts between them ("×", "mm") leave, in equal parts. `None` for a row that holds
    /// anything else (a checkbox or a button goes to the next line whole when it does not fit,
    /// and must not squeeze a field instead), without inputs, or when a share would be too
    /// narrow to read.
    fn row_shares(&self, ui: &Ui, children: &[Node], width: f32) -> Option<f32> {
        let t = Tokens::get();
        let small = |s: &str| {
            let font = egui::FontId::proportional(t.font_small);
            ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font, Color32::WHITE).size().x)
        };
        let mut inputs = 0usize;
        let mut rest = 0.0;
        // The widest number as it is shown: a share narrower than that would make it grow.
        let mut widest = 0.0f32;
        for child in children {
            match child {
                Node::NumberInput { value, unit, decimals, .. } => {
                    inputs += 1;
                    widest = widest.max(self.number_width(ui, *value, *unit, *decimals));
                }
                c if is_field(c) => inputs += 1,
                Node::Label { text, style } => {
                    rest += if *style == TextStyle::Small { small(text) } else { label_width(ui, text) };
                }
                _ => return None,
            }
        }
        if inputs == 0 {
            return None;
        }
        let gaps = t.space_4 * (children.len() - 1) as f32;
        let share = ((width - rest - gaps) / inputs as f32).floor();
        (share >= SHARE_MIN.max(widest)).then_some(share)
    }

    /// How wide a number field is when it fits its text: the value with its unit, and the
    /// field's padding.
    fn number_width(&self, ui: &Ui, value: f64, unit: Unit, decimals: Option<u8>) -> f32 {
        let imperial = unit == Unit::Mm && self.units == DisplayUnits::Imperial;
        let shown = if imperial { value / 25.4 } else { value };
        let decimals = usize::from(decimals.unwrap_or(1)) + if imperial { 2 } else { 0 };
        let suffix = match unit {
            Unit::Mm if imperial => " in",
            Unit::Mm => " mm",
            Unit::Degrees => "°",
            Unit::Percent => " %",
            Unit::None => "",
        };
        let text = format!("{shown:.decimals$}{suffix}");
        let font = egui::TextStyle::Button.resolve(ui.style());
        let width = ui.fonts_mut(|f| f.layout_no_wrap(text, font, Color32::WHITE).size().x);
        width + 2.0 * ui.spacing().button_padding.x + 2.0
    }

    fn pending_f64(&self, id: &str) -> Option<f64> {
        self.state.pending.get(id).and_then(Value::as_f64)
    }

    fn pending_str(&self, id: &str) -> Option<String> {
        self.state.pending.get(id).and_then(Value::as_str).map(str::to_owned)
    }

    /// A dragged value is kept here while dragging and sent when let go; a changed one at once.
    /// Nothing is kept while the value is being typed: a value that moves under a `DragValue`
    /// makes it drop the text typed so far.
    fn after_drag(&mut self, id: &str, value: f64, r: &egui::Response) {
        if r.dragged() || r.changed() {
            self.state.pending.insert(id.to_owned(), json!(value));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            self.events.push(changed(id, json!(value)));
        }
    }

    fn tabs(&mut self, ui: &mut Ui, id: &str, selected: usize, tabs: &[Tab]) {
        let current = self.state.pending.get(id).and_then(Value::as_u64).map_or(selected, |v| v as usize);
        let labels: Vec<&str> = tabs.iter().map(|tab| tab.label.as_str()).collect();
        if let Some(i) = one_of(ui, &labels, current, None) {
            self.state.pending.insert(id.to_owned(), json!(i));
            self.events.push(changed(id, json!(i)));
        }
        ui.separator();
        if let Some(tab) = tabs.get(current) {
            ui.push_id(("tab", current), |ui| self.children(ui, &tab.children));
        }
    }

    /// Two parts with a border the user can drag; the share is kept by egui for this split.
    /// A plugin's tools over the top-left corner of its 3D view, and its caption in the
    /// bottom-left one, on a backing so they read over the model.
    fn over_view(&mut self, ui: &mut Ui, rect: Rect, tools: &[Node], caption: Option<&str>) {
        let t = Tokens::get();
        let inner = rect.shrink(6.0);
        let backing = |ui: &Ui| {
            egui::Frame::new()
                .fill(ui.visuals().panel_fill.gamma_multiply(0.82))
                .corner_radius(t.radius_md)
                .inner_margin(t.space_4)
        };
        if !tools.is_empty() {
            // Room on the right for Meshgrove's own buttons (their signs: views, measuring,
            // frame, wireframe, picture).
            let area =
                Rect::from_min_size(inner.min, vec2((inner.width() - VIEW_BUTTONS).max(120.0), inner.height() * 0.5));
            let mut child = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
            let field = self.field.take();
            child.push_id("tools", |ui| {
                backing(ui).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = t.space_4;
                    self.children(ui, tools);
                });
            });
            self.field = field;
        }
        if let Some(caption) = caption.filter(|c| !c.is_empty()) {
            let width = (inner.width() * 0.6).max(120.0);
            let area = Rect::from_min_max(pos2(inner.min.x, inner.center().y), pos2(inner.min.x + width, inner.max.y));
            let mut child = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::bottom_up(Align::Min)));
            backing(&child).show(&mut child, |ui| {
                ui.add(egui::Label::new(RichText::new(caption).size(t.font_small).color(t.form_dim)).wrap());
            });
        }
    }

    fn split(&mut self, ui: &mut Ui, vertical: bool, ratio: f32, first: &Node, second: &Node) {
        const GAP: f32 = 8.0;
        let rect = ui.available_rect_before_wrap();
        let id = ui.scope_id().with("split");
        let mut ratio = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(ratio).clamp(0.1, 0.9);
        let length = if vertical { rect.height() } else { rect.width() } - GAP;
        let first_len = (length * ratio).max(40.0);
        let (first_rect, handle, second_rect) = if vertical {
            let handle = Rect::from_min_size(pos2(rect.min.x, rect.min.y + first_len), vec2(rect.width(), GAP));
            (
                Rect::from_min_max(rect.min, pos2(rect.max.x, handle.min.y)),
                handle,
                Rect::from_min_max(pos2(rect.min.x, handle.max.y), rect.max),
            )
        } else {
            let handle = Rect::from_min_size(pos2(rect.min.x + first_len, rect.min.y), vec2(GAP, rect.height()));
            (
                Rect::from_min_max(rect.min, pos2(handle.min.x, rect.max.y)),
                handle,
                Rect::from_min_max(pos2(handle.max.x, rect.min.y), rect.max),
            )
        };
        let r = ui.interact(handle, id.with("handle"), Sense::drag());
        if r.dragged() && length > 0.0 {
            let delta = if vertical { r.drag_delta().y } else { r.drag_delta().x };
            ratio = ((first_len + delta) / length).clamp(0.1, 0.9);
            ui.data_mut(|d| d.insert_temp(id, ratio));
        }
        if r.hovered() || r.dragged() {
            let icon = if vertical { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal };
            ui.ctx().set_cursor_icon(icon);
        }
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        if vertical {
            ui.painter().hline(handle.x_range(), handle.center().y, stroke);
        } else {
            ui.painter().vline(handle.center().x, handle.y_range(), stroke);
        }
        for (i, (part, node)) in [(first_rect, first), (second_rect, second)].into_iter().enumerate() {
            // Each part lines up its own forms.
            let labels = std::mem::replace(&mut self.labels, part_labels(ui, node));
            let mut child =
                ui.new_child(UiBuilder::new().id_salt(("part", i)).max_rect(part).layout(Layout::top_down(Align::Min)));
            child.set_clip_rect(part.intersect(ui.clip_rect()));
            // A bar of its own below the content, not one floating over its last line.
            child.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            // What does not fit across and cannot wrap (a wide table or form) can be scrolled
            // to; what can wrap (a row of pictures) wraps at the part's width.
            egui::ScrollArea::horizontal()
                .id_salt(("part-scroll", i))
                .auto_shrink([false, false])
                .scroll_source(egui::containers::scroll_area::ScrollSource::SCROLL_BAR)
                .show(&mut child, |ui| {
                    ui.set_max_width(part.width());
                    self.node(ui, node)
                });
            self.labels = labels;
        }
        ui.advance_cursor_after_rect(rect);
    }

    /// A picture; with an `id` one to click, framed when it is the `selected` one.
    fn image(&mut self, ui: &mut Ui, data: &str, picture: Picture) {
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            data.hash(&mut h);
            h.finish()
        };
        let texture = match self.state.textures.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(data.trim())
                    .ok()
                    .and_then(|bytes| image::load_from_memory(&bytes).ok())
                    .map(|img| {
                        let img = img.to_rgba8();
                        let size = [img.width() as usize, img.height() as usize];
                        egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw())
                    });
                let Some(img) = decoded else {
                    ui.label(RichText::new(picture.alt.unwrap_or("(?)")).weak());
                    return;
                };
                slot.insert(ui.ctx().load_texture(format!("plugin-image-{key}"), img, egui::TextureOptions::LINEAR))
            }
        };
        let texture = egui::load::SizedTexture::from_handle(texture);
        if picture.id.is_none() && picture.caption.is_none() {
            let image = egui::Image::from_texture(texture);
            let r = ui.add(image.max_width(picture.width.unwrap_or_else(|| ui.available_width())));
            if let Some(text) = picture.alt {
                r.on_hover_text(text);
            }
            return;
        }
        let max = picture.width;
        self.tile(ui, picture, None, |avail| {
            let max = max.unwrap_or(avail).max(1.0);
            let size = if texture.size.x > max { texture.size * (max / texture.size.x) } else { texture.size };
            (size, Some(texture))
        });
    }

    /// A picture of one of the plugin's meshes, as the host rendered it (a loading mark until
    /// it did), in a tile like a captioned picture.
    fn mesh_picture(&mut self, ui: &mut Ui, key: &str, picture: Picture, detail: Option<&str>) {
        let side = picture.width.unwrap_or(MESH_PICTURE).max(8.0);
        let texture = self.state.pictures.get(key).map(|id| egui::load::SizedTexture::new(*id, vec2(side, side)));
        self.tile(ui, picture, detail, |_| (vec2(side, side), texture));
    }

    /// A picture in a frame: clickable as `id`, framed when `selected`; with a `caption` a tile
    /// of a gallery, a box of its own with the name (and a `detail` line) under the picture.
    /// `sized` gives the picture's size for the width there is, and its texture (a loading
    /// mark without one).
    fn tile(
        &mut self,
        ui: &mut Ui,
        picture: Picture,
        detail: Option<&str>,
        sized: impl FnOnce(f32) -> (egui::Vec2, Option<egui::load::SizedTexture>),
    ) {
        let Picture { alt, id, selected, caption, .. } = picture;
        // One allocation for picture and frame, so a row of them wraps like buttons do (a
        // container in a wrapping row does not). The frame is always there, so choosing a
        // picture moves nothing.
        let card = caption.is_some();
        let pad: f32 = if card { 8.0 } else { 4.0 };
        let (size, texture) = sized((ui.available_width() - 2.0 * pad).max(1.0));
        // A caption takes a line under the picture, inside the frame; a detail one more.
        let t = Tokens::get();
        let line = |on: bool| if on { t.font_small + t.space_4 } else { 0.0 };
        let lines = line(caption.is_some()) + line(caption.is_some() && detail.is_some());
        let sense = if id.is_some() { Sense::click() } else { Sense::hover() };
        let (rect, r) = ui.allocate_exact_size(size + vec2(2.0 * pad, 2.0 * pad + lines), sense);
        let r = if id.is_some() { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r };
        if ui.is_rect_visible(rect) {
            if card {
                ui.painter().rect(
                    rect,
                    t.radius_md,
                    t.control_fill,
                    t.control_border_stroke(t.control_border),
                    egui::StrokeKind::Inside,
                );
            }
            let area = Rect::from_min_size(rect.min + vec2(pad, pad), size);
            match texture {
                Some(texture) => egui::Image::from_texture(texture).paint_at(ui, area),
                None => {
                    let mut inner = ui.new_child(UiBuilder::new().max_rect(area));
                    inner.centered_and_justified(|ui| super::loading::mark_sized(ui, (size.x * 0.4).min(32.0)));
                }
            }
            let mut below = area.bottom() + t.space_2;
            let mut text = |text: &str, font: egui::FontId, ink: Color32| {
                let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
                job.wrap = egui::text::TextWrapping::truncate_at_width(size.x);
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                ui.painter().galley(pos2(area.center().x - galley.size().x / 2.0, below), galley, ink);
                below += t.font_small + t.space_4;
            };
            if let Some(caption) = caption {
                text(caption, sc::type_face::semibold(t.font_small), t.form_ink);
                if let Some(detail) = detail {
                    text(detail, egui::FontId::proportional(t.font_small), t.form_dim);
                }
            }
            let stroke = match (selected, r.hovered()) {
                (true, _) => egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                (false, true) => ui.visuals().widgets.hovered.bg_stroke,
                (false, false) => egui::Stroke::NONE,
            };
            let corner = if card { t.radius_md.into() } else { egui::CornerRadius::same(4) };
            ui.painter().rect_stroke(rect, corner, stroke, egui::StrokeKind::Inside);
        }
        if let Some(id) = id
            && r.clicked()
        {
            self.events.push(Event::Click { id: id.to_owned() });
        }
        let hover = [alt.or(caption), detail].into_iter().flatten().collect::<Vec<_>>().join("\n");
        if !hover.is_empty() {
            r.on_hover_text(hover);
        }
    }

    /// A text field; `how` is (multiline, enabled, live).
    fn text_input(&mut self, ui: &mut Ui, id: &str, value: &str, hint: Option<&str>, how: (bool, bool, bool)) {
        let (multiline, enabled, live) = how;
        let mut text = self.pending_str(id).unwrap_or_else(|| value.to_owned());
        let hint = hint.unwrap_or_default();
        let form_width = self.field;
        let mut field = |ui: &mut Ui| {
            if multiline {
                // The kit has one line fields; several lines are egui's in the same fill.
                let edit = egui::TextEdit::multiline(&mut text).hint_text(hint).desired_width(f32::INFINITY);
                ui.add(edit.background_color(Tokens::get().input_fill()))
            } else if let Some(width) = form_width {
                // In a form: the field width, as its other fields.
                settings_kit::fixed_width(ui, width, |ui| sc::text_field_reserving(ui, &mut text, hint, 0.0).1)
            } else {
                sc::text_field_reserving(ui, &mut text, hint, 0.0).1
            }
        };
        let r = if enabled { field(ui) } else { ui.add_enabled_ui(false, field).inner };
        if r.has_focus() {
            self.state.typing = Some(id.to_owned());
        } else if self.state.typing.as_deref() == Some(id) {
            self.state.typing = None;
        }
        if r.changed() {
            self.state.pending.insert(id.to_owned(), json!(text));
            // A live field tells every keystroke, also the one that empties it.
            if live {
                self.events.push(changed(id, json!(text)));
                return;
            }
        }
        // Sent when the user is done: Enter or leaving the field.
        let done = r.lost_focus() || (!multiline && r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        if done && text != value && !live {
            self.events.push(changed(id, json!(text)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        ui: &mut Ui,
        id: &str,
        value: f64,
        (min, max, step): (Option<f64>, Option<f64>, Option<f64>),
        unit: Unit,
        decimals: Option<u8>,
        enabled: bool,
    ) {
        // Lengths show in the user's unit and are sent in millimetres.
        let scale = if unit == Unit::Mm && self.units == DisplayUnits::Imperial { 25.4 } else { 1.0 };
        let suffix = match unit {
            Unit::Mm if scale != 1.0 => " in",
            Unit::Mm => " mm",
            Unit::Degrees => "°",
            Unit::Percent => " %",
            Unit::None => "",
        };
        let mut shown = self.pending_f64(id).unwrap_or(value) / scale;
        // A typed value counts when the user is done (Enter, Tab or leaving the field; Escape
        // drops it): not clamped after the first digit, and sent once instead of per keystroke.
        let mut drag = egui::DragValue::new(&mut shown)
            .suffix(suffix)
            .speed(step.unwrap_or(0.1) / scale)
            .update_while_editing(false);
        if min.is_some() || max.is_some() {
            drag = drag.range(min.unwrap_or(f64::MIN) / scale..=max.unwrap_or(f64::MAX) / scale);
        }
        let decimals = decimals.map(usize::from).map(|d| if scale != 1.0 { d + 2 } else { d });
        drag = drag.max_decimals_opt(decimals);
        let r = match self.field {
            // In a form: the field width, as its other fields.
            Some(width) => number_in_field(ui, drag, width, enabled),
            None => ui.add_enabled(enabled, drag),
        };
        // Escape drops the text, but egui takes it a frame later all the same (the field has
        // lost its focus again then, without the key): that change is not the user's.
        if self.state.escaped.as_deref() == Some(id) {
            self.state.escaped = None;
            if r.changed() {
                return;
            }
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.state.escaped = Some(id.to_owned());
        }
        self.after_drag(id, shown * scale, &r);
    }

    fn select(&mut self, ui: &mut Ui, id: &str, options: &[Choice], selected: &str, enabled: bool) {
        let current = self.pending_str(id).unwrap_or_else(|| selected.to_owned());
        let label = options.iter().find(|o| o.value == current).map_or(current.as_str(), |o| o.label.as_str());
        // A form's field width, else no wider than the row: long choices are cut short (the
        // list shows them whole).
        let width = self.field.unwrap_or_else(|| ui.available_width().clamp(80.0, 240.0));
        settings_kit::fixed_width(ui, width, |ui| {
            // One line, as in the kit's forms: a long choice is cut short, not wrapped.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            ui.add_enabled_ui(enabled, |ui| {
                sc::dropdown_menu(ui, id, label, |ui| {
                    for o in options {
                        if settings_kit::choice_row(ui, o.value == current, &o.label) && o.value != current {
                            self.state.pending.insert(id.to_owned(), json!(o.value));
                            self.events.push(changed(id, json!(o.value)));
                        }
                    }
                });
            });
        });
    }

    fn form(&mut self, ui: &mut Ui, id: &str, rows: &[FormRow], submit: Option<&str>) {
        // All forms of a part share the label column of their longest label, so their fields
        // start at one x; a label longer than a share of the width wraps instead of squeezing
        // the values. The values get what the labels leave, and wrap in it: a long checkbox
        // label must not push the form (and what follows it) out of its part.
        let own = rows.iter().map(|r| label_width(ui, &r.label)).fold(0.0, f32::max);
        let available = ui.available_width();
        let labels = self.labels.max(own).min(available * LABEL_SHARE).ceil();
        let values = available - labels - FORM_GAP;
        if values < 100.0 {
            // Too narrow beside each other: each label above its input.
            for (i, row) in rows.iter().enumerate() {
                let t = Tokens::get();
                ui.label(RichText::new(row.label.as_str()).size(t.font_small).color(t.form_dim));
                ui.push_id(i, |ui| self.node(ui, &row.node));
                ui.add_space(4.0);
            }
        } else {
            self.form_rows(ui, id, rows, labels, values);
        }
        if let Some(label) = submit
            && action_button(ui, "submit", label, true, false).clicked()
        {
            let values = rows.iter().filter_map(|row| self.value_of(&row.node)).collect();
            self.events.push(Event::Submit { id: id.to_owned(), values });
        }
    }

    /// The rows of a form: the label in a column `labels` wide, centred on the first line of its
    /// value, and the value in the `values` that are left. Fields in it take that whole width
    /// ([`Self::field`]), so a text, a number, a choice and a dropdown end at one x and use the
    /// room there is.
    fn form_rows(&mut self, ui: &mut Ui, id: &str, rows: &[FormRow], labels: f32, values: f32) {
        let t = Tokens::get();
        let field = values;
        ui.push_id(("form", id), |ui| {
            ui.spacing_mut().item_spacing.y = t.form_gap_y;
            for (i, row) in rows.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = FORM_GAP;
                        // No height for an empty label: a hint under a field stays close to it.
                        let height = if row.label.is_empty() { 0.0 } else { t.control_height };
                        ui.allocate_ui_with_layout(vec2(labels, height), Layout::left_to_right(Align::Center), |ui| {
                            ui.set_min_size(vec2(labels, height));
                            ui.set_max_width(labels);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            ui.label(RichText::new(row.label.as_str()).color(t.form_ink));
                        });
                        // A text as the value of a labelled row stands level with its label,
                        // as a field would.
                        let level = height > 0.0 && matches!(row.node, Node::Label { .. });
                        let layout =
                            if level { Layout::left_to_right(Align::Center) } else { Layout::top_down(Align::Min) };
                        ui.allocate_ui_with_layout(vec2(values, height), layout, |ui| {
                            ui.set_max_width(values);
                            if level {
                                ui.set_min_height(height);
                            }
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            let outer = self.field.replace(field);
                            self.node(ui, &row.node);
                            self.field = outer;
                        });
                    });
                });
            }
        });
    }

    /// An input's id and value as shown (edited or rendered).
    fn value_of(&self, node: &Node) -> Option<(String, Value)> {
        let (id, rendered) = match node {
            Node::TextInput { id, value, .. } => (id, json!(value)),
            Node::NumberInput { id, value, .. } | Node::Slider { id, value, .. } => (id, json!(value)),
            Node::Checkbox { id, checked, .. } => (id, json!(checked)),
            Node::Select { id, selected, .. } | Node::Radio { id, selected, .. } => (id, json!(selected)),
            Node::Color { id, value } => (id, json!(value)),
            _ => return None,
        };
        Some((id.clone(), self.state.pending.get(id).cloned().unwrap_or(rendered)))
    }

    fn table(
        &mut self,
        ui: &mut Ui,
        id: &str,
        columns: &[TableColumn],
        rows: &[TableRow],
        selected: Option<&str>,
        max_height: Option<f32>,
    ) {
        let current = match self.state.pending.get(id) {
            Some(v) => v.as_str().map(str::to_owned),
            None => selected.map(str::to_owned),
        };
        let mut table = egui_extras::TableBuilder::new(ui)
            // "fill": widths remembered from before the table filled its width do not count.
            .id_salt(("table", id, "fill"))
            .striped(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .max_scroll_height(max_height.unwrap_or(f32::INFINITY));
        // Columns without a width of the plugin's can be dragged wider at their right edge, so
        // a value cut short can be read whole (or on hover). The table fills its width: the last
        // column takes what is left, or, when the plugin gave the last one a width, the first
        // column without one does. That one is never resized: egui would keep its width then,
        // and the table would stop filling a part that grows.
        let fills = if columns.last().is_some_and(|c| c.width.is_none()) {
            Some(columns.len() - 1)
        } else {
            columns.iter().position(|c| c.width.is_none())
        };
        for (i, c) in columns.iter().enumerate() {
            table = table.column(match c.width {
                Some(w) => egui_extras::Column::exact(w),
                None if Some(i) == fills => egui_extras::Column::remainder().at_least(40.0),
                None => egui_extras::Column::auto().at_least(40.0).resizable(true),
            });
        }
        let mut clicked = None;
        table
            .header(20.0, |mut header| {
                for c in columns {
                    header.col(|ui| {
                        let t = Tokens::get();
                        let title = RichText::new(c.title.as_str()).font(sc::type_face::semibold(t.font_small));
                        ui.add(egui::Label::new(title.color(t.form_dim)).truncate().selectable(false));
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, rows.len(), |mut row| {
                    let r = &rows[row.index()];
                    row.set_selected(current.as_deref() == Some(r.id.as_str()));
                    for (c, cell) in columns.iter().zip(&r.cells) {
                        // Not selectable: a click on the text picks the row.
                        let label = egui::Label::new(cell.as_str()).truncate().selectable(false);
                        row.col(|ui| {
                            if c.numeric {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(label));
                            } else {
                                ui.add(label);
                            }
                        });
                    }
                    if row.response().clicked() {
                        clicked = Some(r.id.clone());
                    }
                });
            });
        if let Some(row) = clicked {
            let row = (current.as_deref() != Some(row.as_str())).then_some(row);
            self.state.pending.insert(id.to_owned(), json!(row));
            self.events.push(Event::TableSelect { id: id.to_owned(), row });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_and_written_as_hex() {
        assert_eq!(parse_color("#ff8000"), Some(Color32::from_rgb(255, 128, 0)));
        assert_eq!(parse_color("#ff800080").map(|c| c.a()), Some(128));
        assert_eq!(parse_color("ff8000"), None);
        assert_eq!(hex(Color32::from_rgb(1, 2, 3)), "#010203");
    }

    #[test]
    fn a_new_view_drops_what_was_sent_but_keeps_what_is_typed() {
        let mut state = PanelUiState::default();
        state.pending.insert("width".into(), json!(33.5));
        state.pending.insert("name".into(), json!("Kis"));
        state.typing = Some("name".into());
        state.new_view();
        assert!(!state.pending.contains_key("width"));
        assert_eq!(state.pending["name"], "Kis");
    }

    /// Draws every widget once in a headless egui and clicks nothing: no panics, no events.
    #[test]
    fn every_widget_draws() {
        let json = serde_json::json!({"v": 1, "root": {"type": "split", "first": {"type": "scroll", "children": [
            {"type": "form", "id": "f", "submit": "Los", "rows": [
                {"label": "Breite", "node": {"type": "number_input", "id": "w", "value": 20.0, "unit": "mm"}},
                {"label": "Name", "node": {"type": "text_input", "id": "n", "value": "x"}},
                {"label": "Art", "node": {"type": "select", "id": "s", "selected": "a", "options": [{"value": "a", "label": "A"}]}},
                {"label": "An", "node": {"type": "checkbox", "id": "c", "label": "an", "checked": true}}]},
            {"type": "table", "id": "t", "columns": [{"title": "Teil"}, {"title": "Anzahl", "numeric": true}],
             "rows": [{"id": "r1", "cells": ["Bin", "3"]}]},
            {"type": "tabs", "id": "tabs", "tabs": [{"label": "Eins", "children": [{"type": "label", "text": "1"}]}]},
            {"type": "group", "title": "G", "collapsible": true, "children": [{"type": "markdown", "text": "**fett**"}]},
            {"type": "notice", "level": "warn", "text": "Achtung"},
            {"type": "progress", "fraction": 0.5},
            {"type": "radio", "id": "r", "selected": "a", "options": [{"value": "a", "label": "A"}, {"value": "b", "label": "B"}]},
            {"type": "slider", "id": "sl", "value": 1.0, "min": 0.0, "max": 2.0},
            {"type": "color", "id": "col", "value": "#ff0000"},
            {"type": "grid_editor", "id": "g", "cols": 3, "rows": 2, "pitch": 42.0,
             "zones": [{"id": "z", "x": -0.5, "y": 0.0, "w": 0.5, "h": 2.0, "label": "21 mm", "accepts_items": true}],
             "items": [{"id": "0", "x": 0.0, "y": 0.0, "w": 2.0, "h": 1.0, "label": "Bin", "badges": ["6u"]}]},
            {"type": "canvas", "id": "c", "width": 100.0, "height": 50.0, "interactive": true, "shapes": [
                {"shape": "polygon", "points": [[0, 0], [40, 0], [40, 10], [10, 10], [10, 40], [0, 40]], "fill": "#80808080"},
                {"shape": "rect", "x": 50, "y": 5, "w": 20, "h": 20, "id": "r"},
                {"shape": "circle", "x": 80, "y": 30, "r": 8},
                {"shape": "line", "points": [[0, 45], [100, 45]]},
                {"shape": "text", "x": 50, "y": 45, "text": "Silhouette"}]},
            {"type": "something_new"},
            {"type": "button", "id": "b", "label": "Go", "primary": true}]},
          "second": {"type": "mesh_view", "id": "m", "key": "preview", "revision": 1}}});
        let view: View = serde_json::from_value(json).unwrap();
        let ctx = egui::Context::default();
        let mut state = PanelUiState::default();
        let mut keys = Vec::new();
        let mut events = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            events = show(ui, &view, &mut state, &mut |_, args| keys.push(args.key.to_owned()));
        });
        // The font atlas was never uploaded anywhere.
        output.textures_delta.clear();
        // egui may run a first frame twice (to size things).
        assert!(!keys.is_empty() && keys.iter().all(|k| k == "preview"), "{keys:?}");
        assert!(events.is_empty(), "{events:?}");
    }

    type Shapes = Vec<egui::epaint::ClippedShape>;

    /// Runs `view` in a headless egui of `width` × 600 points: two frames to settle, then one
    /// for each input of `steps`, which sees what the last settling frame drew. The events the
    /// view sent, and what the last frame drew.
    fn drive(view: &View, width: f32, steps: impl FnOnce(&Shapes) -> Vec<Vec<egui::Event>>) -> (Vec<Event>, Shapes) {
        drive_in(view, width, PanelUiState::default(), steps)
    }

    /// [`drive`] with what the panel kept (the host's pictures of meshes, say).
    fn drive_in(
        view: &View,
        width: f32,
        mut state: PanelUiState,
        steps: impl FnOnce(&Shapes) -> Vec<Vec<egui::Event>>,
    ) -> (Vec<Event>, Shapes) {
        let ctx = egui::Context::default();
        let mut events = Vec::new();
        let mut time = 0.0;
        let mut frame = |input: Vec<egui::Event>, events: &mut Vec<Event>| {
            time += 0.05;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 600.0))),
                time: Some(time),
                events: input,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                // A 3D view takes its space and the pointer, as the real one does.
                let mut mesh = |ui: &mut Ui, args: MeshViewArgs| {
                    ui.allocate_exact_size(vec2(ui.available_width(), args.height), Sense::click_and_drag());
                };
                events.extend(show(ui, view, &mut state, &mut mesh));
            });
            output.textures_delta.clear();
            output.shapes
        };
        frame(Vec::new(), &mut events);
        let mut shapes = frame(Vec::new(), &mut events);
        for input in steps(&shapes) {
            shapes = frame(input, &mut events);
        }
        (events, shapes)
    }

    /// The rectangles of what can be clicked or dragged after `view` settled in a headless egui
    /// `width` points wide, top to bottom and left to right.
    fn controls(view: &View, width: f32) -> Vec<Rect> {
        let ctx = egui::Context::default();
        let mut state = PanelUiState::default();
        for frame in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0))),
                time: Some(f64::from(frame) * 0.05),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                show(ui, view, &mut state, &mut |ui: &mut Ui, args: MeshViewArgs| {
                    ui.allocate_exact_size(vec2(ui.available_width(), args.height), Sense::hover());
                });
            });
            output.textures_delta.clear();
        }
        let height = Tokens::get().control_height;
        let mut rects: Vec<Rect> = ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter())
                .filter(|w| w.sense.senses_click() || w.sense.senses_drag())
                // Fields and buttons, not the panel's scroll areas or the form's rows.
                .filter(|w| (w.rect.height() - height).abs() < 2.0 && w.rect.width() > 4.0)
                .map(|w| w.rect)
                .collect()
        });
        rects.sort_by(|a, b| (a.min.y, a.min.x).partial_cmp(&(b.min.y, b.min.x)).unwrap());
        // A widget may register more than one rectangle (a field and its inner text): keep one
        // per place, the outermost.
        rects.dedup_by(|a, b| {
            let same = (a.min - b.min).length() < 0.5;
            if same {
                b.max = b.max.max(a.max);
            }
            same
        });
        rects
    }

    fn view(root: serde_json::Value) -> View {
        serde_json::from_value(serde_json::json!({"v": 1, "root": root})).unwrap()
    }

    fn number(id: &str, value: f64) -> serde_json::Value {
        serde_json::json!({"type": "number_input", "id": id, "value": value, "unit": "mm", "decimals": 1})
    }

    fn select(id: &str, label: &str) -> serde_json::Value {
        serde_json::json!({"type": "select", "id": id, "selected": "a", "options": [{"value": "a", "label": label}]})
    }

    /// Two forms one after the other, as Bingrove's Project tab is built: one with long labels,
    /// one with short ones. Every field starts at one x, single fields end at one x, and the
    /// three fields of a size share that width.
    #[test]
    fn the_forms_of_a_part_line_up() {
        let root = serde_json::json!({"type": "scroll", "children": [
            {"type": "form", "id": "drawer", "rows": [
                {"label": "Kind", "node": select("kind", "Drawer insert")},
                {"label": "Name", "node": {"type": "text_input", "id": "name", "value": "Test"}},
                {"label": "Edge zone from", "node": number("edge", 10.0)},
                {"label": "Inside", "node": {"type": "row", "children": [
                    number("w", 259.0), {"type": "label", "text": "×"}, number("d", 302.8),
                    {"type": "label", "text": "×"}, number("h", 100.0)]}}]},
            {"type": "label", "text": "Plate", "style": "strong"},
            {"type": "form", "id": "plate", "rows": [
                {"label": "Plate", "node": select("floor", "open frame")},
                {"label": "Type", "node": {"type": "radio", "id": "t", "selected": "a", "options": [
                    {"value": "a", "label": "Frame"}, {"value": "b", "label": "Floor"}, {"value": "c", "label": "Magnets"}]}}]}]});
        let rects = controls(&view(root), 700.0);
        // Kind, Name, Edge zone, the three sizes, Plate, then the radio's segments.
        assert!(rects.len() >= 8, "{rects:#?}");
        let (kind, name, edge, w, d, h, plate) = (rects[0], rects[1], rects[2], rects[3], rects[4], rects[5], rects[6]);
        let radio = rects[7..].iter().fold(rects[7], |a, b| a.union(*b));
        let near = |a: f32, b: f32| (a - b).abs() < 1.0;
        for (what, r) in [("name", name), ("edge", edge), ("width", w), ("plate", plate), ("radio", radio)] {
            assert!(near(r.min.x, kind.min.x), "{what} starts at {} instead of {}", r.min.x, kind.min.x);
        }
        for (what, r) in [("name", name), ("edge", edge), ("plate", plate), ("radio", radio)] {
            assert!(near(r.max.x, kind.max.x), "{what} ends at {} instead of {}", r.max.x, kind.max.x);
        }
        assert!(kind.max.x > 700.0 - 30.0, "the fields use the room there is: {kind:?}");
        // The sizes: three equal fields on one line, the last one ending where the others end.
        assert!(near(w.width(), d.width()) && near(d.width(), h.width()), "{w:?} {d:?} {h:?}");
        assert!(h.max.x <= kind.max.x + 1.0 && h.max.x > kind.max.x - 8.0, "{h:?} vs {kind:?}");
        assert!(near(w.min.y, d.min.y) && near(d.min.y, h.min.y), "the sizes are on one line");
    }

    /// A part of its own lines up its own forms; outside a form, fields keep their own widths.
    #[test]
    fn a_split_part_has_its_own_label_column_and_loose_fields_keep_their_width() {
        let long = serde_json::json!({"type": "form", "id": "a", "rows": [
            {"label": "A rather long label here", "node": number("a", 1.0)}]});
        let short = serde_json::json!({"type": "form", "id": "b", "rows": [{"label": "B", "node": number("b", 2.0)}]});
        let root = serde_json::json!({"type": "split", "ratio": 0.5,
            "first": {"type": "scroll", "children": [long]},
            "second": {"type": "scroll", "children": [short, number("loose", 3.0)]}});
        let rects = controls(&view(root), 1000.0);
        assert_eq!(rects.len(), 3, "{rects:#?}");
        let (a, b, loose) = (rects[0], rects[1], rects[2]);
        // The second part's field follows its own short label, not the first part's long one.
        assert!(b.min.x - 500.0 < a.min.x, "{a:?} {b:?}");
        assert!(loose.width() < 150.0, "a number outside a form keeps its own width: {loose:?}");
    }

    /// A split dragged narrow: each field stays within its part, none runs out of it.
    #[test]
    fn a_narrow_part_keeps_every_field_inside_it() {
        for width in [120.0, 180.0, 260.0, 340.0] {
            let root = serde_json::json!({"type": "scroll", "children": [{"type": "form", "id": "f", "rows": [
                {"label": "Kind", "node": select("k", "Drawer insert (a long one)")},
                {"label": "Name", "node": {"type": "text_input", "id": "n", "value": "Test"}},
                {"label": "Inside", "node": {"type": "row", "children": [
                    number("w", 259.0), {"type": "label", "text": "×"}, number("d", 302.8)]}},
                {"label": "Type", "node": {"type": "radio", "id": "t", "selected": "a", "options": [
                    {"value": "a", "label": "Frame"}, {"value": "b", "label": "Floor"}]}}]}]});
            let rects = controls(&view(root), width);
            assert!(!rects.is_empty());
            for r in &rects {
                assert!(r.max.x <= width + 1.0, "at {width}: {r:?} runs out of the part");
            }
        }
    }

    /// A very long label wraps in the label column instead of pushing every field aside, and a
    /// row with too many inputs for one field width keeps them at their own widths.
    #[test]
    fn long_labels_wrap_and_crowded_rows_keep_their_widths() {
        let root = serde_json::json!({"type": "scroll", "children": [{"type": "form", "id": "f", "rows": [
            {"label": "Count across × deep (0 = as many as fit, the more the merrier)", "node": number("n", 1.0)},
            {"label": "Short", "node": number("s", 1.0)},
            {"label": "Many", "node": {"type": "row", "children": [
                number("a", 1.0), number("b", 2.0), number("c", 3.0), number("d", 4.0), number("e", 5.0), number("f", 6.0)]}}]}]});
        let width = 500.0;
        let rects = controls(&view(root), width);
        let first = rects[0];
        assert!(first.min.x <= width * LABEL_SHARE + FORM_GAP + 10.0, "the label column is capped: {first:?}");
        assert!(rects.len() >= 8, "{rects:#?}");
        // The six small fields stay readable: none is squeezed below the share minimum.
        assert!(rects[2..].iter().all(|r| r.width() >= 30.0), "{rects:#?}");
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    /// A PNG of one colour, base64, as a plugin sends pictures.
    fn picture(color: [u8; 3]) -> String {
        let img = image::RgbImage::from_pixel(96, 96, image::Rgb(color));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    }

    /// A gallery to pick from: a picture with an id is clicked like a button, one without is not.
    #[test]
    fn a_picture_with_an_id_is_clicked() {
        let gallery = serde_json::json!({"v": 1, "root": {"type": "row", "children": [
            {"type": "image", "data": picture([200, 60, 60]), "width": 64.0, "alt": "Holz", "id": "texture:holz", "selected": true},
            {"type": "image", "data": picture([60, 60, 200]), "width": 64.0, "alt": "Wabe", "id": "texture:wabe"},
            {"type": "image", "data": picture([60, 200, 60]), "width": 64.0, "alt": "nur ein Bild"}]}});
        let view: View = serde_json::from_value(gallery).unwrap();
        // Where the pictures are: the meshes of the three textures, left to right.
        let (_, shapes) = drive(&view, 400.0, |_| Vec::new());
        let mut pictures: Vec<Rect> = Vec::new();
        fn walk(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(r) if r.fill_texture_id() != egui::TextureId::default() => out.push(r.rect),
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => out.push(m.calc_bounds()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        shapes.iter().for_each(|s| walk(&s.shape, &mut pictures));
        pictures.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert_eq!(pictures.len(), 3, "{pictures:?}");
        assert!((pictures[0].width() - 64.0).abs() < 1.0, "as wide as asked for: {:?}", pictures[0]);
        assert_eq!(click_at(&view, pictures[1].center()), [Event::Click { id: "texture:wabe".into() }]);
        assert_eq!(
            click_at(&view, pictures[0].center()),
            [Event::Click { id: "texture:holz".into() }],
            "the chosen one too"
        );
        assert_eq!(click_at(&view, pictures[2].center()), [], "a picture without an id is only looked at");
    }

    /// Where the pictures of a frame were drawn, left to right and top to bottom.
    fn picture_rects(shapes: &Shapes) -> Vec<Rect> {
        fn walk(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Rect(r) if r.fill_texture_id() != egui::TextureId::default() => out.push(r.rect),
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => out.push(m.calc_bounds()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    /// Tiles with a name under the picture: every tile as wide as its picture, a long name
    /// shortened, a click on the name picks the tile too.
    #[test]
    fn a_picture_carries_its_name_under_it() {
        let names = ["Bark", "Intersecting circles", "Dots"];
        let tiles: Vec<serde_json::Value> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                serde_json::json!({"type": "image", "data": picture([60, 60, 60]), "width": 64.0,
                "id": format!("t{i}"), "caption": name})
            })
            .collect();
        let row = serde_json::json!({"type": "row", "children": tiles});
        let (_, shapes) = drive(&view(row.clone()), 600.0, |_| Vec::new());
        let rects = picture_rects(&shapes);
        assert_eq!(rects.len(), 3);
        let drawn = texts(&shapes);
        let bark = drawn.iter().find(|(t, ..)| t == "Bark").expect("the short name whole");
        assert!(
            bark.1.top() >= rects[0].bottom() && bark.1.center().x - rects[0].center().x < 1.0,
            "under it, centred"
        );
        let long = drawn.iter().find(|(t, ..)| t.starts_with("Intersecting")).expect("the long name");
        assert!(long.2 && long.1.width() <= 64.5, "shortened to the picture's width: {long:?}");
        // The tiles stand one width apart: the long name does not widen its tile.
        let gaps: Vec<f32> = rects.windows(2).map(|w| w[1].left() - w[0].left()).collect();
        assert!((gaps[0] - gaps[1]).abs() < 0.5, "{gaps:?}");
        // A click on the name is a click on the tile.
        assert_eq!(click_at(&view(row), bark.1.center()), [Event::Click { id: "t0".into() }]);
    }

    /// Pictures of the plugin's meshes as a strip of parts: a tile each with its name and a
    /// line under it, a loading mark until the host rendered the picture (in the same room, so
    /// nothing moves when it comes), clicked like a picture with an id.
    #[test]
    fn a_picture_of_a_mesh_is_a_tile_with_its_name_and_a_line() {
        let row = serde_json::json!({"type": "row", "children": [
            {"type": "mesh_picture", "key": "box", "revision": 1, "width": 80.0, "id": "part:0",
             "selected": true, "caption": "Box", "detail": "160 g · bed 1"},
            {"type": "mesh_picture", "key": "lid", "revision": 1, "width": 80.0, "id": "part:1",
             "caption": "Lid", "detail": "74 g · bed 1"}]});
        let view = view(row);
        let rendered = egui::TextureId::User(7);
        let state = || {
            let mut state = PanelUiState::default();
            state.pictures.insert("box".into(), rendered);
            state
        };
        let (_, shapes) = drive_in(&view, 600.0, state(), |_| Vec::new());
        let rects = picture_rects(&shapes);
        assert_eq!(rects.len(), 1, "only the box is rendered yet: {rects:?}");
        assert!((rects[0].width() - 80.0).abs() < 0.5 && (rects[0].height() - 80.0).abs() < 0.5, "{rects:?}");
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text} drawn")).1;
        let (name, line) = (at("Box"), at("160 g · bed 1"));
        assert!(name.top() >= rects[0].bottom() && line.top() >= name.bottom(), "the name, then the line");
        // The lid's tile waits with a loading mark, as wide as the box's and level with it.
        let (lid, lid_line) = (at("Lid"), at("74 g · bed 1"));
        assert!((lid.top() - name.top()).abs() < 0.5 && (lid_line.top() - line.top()).abs() < 0.5);
        assert!((lid.center().x - name.center().x - (lid_line.center().x - line.center().x)).abs() < 0.5);
        // Once both are rendered nothing moves.
        let mut both = state();
        both.pictures.insert("lid".into(), egui::TextureId::User(8));
        let (_, after) = drive_in(&view, 600.0, both, |_| Vec::new());
        let later = picture_rects(&after);
        assert_eq!(later.len(), 2);
        assert!(later.iter().any(|r| (r.center().x - lid.center().x).abs() < 0.5), "{later:?} {lid:?}");
        // A click on the line picks the part too.
        let click = |p: egui::Pos2| vec![vec![egui::Event::PointerMoved(p), button(p, true)], vec![button(p, false)]];
        let (events, _) = drive_in(&view, 600.0, state(), |_| click(lid_line.center()));
        assert_eq!(events, [Event::Click { id: "part:1".into() }]);
    }

    /// A row of pictures in a part of a split wraps at the part's width, as a gallery should;
    /// it does not run off to the right.
    #[test]
    fn a_row_in_a_split_wraps_at_the_parts_width() {
        let pictures: Vec<serde_json::Value> = (0..10)
            .map(|i| serde_json::json!({"type": "image", "data": picture([i * 20, 60, 60]), "width": 72.0, "id": format!("t{i}")}))
            .collect();
        let json = serde_json::json!({"v": 1, "root": {"type": "split", "ratio": 0.4,
            "first": {"type": "label", "text": "3D"},
            "second": {"type": "column", "children": [{"type": "row", "children": pictures},
                {"type": "button", "id": "apply", "label": "Apply"}]}}});
        let view: View = serde_json::from_value(json).unwrap();
        let (_, shapes) = drive(&view, 600.0, |_| Vec::new());
        let rects = picture_rects(&shapes);
        assert_eq!(rects.len(), 10, "{rects:?}");
        let right = rects.iter().map(|r| r.right()).fold(0.0, f32::max);
        assert!(right <= 600.0, "nothing runs off the window: {right}");
        let lines = rects.iter().map(|r| r.top().round() as i32).collect::<std::collections::BTreeSet<_>>();
        assert!(lines.len() >= 2, "the pictures wrap: {lines:?}");
        // The button after the row is drawn below the last line of pictures, inside the window.
        let apply = texts(&shapes).into_iter().find(|(t, ..)| t == "Apply").expect("the button");
        let bottom = rects.iter().map(|r| r.bottom()).fold(0.0, f32::max);
        assert!(apply.1.top() >= bottom && apply.1.bottom() < 600.0, "{:?} below {bottom}", apply.1);
    }

    /// Clicks through egui: a frame with the press, one with the release; the events the view sent.
    fn click_at(view: &View, p: egui::Pos2) -> Vec<Event> {
        drive(view, 400.0, |_| vec![vec![egui::Event::PointerMoved(p), button(p, true)], vec![button(p, false)]]).0
    }

    /// Clicks on the text `on`, wherever the view drew it.
    fn click_on(view: &View, on: &str) -> Vec<Event> {
        let click = |shapes: &Shapes| {
            let (_, rect, _) = texts(shapes).into_iter().find(|(t, ..)| t == on).expect("the text is drawn");
            let p = rect.center();
            vec![vec![egui::Event::PointerMoved(p), button(p, true)], vec![button(p, false)]]
        };
        drive(view, 400.0, click).0
    }

    /// The texts a frame drew: each with its place and whether it was cut short.
    fn texts(shapes: &Shapes) -> Vec<(String, Rect, bool)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Rect, bool)>) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().to_owned(), t.visual_bounding_rect(), t.galley.elided))
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| walk(&s.shape, &mut out));
        out
    }

    /// A live text field (a search) tells every keystroke, also the one that empties it; a
    /// plain one waits for Enter.
    #[test]
    fn a_live_field_tells_every_keystroke() {
        let typed = |live: bool| {
            let json = serde_json::json!({"v": 1, "root": {"type": "text_input", "id": "search", "value": "",
                "live": live}});
            let view: View = serde_json::from_value(json).unwrap();
            let at = egui::pos2(20.0, 17.0);
            drive(&view, 400.0, |_| {
                vec![
                    vec![egui::Event::PointerMoved(at), button(at, true)],
                    vec![button(at, false)],
                    Vec::new(),
                    vec![egui::Event::Text("b".into())],
                    vec![egui::Event::Text("r".into())],
                    vec![key(egui::Key::Backspace)],
                    vec![key(egui::Key::Backspace)],
                    Vec::new(),
                ]
            })
            .0
        };
        let said = |text: &str| Event::Changed { id: "search".into(), value: json!(text) };
        assert_eq!(typed(true), [said("b"), said("br"), said("b"), said("")]);
        assert_eq!(typed(false), [], "nothing until Enter (and it ends as it began)");
    }

    /// A number field with a minimum, typed into: nothing while typing (no clamping to 42 after
    /// the "2"), the whole number once on Enter.
    #[test]
    fn typed_numbers_are_sent_once_when_done() {
        let json = serde_json::json!({"v": 1, "root": {"type": "number_input", "id": "w", "value": 42.0,
            "min": 42.0, "max": 500.0, "unit": "mm"}});
        let view: View = serde_json::from_value(json).unwrap();
        let at = egui::pos2(20.0, 17.0);
        let typed = |last: egui::Event| {
            drive(&view, 400.0, |_| {
                vec![
                    vec![egui::Event::PointerMoved(at), button(at, true)],
                    vec![button(at, false)],
                    // The field takes the keyboard and selects its text.
                    Vec::new(),
                    vec![egui::Event::Text("2".into())],
                    vec![egui::Event::Text("50".into())],
                    vec![last],
                    Vec::new(),
                    Vec::new(),
                ]
            })
        };
        let (events, _) = typed(key(egui::Key::Enter));
        assert_eq!(events, [Event::Changed { id: "w".into(), value: json!(250.0) }]);
        let (events, shapes) = typed(key(egui::Key::Escape));
        assert_eq!(events, [], "Escape drops what was typed");
        assert!(texts(&shapes).iter().any(|(t, ..)| t.starts_with("42")), "{:?}", texts(&shapes));
    }

    /// A form's number is narrower than its field: a click beside it selects the number as one on
    /// it does, so what is typed replaces it (it was put behind it once: 5.0 became 5.08). A
    /// second click, into the text, places the cursor.
    #[test]
    fn typing_after_a_click_beside_a_number_replaces_it() {
        let json = serde_json::json!({"v": 1, "root": {"type": "form", "id": "f", "rows": [
            {"label": "Kachel", "node": {"type": "number_input", "id": "w", "value": 5.0, "unit": "mm"}}]}});
        let view: View = serde_json::from_value(json).unwrap();
        let typed = |beside: f32, clicks: usize| {
            let steps = |shapes: &Shapes| {
                let (_, rect, _) = texts(shapes).into_iter().find(|(t, ..)| t.starts_with("5.0")).expect("the number");
                let at = if beside > 0.0 { rect.right_center() + vec2(beside, 0.0) } else { rect.center() };
                let mut steps = Vec::new();
                for _ in 0..clicks {
                    steps.push(vec![egui::Event::PointerMoved(at), button(at, true)]);
                    steps.push(vec![button(at, false)]);
                    // Long enough for the next one not to be a double click.
                    steps.extend(vec![Vec::new(); 12]);
                }
                steps.extend([
                    vec![egui::Event::Text("8".into())],
                    vec![key(egui::Key::Enter)],
                    Vec::new(),
                    Vec::new(),
                ]);
                steps
            };
            drive(&view, 400.0, steps).0
        };
        let said = |value: f64| [Event::Changed { id: "w".into(), value: json!(value) }];
        assert_eq!(typed(0.0, 1), said(8.0), "on the number");
        assert_eq!(typed(150.0, 1), said(8.0), "beside it");
        assert_eq!(typed(150.0, 2), said(5.08), "a second click places the cursor at the end");
    }

    /// The sizes column of a narrow parts table cuts its values short: hovering shows one whole,
    /// and dragging the column's right edge makes room for it.
    #[test]
    fn cut_short_cells_can_be_read() {
        const SIZE: &str = "250.0 × 305.0 × 7.0 mm";
        let json = serde_json::json!({"v": 1, "root": {"type": "table", "id": "parts",
            "columns": [{"title": "Teil"}, {"title": "mm"}, {"title": "Stk.", "width": 36.0, "numeric": true}],
            "rows": [{"id": "0", "cells": ["baseplate_1A_5x4.stl", SIZE, "1"]}]}});
        let view: View = serde_json::from_value(json).unwrap();
        let cell = |shapes: &Shapes| texts(shapes).into_iter().find(|(t, _, elided)| t == SIZE && *elided);
        let whole = |shapes: &Shapes| texts(shapes).into_iter().any(|(t, _, elided)| t == SIZE && !elided);

        let (_, shapes) = drive(&view, 220.0, |shapes| {
            let (_, rect, _) = cell(shapes).expect("cut short at first");
            let hover = vec![egui::Event::PointerMoved(rect.center())];
            // Still for a second: longer than egui waits before a tooltip.
            std::iter::once(hover).chain(std::iter::repeat_n(Vec::new(), 20)).collect()
        });
        assert!(whole(&shapes), "the whole value on hover: {:?}", texts(&shapes));

        let (_, shapes) = drive(&view, 220.0, |shapes| {
            // The resize line of the sizes column: the last vertical line (the first column fills
            // the table and is not resized).
            let mut lines: Vec<f32> = shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::LineSegment { points: [a, b], .. } if a.x == b.x && (b.y - a.y).abs() > 15.0 => {
                        Some(a.x)
                    }
                    _ => None,
                })
                .collect();
            lines.sort_by(f32::total_cmp);
            let x = *lines.last().expect("a resize line");
            let at = |dx: f32| egui::pos2(x + dx, 40.0);
            let mut steps = vec![vec![egui::Event::PointerMoved(at(0.0)), button(at(0.0), true)]];
            steps.extend([10.0, 40.0, 80.0, 120.0].map(|dx| vec![egui::Event::PointerMoved(at(dx))]));
            steps.push(vec![button(at(120.0), false), egui::Event::PointerMoved(egui::pos2(5.0, 300.0))]);
            steps.extend([Vec::new(), Vec::new()]);
            steps
        });
        assert!(whole(&shapes) && cell(&shapes).is_none(), "room for the whole value: {:?}", texts(&shapes));
    }

    #[test]
    fn table_rows_are_picked_by_a_click() {
        let json = serde_json::json!({"v": 1, "root": {"type": "table", "id": "parts",
            "columns": [{"title": "Teil"}, {"title": "Anzahl", "width": 60.0, "numeric": true}],
            "rows": [{"id": "0", "cells": ["a", "1"]}, {"id": "1", "cells": ["b", "2"]}, {"id": "2", "cells": ["c", "3"]}],
            "max_height": 260.0}});
        let view: View = serde_json::from_value(json).unwrap();
        // The first cell of the second row.
        let events = click_on(&view, "b");
        assert_eq!(events, [Event::TableSelect { id: "parts".into(), row: Some("1".into()) }]);
    }

    /// Three buttons in a row too narrow for them: the third one goes to the next line, where
    /// a click finds it.
    #[test]
    fn rows_wrap_buttons_to_the_next_line() {
        let json = serde_json::json!({"v": 1, "root": {"type": "split", "ratio": 0.4,
            "first": {"type": "row", "children": [
                {"type": "button", "id": "a", "label": "Automatisch belegen"},
                {"type": "button", "id": "g", "label": "Generieren + Druckliste"},
                {"type": "button", "id": "k", "label": "Kalibrierteile"}]},
            "second": {"type": "label", "text": "x"}}});
        let view: View = serde_json::from_value(json).unwrap();
        // The part is 0.4 × (400 − 8) ≈ 157 points wide: one button per line.
        let (_, shapes) = drive(&view, 400.0, |_| Vec::new());
        let tops: Vec<f32> = ["Automatisch belegen", "Generieren + Druckliste", "Kalibrierteile"]
            .iter()
            .map(|label| texts(&shapes).into_iter().find(|(t, ..)| t == label).expect("the button").1.top())
            .collect();
        assert!(tops[0] < tops[1] && tops[1] < tops[2], "one below the other: {tops:?}");
        let events = click_on(&view, "Kalibrierteile");
        assert_eq!(events, [Event::Click { id: "k".into() }]);
    }

    /// Checkboxes in a row of a form, as Bingrove's "Mounting": a label is never cut short. One
    /// longer than its line wraps, and the next checkbox stands below it. (The kit's checkbox
    /// is as wide as what is left of its line, and cuts its label there.)
    #[test]
    fn checkboxes_in_a_row_keep_their_labels_whole() {
        let medium = "Screw holes (middle of the corner cells)";
        let long = "Hooks for IKEA Skadis (top edge, slide in from above, one per plate piece)";
        let json = serde_json::json!({"v": 1, "root": {"type": "form", "id": "f", "rows": [
            {"label": "Plate", "node": {"type": "select", "id": "s", "selected": "a",
                "options": [{"value": "a", "label": "with floor"}]}},
            {"label": "Mounting", "node": {"type": "row", "children": [
                {"type": "checkbox", "id": "a", "label": medium, "checked": false},
                {"type": "checkbox", "id": "b", "label": long, "checked": false},
                {"type": "checkbox", "id": "c", "label": "Dovetails", "checked": false}]}}]}});
        let view: View = serde_json::from_value(json).unwrap();
        let (_, shapes) = drive(&view, 420.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let label = |text: &str| {
            let (_, rect, cut) = drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}"));
            assert!(!cut && rect.right() <= 420.0, "{text} is whole and inside the panel: {rect:?}");
            *rect
        };
        let (first, second, third) = (label(medium), label(long), label("Dovetails"));
        assert!(second.top() >= first.bottom() && third.top() >= second.bottom(), "one below the other");
        assert_eq!(click_on(&view, "Dovetails"), [changed("c", serde_json::json!(true))]);
    }

    /// Checkboxes in a form's row each have a line of their own, under the field or the checkbox
    /// before them, also where there would be room beside it.
    #[test]
    fn checkboxes_in_a_form_have_lines_of_their_own_however_wide_it_is() {
        // Bingrove's Floor (a select and a checkbox) and Mounting (two checkboxes), in a part so
        // wide that both would fit beside each other.
        let root = serde_json::json!({"type": "form", "id": "plate", "rows": [
            {"label": "Floor", "node": {"type": "row", "children": [
                select("style", "skeleton (pads)"),
                {"type": "checkbox", "id": "below", "label": "Magnets from below", "checked": false}]}},
            {"label": "Mounting", "node": {"type": "row", "children": [
                {"type": "checkbox", "id": "screws", "label": "Screw holes", "checked": true},
                {"type": "checkbox", "id": "tails", "label": "Dovetails", "checked": true}]}}]});
        let (_, shapes) = drive(&view(root), 1200.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}")).1;
        let (select, below) = (at("skeleton (pads)"), at("Magnets from below"));
        let (screws, tails) = (at("Screw holes"), at("Dovetails"));
        assert!(below.top() >= select.bottom(), "under the select: {below:?} {select:?}");
        assert!((below.left() - select.left()).abs() < 20.0, "at the field's start: {below:?} {select:?}");
        assert!(tails.top() >= screws.bottom(), "under the first checkbox: {tails:?} {screws:?}");
        // (Text rectangles: "S" and "D" start a pixel apart in their glyphs.)
        assert!((tails.left() - screws.left()).abs() < 2.0, "one above the other: {tails:?} {screws:?}");
    }

    /// Bingrove's "Floor": a select and a checkbox in a form's row, too narrow for both on one
    /// line. The checkbox goes to the next line whole, greyed out as well as enabled, and its
    /// label stays on one line.
    #[test]
    fn a_checkbox_in_a_row_goes_to_the_next_line_whole() {
        let label = "Magnets from below";
        let option = "skeleton (pads under every cell)";
        for enabled in [false, true] {
            let json = serde_json::json!({"v": 1, "root": {"type": "form", "id": "f", "rows": [
                {"label": "Floor", "node": {"type": "row", "children": [
                    {"type": "select", "id": "s", "selected": "a", "options": [{"value": "a", "label": option}]},
                    {"type": "checkbox", "id": "m", "label": label, "checked": false, "enabled": enabled}]}}]}});
            let view: View = serde_json::from_value(json).unwrap();
            let (_, shapes) = drive(&view, 420.0, |_| Vec::new());
            let drawn = texts(&shapes);
            let rect = |text: &str| {
                drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}")).clone()
            };
            let ((_, select, _), (_, magnets, cut)) = (rect(option), rect(label));
            assert!(!cut && magnets.height() < 20.0, "enabled {enabled}: whole, on one line: {magnets:?}");
            assert!(magnets.top() >= select.bottom(), "enabled {enabled}: below the select: {magnets:?}, {select:?}");
        }
    }

    /// A checkbox whose label wraps, alone in a form's row: the next row follows it closely.
    #[test]
    fn a_wrapped_checkbox_in_a_form_leaves_no_blank_line() {
        let long = "Hooks in the cells (parts hang on them; without: magnets only, any bin fits)";
        let json = serde_json::json!({"v": 1, "root": {"type": "form", "id": "f", "rows": [
            {"label": "Plate", "node": {"type": "select", "id": "s", "selected": "a",
                "options": [{"value": "a", "label": "with floor"}]}},
            {"label": "Hold", "node": {"type": "checkbox", "id": "h", "label": long, "checked": true}},
            {"label": "Mounting", "node": {"type": "label", "text": "next"}}]}});
        let view: View = serde_json::from_value(json).unwrap();
        let (_, shapes) = drive(&view, 420.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let rect = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}")).1;
        let (hold, next) = (rect(long), rect("next"));
        assert!(hold.height() > 20.0, "the label wraps: {hold:?}");
        let gap = next.top() - hold.bottom();
        assert!(gap < 24.0, "no blank line between the rows: {gap} ({hold:?}, {next:?})");
    }

    /// A table whose last column has a width of the plugin's (Bingrove's "Bed") still fills the
    /// width: its first column without a width takes what is left.
    #[test]
    fn a_table_with_a_fixed_last_column_fills_its_width() {
        let width = 600.0;
        let root = serde_json::json!({"type": "table", "id": "parts",
            "columns": [{"title": "Part"}, {"title": "mm"}, {"title": "Qty", "width": 36.0, "numeric": true},
                        {"title": "Bed", "width": 52.0}],
            "rows": [{"id": "0", "cells": ["baseplate_1A", "212×173×4.7", "1", "fits"]}]});
        let (_, shapes) = drive(&view(root), width, |_| Vec::new());
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}")).1;
        // The fixed columns stand at the right edge, the part's name has the room.
        // (What is left on the right is the scroll bar's room.)
        assert!(at("Bed").left() > width - 52.0 - 40.0, "Bed at {:?}", at("Bed"));
        assert!(at("mm").left() > width / 3.0, "the first column takes what is left: mm at {:?}", at("mm"));
    }

    /// A bar below a long scrolling page, or below a split (as Texgrove's "Apply" bar), stays
    /// in sight at the bottom; the page scrolls above it.
    #[test]
    fn a_bar_below_what_fills_the_rest_stays_in_sight() {
        let lines: Vec<serde_json::Value> =
            (0..80).map(|i| serde_json::json!({"type": "label", "text": format!("line {i}")})).collect();
        let bar = serde_json::json!({"type": "row", "children": [
            {"type": "label", "text": "what you get"}, {"type": "button", "id": "apply", "label": "Apply"}]});
        let scroll = serde_json::json!({"type": "scroll", "children": lines});
        let pages = [
            serde_json::json!({"type": "column", "children": [scroll.clone(), bar.clone()]}),
            serde_json::json!({"type": "column", "children": [
                {"type": "split", "ratio": 0.5, "first": {"type": "label", "text": "preview"},
                 "second": {"type": "tabs", "id": "t", "selected": 0,
                            "tabs": [{"label": "Texture", "children": [scroll.clone()]}]}},
                bar.clone()]}),
        ];
        for page in pages {
            let (_, shapes) = drive(&view(page.clone()), 500.0, |_| Vec::new());
            let drawn = texts(&shapes);
            let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).map(|d| d.1);
            let apply = at("Apply").unwrap_or_else(|| panic!("the bar is drawn: {page}"));
            assert!(apply.bottom() <= 600.0, "in sight: {apply:?}");
            assert!(apply.top() > 500.0, "at the bottom: {apply:?}");
            assert!(at("line 0").is_some_and(|r| r.top() < 100.0), "the page starts at the top");
        }
        // A 3D view without a height leaves room for the parts under it, as Boxgrove's strip.
        let parts = serde_json::json!({"type": "column", "children": [
            {"type": "mesh_view", "id": "v", "key": "preview", "revision": 1},
            {"type": "row", "children": [
                {"type": "mesh_picture", "key": "p0", "revision": 1, "caption": "Box", "detail": "bed 1"},
                {"type": "mesh_picture", "key": "p1", "revision": 1, "caption": "Lid", "detail": "bed 1"}]}]});
        let (_, shapes) = drive(&view(parts), 500.0, |_| Vec::new());
        let lid = texts(&shapes).into_iter().find(|(t, ..)| t == "Lid").expect("the strip is drawn").1;
        assert!(lid.bottom() <= 600.0 && lid.top() > 400.0, "in sight at the bottom: {lid:?}");
        // Without anything after it, a scroll still takes the whole height.
        let (_, shapes) =
            drive(&view(serde_json::json!({"type": "column", "children": [scroll]})), 500.0, |_| Vec::new());
        assert!(texts(&shapes).iter().any(|(t, r, ..)| t == "line 30" && r.bottom() > 500.0));
    }

    /// A text as the value of a labelled form row stands level with its label (a summary).
    #[test]
    fn a_text_value_stands_level_with_its_label() {
        let form = serde_json::json!({"type": "form", "id": "summary", "rows": [
            {"label": "Model", "node": {"type": "label", "text": "mount.stl"}},
            {"label": "Where", "node": {"type": "label", "text": "everywhere"}}]});
        let (_, shapes) = drive(&view(form), 500.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}")).1;
        for (label, value) in [("Model", "mount.stl"), ("Where", "everywhere")] {
            let (l, v) = (at(label).center().y, at(value).center().y);
            assert!((l - v).abs() < 1.5, "{label} at {l}, {value} at {v}");
        }
    }

    /// A row of choices whose value is none of them shows none chosen (a gallery's groups while
    /// a search looks through all of them), and a click still picks.
    #[test]
    fn a_choice_of_none_shows_none_chosen() {
        let chosen = |selected: &str| {
            let radio = serde_json::json!({"type": "radio", "id": "group", "selected": selected,
                "options": [{"value": "a", "label": "Patterns"}, {"value": "b", "label": "Nature"}, {"value": "c", "label": "Yours"}]});
            let (_, shapes) = drive(&view(radio), 500.0, |_| Vec::new());
            let fill = Tokens::get().selected_bg;
            let mut n = 0;
            fn walk(shape: &egui::Shape, fill: Color32, n: &mut usize) {
                match shape {
                    egui::Shape::Rect(r) if r.fill == fill => *n += 1,
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, fill, n)),
                    _ => {}
                }
            }
            shapes.iter().for_each(|s| walk(&s.shape, fill, &mut n));
            n
        };
        assert_eq!(chosen("b"), 1);
        assert_eq!(chosen(""), 0, "none chosen, not the last one");
        let radio = serde_json::json!({"type": "radio", "id": "group", "selected": "",
            "options": [{"value": "a", "label": "Patterns"}, {"value": "c", "label": "Yours"}]});
        assert_eq!(click_on(&view(radio), "Yours"), [Event::Changed { id: "group".into(), value: "c".into() }]);
    }

    /// A spacer in a row puts what follows it at the right edge: Back and Next on the left,
    /// Apply on the right.
    #[test]
    fn a_spacer_puts_the_rest_of_a_row_on_the_right() {
        let row = serde_json::json!({"type": "row", "children": [
            {"type": "button", "id": "back", "label": "Back"},
            {"type": "button", "id": "next", "label": "Next"},
            {"type": "spacer"},
            {"type": "button", "id": "apply", "label": "Apply", "primary": true}]});
        let (_, shapes) = drive(&view(row.clone()), 500.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}")).1;
        assert!(at("Back").left() < 40.0 && at("Next").left() < at("Apply").left());
        assert!(at("Apply").right() > 500.0 - 40.0, "at the right edge: {:?}", at("Apply"));
        assert_eq!(click_on(&view(row), "Apply"), [Event::Click { id: "apply".into() }]);
    }

    /// A plugin's tools over its 3D view's top-left corner take clicks (not the view), and its
    /// caption stands in the bottom-left corner.
    #[test]
    fn tools_over_a_3d_view_take_clicks() {
        let page = serde_json::json!({"type": "column", "children": [
            {"type": "mesh_view", "id": "view", "key": "m", "revision": 1, "height": 400.0,
             "tools": [{"type": "row", "children": [
                {"type": "radio", "id": "tool", "options": [{"value": "off", "label": "Turn"}, {"value": "fill", "label": "Mark"}], "selected": "off"},
                {"type": "button", "id": "undo", "label": "Undo"}]}],
             "caption": "Click a face"}]});
        let (_, shapes) = drive(&view(page.clone()), 600.0, |_| Vec::new());
        let drawn = texts(&shapes);
        let at = |text: &str| drawn.iter().find(|(t, ..)| t == text).unwrap_or_else(|| panic!("{text}: {drawn:?}")).1;
        assert!(at("Turn").top() < 40.0 && at("Turn").left() < 40.0, "top left: {:?}", at("Turn"));
        assert!(at("Click a face").bottom() > 400.0 - 40.0 && at("Click a face").left() < 40.0);
        assert_eq!(click_on(&view(page.clone()), "Undo"), [Event::Click { id: "undo".into() }]);
        assert_eq!(click_on(&view(page), "Mark"), [Event::Changed { id: "tool".into(), value: "fill".into() }]);
    }

    /// The parts table of a panel like Bingrove's: below a 3D view in the second part of a split.
    #[test]
    fn tables_in_a_split_below_a_mesh_view_take_clicks() {
        let json = serde_json::json!({"v": 1, "root": {"type": "split", "ratio": 0.5,
            "first": {"type": "label", "text": "form"},
            "second": {"type": "column", "children": [
                {"type": "mesh_view", "id": "m", "key": "drawer", "revision": 1, "height": 100.0},
                {"type": "table", "id": "parts", "columns": [{"title": "Teil"}, {"title": "Anzahl", "width": 60.0}],
                 "rows": [{"id": "0", "cells": ["baseplate_1A_5x4.stl", "1"]}, {"id": "1", "cells": ["bin_2x1_6u.stl", "2"]}],
                 "max_height": 260.0}]}}});
        let view: View = serde_json::from_value(json).unwrap();
        // On the text of the second row's first cell.
        let events = click_on(&view, "bin_2x1_6u.stl");
        assert_eq!(events, [Event::TableSelect { id: "parts".into(), row: Some("1".into()) }]);
    }
}
