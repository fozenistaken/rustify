use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Bounds, Context, ElementId, Entity, FontWeight, IntoElement,
    MouseButton, ParentElement, Pixels, Point, Render, Rgba, Styled, Window, canvas, div,
    prelude::*, relative,
};

use super::{Model, art, icon, label, now_ms, theme};
use super::zoom::px;
use crate::backend::Request;
use crate::nav::Route;
use crate::player::Repeat;
use crate::state::fmt_time;

pub(super) const BAR_H: f32 = 84.;
const UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(5);

pub struct PlayerBar {
    model: Entity<Model>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    undo: Option<(std::time::Instant, String)>,
}

fn title_size(title: &str) -> f32 {
    match title.chars().count() {
        0..=24 => 16.,
        25..=40 => 14.,
        _ => 13.,
    }
}

fn fraction(bounds: Bounds<Pixels>, at: Point<Pixels>) -> f32 {
    let w = f32::from(bounds.size.width);
    if w <= 0.0 { 0.0 } else { (f32::from(at.x - bounds.origin.x) / w).clamp(0.0, 1.0) }
}

fn measure(cell: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    let cell = cell.clone();
    canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

impl PlayerBar {
    pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let alive = this.update(cx, |bar, cx| {
                    if bar.model.read(cx).playback.playing() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            model,
            seek_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            undo: None,
        }
    }

    fn button(id: &'static str, name: &str, size: f32, color: Rgba) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .size(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(12.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::selected()))
            .child(icon(name, size, color))
    }

    fn slider(id: &'static str, cell: &Rc<Cell<Bounds<Pixels>>>, value: f32) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .relative()
            .h(px(16.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(measure(cell))
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(theme::track())
                    .child(div().h_full().w(relative(value.clamp(0.0, 1.0))).rounded(px(2.)).bg(theme::text())),
            )
    }

    fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Model)) {
        self.model.update(cx, |m, cx| {
            f(m);
            cx.notify();
        });
    }

    fn set_volume(&mut self, v: u8, cx: &mut Context<Self>) {
        self.act(cx, |m| {
            if m.playback.volume != v {
                m.playback.volume = v;
                m.send([crate::player::Command::SetVolume { volume: v }]);
            }
        });
    }
}

