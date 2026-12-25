//! `marie --window <game dir>`: the game in a window, played with the PC's keys, mouse and wheel (research/controls.md).
//! A frame goes as the Vita's does: the engine's clock paces it on real time, what the player did since the last goes to
//! [`Engine::input`], and a late frame steps without being drawn. The mix sounds
//! through [`Output`].

mod keys;
mod output;
mod saves_dir;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::{Engine, Input, Pace};
use gfx::{HEIGHT, Renderer as _, WIDTH};
use render_wgpu::{Grid, Surface, letterbox};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents as _, PumpStatus};
use winit::window::{Window, WindowId};

use output::Output;

use crate::{
    Loader, Options, TextLog, archives, capture_and_file_io, load_system, sound, start, summarise,
};

const TITLE: &str = "marie";
/// What a touchpad's scroll travels, in pixels, for one wheel notch.
const NOTCH_PIXELS: f64 = 40.0;

/// The window and what the system told it since the last frame.
#[derive(Default)]
struct Host {
    window: Option<Result<Arc<Window>, String>>,
    events: Vec<WindowEvent>,
}

impl ApplicationHandler for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(PhysicalSize::new(WIDTH, HEIGHT));
        let window = event_loop
            .create_window(attributes)
            .map(Arc::new)
            .map_err(|error| format!("no window: {error}"));
        self.window = Some(window);
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        self.events.push(event);
    }
}

/// The trace a window keeps: none.
struct Silent;

impl trace::Sink for Silent {
    fn event(&mut self, _: &trace::Event<'_>) {}
}

fn open_window() -> Result<(EventLoop<()>, Host, Arc<Window>), String> {
    let mut event_loop = EventLoop::new().map_err(|error| format!("no display: {error}"))?;
    let mut host = Host::default();
    loop {
        event_loop.pump_app_events(Some(Duration::from_millis(10)), &mut host);
        if let Some(window) = host.window.clone() {
            return Ok((event_loop, host, window?));
        }
    }
}

/// Plays the game in `game`, the folder with its `data1.dat` to `data4.dat`, until it ends or the window closes.
pub fn run(
    game: &Path,
    packs: Option<&Arc<res::Vfs<archives::Archives>>>,
    saves: Option<PathBuf>,
    options: &Options,
) -> Result<(), String> {
    let saves = saves_dir::pick(saves, game)?;
    let vfs = Arc::new(archives::mount(&game.join("data4.dat"), Some(game))?);
    let exec = install::script(&vfs)?;

    let (mut event_loop, mut host, window) = open_window()?;
    let size: [u32; 2] = window.inner_size().into();
    let (mut renderer, mut surface) = render_wgpu::Renderer::windowed(
        Grid::Display,
        event_loop.owned_display_handle(),
        Arc::clone(&window),
        size,
    )?;

    let white = renderer.upload(1, 1, &[255; 4])?;
    let mut loader = Loader::start(&vfs, packs, renderer);
    loader.waits = false;
    let mut sound = sound::Sound::start(
        output::RATE,
        std::io::sink(),
        std::io::sink(),
        Arc::clone(&vfs),
    )?;
    sound.waits = false;
    println!("saves in {}", saves.display());
    let mut store = saves::dir::Dir::new(saves, crate::clock::local_seconds);
    let mut engine = start(&exec, white, options, &mut loader)?;
    engine.run.mode = engine::Mode::Play;
    crate::take_voice_pauses(packs, &mut engine)?;
    let sink = Box::new(std::io::sink());
    let mut text = TextLog::new(&vfs, sink, &mut engine, &mut loader.renderer)?;
    load_system(&mut engine, &mut store, options)?;
    while !engine::boot_ready(&mut loader)? {
        std::thread::sleep(Duration::from_millis(1));
    }

    let mut output = Output::open();
    let mut player = Player::default();
    let launched = Instant::now();
    let now = || u64::try_from(launched.elapsed().as_micros()).unwrap_or(u64::MAX);
    let mut clock = engine::Clock::start(engine.frame, now());
    let mut worked = 0;
    let end = loop {
        if let Some(end) = &engine.end {
            break format!("{end:?}");
        }
        let frame = engine.frame;
        let time = engine::frame_time(frame);
        let draws = match clock.pace(frame, now(), worked) {
            Pace::Wait(us) => {
                std::thread::sleep(Duration::from_micros(us));
                true
            }
            Pace::Draw => true,
            Pace::Skip => false,
        };
        let status = event_loop.pump_app_events(Some(Duration::ZERO), &mut host);
        let events = std::mem::take(&mut host.events);
        let closed = events
            .iter()
            .any(|event| matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed));
        if closed || matches!(status, PumpStatus::Exit(_)) {
            break "window closed".to_owned();
        }
        for event in events {
            if let WindowEvent::Resized(size) = event {
                surface.resize(&loader.renderer, size.into());
                continue;
            }
            player.take(event, &surface, &window, &mut engine)?;
        }
        player.hold_skip(&mut engine)?;

        let started = now();
        capture_and_file_io(&mut engine, &mut store, &mut loader)?;
        text.open_backlog(&exec, &mut engine)?;
        let mut list = engine.step(&mut Silent, &mut loader)?;
        if let Some((texture, filter)) = engine.bake_ahead() {
            loader.bake_ahead(texture, filter);
        }
        engine.file_io(&mut store, &mut loader);
        // `file_io` can load a save after the step built `list`, which still draws what stood before it.
        loader.end_frame(engine.textures().chain(list.textures()));
        let movie = loader.play_movies(engine.scene.movie_clocks(time))?;
        let audio = std::mem::take(&mut engine.audio);
        engine.sounding = sound.frame(frame, movie, audio, output.wants())?;
        output.push(sound.mix());
        text.pages(&exec, &mut engine)?;
        text.draw(&exec, &engine, &mut list, &mut loader.renderer)?;
        text.prepare(&exec, &engine, &mut loader.renderer)?;
        worked = now() - started;
        // A frame a capture is taken on is drawn late too: the next frames sample the capture.
        if draws || engine.scene.captures(time) {
            loader.submit(&list)?;
        }
        if draws {
            surface.present(&loader.renderer)?;
        }
        loader.free();
    };
    engine.close_system(&mut store);
    summarise(&engine, &end);
    loader.stop();
    Ok(())
}

