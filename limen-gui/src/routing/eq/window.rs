//! The window an equalizer is edited in, a window of its own as a plugin's
//! editor is: opened by a double click on its card, from its wrench, or out
//! of its panel, brought to the front when it is open already, and closed
//! with the equalizer, with the control panel, or as the equalizer moves into
//! a panel. What it shows and changes is the control panel's rack, so the
//! card and the window always agree.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, StyledExt, TitleBar};
use gpui_kit::*;
use plugin_graph::{Step, StepId};

use super::editor::editor;
use super::presets::{refresh, save_preset};
use crate::app::AppView;
use crate::routing::drop::name;

/// How large the window opens.
const SIZE: (f32, f32) = (760., 500.);
/// How small it can be made: the curve and a band's three sliders.
const MIN_SIZE: (f32, f32) = (540., 400.);

/// What an equalizer's window draws: the control panel's view of it.
struct EqWindow {
    app: WeakEntity<AppView>,
    id: StepId,
    /// The field a preset is named in, made in this window, as a field
    /// follows the focus of the window it was made in.
    naming: Entity<InputState>,
    /// The name it was last given, which its title shows.
    title: String,
    _following: [Subscription; 3],
}

impl EqWindow {
    fn new(app: &Entity<AppView>, id: StepId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let naming = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(rust_i18n::t!("routing.preset_name").to_string())
        });
        let saving = cx.subscribe(
            &naming,
            move |this: &mut Self, input, event: &InputEvent, cx| {
                match event {
                    InputEvent::PressEnter { .. } => {
                        let name = input.read(cx).value().to_string();
                        _ = this.app.update(cx, |view, cx| {
                            save_preset(view, &name);
                            cx.notify();
                        });
                    }
                    // The button that saves says whether it replaces a preset.
                    InputEvent::Change => cx.notify(),
                    InputEvent::Focus | InputEvent::Blur => {}
                }
            },
        );
        Self {
            app: app.downgrade(),
            id,
            naming,
            title: String::new(),
            _following: [
                saving,
                // Drawn again whenever the control panel changes, since
                // what it shows is the panel's.
                cx.observe(app, |_, _, cx| cx.notify()),
                // Closed with the control panel, without which it edits
                // nothing.
                cx.observe_release_in(app, window, |_, _, window, _| window.remove_window()),
            ],
        }
    }
}

impl Render for EqWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        // Built in the control panel's context, so that what is done here
        // edits its rack and is saved as an edit on its page is.
        let naming = self.naming.clone();
        let shown = self.app.update(cx, |view, cx| {
            let routing = &view.routing;
            let gone = routing.rack.is_some() && routing.bands(id).is_none();
            let named = routing
                .rack
                .as_ref()
                .and_then(|rack| rack.step(id))
                .map(name);
            (gone, named, editor(view, id, &naming, cx))
        });
        let (named, editor) = match shown {
            Ok((false, named, editor)) => (named, editor),
            // An equalizer taken out of the rack takes its window with it.
            Ok((true, _, _)) | Err(_) => {
                window.remove_window();
                (None, None)
            }
        };
        let named = named.unwrap_or_else(|| rust_i18n::t!("routing.eq").to_string());
        if self.title != named {
            window.set_window_title(&named);
            self.title = named.clone();
        }
        let theme = cx.theme();
        div()
            .size_full()
            .v_flex()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitleBar::new().child(div().text_sm().font_medium().child(named)))
            .child(div().flex_1().min_h_0().v_flex().p_6().children(editor))
    }
}

/// Called as the control panel is drawn: let go of what was kept for an
/// equalizer the rack no longer holds: its window, which closes itself, its
/// panel and where that was moved to, and its picked band. And bring the
/// selected equalizer's panel in front, however it was selected: on its
/// card, by pressing its panel, or by moving it.
pub(in crate::routing) fn follow(view: &mut AppView) {
    let Some(rack) = &view.routing.rack else {
        return;
    };
    let kept = |id: &StepId| matches!(rack.step(*id), Some(Step::Eq { .. }));
    let editors = &mut view.routing_editors;
    editors.windows.retain(|id, _| kept(id));
    editors.docked.retain(|docked| kept(&docked.id));
    editors.at.retain(|id, _| kept(id));
    editors.grab = editors.grab.filter(|(id, _)| kept(id));
    view.routing.picked.retain(|id, _| kept(id));
    let behind = view.routing.selection.filter(|id| {
        editors
            .docked
            .iter()
            .rev()
            .skip(1)
            .any(|docked| docked.id == *id)
    });
    if let Some(id) = behind {
        editors.raise(id);
    }
}

/// Bring the window of the equalizer `id` to the front, opening it when it
/// is not open, and out of its panel when it is open there.
pub(in crate::routing) fn open(view: &mut AppView, id: StepId, cx: &mut Context<AppView>) {
    refresh(view);
    let editors = &mut view.routing_editors;
    editors.close(id);
    let raised = editors.windows.get(&id).is_some_and(|window| {
        window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    });
    if raised {
        return;
    }
    let app = cx.entity();
    // Opened once the control panel is done being updated: a window draws its
    // first frame as it opens, and this one draws from the panel.
    cx.defer(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(SIZE.0), px(SIZE.1)),
                cx,
            ))),
            window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
            titlebar: Some(TitlebarOptions {
                title: Some(rust_i18n::t!("routing.eq").to_string().into()),
                ..TitleBar::title_bar_options()
            }),
            ..crate::window_options()
        };
        match gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| EqWindow::new(&app, id, window, cx))
        }) {
            Ok((window, _)) => app.update(cx, |view, _| {
                view.routing_editors.windows.insert(id, window);
            }),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "failed to open an equalizer's window");
            }
        }
    });
}
