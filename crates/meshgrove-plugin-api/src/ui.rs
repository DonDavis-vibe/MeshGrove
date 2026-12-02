//! The panels of a plugin, Elm-like: the plugin renders a [`View`] (a tree of [`Node`]s),
//! Meshgrove draws it with its own widgets and sends back an [`Event`] when the user does
//! something; the plugin answers with [`Effect`]s and renders anew.
//!
//! Widgets Meshgrove does not know (from a newer API) are read as [`Node::Unknown`] and drawn
//! as a placeholder, so an older Meshgrove still shows the rest of the panel.

use serde::{Deserialize, Serialize};

use crate::bundle::Bundle;
use crate::manifest::HostInfo;

/// Version of the widget tree.
pub const UI_VERSION: u32 = 1;

/// What `panel.render()` returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct View {
    /// [`UI_VERSION`] when it was rendered.
    pub v: u32,
    pub root: Node,
}

impl View {
    pub fn new(root: Node) -> View {
        View { v: UI_VERSION, root }
    }
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn one() -> u32 {
    1
}

/// One widget. Every input carries an `id`; its events name it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Node {
    // ---- Layout ----
    Column {
        #[serde(default)]
        children: Vec<Node>,
    },
    Row {
        #[serde(default)]
        children: Vec<Node>,
    },
    /// A framed group, with a title that folds it when `collapsible`.
    Group {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        collapsible: bool,
        #[serde(default)]
        children: Vec<Node>,
    },
    Tabs {
        id: String,
        #[serde(default)]
        selected: usize,
        tabs: Vec<Tab>,
    },
    /// Two parts side by side (or one above the other when `vertical`), the user can move the
    /// border; `ratio` is the first part's share.
    Split {
        #[serde(default, skip_serializing_if = "is_false")]
        vertical: bool,
        #[serde(default = "half")]
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height: Option<f32>,
        #[serde(default)]
        children: Vec<Node>,
    },

