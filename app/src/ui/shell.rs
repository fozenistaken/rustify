use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding, ParentElement,
    Render, SharedString, Styled, Window, WindowControlArea, actions,
    div, prelude::*,
};

use super::player_bar::PlayerBar;
use super::side::Side;
use super::text_input::{InputEvent, TextInput};
use super::tracks::Sort;
use super::{Model, art, icon, label, theme};
use crate::backend::{Backend, Request};
use crate::nav::Route;
use crate::player::{Command, Health};
use super::menu::Menu;
use super::zoom::{px, unpx};

pub(super) const GAP: f32 = 12.0;
pub(super) const LIB_W: f32 = 300.0;
pub(super) const SIDE_W: f32 = 300.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum LibFilter {
    #[default]
    Playlists,
    Albums,
    Artists,
    Podcasts,
    Audiobooks,
}

impl LibFilter {
    pub(super) const ALL: [LibFilter; 5] =
        [LibFilter::Playlists, LibFilter::Albums, LibFilter::Artists, LibFilter::Podcasts, LibFilter::Audiobooks];

    pub(super) fn name(self) -> &'static str {
        match self {
            LibFilter::Playlists => "Playlists",
            LibFilter::Albums => "Albums",
            LibFilter::Artists => "Artists",
            LibFilter::Podcasts => "Podcasts",
            LibFilter::Audiobooks => "Audiobooks",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SearchFilter {
    #[default]
    All,
    Songs,
    Artists,
    Albums,
    Playlists,
    Podcasts,
    Audiobooks,
}

impl SearchFilter {
    pub(super) const ALL: [(SearchFilter, &'static str); 7] = [
        (SearchFilter::All, "All"),
        (SearchFilter::Songs, "Songs"),
        (SearchFilter::Artists, "Artists"),
        (SearchFilter::Albums, "Albums"),
        (SearchFilter::Playlists, "Playlists"),
        (SearchFilter::Podcasts, "Podcasts"),
        (SearchFilter::Audiobooks, "Audiobooks"),
    ];

    pub(super) fn shows(self, section: SearchFilter) -> bool {
        self == SearchFilter::All || self == section
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum LibSort {
    #[default]
    Recents,
    Alphabetical,
    Creator,
}

impl LibSort {
    pub(super) fn next(self) -> Self {
        match self {
            LibSort::Recents => LibSort::Alphabetical,
            LibSort::Alphabetical => LibSort::Creator,
            LibSort::Creator => LibSort::Recents,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            LibSort::Recents => "Recents",
            LibSort::Alphabetical => "Alphabetical",
            LibSort::Creator => "Creator",
        }
    }
}


actions!(
    shell,
    [PlayPause, Next, Prev, VolumeUp, VolumeDown, Mute, ToggleShuffle, ToggleRepeat, LikeSong, FocusSearch, FindInPage, Back, Forward, GoHome, GoLiked, GoSettings, TogglePanel, ToggleQueue, ToggleEffects, GoEqualizer, GoDj, ToggleOverlay, ToggleLibrary, ShowKeys, Dismiss]
);

const CONTEXT: &str = "Shell";
const MAC: bool = cfg!(target_os = "macos");
const TRAFFIC_LIGHTS_W: f32 = 68.;

const NAV_W: f32 = 70.;
const SPECTRUM_FRAME: Duration = Duration::from_millis(33);

pub fn bind_keys(cx: &mut gpui::App) {
    let free = Some("Shell && !TextInput && !Menu && !Booth && !Asking");
    let moves = Some("Shell && !TextInput && !Menu && !Asking");
    let any = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("space", PlayPause, free),
        KeyBinding::new("m", Mute, free),
        KeyBinding::new(primary!("right"), Next, moves),
        KeyBinding::new(primary!("left"), Prev, moves),
        KeyBinding::new(primary!("up"), VolumeUp, moves),
        KeyBinding::new(primary!("down"), VolumeDown, moves),
        KeyBinding::new(primary!("s"), ToggleShuffle, any),
        KeyBinding::new(primary!("r"), ToggleRepeat, any),
        KeyBinding::new("alt-shift-b", LikeSong, any),
        KeyBinding::new(primary!("k"), FocusSearch, any),
        KeyBinding::new(primary!("l"), FocusSearch, any),
        KeyBinding::new(primary!("f"), FindInPage, any),
        KeyBinding::new("alt-left", Back, any),
        KeyBinding::new("alt-right", Forward, any),
        KeyBinding::new("alt-shift-h", GoHome, any),
        KeyBinding::new("alt-shift-s", GoLiked, any),
        KeyBinding::new("alt-shift-r", TogglePanel, any),
        KeyBinding::new("alt-shift-q", ToggleQueue, any),
        KeyBinding::new("alt-shift-l", ToggleLibrary, any),
        KeyBinding::new("alt-shift-e", ToggleEffects, any),
        KeyBinding::new("alt-shift-t", GoEqualizer, any),
        KeyBinding::new("alt-shift-d", GoDj, any),
        KeyBinding::new("alt-shift-o", ToggleOverlay, any),
        KeyBinding::new(primary!(","), GoSettings, any),
        KeyBinding::new("f1", ShowKeys, any),
        KeyBinding::new("escape", Dismiss, any),
        KeyBinding::new("escape", Dismiss, Some("Dialog > TextInput")),
    ]);
}


pub struct Shell {
    pub(super) model: Entity<Model>,
    bar: Entity<PlayerBar>,
    pub(super) side: Entity<Side>,
    pub(super) search: Entity<TextInput>,
    pub(super) filter: Entity<TextInput>,
    pub(super) lib_filter: LibFilter,
    pub(super) sort: Sort,
    pub(super) list_scroll: gpui::ListState,
    pub(super) folded: bool,
    main_scroll: gpui::ScrollHandle,
    wheel: super::scroll::Wheel,
    pub(super) bar_held: Rc<std::cell::Cell<Option<gpui::Pixels>>>,
    pub(super) list_view: Rc<Vec<usize>>,
    pub(super) list_gone: super::leave::Leavings<(usize, crate::web_api::library::Track)>,
    pub(super) heroes: super::hero::Heroes,
    pub(super) description: Rc<std::cell::RefCell<super::pages::Description>>,
    pub(super) grid_at: Rc<std::cell::RefCell<std::collections::HashMap<SharedString, (f32, f32)>>>,
    pub(super) view: Rc<Vec<usize>>,
    pub(super) menu: Option<Menu>,
    pub(super) menu_seq: u64,
    pub(super) dialog: Option<super::dialog::Dialog>,
    pub(super) confirm_row: Option<String>,
    pub(super) lib_gone: super::leave::Leavings<(crate::web_api::library::Card, Option<std::sync::Arc<gpui::Image>>)>,
    pub(super) dialog_seq: u64,
    pub(super) edit_name: Entity<TextInput>,
    pub(super) edit_desc: Entity<TextInput>,
    pub(super) lib_search: Entity<TextInput>,
    pub(super) add_search: Entity<TextInput>,
    lib_for_add: bool,
    pub(super) lib_sort: LibSort,
    pub(super) lib_rows: Rc<std::cell::RefCell<Vec<(gpui::Pixels, gpui::Pixels)>>>,
    pub(super) focus: FocusHandle,
    search_seq: u64,
    pub(super) search_hl: Option<usize>,
    pub(super) search_open: bool,
    pub(super) search_scroll: gpui::ScrollHandle,
    pub(super) search_filter: SearchFilter,
    pub(super) search_shown: SearchFilter,
    pub(super) search_from: f32,
    pub(super) profile: super::Popover,
    pub(super) lib_open: bool,
    pub(super) lib_pick: super::Popover,
    pub(super) inputs: super::setup::Inputs,
    pub(super) pads_held: super::effects::Held,
    pub(super) equalizer: super::equalizer::Equalizer,
    pub(super) pulled: super::pull::Pulled,
    pub(super) timeline: super::dj_mix::Timeline,
    pub(super) lines: Entity<super::text_lines::TextLines>,
    pub(super) desk: super::dj_page::Desk,
}

impl Shell {
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.model.clone();
        window.on_window_should_close(cx, move |window, cx| !(model.read(cx).prefs.close_to_tray && crate::tray::hide(window, cx)));
        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            let copied = active.then(|| cx.read_from_clipboard().and_then(|c| c.text())).flatten();
            if !active {
                this.release_pads(cx);
                this.release_booth(cx);
            }
            this.model.update(cx, |m, cx| {
                m.window_active = active;
                if active {
                    m.refresh_setup();
                    cx.notify();
                }
                m.request(Request::Focus(active));
                if let Some(text) = copied {
                    m.check_clipboard(&text);
                }
            });
        })
        .detach();
    }

