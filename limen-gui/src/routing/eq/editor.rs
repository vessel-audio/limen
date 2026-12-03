//! What an equalizer's window and panel hold: its presets along the top; its
//! curve with a point for each band, as large as there is room for; and
//! under it the picked band, its number among the others, its shape, its
//! switch, and its frequency, gain (for a band that has one), and Q.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, StyledExt};
use gpui_kit::*;
use parametric_eq::{Band, Shape};
use plugin_graph::{Step, StepId};

use super::analyzer::analyzer;
use super::curve::{Power, editor_curve, shown_bands};
use super::presets::toolbar;
use crate::a11y;
use crate::app::AppView;
use crate::routing::diagram::CAPTION;
use crate::routing::level::fader;
use crate::routing::setting::{Level, Param};

/// Every shape a band can take, from the lowest frequencies to the highest,
/// with what it is called in element ids.
const SHAPES: [(Shape, &str); 6] = [
    (Shape::LowCut, "low-cut"),
    (Shape::LowShelf, "low-shelf"),
    (Shape::Bell, "bell"),
    (Shape::Notch, "notch"),
    (Shape::HighShelf, "high-shelf"),
    (Shape::HighCut, "high-cut"),
];

/// What a shape is called.
fn named(shape: Shape) -> String {
    match shape {
        Shape::LowCut => rust_i18n::t!("routing.low_cut"),
        Shape::LowShelf => rust_i18n::t!("routing.low_shelf"),
        Shape::Bell => rust_i18n::t!("routing.bell"),
        Shape::Notch => rust_i18n::t!("routing.notch"),
        Shape::HighShelf => rust_i18n::t!("routing.high_shelf"),
        Shape::HighCut => rust_i18n::t!("routing.high_cut"),
    }
    .to_string()
}

/// The editor of the equalizer `id`, while the rack holds it, with `naming`
/// the field a preset is named in, of the window it is drawn in.
pub(super) fn editor(
    view: &AppView,
    id: StepId,
    naming: &Entity<InputState>,
    cx: &mut Context<AppView>,
) -> Option<Div> {
    let saved = view.routing.bands(id)?.to_vec();
    let bands = shown_bands(view, id, &saved, cx);
    let picked = view.routing.band_of(id).min(bands.len().saturating_sub(1));
    // Switched off, it makes of what it hears nothing but that.
    let (power, applied) = match view.routing.rack.as_ref().and_then(|rack| rack.step(id)) {
        Some(Step::Eq { enabled: false, .. }) => (Power::Off, Vec::new()),
        Some(
            Step::Eq { enabled: true, .. }
            | Step::Plugin { .. }
            | Step::Gain { .. }
            | Step::Parallel { .. },
        )
        | None => (Power::On, bands.clone()),
    };
    let spectrum = analyzer(view, id, &applied, cx);
    let curve = editor_curve(id, &bands, picked, power, spectrum, cx);
    let band = bands
        .get(picked)
        .map(|band| controls(view, id, (picked, bands.len()), band, cx));
    Some(
        div()
            .flex_1()
            .min_h_0()
            .v_flex()
            .gap_4()
            .child(toolbar(view, id, naming, cx))
            .child(curve)
            .children(band),
    )
}

/// The controls of band `picked` of `count`: which band it is, its shape,
/// its switch, and its sliders.
fn controls(
    view: &AppView,
    id: StepId,
    (picked, count): (usize, usize),
    band: &Band,
    cx: &mut Context<AppView>,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let pickers = (0..count)
        .map(|index| {
            a11y::button(format!("eq-{id}-band-{index}"))
                .outline()
                .small()
                .label(format!("{}", index + 1))
                .accessibility_label(rust_i18n::t!("routing.band", number = index + 1).to_string())
                .selected(index == picked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.routing.pick_band(id, index);
                    cx.notify();
                }))
        })
        .collect::<Vec<_>>();
    let current = band.shape;
    let acting = cx.entity().downgrade();
    let shape = a11y::button(format!("eq-{id}-shape"))
        .outline()
        .small()
        .label(named(current))
        .dropdown_caret(true)
        .accessibility_label(rust_i18n::t!("routing.shape", shape = named(current)).to_string())
        .dropdown_menu(move |menu, _, _| {
            SHAPES
                .iter()
                .fold(menu.min_w(px(160.)), |menu, (shape, slug)| {
                    let (shape, key, label, acting) = (
                        *shape,
                        SharedString::from(format!("eq-{id}-shape-{slug}")),
                        SharedString::from(named(*shape)),
                        acting.clone(),
                    );
                    menu.item(
                        // The kit's row, around a label the tests and assistive
                        // technology can find by the shape's id.
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .id(key.clone())
                                .test_support()
                                .accessibility_id(key.clone())
                                .role(Role::Label)
                                .aria_label(label.clone())
                                .child(label.clone())
                        })
                        .checked(shape == current)
                        .on_click(move |_, _, cx| {
                            _ = acting.update(cx, |this, cx| {
                                let request = this.routing.set_shape(id, picked, shape);
                                this.send_audio(request);
                                cx.notify();
                            });
                        }),
                    )
                })
        });
    let words = rust_i18n::t!("routing.band_on").to_string();
    let switch = Switch::new(SharedString::from(format!("eq-{id}-band-{picked}-on")))
        .small()
        .checked(band.enabled)
        .tooltip(words.clone())
        .accessibility_label(words)
        .on_click(cx.listener(move |this, _: &bool, _, cx| {
            let request = this.routing.toggle_band(id, picked);
            this.send_audio(request);
            cx.notify();
        }));
    // A cut or a notch only takes out, so it has no gain to set.
    let sliders = [
        (Param::Frequency, "routing.frequency"),
        (Param::Gain, "routing.band_gain"),
        (Param::Q, "routing.q"),
    ]
    .into_iter()
    .filter(|(param, _)| match param {
        Param::Gain => band.shape.has_gain(),
        Param::Frequency | Param::Q => true,
    })
    .map(|(param, key)| {
        let label = rust_i18n::t!(key).to_string();
        div()
            .flex_1()
            .min_w_0()
            .v_flex()
            .gap_1()
            .child(
                div()
                    .text_size(rems(CAPTION))
                    .font_medium()
                    .text_color(muted)
                    .child(label.clone()),
            )
            .child(fader(view, Level::Band(id, picked, param), label, cx))
    })
    .collect::<Vec<_>>();
    div()
        .v_flex()
        .gap_4()
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(div().h_flex().gap_1().children(pickers))
                .child(shape)
                .child(switch),
        )
        .child(div().h_flex().gap_6().children(sliders))
}
