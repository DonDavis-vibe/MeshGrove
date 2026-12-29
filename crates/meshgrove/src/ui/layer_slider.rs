//! The layer slider of G-code toolpaths in the 3D views: it shows the print up to the chosen
//! layer, with that layer lit up. It stands at the right edge of the view, with the layer's
//! number and height beside its knob. Drag it or click on it, turn the mouse wheel on it, or
//! give it the keyboard (a click does) for ↑/↓, Page Up/Down (ten layers) and Home/End.

use egui::{Color32, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};
use meshgrove_core::loaders::gcode::GcodeLayer;

use crate::i18n;

/// Points of wheel turn that move one layer.
const WHEEL_STEP: f32 = 24.0;
/// The view leaves no room for the slider below this height.
const SHORTEST: f32 = 60.0;

/// The layer a view shows, and what the wheel turned towards the next.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LayerSlider {
    /// The layer shown last, from 0; `None` is the top: all of the print, nothing lit up.
    pub shown: Option<usize>,
    wheel: f32,
}

impl LayerSlider {
    /// How far from the right edge of the view the slider and the label beside its knob reach, for up
    /// to 99 999 layers: what stands in the top right corner of the view moves left by as much.
    pub const ROOM: f32 = 180.0;

    /// The layer the view draws up to, for [`meshgrove_render::ViewParams::layer`].
    pub fn layer(&self) -> Option<u32> {
        self.shown.map(|l| l as u32)
    }

    /// The part of `view` it takes, if it has room there; also where the pointer does not
    /// turn the model.
    pub fn area(view: Rect) -> Option<Rect> {
        let track = track(view)?;
        Some(Rect::from_x_y_ranges(track.x - 14.0..=track.x + 14.0, track.top - 12.0..=track.bottom + 12.0))
    }

    /// Draws the slider for `layers` over `view` and follows the pointer and the keys; true
    /// when it shows another layer than before.
    pub fn ui(&mut self, ui: &mut Ui, view: Rect, layers: &[GcodeLayer]) -> bool {
        let count = layers.len();
        let (Some(track), Some(area)) = (track(view), Self::area(view)) else { return false };
        if count < 2 {
            return false;
        }
        let before = self.shown;
        let top = count - 1;
        let mut layer = self.shown.unwrap_or(top).min(top);
        let response = ui.interact(area, ui.make_persistent_id("layer-slider"), Sense::click_and_drag());
        if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on()) {
            layer = layer_at(pointer.y, track.top, track.bottom, count);
            response.request_focus();
        }
        if response.hovered() {
            self.wheel += ui.input(|i| i.smooth_scroll_delta.y);
            let steps = (self.wheel / WHEEL_STEP).trunc();
            self.wheel -= steps * WHEEL_STEP;
            layer = (layer as isize + steps as isize).clamp(0, top as isize) as usize;
        } else {
            self.wheel = 0.0;
        }
        if response.has_focus() {
            // The arrow keys move the layer, not the keyboard focus.
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() },
                );
            });
            for key in [Key::ArrowUp, Key::ArrowDown, Key::PageUp, Key::PageDown, Key::Home, Key::End] {
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    layer = stepped(layer, count, key);
                }
            }
        }
        self.shown = (layer < top).then_some(layer);
        let response = response.on_hover_text(t!("viewer.layer_hint"));
        response.widget_info(|| {
            egui::WidgetInfo::slider(true, (layer + 1) as f64, t!("viewer.layer", n = layer + 1, total = count))
        });
        paint(ui, track, layer, &layers[layer], count, response.has_focus());
        self.shown != before
    }
}

/// The track the knob runs on: its x and the heights of the top layer and the first.
struct Track {
    x: f32,
    top: f32,
    bottom: f32,
}

fn track(view: Rect) -> Option<Track> {
    // Below the viewer's tools and the large preview's ☰.
    let top = view.top() + solidcraft_theme::Tokens::get().control_height + 26.0;
    let bottom = view.bottom() - 16.0;
    (bottom - top >= SHORTEST).then_some(Track { x: view.right() - 18.0, top, bottom })
}