    pub fn new(backend: Backend, cx: &mut Context<Self>) -> Self {
        let model = cx.new(|_| Model::new(backend.requests.clone()));
        let messages = backend.messages.clone();
        let m = model.downgrade();
        cx.spawn(async move |_, cx| {
            while let Ok(msg) = messages.recv().await {
                if m.update(cx, |model, cx| model.handle(msg, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        model.update(cx, |m, _| {
            m.refresh_setup();
            m.look_at_effects();
            m.read_sets();
            crate::effects::set_phones(m.prefs.dj_phones.clone());
            m.fx_changed();
        });
        super::zoom::set(model.read(cx).prefs.zoom());
        if model.read(cx).prefs.start_with_windows {
            std::thread::spawn(|| crate::system::set(true));
        }
        if std::env::var_os("RUSTIFY_ANIM_DEMO").is_some() {
            let m = model.downgrade();
            cx.spawn(async move |this, cx| {
                for step in 0u32.. {
                    cx.background_executor().timer(Duration::from_millis(1500)).await;
                    let toggled = if step % 6 < 4 {
                        m.update(cx, |model, cx| {
                            if step % 6 < 2 {
                                model.toggle_devices();
                            } else {
                                model.add_open = !model.add_open;
                            }
                            cx.notify();
                        })
                    } else {
                        this.update(cx, |shell, cx| {
                            shell.lib_pick.open = !shell.lib_pick.open;
                            cx.notify();
                        })
                    };
                    if toggled.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        if std::env::var_os("RUSTIFY_FAKE_JAM").is_some() {
            model.update(cx, |m, _| super::jam::fake(m));
            let m = model.downgrade();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs(20)).await;
                let _ = m.update(cx, |m, cx| {
                    m.jam_offer = Some(("token9".into(), Some("Someone with a rather long display name".into())));
                    cx.notify();
                });
            })
            .detach();
        }
        let feeder = model.downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let tick = |m: &mut Model, cx: &mut Context<Model>| {
                    m.feed_queue();
                    m.watch_for_stuck_song(cx);
                    if (m.fx_open || m.dj.is_some() || m.pull.is_some()) && m.look_at_effects() {
                        cx.notify();
                    }
                    if m.open_step().is_some() {
                        m.refresh_setup();
                        cx.notify();
                    }
                };
                if feeder.update(cx, tick).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SPECTRUM_FRAME).await;
                let drawn = this.update(cx, |this: &mut Self, cx| {
                    this.hear_controllers(cx);
                    this.model.update(cx, |m, cx| {
                        m.dj_tick(cx);
                        m.watch_for_silence(cx);
                        m.set_tick(cx);
                    });
                    if this.spectrum_moves(cx) {
                        cx.notify();
                    }
                });
                if drawn.is_err() {
                    break;
                }
            }
        })
        .detach();
        let requests = backend.requests.clone();
        let stopped = backend.stopped.clone();
        cx.on_app_quit(move |_, _| {
            crate::effects::stop();
            let _ = requests.try_send(Request::Shutdown);
            let stopped = stopped.clone();
            async move {
                let _ = stopped.recv().await;
            }
        })
        .detach();
        cx.observe(&model, |this, model, cx| {
            if let Some(r) = model.update(cx, |m, _| m.go_to.take()) {
                this.go(r, cx);
            }
            cx.notify();
        })
        .detach();
        super::overlay::follow(&model, cx);
        let bar = cx.new(|cx| PlayerBar::new(model.clone(), cx));
        let side = cx.new(|cx| Side::new(model.clone(), cx));
        let search = cx.new(|cx| TextInput::new("What do you want to play?", cx));
        let filter = cx.new(|cx| TextInput::new("Find in this list", cx));
        let lib_search = cx.new(|cx| TextInput::new("Search in Your Library", cx));
        let lines = cx.new(|_| super::text_lines::TextLines::new());
        cx.subscribe(&lines, |this, _, _: &super::text_lines::Typed, cx| this.lines_typed(cx)).detach();
        let add_search = cx.new(|cx| TextInput::new("Find a playlist", cx));
        cx.subscribe(&add_search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        cx.subscribe(&lib_search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let edit_name = cx.new(|cx| TextInput::new("Add a name", cx));
        let edit_desc = cx.new(|cx| TextInput::new("Add an optional description", cx));
        for input in [&edit_name, &edit_desc] {
            cx.subscribe(input, |this, _, ev: &InputEvent, cx| match ev {
                InputEvent::Submit(_) => this.save_dialog(cx),
                InputEvent::Changed(_) => cx.notify(),
                InputEvent::Step(_) | InputEvent::Lines(_) | InputEvent::Join => {}
            })
            .detach();
        }
        cx.subscribe(&search, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Changed(q) => {
                this.search_open = true;
                this.search_hl = None;
                this.on_search(q.clone(), false, cx);
                cx.notify();
            }
            InputEvent::Submit(q) => this.submit_search(q.clone(), cx),
            InputEvent::Step(d) => this.step_search(*d, cx),
            InputEvent::Lines(_) | InputEvent::Join => {}
        })
        .detach();
        cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        Self {
            model,
            bar,
            side,
            search,
            filter,
            lib_filter: LibFilter::default(),
            sort: Sort::default(),
            list_scroll: gpui::ListState::new(0, gpui::ListAlignment::Top, px(600.)),
            folded: false,
            main_scroll: gpui::ScrollHandle::new(),
            wheel: Default::default(),
            bar_held: Rc::default(),
            list_view: Rc::default(),
            list_gone: Default::default(),
            grid_at: Rc::default(),
            heroes: super::hero::Heroes::default(),
            description: Rc::default(),
            view: Rc::default(),
            menu: None,
            menu_seq: 0,
            dialog: None,
            confirm_row: None,
            lib_gone: Default::default(),
            dialog_seq: 0,
            edit_name,
            edit_desc,
            lib_search,
            add_search,
            lib_for_add: false,
            lib_sort: LibSort::default(),
            lib_rows: Rc::default(),
            focus: cx.focus_handle(),
            search_seq: 0,
            search_hl: None,
            search_open: false,
            search_scroll: gpui::ScrollHandle::new(),
            search_filter: SearchFilter::default(),
            search_shown: SearchFilter::default(),
            search_from: 0.,
            profile: super::Popover::default(),
            lib_open: true,
            lib_pick: super::Popover::default(),
            inputs: super::setup::Inputs::new(cx),
            pads_held: Default::default(),
            equalizer: Default::default(),
            pulled: Default::default(),
            timeline: Default::default(),
            lines,
            desk: Default::default(),
        }
    }

    pub(super) fn player(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut super::Model) -> Vec<Command>) {
        self.model.update(cx, |m, cx| {
            let cmds = f(m);
            m.send(cmds);
            cx.notify();
        });
    }

    fn shortcuts(&self, root: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let context = if self.menu.is_some() { "Shell Menu" } else if self.desk.asking.is_some() { "Shell Asking" } else if self.at_booth(cx) { "Shell Booth" } else { CONTEXT };
        root.key_context(context)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_key_up(cx.listener(|this, e: &gpui::KeyUpEvent, _, cx| {
                this.pad_up(&e.keystroke.key, cx);
                this.booth_key_up(&e.keystroke.key, cx);
            }))
            .on_action(cx.listener(|this, _: &GoDj, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.toggle_dj();
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|_, _: &ToggleOverlay, _, cx| cx.defer(super::overlay::toggle)))
            .on_action(cx.listener(|this, _: &ToggleEffects, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.toggle_fx();
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &ShowKeys, window, cx| this.toggle_keys(window, cx)))
            .on_action(cx.listener(|this, _: &GoSettings, _, cx| this.go(Route::Settings, cx)))
            .on_action(cx.listener(|this, _: &GoEqualizer, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.toggle_pull(super::pull::Pull::Equalizer);
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|this, _: &ToggleQueue, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.show_side(super::SideTab::Queue);
                    cx.notify();
                })
            }))
            .on_action(cx.listener(|this, _: &ToggleLibrary, _, cx| {
                this.lib_open = !this.lib_open;
                this.model.update(cx, |m, _| m.add_open = false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PlayPause, _, cx| this.toggle_play(cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.player(cx, |m| {
                m.skip_next();
                Vec::new()
            })))
            .on_action(cx.listener(|this, _: &Prev, _, cx| this.player(cx, |_| vec![Command::SkipPrev])))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.nudge_volume(10, cx)))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.nudge_volume(-10, cx)))
            .on_action(cx.listener(|this, _: &Mute, _, cx| this.player(cx, |m| vec![m.toggle_mute()])))
            .on_action(cx.listener(|this, _: &ToggleShuffle, _, cx| this.player(cx, |m| vec![m.playback.toggle_shuffle()])))
            .on_action(cx.listener(|this, _: &ToggleRepeat, _, cx| this.player(cx, |m| m.playback.cycle_repeat().into_iter().collect())))
            .on_action(cx.listener(|this, _: &LikeSong, _, cx| {
                this.model.update(cx, |m, cx| {
                    if m.signed_in()
                        && let Some(uri) = m.front().map(|i| i.uri.clone())
                    {
                        m.toggle_saved(uri);
                        cx.notify();
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if this.dialog.is_some() {
                    return;
                }
                if this.at_booth(cx) {
                    this.focus_crate(window, cx);
                    return;
                }
                let f = this.search.read(cx).focus_handle(cx);
                window.focus(&f, cx);
                this.search.update(cx, |s, cx| s.select_all(&super::text_input::SelectAll, window, cx));
                this.menu = None;
                this.search_open = true;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FindInPage, window, cx| {
                let f = this.filter.read(cx).focus_handle(cx);
                window.focus(&f, cx);
                this.menu = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| this.step(false, cx)))
            .on_action(cx.listener(|this, _: &Forward, _, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &GoHome, _, cx| this.go(Route::Home, cx)))
            .on_action(cx.listener(|this, _: &GoLiked, _, cx| this.go(Route::Liked, cx)))
            .on_action(cx.listener(|this, _: &TogglePanel, _, cx| {
                this.model.update(cx, |m, cx| {
                    m.side_open = !m.side_open;
                    cx.notify();
                })
            }))
    }

    fn nudge_volume(&mut self, by: i16, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.set_volume((i16::from(m.playback.volume) + by).clamp(0, 100) as u8, true);
            cx.notify();
        })
    }

    fn reset_page_state(&mut self, cx: &mut Context<Self>) {
        self.sort = Sort::default();
        self.menu = None;
        self.filter.update(cx, |f, cx| f.set_text("", cx));
        self.list_scroll.reset(0);
        self.main_scroll.set_offset(gpui::Point::default());
        self.wheel.stop();
        self.list_view = Rc::default();
        self.list_gone.clear();
    }

    pub(super) fn go(&mut self, route: Route, cx: &mut Context<Self>) {
        if !matches!(route, Route::Search(_)) {
            self.search.update(cx, |s, cx| s.set_text("", cx));
        }
        self.reset_page_state(cx);
        self.model.update(cx, |m, cx| {
            if let Route::Search(q) = m.history.current().clone() {
                m.remember_search(&q);
            }
            m.navigate(route);
            cx.notify();
        });
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let moved = self.model.update(cx, |m, _| if forward { m.history.forward() } else { m.history.back() });
        if !moved {
            return;
        }
        self.reset_page_state(cx);
        let q = self.model.update(cx, |m, cx| {
            m.load_current();
            cx.notify();
            match m.history.current() {
                Route::Search(q) => q.clone(),
                _ => String::new(),
            }
        });
        self.search.update(cx, |s, cx| s.set_text(&q, cx));
        if !q.is_empty() {
            self.model.read(cx).request(Request::Search(q));
        }
    }

    pub(super) fn on_search(&mut self, q: String, now: bool, cx: &mut Context<Self>) {
        let q = q.trim().to_owned();
        if q.is_empty() {
            if matches!(self.model.read(cx).history.current(), Route::Search(_)) {
                self.step(false, cx);
            }
            return;
        }
        self.search_seq += 1;
        if now {
            self.menu = None;
            self.search_open = false;
            self.model.update(cx, |m, cx| {
                m.navigate(Route::Search(q.clone()));
                m.remember_search(&q);
                cx.notify();
            });
            self.model.read(cx).request(Request::Search(q));
            return;
        }
        let seq = self.search_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq == seq {
                    this.model.read(cx).request(Request::Search(q));
                }
            });
        })
        .detach();
    }

    pub(super) fn toggle_play(&self, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.toggle_play();
            cx.notify();
        });
    }

    pub(super) fn play(&self, context: Option<String>, uris: Vec<String>, track: String, cx: &mut Context<Self>) {
        self.model.update(cx, |m, cx| {
            m.play_in(context, uris, track);
            if m.dj.is_none() && m.prefs.open_side_on_play && !(m.side_open && m.side_tab == super::SideTab::Playing) {
                m.show_side(super::SideTab::Playing);
                cx.notify();
            }
        });
    }

    fn notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.model.read(cx);
        let p = &m.playback;
        let (title, body, action): (&str, String, Option<(SharedString, Request)>) = match &p.health {
            Health::Running if p.logged_in == Some(false) && p.pairing_ended && m.open_step().is_none() => (
                "Connect Rustify",
                "Open Spotify on your phone, tap the speaker icon and pick Rustify.".into(),
                None,
            ),
            Health::Running | Health::Starting | Health::NotInstalled | Health::NoKey => return None,
            Health::Expired => (
                "Soloist has expired",
                m.setup.install_error().unwrap_or("Spotify's player stops working after about 90 days.").to_owned(),
                Some((m.setup.update_button(), Request::InstallPlayer)),
            ),
            Health::Stopped(why) => ("Player stopped", why.clone(), Some(("Restart player".into(), Request::RestartPlayer))),
        };
        Some(self.card(title, body, action))
    }

    fn card(&self, title: &str, body: String, action: Option<(SharedString, Request)>) -> AnyElement {
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(22.))
            .rounded(px(18.))
            .bg(theme::card())
            .child(label(SharedString::from(title.to_owned()), 24., FontWeight::BOLD, theme::text()))
            .child(label(body, 14., FontWeight::NORMAL, theme::text_2()));
        if let Some((text, req)) = action {
            let model = self.model.clone();
            card = card.child(super::setup::button(SharedString::from(format!("card-{title}")), text, true).on_click(move |_, _, cx| {
                model.update(cx, |m, cx| {
                    m.card_action(req.clone());
                    cx.notify();
                })
            }));
        }
        card.into_any_element()
    }

    fn nav_button(&self, id: &'static str, name: &'static str, enabled: bool, forward: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let b = div()
            .id(id)
            .size(px(32.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::panel())
            .occlude()
            .child(icon(name, 18., if enabled { theme::text() } else { theme::text_3() }));
        if enabled {
            b.cursor_pointer()
                .hover(|s| s.bg(theme::raised()))
                .on_click(cx.listener(move |this, _, _, cx| this.step(forward, cx)))
        } else {
            b
        }
    }

    pub(super) fn profile_button(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let me = self.model.update(cx, |m, _| m.me.clone().map(|me| (m.cover(me.image.as_deref()), me.name)));
        me.map(|(image, name)| {
            let initial: String = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            let open = self.profile.open;
            let live = open || window.is_window_active();
            let pill_w = 40. + 6. + super::pills::text_w(&name.clone().into(), 14., FontWeight::SEMIBOLD, window) + 14.;
            let list_w = super::menu::PROFILE_W.max(pill_w + 12.);
            let pill = |id: &'static str| {
                div()
                    .id(id)
                    .w(px(pill_w))
                    .h(px(40.))
                    .pr(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .child(
                        div().size(px(40.)).flex_none().rounded_full().bg(theme::raised()).flex().items_center().justify_center().child(
                            match image.clone() {
                                Some(i) => art(Some(i), px(32.), px(16.)),
                                None => label(initial.clone(), 14., FontWeight::BOLD, theme::text()).into_any_element(),
                            },
                        ),
                    )
                    .child(label(name.clone(), 14., FontWeight::SEMIBOLD, theme::text()))
            };
            let head = pill("profile-open");
            let head = if open {
                head.on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.profile.open = false;
                    cx.notify();
                }))
            } else {
                head
            };
            let menu = self.profile_menu(list_w, cx).map(|list| {
                let size = super::library::Joined { head_w: pill_w, head_h: 40., list_w, list_h: super::menu::PROFILE_H };
                super::library::joined("profile-drop", size, open, live, theme::base(), head, list, cx.listener(|this, _, _, cx| {
                    this.profile.dismiss();
                    cx.notify();
                }))
            });
            div()
                .relative()
                .child(pill("profile").rounded_full().occlude().hover(|s| s.bg(theme::raised())).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.profile.press();
                        cx.notify();
                    }),
                ))
                .children(menu)
        })
    }

    pub(super) fn nav_arrows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (can_back, can_forward) = {
            let h = &self.model.read(cx).history;
            (h.can_back(), h.can_forward())
        };
        div()
            .flex()
            .gap(px(6.))
            .child(self.nav_button("back", "back", can_back, false, cx))
            .child(self.nav_button("forward", "forward", can_forward, true, cx))
    }

    fn update_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let m = self.model.read(cx);
        let found = m.update.as_ref()?;
        let text = match m.updating {
            Some(done) if done < 1. => format!("Updating {:.0}%", done * 100.),
            Some(_) => "Restarting".into(),
            None => format!("Update to {}", found.version),
        };
        Some(
            div()
                .id("top-update")
                .occlude()
                .h(px(32.))
                .px(px(14.))
                .mr(px(4.))
                .flex()
                .flex_none()
                .items_center()
                .rounded_full()
                .bg(theme::accent())
                .active(|s| s.opacity(0.85))
                .cursor_pointer()
                .tooltip(super::tip("Restarts Rustify. Your settings and sign-in stay"))
                .child(label(text, 13., FontWeight::BOLD, theme::on_accent()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.model.update(cx, |m, cx| {
                        m.start_update();
                        cx.notify();
                    })
                })),
        )
    }

    fn top_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let control = |id: &'static str, name: &str, area: WindowControlArea| {
            div()
                .id(id)
                .w(px(40.))
                .h(px(28.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .window_control_area(area)
                .child(icon(name, 16., theme::text_2()))
        };
        let search = self.search_bar(window, cx);
        let profile = self.profile_button(window, cx);
        let at_home = *self.model.read(cx).history.current() == Route::Home;
        let home = super::library::icon_button("top-home", "home")
            .occlude()
            .when(at_home, |d| d.bg(theme::selected()))
            .on_click(cx.listener(|this, _, _, cx| this.go(Route::Home, cx)));
        let arrows = self.nav_arrows(cx);
        let update = self.update_button(cx);
        div()
            .h(px(56.))
            .flex_none()
            .relative()
            .px(px(GAP))
            .flex()
            .items_center()
            .gap(px(GAP))
            .when(MAC, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, |ev, window, _| {
                    if ev.click_count == 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                })
            })
            .child(
                div()
                    .w(px(LIB_W))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(MAC, |d| d.pl(gpui::px(TRAFFIC_LIGHTS_W)))
                    .child(home)
                    .children(profile),
            )
            .child(div().flex_1())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(56.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(NAV_W)).flex_none().child(arrows))
                    .child(search)
                    .child(div().w(px(NAV_W)).flex_none()),
            )
            .child(super::library::spring_w(
                div()
                    .justify_end()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(update)
                    .child(
                        super::library::icon_button("top-overlay", "overlay")
                            .occlude()
                            .when(self.model.read(cx).prefs.overlay, |d| d.bg(theme::selected()))
                            .on_click(|_, _, cx| cx.defer(super::overlay::toggle)),
                    )
                    .when(!MAC, |d| {
                        d.child(control("win-min", "win-min", WindowControlArea::Min).hover(|s| s.bg(theme::selected())))
                        .child(
                            control(
                                "win-max",
                                if window.is_maximized() { "win-restore" } else { "win-max" },
                                WindowControlArea::Max,
                            )
                            .hover(|s| s.bg(theme::selected())),
                        )
                        .child(control("win-close", "win-close", WindowControlArea::Close).hover(|s| s.bg(theme::danger())))
                    }),
                "top-side-w",
                if self.model.read(cx).side_open { SIDE_W } else { super::library::RAIL_W },
            ))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.model.update(cx, |m, _| m.covers.new_frame());
        let route_now = self.model.read(cx).history.current().clone();
        self.heroes.frame(&route_now, window);
        if route_now != Route::Dj {
            self.leave_booth(window, cx);
        }
        self.profile.frame();
        self.lib_pick.frame();
        let notice = self.notice(cx);
        let toast = self.model.read(cx).notice.clone();
        let step = self.model.read(cx).open_step().filter(|_| route_now != Route::Settings);
        let (content, scrolls) = match step {
            Some(step) => (self.setup_page(step, cx), true),
            None => self.main_content(window, cx),
        };
        let pull = crate::effects::available().then(|| self.pull_sheet(window, cx));
        let mut main = div()
            .id("main")
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(20.))
            .bg(theme::panel())
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(notice.map(|n| div().px(px(16.)).pt(px(16.)).child(n)))
            .children(toast.map(|t| {
                div()
                    .mx(px(16.))
                    .mt(px(16.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(12.))
                    .bg(theme::raised())
                    .child(label(t, 13., FontWeight::NORMAL, theme::text()))
            }));
        main = if scrolls {
            main.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(div().id("main-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.main_scroll).child(content))
                    .child(super::scroll::bar(self.main_scroll.clone(), self.bar_held.clone()).right(px(6.)).top(px(20.)).bottom(px(20.))),
            )
        } else {
            main.child(div().flex_1().min_h_0().flex().flex_col().child(content))
        };
        main = main.children(pull);
        let add = self.model.read(cx).add_open;
        if add && !self.lib_open {
            self.lib_open = true;
            self.lib_for_add = true;
        }
        if !add && self.lib_for_add {
            self.lib_open = false;
            self.lib_for_add = false;
        }
        let lib = if self.lib_open { self.library_panel(window, cx).into_any_element() } else { self.library_rail(cx).into_any_element() };
        let add_join = add && self.lib_open;
        let dev_visible = match self.model.read(cx) {
            m if m.side_open && m.devices_open => super::side::devices_visible(m),
            m if m.side_open && m.fx_open => super::effects::visible(m),
            _ => 0.,
        };
        let menu = self.menu_layer(cx);
        let dialog = self.dialog_layer(window, cx);
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let me = cx.entity().downgrade();
        let blur = gpui::canvas(|_, _, _| (), move |_, _, window, _| {
            let me = me.clone();
            window.on_mouse_event(move |ev: &gpui::MouseDownEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                me.update(cx, |this, cx| {
                    let elsewhere = !this.focus.is_focused(window);
                    window.focus(&this.focus, cx);
                    if elsewhere {
                        cx.notify();
                    }
                    if let gpui::MouseButton::Navigate(direction) = ev.button {
                        this.step(direction == gpui::NavigationDirection::Forward, cx);
                    }
                })
                .ok();
            });
        })
        .absolute()
        .size_0();
        let root = div().id("root").child(blur).children((route_now != Route::Dj).then(|| self.wheel.catch()));
        self.shortcuts(root, cx)
            .size_full()
            .bg(theme::base())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_col()
            .child(self.top_strip(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .px(px(GAP))
                    .pb(px(GAP))
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .gap(px(GAP))
                            .child(
                                div()
                                    .h_full()
                                    .relative()
                                    .occlude()
                                    .flex()
                                    .flex_col()
                                    .child(join_curve("add-join", true, if add_join { super::add::VISIBLE } else { 0. }))
                                    .child(div().flex_1().min_h_0().child(lib))
                                    .child(self.add_card(window, cx)),
                            )
                            .child(main.occlude())
                            .child(div().h_full().relative().occlude().child(join_curve("devices-join", false, dev_visible)).child(self.side.clone())),
                    )
                    .child(div().occlude().child(self.bar.clone())),
            )
            .children(menu)
            .children(dialog)
            .children(self.heroes.overlay())
    }
}