impl Render for PlayerBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.model.read(cx).playback.clone();
        let now = now_ms();
        let pos = p.position_at(now);
        let dur = p.duration_ms();
        let progress = if dur > 0.0 { (pos / dur) as f32 } else { 0.0 };
        let has_item = p.item.is_some();
        let accent_if = |on: bool| if on { theme::accent() } else { theme::text_2() };

        let mut left = div().w(relative(0.3)).min_w_0().flex().items_center().gap(px(12.));
        if let Some(item) = &p.item {
            let url = item.cover("default").map(str::to_owned);
            let cover = self.model.update(cx, |m, _| m.cover(url.as_deref()));
            let link = |id: &'static str, el: gpui::Div, uri: Option<&str>| {
                let route = uri.and_then(Route::from_uri);
                el.id(id).when_some(route, |d, r| {
                    d.cursor_pointer().hover(|s| s.underline()).on_click(cx.listener(move |this, _, _, cx| {
                        let r = r.clone();
                        this.act(cx, |m| m.go_to = Some(r));
                    }))
                })
            };
            let title = label(item.name().to_owned(), title_size(item.name()), FontWeight::BOLD, theme::text());
            let artists = label(item.artists(), if item.artists().len() > 32 { 12. } else { 13. }, FontWeight::NORMAL, theme::text_2());
            left = left.child(art(cover, px(56.), px(10.))).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_w_0()
                    .line_height(relative(1.2))
                    .child(link("bar-title", title, item.album_uri()))
                    .child(link("bar-artist", artists, item.artist_uri()))
                    .children(
                        self.model
                            .read(cx)
                            .remote
                            .as_ref()
                            .map(|r| label(format!("Playing on {}", r.device), 12., FontWeight::SEMIBOLD, theme::accent())),
                    ),
            );
            if p.signed_in == Some(true)
                && let (Some(saved), Some(uri)) = (p.saved, p.uri().map(str::to_owned))
            {
                let undo_uri = uri.clone();
                let can_undo = saved && self.undo.as_ref().is_some_and(|(at, u)| *u == uri && at.elapsed() < UNDO_FOR);
                left = left
                    .child(Self::button("like", if saved { "liked" } else { "like" }, 22., accent_if(saved)).on_click(
                        cx.listener(move |this, e, _, cx| {
                            if this.model.update(cx, |m, _| m.just_dismissed(e)) {
                                return;
                            }
                            let uri = uri.clone();
                            if !saved {
                                this.undo = Some((std::time::Instant::now(), uri.clone()));
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor().timer(UNDO_FOR).await;
                                    this.update(cx, |_, cx| cx.notify()).ok();
                                })
                                .detach();
                            }
                            this.act(cx, |m| {
                                if saved {
                                    m.add_open = !m.add_open;
                                } else {
                                    m.playback.saved = Some(true);
                                    m.request(Request::SetSaved(uri, true));
                                }
                            });
                        }),
                    ))
                    .when(can_undo, |d| {
                        d.child(super::menu::reveal(
                            div()
                                .id("like-undo")
                                .h(px(28.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .bg(theme::raised())
                                .hover(|s| s.bg(theme::selected()))
                                .cursor_pointer()
                                .child(label("Undo", 12., FontWeight::SEMIBOLD, theme::text()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.undo = None;
                                    let uri = undo_uri.clone();
                                    this.act(cx, |m| {
                                        m.playback.saved = Some(false);
                                        m.add_open = false;
                                        m.request(Request::SetSaved(uri, false));
                                    });
                                })),
                            "like-undo-in",
                            0.,
                        ))
                    });
            }
        }

        let play_icon = if p.playing() { "pause" } else { "play" };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(Self::button("shuffle", "shuffle", 18., accent_if(p.shuffle)).on_click(cx.listener(
                |this, _, _, cx| this.act(cx, |m| {
                    let c = m.playback.toggle_shuffle();
                    m.send([c]);
                }),
            )))
            .child(Self::button("prev", "prev", 20., theme::text_2()).on_click(cx.listener(|this, _, _, cx| {
                this.act(cx, |m| m.send([crate::player::Command::SkipPrev]))
            })))
            .child(
                div()
                    .id("play")
                    .size(px(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .bg(theme::accent())
                    .cursor_pointer()
                    .child(icon(play_icon, 18., theme::on_accent()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(cx, |m| {
                            let playing = !m.playback.playing();
                            let cmds = m.playback.set_playing(playing, now_ms());
                            m.send(cmds);
                        })
                    })),
            )
            .child(Self::button("next", "next", 20., theme::text_2()).on_click(cx.listener(|this, _, _, cx| {
                this.act(cx, |m| m.skip_next())
            })))
            .child(
                Self::button(
                    "repeat",
                    if p.repeat == Repeat::Track { "repeat-one" } else { "repeat" },
                    18.,
                    accent_if(p.repeat != Repeat::Off),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(cx, |m| {
                        let cmds = m.playback.cycle_repeat();
                        m.send(cmds);
                    })
                })),
            );

        let seek_cell = self.seek_bounds.clone();
        let time = |t: String| div().text_size(px(11.)).text_color(theme::text_3()).child(t);
        let progress_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(time(if has_item { fmt_time(pos) } else { String::new() }))
            .child(
                Self::slider("seek", &self.seek_bounds, progress)
                    .flex_1()
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                            let f = fraction(seek_cell.get(), e.position);
                            this.act(cx, |m| {
                                let c = m.playback.seek(f, now_ms());
                                m.send([c]);
                            });
                        }),
                    ),
            )
            .child(time(if has_item { fmt_time(dur) } else { String::new() }));

        let vol_cell = self.volume_bounds.clone();
        let vol_cell_move = self.volume_bounds.clone();
        let remote = self.model.read(cx).remote.is_some();
        let jam = super::jam::bar_pill(&self.model, cx);
        let volume = div()
            .w(relative(0.3))
            .flex()
            .justify_end()
            .items_center()
            .gap(px(4.))
            .children(jam)
            .child(
                Self::button("devices", "devices", 18., accent_if(remote || self.model.read(cx).devices_open)).on_click(cx.listener(
                    |this, e, _, cx| {
                        this.model.update(cx, |m, cx| {
                            if m.just_dismissed(e) {
                                return;
                            }
                            m.toggle_devices();
                            cx.notify();
                        })
                    },
                )),
            )
            .child(
                Self::button("mute", if p.volume == 0 { "volume-off" } else { "volume" }, 18., theme::text_2())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(cx, |m| {
                            let c = m.toggle_mute();
                            m.send([c]);
                        })
                    })),
            )
            .child(
                Self::slider("volume", &self.volume_bounds, f32::from(p.volume) / 100.0)
                    .w(px(96.))
                    .ml(px(6.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let v = (fraction(vol_cell.get(), e.position) * 100.0).round() as u8;
                            this.model.update(cx, |m, _| m.unmute_to = None);
                            this.set_volume(v, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            let v = (fraction(vol_cell_move.get(), e.position) * 100.0).round() as u8;
                            this.set_volume(v, cx);
                        }
                    })),
            );

        div()
            .id(ElementId::from("bar"))
            .h(px(BAR_H))
            .flex_none()
            .w_full()
            .rounded(px(20.))
            .bg(theme::bar())
            .pl(px(14.))
            .pr(px(18.))
            .flex()
            .items_center()
            .gap(px(20.))
            .child(left)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .child(controls)
                    .child(progress_row),
            )
            .child(volume)
    }
}
