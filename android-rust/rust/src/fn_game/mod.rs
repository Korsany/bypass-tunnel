//! Full Fruit Ninja (ported 1:1 from Korsany/fruit-ninja-rust) running natively on OpenGL ES 2.0.
#![allow(dead_code)]

pub mod art;
pub mod engine;
pub mod mq;
pub mod store;
pub mod view;

use crate::gl::Renderer;
use engine::{Engine, Mode, ENGLISH};
use mq::{vec2, Rect};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Home,
    Blades,
    Play,
    Pause,
    Ending,
    End,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Start(Mode),
    Sound,
    Language,
    Blitz,
    FreeBombs,
    Night,
    Soft,
    Blades,
    Blade(usize),
    Back,
    Pause,
    Resume,
    Replay,
    Home,
    Finish,
    Exit,
}

pub struct Game {
    pub state: State,
    pub opts: store::Options,
    pub engine: Option<Engine>,
    pub record: bool,
    pub notice: (String, f32),
    end_wait: f32,
    pressed: Option<Action>,
    save_path: PathBuf,
    want_exit: bool,
}

impl Game {
    fn new(save_path: PathBuf) -> Self {
        let raw = std::fs::read_to_string(&save_path).unwrap_or_default();
        let opts = store::Options::decode(&raw);
        ENGLISH.store(opts.english, Ordering::Relaxed);
        Self {
            state: State::Home,
            opts,
            engine: None,
            record: false,
            notice: (String::new(), 0.0),
            end_wait: 0.0,
            pressed: None,
            save_path,
            want_exit: false,
        }
    }

    fn begin(&mut self, mode: Mode) {
        let (w, h) = view::logical_size();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(1337);
        self.engine = Some(Engine::new(w, h, seed, mode, self.opts.free_bombs, self.opts.blitz, self.opts.blade));
        self.record = false;
        self.notice = (String::new(), 0.0);
        self.state = State::Play;
    }

    fn check_unlocks(&mut self) {
        let Some(e) = &self.engine else { return };
        let score = e.score.max(e.blade_peak);
        if let Some(msg) = self.opts.unlock(score) {
            self.notice = (msg, 2.5);
            self.save();
        }
    }

    fn record_round(&mut self) {
        self.check_unlocks();
        let Some(e) = &self.engine else { return };
        if e.score > self.opts.best[e.mode as usize] {
            self.opts.best[e.mode as usize] = e.score;
            self.record = true;
            self.save();
        }
    }

    fn save(&self) {
        let _ = std::fs::write(&self.save_path, self.opts.encode());
    }

