//! The Audio routing page.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt, button::ButtonVariants,
    scroll::ScrollbarMode,
};
use gpui_kit::*;
use limen_core::Playback;
use plugin_graph::{Step, StepId};

use super::diagram::diagram;
use super::setting::Level;
use super::state::{Notice, TestState};
use crate::a11y;
use crate::app::{AppView, Page};
use crate::bridge::{AudioRequest, BridgeCommand};

/// How long a test recording lasts, in seconds.
const TEST_SECONDS: u32 = 5;

/// Which recording of the test is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Original,
    Processed,
}

/// A test recording playing through the speakers.
pub struct Playing {
    which: Which,
    playback: Playback,
}

impl AppView {
    /// Open the editor of the step `id`, as a double click on it or its
    /// wrench's "Edit" does: an equalizer's in a window of its own, and a
    /// plugin's by the daemon, whose request this returns.
    pub(super) fn open_editor(
        &mut self,
        id: StepId,
        cx: &mut Context<AppView>,
    ) -> Option<AudioRequest> {
        match self.routing.rack.as_ref()?.step(id)? {
            Step::Plugin { .. } => Some(AudioRequest::OpenEditor { node: id }),
            Step::Eq { .. } => {
                super::eq::open(self, id, cx);
                None
            }
            Step::Gain { .. } | Step::Parallel { .. } => None,
        }
    }

    /// Send a request to the daemon, if there is one to send.
    pub(crate) fn send_audio(&self, request: Option<AudioRequest>) {
        if let Some(request) = request {
            let _ = self.commands.try_send(BridgeCommand::Audio(request));
        }
    }

    fn play(&mut self, which: Which) {
        let TestState::Ready(files) = &self.routing.test else {
            return;
        };
        let wav = match which {
            Which::Original => &files.dry,
            Which::Processed => &files.wet,
        };
        // The other recording starts where this one is, so that the two can
        // be compared on the same words.
        let from = self
            .playing
            .as_ref()
            .map(|playing| playing.playback.position())
            .unwrap_or_default();
        match Playback::start_at(Path::new(wav), from) {
            Ok(playback) => self.playing = Some(Playing { which, playback }),
            Err(error) => {
                self.playing = None;
                self.routing.notice = Some(Notice::Daemon(format!("{error:#}")));
            }
        }
    }
}

/// Called as the page is drawn: ask the daemon for the graph when the page is
/// shown, keep the levels' sliders and the equalizers' windows with the rack,
/// and let go of a recording that has played to its end. A band still held
/// as the page is left, its release never seen, is let go unsaved, and a
/// running take goes back to the bands the rack has, in place of any its
/// drag left waiting to be sent.
pub(crate) fn follow(view: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    let dictation = view.model.snapshot.as_ref().map(|snapshot| {
        (
            snapshot.state.take,
            matches!(
                snapshot.state.dictation.state,
                limen_core::DictationState::Idle
            ),
        )
    });
    let held = view
        .routing
        .pulling
        .map(|(eq, _)| eq)
        .or(match view.routing.turning {
            Some(Level::Band(eq, ..)) => Some(eq),
            Some(Level::Gain(_) | Level::Branch(..)) | None => None,
        });
    let request = view.routing.follow(view.page == Page::Routing, dictation);
    view.send_audio(request);
    let still_held = view.routing.pulling.is_some() || view.routing.turning.is_some();
    let saved = held.filter(|_| !still_held).and_then(|eq| {
        view.routing
            .rack
            .as_ref()?
            .equalizers()
            .into_iter()
            .find(|(node, _)| *node == eq)
            .map(|(_, bands)| (eq, bands.to_vec()))
    });
    if let Some((eq, bands)) = saved {
        view.retunes.tune(eq, bands);
    }
    super::level::follow(view, window, cx);
    super::eq::follow(view);
    if view
        .playing
        .as_mut()
        .is_some_and(|playing| playing.playback.finished())
    {
        view.playing = None;
    }
}