fn join_curve(id: &'static str, left: bool, visible: f32) -> impl IntoElement {
    use super::library::{neck, CARD_R, JOIN_R};
    let (bw, bh) = (CARD_R + JOIN_R, JOIN_R);
    let el = div().absolute().bottom(px(-GAP)).w(px(bw)).h(px(bh));
    let el = if left { el.right(px(-JOIN_R)) } else { el.left(px(-JOIN_R)) };
    gpui::AnimationExt::with_spring(el, id, gpui::SpringAnimation::new(super::library::PANEL_SPRING).to(px(visible)), move |el, v| {
        let v = unpx(v);
        el.child(
            gpui::canvas(|_, _, _| (), move |b, _, window, _| {
                let Some(n) = neck(v) else { return };
                let pt = |u: f32, h: f32| {
                    let x = if left { u + CARD_R } else { bw - u - CARD_R };
                    gpui::point(b.origin.x + px(x), b.origin.y + px(bh - h))
                };
                let mut p = gpui::PathBuilder::fill();
                p.move_to(pt(n.foot, 0.));
                p.arc_to(gpui::point(px(n.radius), px(n.radius)), px(0.), false, left, pt(n.tangent.0, n.tangent.1));
                p.line_to(pt(-CARD_R, 0.));
                p.close();
                if let Ok(path) = p.build() {
                    window.paint_path(path, theme::bar());
                }
            })
            .size_full(),
        )
    })
}