    // ---- Display ----
    Label {
        text: String,
        #[serde(default, skip_serializing_if = "TextStyle::is_body")]
        style: TextStyle,
    },
    Markdown {
        text: String,
    },
    Separator,
    /// In a `row`: what follows it stands at the row's right edge (a button that ends a line,
    /// as "Apply"). From API 0.4 (Meshgrove 0.15.0); older ones show a placeholder there.
    Spacer,
    /// A picture: PNG or JPEG, base64. With an `id` it can be clicked, for a gallery to pick
    /// from.
    Image {
        data: String,
        #[serde(default = "png")]
        mime: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        /// A click on the picture sends [`Event::Click`] with this id. From API 0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Drawn as the one that is chosen (a frame round it); for pictures with an `id`.
        /// From API 0.2.
        #[serde(default, skip_serializing_if = "is_false")]
        selected: bool,
        /// A name under the picture, as wide as it (shortened with … when longer, the whole on
        /// hover): tiles of a gallery keep one width. From API 0.4 (Meshgrove 0.15.0); older
        /// ones show the picture alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
    Notice {
        #[serde(default)]
        level: Level,
        text: String,
    },
    /// `None`: busy, no idea how far.
    Progress {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fraction: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },

    // ---- Input ----
    Button {
        id: String,
        label: String,
        #[serde(default, skip_serializing_if = "is_false")]
        primary: bool,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    TextInput {
        id: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        multiline: bool,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
        /// [`Event::Changed`] on every keystroke (a search that follows the typing), not only when
        /// the user is done (Enter or leaving the field). From API 0.4 (Meshgrove 0.15.0); older
        /// ones send it when done.
        #[serde(default, skip_serializing_if = "is_false")]
        live: bool,
    },
    /// A number; with `unit` Mm Meshgrove shows it in the user's units (mm or inches) but always
    /// reports millimetres.
    NumberInput {
        id: String,
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "Unit::is_none")]
        unit: Unit,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decimals: Option<u8>,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    Slider {
        id: String,
        value: f64,
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    Checkbox {
        id: String,
        label: String,
        checked: bool,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    /// A drop-down; `selected` is a choice's value.
    Select {
        id: String,
        options: Vec<Choice>,
        selected: String,
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        enabled: bool,
    },
    Radio {
        id: String,
        options: Vec<Choice>,
        selected: String,
    },
    /// `#rrggbb` or `#rrggbbaa`.
    Color {
        id: String,
        value: String,
    },
    /// Labelled rows; with `submit` a button that sends [`Event::Submit`] with every value.
    Form {
        id: String,
        rows: Vec<FormRow>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submit: Option<String>,
    },
    Table {
        id: String,
        columns: Vec<TableColumn>,
        rows: Vec<TableRow>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height: Option<f32>,
    },

    // ---- Host widgets ----
    GridEditor(GridEditor),
    Canvas(Canvas),
    /// A 3D view of the plugin's triangles: when `revision` changes Meshgrove asks
    /// `panel.mesh(key)` for them anew.
    MeshView {
        id: String,
        key: String,
        revision: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f32>,
        /// A printer bed to show under the model (x, y in mm).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bed: Option<[f32; 2]>,
        /// The space the model is meant to fit (its minimum and maximum corner, in the
        /// coordinates of the triangles), drawn as a coloured frame round the model and kept in
        /// the picture; a rectangle when it has no extent along one axis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<[[f32; 3]; 2]>,
        /// The user paints on the model, or picks points on it, instead of turning it with the
        /// left button ([`Event::MeshStroke`], [`Event::MeshPick`]). From API 0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paint: Option<MeshPaint>,
        /// Colours over the model, one class per triangle, which Meshgrove asks for with
        /// `panel.mesh(overlay.key)` when the overlay's revision changes. From API 0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overlay: Option<MeshOverlay>,
        /// The plugin's tools for this view, drawn over its top-left corner (rows of buttons,
        /// radios, sliders: one node per line); Meshgrove's own buttons move to the top right.
        /// From API 0.4 (Meshgrove 0.15.0); older ones leave them out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tools: Vec<Node>,
        /// A line of text in the view's bottom-left corner, as how the tool in hand works.
        /// From API 0.4 (Meshgrove 0.15.0).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        /// The camera fits the model alone; the frame stays as lines round it, running out of
        /// the picture where it is much larger (a small box in a large build volume). From
        /// API 0.4 (Meshgrove 0.15.0); older ones keep model and frame in the picture.
        #[serde(default, skip_serializing_if = "is_false")]
        fit_model: bool,
        /// Sizes drawn on the model as in a drawing: extension lines from its edges, a line with
        /// arrows, the number in the middle, coloured by axis. Meshgrove puts each on an edge
        /// that faces the camera; a click on an editable one lets the user type a new size,
        /// sent as [`Event::Changed`] with the dimension's id and the size in millimetres. From
        /// API 0.4 (Meshgrove 0.15.0); older ones leave them out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        dimensions: Vec<MeshDimension>,
    },
    /// A small picture of one of the plugin's meshes, as Meshgrove renders models for its
    /// gallery: when `revision` changes it asks `panel.mesh(key)` anew (a key a
    /// [`Node::MeshView`] shows too is asked for once). Drawn as a tile like a captioned
    /// [`Node::Image`]: a box round the picture, `caption` and `detail` under it, clickable with
    /// an `id`, framed when `selected`. For a list of parts. From API 0.4 (Meshgrove 0.15.0);
    /// older ones show a placeholder.
    MeshPicture {
        key: String,
        revision: u64,
        /// The picture's width and height in points (96 when not set).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        selected: bool,
        /// A name under the picture, shortened with … to its width (the whole on hover).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
        /// A second, smaller line under the name ("160 g · bed 1").
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },

    /// A widget this Meshgrove does not know.
    #[serde(other)]
    Unknown,
}

fn half() -> f32 {
    0.5
}

fn five() -> f32 {
    5.0
}

/// Painting on a [`Node::MeshView`]. While it is set the left button belongs to the tool: the
/// right button turns the model, the middle one moves it, the wheel zooms. What a press starts
/// it finishes, whatever the pointer does on the way; Shift held at the press erases. A press
/// outside the view does nothing, and a double click does not reset the camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeshPaint {
    #[serde(default)]
    pub tool: PaintTool,
    /// Radius of the brush in mm, shown as a circle on the surface under the pointer.
    #[serde(default = "five")]
    pub radius_mm: f32,
    /// What Meshgrove tints painted triangles with until the next overlay arrives
    /// (`#rrggbb[aa]`); none: a light orange.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    /// The same for erasing; none: the model's own colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erase_tint: Option<String>,
    /// With [`PaintTool::Click`]: the smooth surface under the pointer lights up before the
    /// click, so the user sees what a click would pick. The surface is every triangle reached
    /// from the one under the pointer over edges whose two faces differ by no more than this
    /// many degrees, each step measured from the face it comes from (as a plugin picks a wall
    /// up to its sharp edges). Edges with one face, or more than two, end it. None: no light
    /// (and so for Meshgrove before 0.15.0, which does not know the field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_degrees: Option<f32>,
}

impl Default for MeshPaint {
    fn default() -> MeshPaint {
        MeshPaint { tool: PaintTool::Brush, radius_mm: five(), tint: None, erase_tint: None, surface_degrees: None }
    }
}

/// What the left button does on a painted [`Node::MeshView`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PaintTool {
    /// Dabs along the stroke, one where it has moved by a quarter of the radius: each a hit
    /// at the dab's centre (the plugin takes the triangles within `radius_mm` of it).
    #[default]
    Brush,
    /// Every triangle the pointer passes over, once per stroke.
    Triangles,
    /// A click sends [`Event::MeshPick`]; dragging does nothing.
    Click,
    /// Where the pointer goes on the surface, one hit per few pixels (to place or move
    /// something); nothing is tinted.
    Drag,
}

/// See [`Node::MeshView`]'s `overlay`. The plugin answers `panel.mesh(key)` with `positions`
/// empty and `indices` holding one class per triangle of the mesh view's triangles, in their
/// order; class `k` is drawn in `palette[k]`. A class without an entry, or with a transparent
/// one, shows the model's own colour; a half transparent one is mixed with it. An overlay
/// whose length does not match the triangles (it was made for another mesh) is ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeshOverlay {
    pub key: String,
    pub revision: u64,
    /// `#rrggbb` or `#rrggbbaa` per class.
    #[serde(default)]
    pub palette: Vec<String>,
}

/// One size on a [`Node::MeshView`]: how long a box is along one axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeshDimension {
    /// Names the size in [`Event::Changed`] when the user types a new one.
    pub id: String,
    /// The box the size is measured on (its minimum and maximum corner, in the coordinates of
    /// the triangles), usually the model's outside or the space it fits.
    pub bounds: [[f32; 3]; 2],
    /// Which way the size runs.
    pub axis: Axis,
    /// The size in millimetres, as the number shows it (in the user's units).
    pub value: f64,
    /// Decimals of the number (1 when not set; two more in inches).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    /// The user may type a new size within this range (millimetres); none: shown only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<[f64; 2]>,
    /// Dashed lines: a second set, as the space the model fits beside the model's own sizes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dashed: bool,
}

