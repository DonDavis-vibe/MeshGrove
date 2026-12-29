//! Test hook: `MESHGROVE_SCREENSHOT=out.png [MESHGROVE_SCREENSHOT_DELAY=8]` saves a picture of the
//! window once the delay has passed (thumbnails had time to load) and then quits.
//! Lets us check the UI from scripts and CI without capturing the user's desktop.
//! `MESHGROVE_POINTER=x,y` additionally pins the mouse pointer (logical points) to test hover effects,
//! `MESHGROVE_LOADING=grove|unfold|light` shows that loading animation at every wait (read in
//! `ui/loading.rs`), `MESHGROVE_SEARCH=query` starts with a library search, `MESHGROVE_HOLD=1` holds the left button down
//! at the pointer from 0.7 s on and `MESHGROVE_WHEEL=dy` turns the mouse wheel there for half a second after 1 s.
//! `MESHGROVE_CLICKS=x,y;x,y;…` clicks those points one after the other, from 3 s on, every 0.8 s
//! (`x,y*2` double-clicks, `x,y*r` right-clicks, `x,y*s` clicks with Shift held), and `MESHGROVE_TYPE=text` types the text after the last click; steps
//! separated by `|` follow half a second apart, `{enter}`, `{down}`, `{up}`, `{left}`, `{right}`, `{pageup}`,
//! `{pagedown}`, `{home}`, `{end}`, `{esc}`, `{space}`, `{w}`, `{b}` and the digits `{0}` … `{9}` press those keys,
//! `{undo}` and `{redo}` Ctrl+Z and Ctrl+Y,
//! `{click x,y}` clicks there (to click after typing), `{rclick x,y}` right-clicks, `{wheel dy}` turns
//! the wheel at the pointer, `{copy}`, `{cut}` and `{paste}` are Ctrl+C, Ctrl+X and Ctrl+V;
//! `{press x,y}`, `{move x,y}` and `{release}` drag with the left button, `{rpress x,y}` instead
//! with the right one, `{spress x,y}` with the left one and Shift held until the release.
//! `{hover file;file}` holds files over the window as a drag from a file manager does, `{drop file;file}`
//! drops them on it.
//! `MESHGROVE_MEASURE=fx,fy;fx,fy` measures between those points (fractions of the view) in the
//! first model window that opens, which the hook's input cannot reach; `MESHGROVE_WINDOW_VIEW=top`
//! (or `front`, `left` …) starts that window in a standard view.

//! A run with the hook leaves the user's settings and pane layout files alone (a click of the hook
//! on a setting once changed the real ones); `MESHGROVE_SCREENSHOT_SAVE=1` writes them as usual,
//! to test that something is remembered.

use std::time::{Duration, Instant};

/// Whether this run must not write the settings and layout files: a run of the hook, unless it
/// asks for them to be written.
pub fn leaves_settings_alone() -> bool {
    static LEAVES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEAVES.get_or_init(|| {
        std::env::var_os("MESHGROVE_SCREENSHOT").is_some() && std::env::var_os("MESHGROVE_SCREENSHOT_SAVE").is_none()
    })
}