pub(crate) fn page(view: &AppView, cx: &mut Context<AppView>) -> Div {
    let routing = &view.routing;
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let scroll = &view.routing_scroll;

    let notice = routing.notice.as_ref().map(|notice| {
        let text = match notice {
            Notice::IntoItself => rust_i18n::t!("routing.into_itself").to_string(),
            Notice::Daemon(message) => message.clone(),
        };
        a11y::alert("routing-notice", text.clone())
            .text_sm()
            .text_color(danger)
            .child(text)
    });
    let body = match routing.rack.is_some() {
        true => div()
            .v_flex()
            .gap_5()
            .min_w_0()
            .child(diagram(view, cx))
            .child(test_panel(view, cx)),
        false => div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(rust_i18n::t!("routing.loading").to_string()),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        a11y::button("routing-retry")
                            .outline()
                            .small()
                            .label(rust_i18n::t!("routing.retry").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.routing.retry();
                                cx.notify();
                            })),
                    )
                    // A routing that cannot be read can be started over;
                    // the daemon keeps the old file beside the new one.
                    .children(routing.notice.as_ref().map(|_| {
                        a11y::button("routing-reset")
                            .outline()
                            .small()
                            .label(rust_i18n::t!("routing.reset").to_string())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let request = this.routing.reset();
                                this.send_audio(request);
                                cx.notify();
                            }))
                    })),
            ),
    };

    let content = div()
        .v_flex()
        .gap_4()
        .p_8()
        .on_scroll(scroll.on_scroll())
        .child(header(cx))
        .children(notice)
        .child(body);
    scroll
        .container(
            div().id("routing-content").test_support().child(content),
            ScrollbarMode::Always,
        )
        .flex_1()
}

/// The serif page title, as every page has, over what the page is for.
fn header(cx: &mut Context<AppView>) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(crate::pages::title(rust_i18n::t!("routing.title")))
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(rust_i18n::t!("routing.hint").to_string()),
        )
}

/// A canvas card with a hairline, under a title.
fn section(heading: &str, cx: &mut Context<AppView>) -> Div {
    let theme = cx.theme();
    div()
        .v_flex()
        .gap_3()
        .p_6()
        .rounded_xl()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            div()
                .text_base()
                .font_medium()
                .text_color(theme.foreground)
                .child(rust_i18n::t!(heading).to_string()),
        )
}

/// Record a few seconds and hear them before and after the plugins.
fn test_panel(view: &AppView, cx: &mut Context<AppView>) -> Div {
    let routing = &view.routing;
    let recording = matches!(routing.test, TestState::Recording(_));
    let playing = view.playing.as_ref().map(|playing| playing.which);
    let record = a11y::button("record-test")
        .primary()
        .small()
        .icon(IconName::Mic)
        .label(match recording {
            true => rust_i18n::t!("routing.recording").to_string(),
            false => format!("{} ({TEST_SECONDS} s)", rust_i18n::t!("routing.record")),
        })
        .disabled(recording)
        .on_click(cx.listener(|this, _, _, cx| {
            this.playing = None;
            let request = this.routing.record_test(TEST_SECONDS);
            this.send_audio(request);
            cx.notify();
        }));
    let play = |id: &'static str, which: Which, key: &str, cx: &mut Context<AppView>| {
        a11y::button(id)
            .outline()
            .small()
            .icon(IconName::Play)
            .label(rust_i18n::t!(key).to_string())
            .selected(playing == Some(which))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play(which);
                cx.notify();
            }))
    };
    let after = match routing.test {
        TestState::Ready(_) => Some(
            div()
                .h_flex()
                .gap_2()
                .child(play(
                    "play-original",
                    Which::Original,
                    "routing.play_original",
                    cx,
                ))
                .child(play(
                    "play-processed",
                    Which::Processed,
                    "routing.play_processed",
                    cx,
                ))
                .child(
                    a11y::button("stop-playback")
                        .ghost()
                        .small()
                        .icon(IconName::Square)
                        .label(rust_i18n::t!("routing.stop").to_string())
                        .disabled(playing.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.playing = None;
                            cx.notify();
                        })),
                ),
        ),
        TestState::Idle | TestState::Recording(_) => None,
    };
    section("routing.test", cx)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(rust_i18n::t!("routing.test_hint").to_string()),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_2()
                .child(record)
                .children(after),
        )
}