/// The layer at height `y` on a track from `top` (the last layer) to `bottom` (the first).
fn layer_at(y: f32, top: f32, bottom: f32, count: usize) -> usize {
    let along = ((bottom - y) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
    (along * (count - 1) as f32).round() as usize
}

/// Where layer `layer` of `count` stands on that track.
fn y_of(layer: usize, top: f32, bottom: f32, count: usize) -> f32 {
    bottom - (bottom - top) * layer as f32 / (count - 1).max(1) as f32
}

/// The layer a key moves to: ↑/↓ one up or down, Page Up/Down ten, Home the first, End the top.
fn stepped(layer: usize, count: usize, key: Key) -> usize {
    let top = count.saturating_sub(1);
    match key {
        Key::ArrowUp => (layer + 1).min(top),
        Key::ArrowDown => layer.saturating_sub(1),
        Key::PageUp => (layer + 10).min(top),
        Key::PageDown => layer.saturating_sub(10),
        Key::Home => 0,
        Key::End => top,
        _ => layer,
    }
}

fn paint(ui: &Ui, track: Track, layer: usize, shown: &GcodeLayer, count: usize, focused: bool) {
    let t = solidcraft_theme::Tokens::get();
    let painter = ui.painter();
    let primary = solidcraft_ui_kit::primary_mark();
    let knob = pos2(track.x, y_of(layer, track.top, track.bottom, count));
    // A dark backing keeps the track in sight over any model and background.
    let backing = Rect::from_x_y_ranges(track.x - 6.0..=track.x + 6.0, track.top - 6.0..=track.bottom + 6.0);
    painter.rect_filled(backing, 6.0, Color32::from_black_alpha(90));
    let rail = |from: f32, to: f32| Rect::from_x_y_ranges(track.x - 2.0..=track.x + 2.0, from..=to);
    painter.rect_filled(rail(track.top, track.bottom), 2.0, t.dialog_rule);
    // What is printed by this layer, filled from the bed up.
    painter.rect_filled(rail(knob.y, track.bottom), 2.0, primary);
    let ring = if focused { t.form_ink } else { primary };
    painter.circle(knob, 7.0, t.control_fill, Stroke::new(2.0, ring));

    // "Layer 17/240" over "3.4 mm", left of the knob, in the view's overlay style.
    let font = egui::FontId::proportional(13.0);
    let name =
        painter.layout_no_wrap(t!("viewer.layer", n = layer + 1, total = count).into_owned(), font, Color32::WHITE);
    let small = egui::FontId::proportional(11.5);
    let height = painter.layout_no_wrap(i18n::short_length(shown.z), small, Color32::from_gray(205));
    let size = vec2(name.size().x.max(height.size().x), name.size().y + height.size().y);
    let right = track.x - 16.0;
    let y = (knob.y - size.y / 2.0).clamp(track.top - 10.0, track.bottom + 10.0 - size.y);
    let label = Rect::from_min_size(pos2(right - size.x, y), size);
    painter.rect_filled(label.expand(5.0), 5.0, Color32::from_black_alpha(170));
    let name_x = label.right() - name.size().x;
    let height_x = label.right() - height.size().x;
    let name_height = name.size().y;
    painter.galley(pos2(name_x, label.top()), name, Color32::WHITE);
    painter.galley(pos2(height_x, label.top() + name_height), height, Color32::from_gray(205));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_track_runs_from_the_first_layer_at_the_bottom_to_the_last_at_the_top() {
        let (top, bottom, count) = (100.0, 500.0, 241);
        assert_eq!(layer_at(bottom, top, bottom, count), 0);
        assert_eq!(layer_at(top, top, bottom, count), 240);
        assert_eq!(layer_at(top - 30.0, top, bottom, count), 240, "above the track: the top");
        assert_eq!(layer_at(bottom + 30.0, top, bottom, count), 0);
        for layer in [0, 1, 17, 120, 239, 240] {
            assert_eq!(layer_at(y_of(layer, top, bottom, count), top, bottom, count), layer);
        }
        assert_eq!(y_of(0, top, bottom, 1), bottom, "a single layer does not divide by nothing");
    }

    #[test]
    fn keys_step_through_the_layers() {
        assert_eq!(stepped(5, 50, Key::ArrowUp), 6);
        assert_eq!(stepped(49, 50, Key::ArrowUp), 49);
        assert_eq!(stepped(0, 50, Key::ArrowDown), 0);
        assert_eq!(stepped(5, 50, Key::PageUp), 15);
        assert_eq!(stepped(45, 50, Key::PageUp), 49);
        assert_eq!(stepped(5, 50, Key::PageDown), 0);
        assert_eq!((stepped(20, 50, Key::Home), stepped(20, 50, Key::End)), (0, 49));
    }

    #[test]
    fn a_view_too_low_has_no_slider() {
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 80.0));
        assert!(LayerSlider::area(view).is_none());
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 400.0));
        let area = LayerSlider::area(view).unwrap();
        assert!(view.contains_rect(area) && area.left() > 250.0, "at the right edge: {area:?}");
    }

    #[test]
    fn the_slider_follows_a_click_and_the_top_shows_all() {
        let layers: Vec<GcodeLayer> =
            (0..10).map(|i| GcodeLayer { end: (i + 1) * 4, z: 0.2 * (i + 1) as f32 }).collect();
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0));
        let track = track(view).unwrap();
        let ctx = egui::Context::default();
        let mut slider = LayerSlider::default();
        let frame = |slider: &mut LayerSlider, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(view), events, ..Default::default() };
            let mut changed = false;
            ctx.run_ui(input, |ui| changed |= slider.ui(ui, view, &layers)).textures_delta.clear();
            changed
        };
        assert!(!frame(&mut slider, Vec::new()), "the first frame shows the top");
        let at = pos2(track.x, y_of(3, track.top, track.bottom, 10));
        frame(&mut slider, vec![egui::Event::PointerMoved(at)]);
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert!(frame(&mut slider, vec![press(true)]), "a click on the track picks its layer");
        frame(&mut slider, vec![press(false)]);
        assert_eq!(slider.shown, Some(3));
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert!(frame(&mut slider, vec![key(Key::ArrowUp)]), "the click gave it the keys");
        assert_eq!(slider.layer(), Some(4));
        frame(&mut slider, vec![key(Key::End)]);
        assert_eq!(slider.shown, None, "the top layer is all of the print");
    }
}