    pub fn pause(&mut self) {
        if let Some(e) = &mut self.engine {
            e.touch_up();
        }
        match self.state {
            State::Play => self.state = State::Pause,
            State::Ending => self.state = State::End,
            _ => {}
        }
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Start(m) => self.begin(m),
            Action::Sound => self.opts.sound = !self.opts.sound,
            Action::Language => {
                self.opts.english = !self.opts.english;
                ENGLISH.store(self.opts.english, Ordering::Relaxed);
            }
            Action::Blitz => self.opts.blitz = !self.opts.blitz,
            Action::FreeBombs => {
                self.opts.free_bombs = !self.opts.free_bombs;
                if let Some(e) = &mut self.engine {
                    e.set_free_bombs(self.opts.free_bombs);
                }
            }
            Action::Night => {
                if self.opts.night_unlocked() {
                    self.opts.night = !self.opts.night;
                }
            }
            Action::Soft => self.opts.soft = !self.opts.soft,
            Action::Blades => self.state = State::Blades,
            Action::Blade(b) => {
                if self.opts.owns(b) {
                    self.opts.blade = b;
                    if let Some(e) = &mut self.engine {
                        e.blade = b;
                    }
                    self.state = if self.engine.is_some() { State::Pause } else { State::Home };
                }
            }
            Action::Back => self.state = if self.engine.is_some() { State::Pause } else { State::Home },
            Action::Pause => self.pause(),
            Action::Resume => self.state = State::Play,
            Action::Replay => {
                if let Some(m) = self.engine.as_ref().map(|e| e.mode) {
                    self.begin(m);
                }
            }
            Action::Home => {
                if self.engine.as_ref().is_some_and(|e| e.mode == Mode::Free) {
                    self.record_round();
                }
                self.engine = None;
                self.state = State::Home;
            }
            Action::Finish => {
                if self.engine.as_mut().is_some_and(|e| e.finish_free()) {
                    self.record_round();
                    self.state = State::End;
                }
            }
            Action::Exit => {
                self.want_exit = true;
            }
        }
        self.save();
    }

    pub fn back(&mut self) -> bool {
        match self.state {
            State::Play | State::Ending => {
                self.pause();
                true
            }
            State::Blades => {
                self.act(Action::Back);
                true
            }
            State::Pause | State::End => {
                self.act(Action::Home);
                true
            }
            State::Home => false,
        }
    }

    fn update(&mut self, dt: f32) {
        self.notice.1 -= dt;
        if !matches!(self.state, State::Play | State::Ending) {
            return;
        }
        if dt > 0.75 {
            self.pause();
            return;
        }
        let Some(e) = &mut self.engine else { return };
        e.step(dt);
        e.sounds.clear();
        e.haptics.clear();
        let over = e.over;
        let wait = e.bomb.as_ref().map_or(0.42, |b| (b.duration - b.age).max(0.42));
        self.check_unlocks();
        if over && self.state == State::Play {
            self.state = State::Ending;
            self.end_wait = wait;
            self.record_round();
        }
        if self.state == State::Ending {
            self.end_wait -= dt;
            if self.end_wait <= 0.0 {
                self.state = State::End;
            }
        }
    }
}

pub struct FruitGame {
    game: Game,
    view: Option<view::View>,
    zones: Vec<(Rect, Action)>,
    elapsed: f64,
}

impl FruitGame {
    pub fn new(data_dir: &str) -> Self {
        let save_path = PathBuf::from(data_dir).join("fruit_ninja_full.sav");
        Self {
            game: Game::new(save_path),
            view: None,
            zones: Vec::new(),
            elapsed: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.game.want_exit = false;
        self.game.pressed = None;
    }

    pub fn invalidate_gl(&mut self) {
        self.view = None;
    }

    pub fn on_back(&mut self) -> bool {
        self.game.back()
    }

    /// Returns `true` if the user wants to exit back to Bypass Tunnel.
    pub fn touch(&mut self, action: i32, x: f32, y: f32, w: f32, h: f32) -> bool {
        mq::set_screen_size(w, h, self.elapsed);
        let phase = match action {
            0 => 0, // down
            2 => 1, // move
            1 => 2, // up
            _ => 3, // cancel
        };
        let p = vec2(x, y) / view::unit();
        let hit = self.zones.iter().rev().find(|(r, _)| r.contains(p)).map(|z| z.1);
        if phase == 0 {
            self.game.pressed = hit;
        }
        if let Some(a) = self.game.pressed {
            if phase >= 2 {
                self.game.pressed = None;
                if phase == 2 && hit == Some(a) {
                    self.game.act(a);
                }
            }
            if self.game.want_exit {
                self.game.want_exit = false;
                return true;
            }
            return false;
        }
        if self.game.state != State::Play {
            return false;
        }
        let ms = self.elapsed * 1000.0;
        if let Some(e) = &mut self.game.engine {
            let q = view::to_field(e, p);
            match phase {
                0 => e.touch_down(q.x, q.y, ms),
                1 => e.touch_move(q.x, q.y, ms),
                _ => {
                    e.touch_move(q.x, q.y, ms);
                    e.touch_up();
                }
            }
        }
        false
    }

    pub fn tick(&mut self, dt: f32, w: f32, h: f32) {
        self.elapsed += dt as f64;
        mq::set_screen_size(w, h, self.elapsed);
        self.game.update(dt);
    }

    pub fn render(&mut self, r: &mut Renderer) {
        mq::begin_frame(r, self.elapsed);
        let v = self.view.get_or_insert_with(view::View::new);
        self.zones = v.draw(&self.game);
        mq::end_frame();
    }
}