/// The comment box's text as the player types it.
struct Typing {
    text: String,
    limit: usize,
}

/// What the player holds: the keys, the pointer and a text being typed.
#[derive(Default)]
struct Player {
    modifiers: ModifiersState,
    pointer: (f32, f32),
    pressed: bool,
    /// The wheel's travel short of a whole notch, away from the player above 0.
    notches: f64,
    ctrl_held: bool,
    unread_held: bool,
    typing: Option<Typing>,
}

impl Player {
    /// Hands `event` to `engine` as the inputs it stands for.
    fn take(
        &mut self,
        event: WindowEvent,
        surface: &Surface,
        window: &Window,
        engine: &mut Engine<'_>,
    ) -> Result<(), String> {
        self.open_typing(window, engine);
        match event {
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if self.typing.is_some() {
                    self.type_key(&event, window, engine);
                } else {
                    self.press_key(&event, engine)?;
                }
            }
            WindowEvent::Ime(Ime::Commit(words)) => self.type_words(&words, window),
            _ if self.typing.is_some() => {}
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = on_display(surface.size(), position.into());
                let (x, y) = self.pointer;
                engine.input(Input::Hover { x, y }, &mut Silent)?;
            }
            WindowEvent::CursorLeft { .. } if !self.pressed => {
                engine.input(Input::Hover { x: -1.0, y: -1.0 }, &mut Silent)?;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.pointer;
                self.pressed = state.is_pressed();
                let input = if self.pressed {
                    Input::Press { x, y }
                } else {
                    Input::Tap { x, y }
                };
                engine.input(input, &mut Silent)?;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => engine.input(Input::Menu, &mut Silent)?,
            WindowEvent::MouseWheel { delta, .. } => {
                for input in self.scroll(delta) {
                    engine.input(input, &mut Silent)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn press_key(&self, event: &KeyEvent, engine: &mut Engine<'_>) -> Result<(), String> {
        let in_a_screen = engine.in_a_screen() || engine.extra.is_some();
        let pressed = keys::pressed(
            &event.logical_key,
            event.location,
            self.modifiers.shift_key(),
            in_a_screen,
        );
        match pressed {
            Some(keys::Pressed::Input(input)) if !event.repeat || keys::repeats(input) => {
                engine.input(input, &mut Silent)
            }
            Some(keys::Pressed::AutoText) if !event.repeat => {
                let shown = engine.config_flag(keys::AUTO_TEXT);
                let turned = if shown { "FALSE" } else { "TRUE" };
                engine.set_config(keys::AUTO_TEXT, turned.to_owned());
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The whole notches `delta` brings the wheel to.
    fn scroll(&mut self, delta: MouseScrollDelta) -> Vec<Input> {
        self.notches += match delta {
            MouseScrollDelta::LineDelta(_, lines) => f64::from(lines),
            MouseScrollDelta::PixelDelta(travel) => travel.y / NOTCH_PIXELS,
        };
        let mut inputs = Vec::new();
        loop {
            if self.notches >= 1.0 {
                inputs.push(Input::ScrollUp);
                self.notches -= 1.0;
            } else if self.notches <= -1.0 {
                inputs.push(Input::ScrollDown);
                self.notches += 1.0;
            } else {
                return inputs;
            }
        }
    }

    /// Ctrl skips while it is held, and Shift with it passes unread text and ends a movie. The engine leaves a skip on
    /// after a short press, as the Vita's R does; the PC's Ctrl never does, so its lift ends the skip.
    fn hold_skip(&mut self, engine: &mut Engine<'_>) -> Result<(), String> {
        let ctrl = self.modifiers.control_key() && self.typing.is_none();
        let unread = ctrl && self.modifiers.shift_key();
        if unread && !self.unread_held {
            engine.input(Input::Skip, &mut Silent)?;
        }
        if self.ctrl_held && !ctrl {
            engine.skip.on = false;
        }
        engine.skip.held = ctrl;
        engine.skip.unread = unread;
        (self.ctrl_held, self.unread_held) = (ctrl, unread);
        Ok(())
    }

    /// Starts typing when the comment box asks for a text: the window's title shows it, as the box itself shows only
    /// the text it was given.
    fn open_typing(&mut self, window: &Window, engine: &Engine<'_>) {
        if self.typing.is_some() {
            return;
        }
        if let Some((text, limit)) = engine.text_wanted() {
            let text = text.to_owned();
            self.typing = Some(Typing { text, limit });
            window.set_ime_allowed(true);
            self.show_typing(window);
        }
    }

    fn show_typing(&self, window: &Window) {
        match &self.typing {
            Some(typing) => window.set_title(&format!(
                "{TITLE}: comment: {}_ (Enter keeps it, Escape drops it)",
                typing.text
            )),
            None => window.set_title(TITLE),
        }
    }

    fn type_key(&mut self, event: &KeyEvent, window: &Window, engine: &mut Engine<'_>) {
        match event.logical_key {
            Key::Named(NamedKey::Enter) => {
                let text = self.typing.take().map(|typing| typing.text);
                self.end_typing(text, window, engine);
            }
            Key::Named(NamedKey::Escape) => self.end_typing(None, window, engine),
            Key::Named(NamedKey::Backspace) => {
                if let Some(typing) = &mut self.typing {
                    typing.text.pop();
                }
                self.show_typing(window);
            }
            _ => {
                if let Some(words) = &event.text {
                    self.type_words(words, window);
                }
            }
        }
    }

    fn type_words(&mut self, words: &str, window: &Window) {
        if let Some(typing) = &mut self.typing {
            let room = typing.limit.saturating_sub(typing.text.chars().count());
            let words = words.chars().filter(|word| !word.is_control());
            typing.text.extend(words.take(room));
        }
        self.show_typing(window);
    }

    fn end_typing(&mut self, text: Option<String>, window: &Window, engine: &mut Engine<'_>) {
        self.typing = None;
        window.set_ime_allowed(false);
        self.show_typing(window);
        engine.give_text(text);
    }
}

/// Window pixel `at` in the display's pixels, in a window `size` whose display stands between its bars.
fn on_display(size: [u32; 2], at: (f64, f64)) -> (f32, f32) {
    let [left, top, width, height] = letterbox(Grid::Display, size).map(f64::from);
    #[allow(
        clippy::cast_possible_truncation,
        reason = "display pixels, far below f32's range"
    )]
    let point = (
        ((at.0 - left) * f64::from(WIDTH) / width) as f32,
        ((at.1 - top) * f64::from(HEIGHT) / height) as f32,
    );
    point
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_lands_on_the_display_pixel_under_it_between_the_bars() {
        assert_eq!(on_display([960, 544], (480.0, 272.0)), (480.0, 272.0));
        assert_eq!(on_display([1920, 1288], (0.0, 100.0)), (0.0, 0.0));
        assert_eq!(on_display([1920, 1288], (960.0, 644.0)), (480.0, 272.0));
        assert_eq!(on_display([1160, 544], (100.0, 544.0)), (0.0, 544.0));
    }

    #[test]
    fn a_touchpad_scrolls_a_notch_once_its_travel_makes_one() {
        let mut player = Player::default();
        let pixels = |y| MouseScrollDelta::PixelDelta((0.0, y).into());
        assert_eq!(player.scroll(pixels(-25.0)), []);
        assert_eq!(player.scroll(pixels(-25.0)), [Input::ScrollDown]);
        let mut player = Player::default();
        assert_eq!(
            player.scroll(MouseScrollDelta::LineDelta(0.0, 2.0)),
            [Input::ScrollUp; 2]
        );
    }
}