/// An axis of the plugin's coordinates; dimensions are coloured by it (x red, y green, z blue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}

/// A point on a mesh view's triangles, in the plugin's coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MeshHit {
    /// The triangle's index in the mesh the plugin gave (`indices[3 * triangle ..]`).
    pub triangle: u32,
    pub point: [f32; 3],
    /// The triangle's normal, turned towards the camera.
    pub normal: [f32; 3],
}

/// Where a [`Event::MeshStroke`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StrokePhase {
    Start,
    Move,
    End,
}

fn png() -> String {
    "image/png".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Tab {
    pub label: String,
    #[serde(default)]
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    #[default]
    Body,
    Heading,
    Strong,
    Small,
    Weak,
    Mono,
}

impl TextStyle {
    fn is_body(&self) -> bool {
        *self == TextStyle::Body
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Level {
    #[default]
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    None,
    /// A length in millimetres.
    Mm,
    Degrees,
    Percent,
}

impl Unit {
    fn is_none(&self) -> bool {
        *self == Unit::None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FormRow {
    pub label: String,
    pub node: Node,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TableColumn {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Numbers right-aligned.
    #[serde(default, skip_serializing_if = "is_false")]
    pub numeric: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TableRow {
    pub id: String,
    pub cells: Vec<String>,
}

/// A grid of cells with items on it (Gridfinity bins in a drawer). Meshgrove handles the mouse
/// and keys itself (drag, resize, draw a new item, select several, arrows, Delete, a context
/// menu) with snapping and a red preview where something does not fit, and reports each change
/// as an [`Event::Grid`]; the plugin checks it and renders anew.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GridEditor {
    pub id: String,
    /// Cells across and down.
    pub cols: u32,
    pub rows: u32,
    /// Edge of one cell in mm (42 for Gridfinity).
    pub pitch: f32,
    /// Positions snap to this fraction of a cell (2: half cells).
    #[serde(default = "one")]
    pub snap_div: u32,
    /// Areas around or on the grid (the edges of a drawer), in cells; they may reach outside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zones: Vec<GridZone>,
    #[serde(default)]
    pub items: Vec<GridItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GridZone {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Items may be placed into it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub accepts_items: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GridItem {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Short marks in a corner ("6u", "⚲").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    /// Entries of its context menu, reported as [`GridChange::Action`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Action {
    pub id: String,
    pub label: String,
}

/// A drawing in its own units (scaled to fit), for outlines and silhouettes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Canvas {
    pub id: String,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub shapes: Vec<Shape>,
    /// Clicks and drags are reported ([`Event::Canvas`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub interactive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Shape {
    Line {
        points: Vec<[f32; 2]>,
        #[serde(default)]
        stroke: Stroke,
    },
    Polygon {
        points: Vec<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default)]
        stroke: Stroke,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default)]
        stroke: Stroke,
        /// Named shapes are reported when clicked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Circle {
        x: f32,
        y: f32,
        r: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<String>,
        #[serde(default)]
        stroke: Stroke,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stroke {
    pub width: f32,
    pub color: String,
}

impl Default for Stroke {
    fn default() -> Stroke {
        Stroke { width: 1.0, color: "#888888".into() }
    }
}

/// What the user did, or what happened to work the panel started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Click {
        id: String,
    },
    /// An input's new value (text, number in mm, bool, a choice's value, a tab's index).
    Changed {
        id: String,
        value: serde_json::Value,
    },
    /// A form's submit button: every input of the form by its id.
    Submit {
        id: String,
        values: serde_json::Map<String, serde_json::Value>,
    },
    TableSelect {
        id: String,
        row: Option<String>,
    },
    Grid {
        id: String,
        change: GridChange,
    },
    Canvas {
        id: String,
        change: CanvasChange,
    },
    JobProgress {
        job: String,
        fraction: f32,
        #[serde(default)]
        message: String,
    },
    /// A job is done: its answer, or why it failed.
    JobFinished {
        job: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// A file the user picked after [`Effect::OpenFileDialog`], copied to `path` (below `/tmp`,
    /// or `/data/picked` when the effect asked for it); `name` is the file's own.
    FilePicked {
        id: String,
        name: String,
        path: String,
    },
    /// Language, theme or printers changed.
    HostChanged {
        info: HostInfo,
    },
    /// What became of a bundle the panel handed over with [`Effect::ApplyBundle`] or
    /// [`Effect::ProposeBundle`]. `title` is the bundle's. An older Meshgrove does not send it.
    BundleFinished {
        title: String,
        outcome: BundleOutcome,
    },
    /// A click on a mesh view whose paint tool is `click`: where it hit the model (none: next
    /// to it), and whether Shift was held when the button went down. From API 0.2.
    MeshPick {
        id: String,
        hit: Option<MeshHit>,
        #[serde(default, skip_serializing_if = "is_false")]
        shift: bool,
    },
    /// Painting on a mesh view (tools `brush`, `triangles`, `drag`), sent while the button is
    /// held about every 50 ms with what was added since: `start` first, then `move`, `end` when
    /// it is let go (it may bring hits as well). `stroke` numbers the strokes of the view;
    /// `erase` is Shift at the press and stays for the whole stroke. Meshgrove sends none while
    /// the panel is busy with an event and holds the hits back meanwhile. From API 0.2.
    MeshStroke {
        id: String,
        stroke: u64,
        phase: StrokePhase,
        #[serde(default, skip_serializing_if = "is_false")]
        erase: bool,
        #[serde(default)]
        hits: Vec<MeshHit>,
    },
    /// Library files the user opened with this panel, by their ids (a file type that receives
    /// ids, [`crate::manifest::Receive::Ids`]): one file or a whole selection. The panel and the
    /// jobs it starts may read exactly these through `library` from now on, whether or not the
    /// user lets the plugin read the library. From API 0.2.
    ModelsOpened {
        ids: Vec<String>,
    },
    /// The folder the user chose after [`Effect::PickFolder`]. `target` stands for it: put it in
    /// a bundle's [`crate::Bundle::target`] and the files land there. It is good for this panel
    /// (also after a restart), and says nothing about where the folder is. `label` names it for
    /// the user ("Werkstatt/Boxen": library, then the folders below it); the folder may not
    /// exist yet (the user named a new one), it is made when files land in it. From API 0.3.
    FolderPicked {
        id: String,
        target: String,
        label: String,
    },
    /// An event of a newer API than this crate's: nothing to do.
    #[serde(other)]
    Unknown,
}

/// See [`Event::BundleFinished`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BundleOutcome {
    /// In the library, as one change the history can undo: `steps` went through, `skipped` did
    /// nothing (a file already had that tag, say).
    Applied { steps: u32, skipped: u32 },
    /// Waiting in the review, for the user to decide.
    Queued,
    /// The user has not allowed this plugin to put files into the library (Settings → Plugins).
    /// The files are gone; nothing was tried.
    Refused,
    /// It did not work, and the library is as it was.
    Failed { error: String },
}

/// A change on a [`GridEditor`], in cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GridChange {
    Moved {
        item: String,
        x: f32,
        y: f32,
    },
    Resized {
        item: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// The user drew a new item on free cells.
    Created {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Merge {
        items: Vec<String>,
    },
    Split {
        item: String,
    },
    Deleted {
        items: Vec<String>,
    },
    Selected {
        items: Vec<String>,
    },
    /// An entry of the item's context menu.
    Action {
        item: String,
        action: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CanvasChange {
    Click {
        x: f32,
        y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shape: Option<String>,
    },
    Drag {
        from: [f32; 2],
        to: [f32; 2],
    },
}

/// What the plugin asks Meshgrove to do after an event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    Toast {
        text: String,
        #[serde(default)]
        level: Level,
    },
    /// Background jobs, run in parallel, each in a fresh instance of the plugin; they all write
    /// into one staging folder (`/out`), which a following bundle hands over.
    StartJobs {
        jobs: Vec<JobSpec>,
    },
    CancelJob {
        job: String,
    },
    /// Put the files into the library now (the user clicked for it); undo is in the history.
    ApplyBundle {
        bundle: Bundle,
    },
    /// Let the user look at the bundle in the review first.
    ProposeBundle {
        bundle: Bundle,
    },
    /// Offer a file the plugin wrote (below `/out` or `/tmp`) for saving where the user likes.
    SaveFile {
        path: String,
        name: String,
    },
    /// Ask for a file with the system's file dialog; it arrives as [`Event::FilePicked`].
    OpenFileDialog {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Without the dot ("json", "png").
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extensions: Vec<String>,
        /// Several files may be picked: each arrives as a [`Event::FilePicked`] of its own.
        /// From API 0.2.
        #[serde(default, skip_serializing_if = "is_false")]
        multiple: bool,
        /// Where the copies go. From API 0.2.
        #[serde(default, skip_serializing_if = "PickInto::is_tmp")]
        into: PickInto,
    },
    OpenPanel {
        panel: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
    },
    /// Show a library file in the gallery (by its id).
    SelectModel {
        id: String,
    },
    /// Render again after this long (an animation, polling).
    RepaintAfter {
        ms: u32,
    },
    /// Let the user choose a folder in one of the libraries, with Meshgrove's own folder
    /// chooser; it arrives as [`Event::FolderPicked`], nothing arrives when the user cancels.
    /// `title` heads the chooser ("Where should the drawer go?"). From API 0.3.
    PickFolder {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// An effect of a newer API than this Meshgrove's: it is skipped, the others are done.
    #[serde(other)]
    Unknown,
}

/// Where a file the user picked is copied to ([`Effect::OpenFileDialog`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PickInto {
    /// The panel's `/tmp`, as `/tmp/<name>`: gone when the panel closes, and jobs do not see it
    /// (each has a `/tmp` of its own).
    #[default]
    Tmp,
    /// The plugin's `/data`, as `/data/picked/<name>`: it stays, and the panel's jobs read it
    /// too. A file of that name with other content is kept; the new one gets a number.
    Data,
}

impl PickInto {
    fn is_tmp(&self) -> bool {
        *self == PickInto::Tmp
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct JobSpec {
    /// The panel's name for it, in [`Event::JobProgress`] and [`Event::JobFinished`].
    pub id: String,
    /// What `run-job` gets as `kind`.
    pub kind: String,
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

// ---- Shorthands ----

impl Node {
    pub fn column(children: Vec<Node>) -> Node {
        Node::Column { children }
    }

    pub fn row(children: Vec<Node>) -> Node {
        Node::Row { children }
    }

    pub fn label(text: impl Into<String>) -> Node {
        Node::Label { text: text.into(), style: TextStyle::Body }
    }

    pub fn heading(text: impl Into<String>) -> Node {
        Node::Label { text: text.into(), style: TextStyle::Heading }
    }

    pub fn button(id: impl Into<String>, label: impl Into<String>) -> Node {
        Node::Button { id: id.into(), label: label.into(), primary: false, enabled: true }
    }

    /// A length in millimetres.
    pub fn mm(id: impl Into<String>, value: f64, min: f64, max: f64) -> Node {
        Node::NumberInput {
            id: id.into(),
            value,
            min: Some(min),
            max: Some(max),
            step: None,
            unit: Unit::Mm,
            decimals: Some(1),
            enabled: true,
        }
    }

    pub fn text_input(id: impl Into<String>, value: impl Into<String>) -> Node {
        Node::TextInput { id: id.into(), value: value.into(), hint: None, multiline: false, enabled: true, live: false }
    }

    /// A picture (`data`: base64 PNG) with nothing else set. Build pictures and 3D views with
    /// these shorthands and set what you need afterwards (`if let Node::Image { width, .. } =
    /// &mut node`): a struct literal stops compiling when a newer API adds a field.
    pub fn image(data: impl Into<String>) -> Node {
        Node::Image { data: data.into(), mime: png(), width: None, alt: None, id: None, selected: false, caption: None }
    }

    /// A 3D view of the plugin's mesh `key` (asked for anew when `revision` changes), filling
    /// the room left, with nothing else set; see [`Node::image`].
    pub fn mesh_view(id: impl Into<String>, key: impl Into<String>, revision: u64) -> Node {
        Node::MeshView {
            id: id.into(),
            key: key.into(),
            revision,
            height: None,
            bed: None,
            frame: None,
            paint: None,
            overlay: None,
            tools: Vec::new(),
            caption: None,
            fit_model: false,
            dimensions: Vec::new(),
        }
    }

    /// Every node in the tree, depth first (this one first).
    pub fn walk(&self) -> Vec<&Node> {
        let mut out = vec![self];
        let mut i = 0;
        while i < out.len() {
            let node = out[i];
            match node {
                Node::Column { children } | Node::Row { children } => out.extend(children),
                Node::Group { children, .. } | Node::Scroll { children, .. } => out.extend(children),
                Node::Tabs { tabs, .. } => out.extend(tabs.iter().flat_map(|t| &t.children)),
                Node::Split { first, second, .. } => out.extend([first.as_ref(), second.as_ref()]),
                Node::Form { rows, .. } => out.extend(rows.iter().map(|r| &r.node)),
                Node::MeshView { tools, .. } => out.extend(tools),
                _ => {}
            }
            i += 1;
        }
        out
    }

    /// The input with this id, anywhere in the tree.
    pub fn find(&self, id: &str) -> Option<&Node> {
        self.walk().into_iter().find(|n| n.id() == Some(id))
    }

    /// The id of an input (or a host widget).
    pub fn id(&self) -> Option<&str> {
        match self {
            Node::Tabs { id, .. }
            | Node::Button { id, .. }
            | Node::TextInput { id, .. }
            | Node::NumberInput { id, .. }
            | Node::Slider { id, .. }
            | Node::Checkbox { id, .. }
            | Node::Select { id, .. }
            | Node::Radio { id, .. }
            | Node::Color { id, .. }
            | Node::Form { id, .. }
            | Node::Table { id, .. }
            | Node::MeshView { id, .. } => Some(id),
            Node::GridEditor(g) => Some(&g.id),
            Node::Canvas(c) => Some(&c.id),
            Node::Image { id, .. } | Node::MeshPicture { id, .. } => id.as_deref(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From API 0.4 (Meshgrove 0.15.0): pictures of meshes, and a 3D view that fits the model. A
    /// view without `fit_model` reads as before and writes nothing new.
    #[test]
    fn mesh_pictures_and_fitting_the_model_read_as_documented() {
        let json = serde_json::json!({"type": "mesh_picture", "key": "part:0", "revision": 2, "width": 80.0,
            "id": "part", "selected": true, "caption": "Box", "detail": "160 g · bed 1"});
        let node: Node = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(
            node,
            Node::MeshPicture {
                key: "part:0".into(),
                revision: 2,
                width: Some(80.0),
                id: Some("part".into()),
                selected: true,
                caption: Some("Box".into()),
                detail: Some("160 g · bed 1".into()),
            }
        );
        assert_eq!(serde_json::to_value(&node).unwrap(), json);
        assert_eq!(node.id(), Some("part"));
        let plain = serde_json::json!({"type": "mesh_picture", "key": "k", "revision": 1});
        assert_eq!(serde_json::to_value(serde_json::from_value::<Node>(plain.clone()).unwrap()).unwrap(), plain);

        let old = serde_json::json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1});
        let view: Node = serde_json::from_value(old.clone()).unwrap();
        assert!(matches!(view, Node::MeshView { fit_model: false, .. }));
        assert_eq!(serde_json::to_value(&view).unwrap(), old);
        let fitted: Node = serde_json::from_value(
            serde_json::json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1, "fit_model": true}),
        )
        .unwrap();
        assert!(matches!(fitted, Node::MeshView { fit_model: true, .. }));
    }

    /// A dimension as `docs/plugins.md` shows it; a view without any writes none.
    #[test]
    fn dimensions_read_as_documented() {
        let json = serde_json::json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1, "dimensions": [
            {"id": "w", "bounds": [[0.0, 0.0, 0.0], [163.5, 113.5, 64.5]], "axis": "x", "value": 163.6,
             "edit": [20.0, 400.0]},
            {"id": "frame_w", "bounds": [[-5.0, -5.0, 0.0], [170.0, 120.0, 70.0]], "axis": "z", "value": 70.0,
             "decimals": 0, "dashed": true}]});
        let view: Node = serde_json::from_value(json.clone()).unwrap();
        let Node::MeshView { dimensions, .. } = &view else { panic!() };
        assert_eq!(
            dimensions[0],
            MeshDimension {
                id: "w".into(),
                bounds: [[0.0, 0.0, 0.0], [163.5, 113.5, 64.5]],
                axis: Axis::X,
                value: 163.6,
                decimals: None,
                edit: Some([20.0, 400.0]),
                dashed: false,
            }
        );
        assert!(dimensions[1].dashed && dimensions[1].axis == Axis::Z && dimensions[1].edit.is_none());
        assert_eq!(serde_json::to_value(&view).unwrap(), json);
    }

    #[test]
    fn a_bundles_outcome_reads_as_documented() {
        let applied =
            Event::BundleFinished { title: "Box".into(), outcome: BundleOutcome::Applied { steps: 56, skipped: 0 } };
        let json = serde_json::json!({"type": "bundle_finished", "title": "Box",
            "outcome": {"status": "applied", "steps": 56, "skipped": 0}});
        assert_eq!(serde_json::to_value(&applied).unwrap(), json);
        assert_eq!(serde_json::from_value::<Event>(json).unwrap(), applied);
        for (outcome, json) in [
            (BundleOutcome::Queued, serde_json::json!({"status": "queued"})),
            (BundleOutcome::Refused, serde_json::json!({"status": "refused"})),
            (
                BundleOutcome::Failed { error: "disk full".into() },
                serde_json::json!({"status": "failed", "error": "disk full"}),
            ),
        ] {
            assert_eq!(serde_json::to_value(&outcome).unwrap(), json);
            assert_eq!(serde_json::from_value::<BundleOutcome>(json).unwrap(), outcome);
        }
    }

    #[test]
    fn events_of_a_newer_api_are_read_as_unknown() {
        let event: Event = serde_json::from_str(r#"{"type": "from_the_future", "x": 1}"#).unwrap();
        assert_eq!(event, Event::Unknown);
    }
    use serde_json::json;

    fn round_trip<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(value: &T) {
        let text = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
    }

    fn sample() -> View {
        View::new(Node::column(vec![
            Node::heading("Box"),
            Node::Form {
                id: "size".into(),
                rows: vec![
                    FormRow { label: "Width".into(), node: Node::mm("width", 20.0, 1.0, 300.0) },
                    FormRow { label: "Name".into(), node: Node::text_input("name", "box") },
                ],
                submit: None,
            },
            Node::Split {
                vertical: false,
                ratio: 0.6,
                first: Box::new(Node::GridEditor(GridEditor {
                    id: "grid".into(),
                    cols: 5,
                    rows: 7,
                    pitch: 42.0,
                    snap_div: 1,
                    zones: vec![GridZone {
                        id: "left".into(),
                        x: -0.46,
                        y: 0.0,
                        w: 0.46,
                        h: 7.0,
                        label: Some("19.5".into()),
                        color: None,
                        accepts_items: true,
                    }],
                    items: vec![GridItem {
                        id: "b1".into(),
                        x: 0.0,
                        y: 0.0,
                        w: 2.0,
                        h: 1.0,
                        color: Some("#4a90d9".into()),
                        label: Some("2×1".into()),
                        badges: vec!["6u".into()],
                        actions: vec![Action { id: "split".into(), label: "Split".into() }],
                        locked: false,
                    }],
                    selected: vec![],
                    height: None,
                })),
                second: Box::new(Node::MeshView {
                    id: "view".into(),
                    key: "box".into(),
                    revision: 3,
                    height: Some(240.0),
                    bed: None,
                    frame: Some([[0.0, 0.0, 0.0], [84.0, 42.0, 21.0]]),
                    paint: Some(MeshPaint { tool: PaintTool::Triangles, ..MeshPaint::default() }),
                    overlay: Some(MeshOverlay { key: "mask".into(), revision: 2, palette: vec!["#00000000".into()] }),
                    tools: vec![Node::button("undo", "Undo")],
                    caption: Some("Click a face".into()),
                    fit_model: true,
                    dimensions: Vec::new(),
                }),
            },
            Node::Canvas(Canvas {
                id: "outline".into(),
                width: 100.0,
                height: 50.0,
                shapes: vec![
                    Shape::Polygon {
                        points: vec![[0.0, 0.0], [10.0, 0.0], [5.0, 8.0]],
                        fill: None,
                        stroke: Stroke::default(),
                    },
                    Shape::Text { x: 1.0, y: 2.0, text: "A".into(), size: None, color: None },
                ],
                interactive: true,
                background: None,
            }),
            Node::Table {
                id: "bom".into(),
                columns: vec![TableColumn { title: "Part".into(), width: None, numeric: false }],
                rows: vec![TableRow { id: "p1".into(), cells: vec!["bin".into()] }],
                selected: None,
                max_height: None,
            },
            Node::button("apply", "Apply"),
            Node::Separator,
        ]))
    }

    #[test]
    fn views_round_trip() {
        let view = sample();
        round_trip(&view);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["v"], 1);
        assert_eq!(json["root"]["children"][1]["rows"][0]["node"]["unit"], "mm");
        assert!(json["root"]["children"][6].get("enabled").is_none(), "defaults stay out of the JSON");
        assert_eq!(view.root.find("width").and_then(Node::id), Some("width"));
        assert!(matches!(view.root.find("grid"), Some(Node::GridEditor(_))));
    }

    #[test]
    fn a_mesh_view_reads_with_and_without_a_frame() {
        // What a plugin built against an older API sends: no frame.
        let old: Node =
            serde_json::from_value(json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1})).unwrap();
        assert!(matches!(old, Node::MeshView { frame: None, bed: None, .. }), "{old:?}");
        assert!(!serde_json::to_string(&old).unwrap().contains("frame"));
        let with: Node = serde_json::from_value(json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1,
            "frame": [[0.0, 0.0, 0.0], [250.0, 305.0, 100.0]]}))
        .unwrap();
        assert!(matches!(with, Node::MeshView { frame: Some([_, [250.0, 305.0, 100.0]]), .. }), "{with:?}");
    }

    #[test]
    fn a_mesh_view_paints_and_shows_an_overlay() {
        // What an API 0.1 plugin sends: neither.
        let old: Node =
            serde_json::from_value(json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1})).unwrap();
        assert!(matches!(old, Node::MeshView { paint: None, overlay: None, .. }));
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("paint").is_none() && json.get("overlay").is_none());
        let painted: Node = serde_json::from_value(json!({"type": "mesh_view", "id": "v", "key": "k", "revision": 1,
            "paint": {}, "overlay": {"key": "mask", "revision": 4, "palette": ["#00000000", "#ff8000c0"]}}))
        .unwrap();
        let Node::MeshView { paint: Some(paint), overlay: Some(overlay), .. } = &painted else { panic!("{painted:?}") };
        assert_eq!(*paint, MeshPaint { tool: PaintTool::Brush, radius_mm: 5.0, ..MeshPaint::default() });
        assert_eq!((overlay.key.as_str(), overlay.revision, overlay.palette.len()), ("mask", 4, 2));
        round_trip(&painted);
        let tool: MeshPaint = serde_json::from_value(json!({"tool": "click", "radius_mm": 2.5})).unwrap();
        assert_eq!((tool.tool, tool.radius_mm), (PaintTool::Click, 2.5));
    }

    #[test]
    fn picks_and_strokes_read_as_documented() {
        let hit = MeshHit { triangle: 7, point: [1.0, 2.0, 3.0], normal: [0.0, 0.0, 1.0] };
        let pick = Event::MeshPick { id: "view".into(), hit: Some(hit), shift: false };
        assert_eq!(
            serde_json::to_value(&pick).unwrap(),
            json!({"type": "mesh_pick", "id": "view", "hit": {"triangle": 7, "point": [1.0, 2.0, 3.0], "normal": [0.0, 0.0, 1.0]}})
        );
        let missed: Event = serde_json::from_value(json!({"type": "mesh_pick", "id": "view", "hit": null})).unwrap();
        assert_eq!(missed, Event::MeshPick { id: "view".into(), hit: None, shift: false });
        let stroke =
            Event::MeshStroke { id: "view".into(), stroke: 3, phase: StrokePhase::End, erase: true, hits: vec![hit] };
        let json = serde_json::to_value(&stroke).unwrap();
        assert_eq!(
            (json["phase"].as_str(), json["erase"].as_bool(), json["stroke"].as_u64()),
            (Some("end"), Some(true), Some(3))
        );
        round_trip(&stroke);
        let plain: Event =
            serde_json::from_value(json!({"type": "mesh_stroke", "id": "v", "stroke": 1, "phase": "start"})).unwrap();
        assert!(matches!(plain, Event::MeshStroke { erase: false, ref hits, .. } if hits.is_empty()));
    }

    #[test]
    fn a_picture_can_be_one_to_click() {
        // As an API 0.1 plugin sends it: a picture to look at.
        let plain: Node = serde_json::from_value(json!({"type": "image", "data": "aGk="})).unwrap();
        assert!(matches!(&plain, Node::Image { id: None, selected: false, mime, .. } if mime == "image/png"));
        assert_eq!(plain.id(), None);
        let json = serde_json::to_value(&plain).unwrap();
        assert!(json.get("id").is_none() && json.get("selected").is_none(), "{json}");
        let pick = json!({"type": "image", "data": "aGk=", "mime": "image/png", "width": 64.0,
            "alt": "Honeycomb", "id": "texture:honeycomb", "selected": true});
        let node: Node = serde_json::from_value(pick.clone()).unwrap();
        assert!(matches!(&node, Node::Image { selected: true, .. }));
        assert_eq!(node.id(), Some("texture:honeycomb"));
        assert_eq!(serde_json::to_value(&node).unwrap(), pick);
        let gallery = Node::row(vec![plain, node]);
        assert!(gallery.find("texture:honeycomb").is_some());
    }

    #[test]
    fn unknown_widgets_become_placeholders() {
        let json = json!({"v": 2, "root": {"type": "column", "children": [
            {"type": "hologram", "id": "x", "depth": 3},
            {"type": "label", "text": "still here"}
        ]}});
        let view: View = serde_json::from_value(json).unwrap();
        assert_eq!(view.root.walk()[1], &Node::Unknown);
        assert_eq!(view.root.walk()[2], &Node::label("still here"));
    }

    #[test]
    fn events_and_effects_round_trip() {
        let events = [
            Event::Click { id: "apply".into() },
            Event::Changed { id: "width".into(), value: json!(30.5) },
            Event::Submit { id: "size".into(), values: json!({"width": 30.0}).as_object().unwrap().clone() },
            Event::TableSelect { id: "bom".into(), row: Some("p1".into()) },
            Event::Grid { id: "grid".into(), change: GridChange::Moved { item: "b1".into(), x: 1.0, y: 2.0 } },
            Event::Grid { id: "grid".into(), change: GridChange::Action { item: "b1".into(), action: "split".into() } },
            Event::Canvas { id: "outline".into(), change: CanvasChange::Drag { from: [0.0, 0.0], to: [1.0, 1.0] } },
            Event::JobProgress { job: "j1".into(), fraction: 0.5, message: "half".into() },
            Event::JobFinished { job: "j1".into(), result: None, error: Some("broke".into()) },
            Event::FilePicked { id: "photo".into(), name: "a.png".into(), path: "/tmp/picked/a.png".into() },
            Event::HostChanged { info: HostInfo { language: "de".into(), ..HostInfo::default() } },
            Event::ModelsOpened { ids: vec!["Eigene/box.stl".into(), "Eigene/lid.3mf".into()] },
            Event::FolderPicked {
                id: "dest".into(),
                target: "3f9a0c11d2e4b567".into(),
                label: "Werkstatt/Boxen".into(),
            },
        ];
        events.iter().for_each(round_trip);
        assert_eq!(serde_json::to_value(&events[0]).unwrap(), json!({"type": "click", "id": "apply"}));
        let effects = [
            Effect::Toast { text: "done".into(), level: Level::Success },
            Effect::StartJobs {
                jobs: vec![JobSpec { id: "j1".into(), kind: "box".into(), params: json!({"w": 1}), label: None }],
            },
            Effect::CancelJob { job: "j1".into() },
            Effect::ApplyBundle { bundle: Bundle { title: "Box".into(), ..Bundle::default() } },
            Effect::ProposeBundle { bundle: Bundle { title: "Box".into(), ..Bundle::default() } },
            Effect::SaveFile { path: "/out/box.stl".into(), name: "box.stl".into() },
            Effect::OpenFileDialog {
                id: "photo".into(),
                title: None,
                extensions: vec!["png".into()],
                multiple: true,
                into: PickInto::Data,
            },
            Effect::OpenPanel { panel: "box".into(), state: None },
            Effect::SelectModel { id: "Eigene/box.stl".into() },
            Effect::RepaintAfter { ms: 100 },
            Effect::PickFolder { id: "dest".into(), title: Some("Where should the drawer go?".into()) },
        ];
        effects.iter().for_each(round_trip);
        let toast: Effect = serde_json::from_str(r#"{"type":"toast","text":"hi"}"#).unwrap();
        assert_eq!(toast, Effect::Toast { text: "hi".into(), level: Level::Info });
        // As an API 0.1 plugin asks for a file: one, into /tmp.
        let dialog: Effect = serde_json::from_str(r#"{"type":"open_file_dialog","id":"photo"}"#).unwrap();
        let plain = Effect::OpenFileDialog {
            id: "photo".into(),
            title: None,
            extensions: vec![],
            multiple: false,
            into: PickInto::Tmp,
        };
        assert_eq!(dialog, plain);
        assert_eq!(serde_json::to_value(&plain).unwrap(), json!({"type": "open_file_dialog", "id": "photo"}));
        assert_eq!(serde_json::to_value(&effects[6]).unwrap()["into"], "data");
        let pick: Effect = serde_json::from_str(r#"{"type":"pick_folder","id":"dest"}"#).unwrap();
        assert_eq!(pick, Effect::PickFolder { id: "dest".into(), title: None });
        assert_eq!(
            serde_json::to_value(events.last().unwrap()).unwrap(),
            json!({"type": "folder_picked", "id": "dest", "target": "3f9a0c11d2e4b567", "label": "Werkstatt/Boxen"})
        );
    }

    #[test]
    fn effects_of_a_newer_api_do_not_spoil_the_list() {
        let effects: Vec<Effect> =
            serde_json::from_str(r#"[{"type": "hologram", "depth": 3}, {"type": "toast", "text": "still here"}]"#)
                .unwrap();
        assert_eq!(effects, [Effect::Unknown, Effect::Toast { text: "still here".into(), level: Level::Info }]);
    }

    /// The shorthands for pictures and 3D views write only what is set, as a plugin built
    /// against an older API would.
    #[test]
    fn shorthands_write_the_plain_node() {
        let picture = serde_json::to_value(Node::image("iVBORw0")).unwrap();
        assert_eq!(picture, serde_json::json!({"type": "image", "data": "iVBORw0", "mime": "image/png"}));
        let mut view = Node::mesh_view("preview", "box", 3);
        if let Node::MeshView { fit_model, .. } = &mut view {
            *fit_model = true;
        }
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"type": "mesh_view", "id": "preview", "key": "box", "revision": 3, "fit_model": true})
        );
        assert_eq!(serde_json::from_value::<Node>(json).unwrap(), view);
    }
}