pub struct ScreenshotHook {
    pub pointer: Option<egui::Pos2>,
    hold: bool,
    wheel: f32,
    /// Point and how: `1` click, `2` double click, `0` right click, `3` click with Shift.
    clicks: Vec<(egui::Pos2, u8)>,
    next_click: usize,
    /// Steps to type after the clicks, half a second apart: text, `{enter}`, `{down}`, `{esc}`.
    typing: std::collections::VecDeque<String>,
    typed_at: f32,
    /// Files a `{hover …}` step holds over the window, until they are dropped.
    hovering: Vec<std::path::PathBuf>,
    /// Where a `{move x,y}` step takes the pointer, a few points per frame.
    glide: Option<egui::Pos2>,
    /// The button to let go next frame, and whether Shift is let go the frame after (a hand
    /// lets go of the key after the button).
    release: Option<(egui::Pos2, egui::PointerButton, bool)>,
    /// The button a `{press}` step holds down, and whether Shift is held with it.
    held: Option<(egui::PointerButton, bool)>,
    unshift: bool,
    started: Instant,
    pressed: bool,
    pub search: Option<String>,
    /// Measuring points for the first model window.
    pub measure: Vec<egui::Vec2>,
    /// Standard view for the first model window.
    pub window_view: Option<String>,
    /// `MESHGROVE_FLATTEN=1`: start with "include subfolders" on.
    pub flatten: bool,
    /// `MESHGROVE_VIEW`: what to open once it can be shown. `duplicates` (the duplicates view),
    /// `inbox`, `import`, `review`, `history`, `settings` or `settings:<category>` (the settings window,
    /// e.g. `settings:printer`, `settings:ai`), `folder_pick` (the folder chooser of plugin panels).
    pub view: Option<String>,
    path: String,
    at: Instant,
    requested: bool,
    /// The picture is written: no more frames needed for it.
    saved: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl ScreenshotHook {
    pub fn from_env() -> Option<ScreenshotHook> {
        let path = std::env::var("MESHGROVE_SCREENSHOT").ok()?;
        let delay = std::env::var("MESHGROVE_SCREENSHOT_DELAY").ok().and_then(|s| s.parse().ok()).unwrap_or(8.0);
        let point = |s: &str| {
            let (x, y) = s.split_once(',')?;
            Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
        };
        let pointer = std::env::var("MESHGROVE_POINTER").ok().and_then(|s| point(&s));
        let click = |s: &str| match (s.strip_suffix("*2"), s.strip_suffix("*r"), s.strip_suffix("*s")) {
            (Some(s), _, _) => point(s).map(|p| (p, 2)),
            (_, Some(s), _) => point(s).map(|p| (p, 0)),
            (_, _, Some(s)) => point(s).map(|p| (p, 3)),
            _ => point(s).map(|p| (p, 1)),
        };
        let clicks =
            std::env::var("MESHGROVE_CLICKS").map(|s| s.split(';').filter_map(click).collect()).unwrap_or_default();
        let search = std::env::var("MESHGROVE_SEARCH").ok();
        let measure = std::env::var("MESHGROVE_MEASURE")
            .map(|s| s.split(';').filter_map(point).map(|p| p.to_vec2()).collect())
            .unwrap_or_default();
        let hold = std::env::var_os("MESHGROVE_HOLD").is_some();
        let flatten = std::env::var_os("MESHGROVE_FLATTEN").is_some();
        let wheel = std::env::var("MESHGROVE_WHEEL").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        Some(ScreenshotHook {
            pointer,
            hold,
            wheel,
            clicks,
            next_click: 0,
            release: None,
            held: None,
            unshift: false,
            typing: std::env::var("MESHGROVE_TYPE")
                .map(|s| s.split('|').map(str::to_owned).collect())
                .unwrap_or_default(),
            typed_at: 0.0,
            hovering: Vec::new(),
            glide: None,
            started: Instant::now(),
            pressed: false,
            search,
            measure,
            window_view: std::env::var("MESHGROVE_WINDOW_VIEW").ok(),
            flatten,
            view: std::env::var("MESHGROVE_VIEW").ok(),
            path,
            at: Instant::now() + Duration::from_secs_f32(delay),
            requested: false,
            saved: Default::default(),
        })
    }

    /// The picture is saved and the window was told to close.
    pub fn finished(&self) -> bool {
        self.saved.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        // Frames keep coming until the picture is saved, also in a window with nothing to
        // animate: the picture is taken in one frame and handed over in a later one, and an
        // idle window (Windows draws none unless asked) would never get there.
        if self.requested {
            if !self.saved.load(std::sync::atomic::Ordering::Relaxed) {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            return;
        }
        // eframe skips frames for hidden/occluded windows; a test run must not hang on that.
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        let now = Instant::now();
        if now < self.at {
            ctx.request_repaint_after((self.at - now).min(Duration::from_millis(250)));
            return;
        }
        self.requested = true;
        let (path, ctx2, done) = (self.path.clone(), ctx.clone(), self.saved.clone());
        ctx.request_screenshot(move |image| {
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
            let saved = image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, rgba)
                .map(|img| img.save(&path))
                .map(|r| r.map_err(|e| e.to_string()));
            match saved {
                Some(Ok(())) => log::info!("screenshot saved to {path}"),
                Some(Err(e)) => log::error!("screenshot failed: {e}"),
                None => log::error!("screenshot failed: bad image size"),
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
        });
        ctx.request_repaint();
    }
}

/// A file a `{drop …}` step drops on the window.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

impl ScreenshotHook {
    /// Replaces real pointer input with the scripted one.
    pub fn inject(&mut self, raw: &mut egui::RawInput) {
        if self.pointer.is_none()
            && self.clicks.is_empty()
            && self.typing.is_empty()
            && self.release.is_none()
            && self.hovering.is_empty()
        {
            return;
        }
        // The scripted run has the keyboard whatever window the desktop has in front: egui
        // drops a field's focus (and with it a list open under the field) when its window is
        // not the active one, and a run in the background would show another picture.
        raw.focused = true;
        raw.events.retain(|e| {
            !matches!(
                e,
                egui::Event::PointerMoved(_)
                    | egui::Event::PointerGone
                    | egui::Event::PointerButton { .. }
                    | egui::Event::MouseWheel { .. }
                    | egui::Event::WindowFocused(_)
            )
        });
        let t = self.started.elapsed().as_secs_f32();
        let press = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let button = |pos, pressed| press(pos, egui::PointerButton::Primary, pressed);
        if std::mem::take(&mut self.unshift) {
            raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        }
        if let Some((pos, which, shift)) = self.release.take() {
            raw.events.push(press(pos, which, false));
            self.unshift = shift;
        } else if let Some(&(pos, how)) = self.clicks.get(self.next_click)
            && t >= 3.0 + 0.8 * self.next_click as f32
        {
            self.next_click += 1;
            self.pointer = Some(pos);
            raw.events.push(egui::Event::PointerMoved(pos));
            if how == 2 {
                // The first click completes now, the second one with the release next frame.
                raw.events.push(button(pos, true));
                raw.events.push(button(pos, false));
            }
            let which = if how == 0 { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
            if how == 3 {
                raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
            }
            raw.events.push(press(pos, which, true));
            self.release = Some((pos, which, how == 3));
        }
        if self.next_click == self.clicks.len()
            && t >= 3.0 + 0.8 * self.clicks.len() as f32
            && t >= self.typed_at + 0.5
            && let Some(step) = self.typing.pop_front()
        {
            self.typed_at = t;
            let none = egui::Modifiers::NONE;
            let key = match step.as_str() {
                "{enter}" => Some((egui::Key::Enter, none)),
                "{down}" => Some((egui::Key::ArrowDown, none)),
                "{up}" => Some((egui::Key::ArrowUp, none)),
                "{pageup}" => Some((egui::Key::PageUp, none)),
                "{pagedown}" => Some((egui::Key::PageDown, none)),
                "{home}" => Some((egui::Key::Home, none)),
                "{end}" => Some((egui::Key::End, none)),
                "{left}" => Some((egui::Key::ArrowLeft, none)),
                "{right}" => Some((egui::Key::ArrowRight, none)),
                "{esc}" => Some((egui::Key::Escape, none)),
                "{w}" => Some((egui::Key::W, none)),
                "{b}" => Some((egui::Key::B, none)),
                "{space}" => Some((egui::Key::Space, none)),
                "{undo}" => Some((egui::Key::Z, egui::Modifiers::COMMAND)),
                "{redo}" => Some((egui::Key::Y, egui::Modifiers::COMMAND)),
                _ => step
                    .strip_prefix('{')
                    .and_then(|s| s.strip_suffix('}'))
                    .and_then(|s| s.parse::<u8>().ok())
                    .and_then(|digit| egui::Key::from_name(&digit.to_string()))
                    .map(|key| (key, none)),
            };
            let point = |s: &str| {
                let (x, y) = s.strip_suffix('}')?.split_once(',')?;
                Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
            };
            let click = step.strip_prefix("{click ").and_then(point);
            let right_click = step.strip_prefix("{rclick ").and_then(point);
            let (press_at, held) = match (
                step.strip_prefix("{press ").and_then(point),
                step.strip_prefix("{rpress ").and_then(point),
                step.strip_prefix("{spress ").and_then(point),
            ) {
                (Some(at), ..) => (Some(at), (egui::PointerButton::Primary, false)),
                (_, Some(at), _) => (Some(at), (egui::PointerButton::Secondary, false)),
                (.., Some(at)) => (Some(at), (egui::PointerButton::Primary, true)),
                _ => (None, (egui::PointerButton::Primary, false)),
            };
            let files = |s: &str| -> Option<Vec<std::path::PathBuf>> {
                Some(s.strip_suffix('}')?.split(';').map(std::path::PathBuf::from).collect())
            };
            let hovered = step.strip_prefix("{hover ").and_then(files);
            let dropped = step.strip_prefix("{drop ").and_then(files);
            let move_to = step.strip_prefix("{move ").and_then(point);
            let wheel =
                step.strip_prefix("{wheel ").and_then(|s| s.strip_suffix('}')).and_then(|s| s.trim().parse().ok());
            match key {
                _ if hovered.is_some() => self.hovering = hovered.unwrap_or_default(),
                _ if dropped.is_some() => {
                    self.hovering.clear();
                    let file = |path| -> egui::DroppedFileHandle { std::sync::Arc::new(Dropped(path)) };
                    raw.dropped_files = dropped.unwrap_or_default().into_iter().map(file).collect();
                }
                _ if wheel.is_some() => raw.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, wheel.unwrap_or_default()),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                }),
                _ if click.is_some() || right_click.is_some() => {
                    let pos = click.or(right_click).unwrap_or_default();
                    let which =
                        if click.is_some() { egui::PointerButton::Primary } else { egui::PointerButton::Secondary };
                    self.pointer = Some(pos);
                    raw.events.push(egui::Event::PointerMoved(pos));
                    raw.events.push(press(pos, which, true));
                    self.release = Some((pos, which, false));
                }
                _ if press_at.is_some() => {
                    let pos = press_at.unwrap_or_default();
                    self.pointer = Some(pos);
                    raw.events.push(egui::Event::PointerMoved(pos));
                    if held.1 {
                        raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
                    }
                    raw.events.push(press(pos, held.0, true));
                    self.held = Some(held);
                }
                // The pointer goes there in steps, as a hand would move it.
                _ if move_to.is_some() => self.glide = move_to,
                _ if step == "{release}" => {
                    let (which, shift) = self.held.take().unwrap_or((egui::PointerButton::Primary, false));
                    if let Some(pos) = self.pointer {
                        raw.events.push(press(pos, which, false));
                    }
                    if shift {
                        raw.events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                    }
                }
                _ if step == "{copy}" => raw.events.push(egui::Event::Copy),
                _ if step == "{cut}" => raw.events.push(egui::Event::Cut),
                _ if step == "{paste}" => raw.events.push(egui::Event::Paste(String::new())),
                Some((key, modifiers)) => {
                    for pressed in [true, false] {
                        raw.events.push(egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers,
                        });
                    }
                }
                None => raw.events.push(egui::Event::Text(step)),
            }
        }
        if let (Some(target), Some(pos)) = (self.glide, self.pointer) {
            let step = target - pos;
            let next = if step.length() < 8.0 { target } else { pos + step.normalized() * 8.0 };
            self.pointer = Some(next);
            if next == target {
                self.glide = None;
            }
        }
        let held = |path: &std::path::PathBuf| egui::HoveredFile { path: Some(path.clone()), ..Default::default() };
        raw.hovered_files = self.hovering.iter().map(held).collect();
        let Some(pos) = self.pointer else { return };
        raw.events.push(egui::Event::PointerMoved(pos));
        // Press only once the gallery is on screen, so the press lands on a tile.
        if self.hold && !self.pressed && t >= 0.7 {
            self.pressed = true;
            raw.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
        }
        if self.wheel != 0.0 && (1.0..1.5).contains(&t) {
            raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, self.wheel),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }
}
