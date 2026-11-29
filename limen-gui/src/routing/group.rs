//! A parallel group on the diagram: its branches one under another between
//! two brackets, each a strip of its own ending in its volume, and, hovered, the "+" before and
//! after it and under it and the wrench and "×" in its corner.

use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt, button::ButtonVariants};
use gpui_kit::*;
use plugin_graph::{Branch, ChainRef, Place, Step, StepId};

use super::card::corner;
use super::diagram::{BRACKET, CAPTION, PLUS, STRIP, reveal, series, shown, wire};
use super::drop::{Preview, target};
use super::picker::add_button;
use super::state::Dragged;
use crate::a11y;
use crate::app::AppView;

/// A parallel group: a bracket, which selects and drags the whole group,
/// its branches one under another, each a strip ending in its volume, and the strip
/// under them that adds a branch; hovered, a "+" before and after it and
/// under it, and its corner.
pub(super) fn group(
    view: &AppView,
    id: StepId,
    branches: &[Branch],
    (chain, index): (ChainRef, usize),
    dragging: bool,
    cx: &mut Context<AppView>,
) -> Div {
    let theme = cx.theme();
    let selected = view.routing.selection == Some(id);
    let color = match selected {
        true => theme.primary,
        false => theme.muted_foreground.opacity(0.45),
    };
    let label = rust_i18n::t!("routing.group").to_string();
    let handle_id = SharedString::from(format!("step-{id}"));
    let handle = div()
        .id(handle_id.clone())
        .w(px(BRACKET))
        .flex_shrink_0()
        .border_l_2()
        .border_t_2()
        .border_b_2()
        .rounded_l_lg()
        .border_color(color)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.routing.selection = Some(id);
            cx.notify();
        }))
        .on_drag(Dragged(id), {
            let label = label.clone();
            move |_, _, _, cx| cx.new(|_| Preview(label.clone()))
        })
        .test_support()
        .accessibility_id(handle_id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(match selected {
            true => Toggled::True,
            false => Toggled::False,
        });
    // Each branch is a strip of its own, as a rack's chains are: its steps
    // and, at its end, its volume, so the volume plainly belongs to it.
    let (lane, edge) = (theme.background.opacity(0.5), theme.border);
    let rows = branches
        .iter()
        .enumerate()
        .map(|(branch, inner)| {
            let hover = SharedString::from(format!("branch-{id}-{branch}-hover"));
            div()
                .id(SharedString::from(format!("lane-{id}-{branch}")))
                .group(hover.clone())
                .h_flex()
                .items_center()
                .rounded_xl()
                .border_1()
                .border_color(edge)
                .bg(lane)
                .child(series(
                    view,
                    &inner.steps,
                    ChainRef::Branch { group: id, branch },
                    dragging,
                    cx,
                ))
                .child(div().min_w(px(12.)).flex_1().child(wire(cx)))
                .child(volume(&hover, id, branch, inner.volume_db, cx))
        })
        .collect::<Vec<_>>();
    let add = target(
        div()
            .id(SharedString::from(format!("branch-{id}")))
            .h(px(STRIP))
            .w_full()
            .rounded_sm()
            .flex()
            .items_center()
            .children(match dragging {
                true => Some(
                    div()
                        .h(px(2.))
                        .w_full()
                        .rounded_full()
                        .bg(cx.theme().muted_foreground.opacity(0.45)),
                ),
                false => None,
            }),
        Place::NewBranch(id),
        cx,
    );
    let (before, after, branch) = (
        Place::Series { chain, index },
        Place::Series {
            chain,
            index: index + 1,
        },
        Place::NewBranch(id),
    );
    let hover = SharedString::from(format!("step-{id}-hover"));
    let show = shown(view, id, &[before, after, branch]);
    let step = Step::Parallel {
        id,
        branches: branches.to_vec(),
    };
    let controls = match dragging {
        true => Vec::new(),
        false => vec![
            div()
                .absolute()
                .left(px(-PLUS / 2.))
                .top(px(-PLUS / 2.))
                .child(add_button(
                    view,
                    format!("add-before-{id}"),
                    rust_i18n::t!("routing.add_before", name = label.clone()).to_string(),
                    before,
                    cx,
                )),
            div()
                .absolute()
                .right(px(-PLUS / 2.))
                .top(px(-PLUS / 2.))
                .child(add_button(
                    view,
                    format!("add-after-{id}"),
                    rust_i18n::t!("routing.add_after", name = label.clone()).to_string(),
                    after,
                    cx,
                )),
            div()
                .absolute()
                .left(px(BRACKET + 12.))
                .bottom(px(-PLUS / 2.))
                .child(add_button(
                    view,
                    format!("add-branch-{id}"),
                    rust_i18n::t!("routing.add_branch").to_string(),
                    branch,
                    cx,
                )),
            div()
                .absolute()
                .right(px(BRACKET + PLUS / 2. + 8.))
                .top(px(-14.))
                .child(corner(view, &step, cx)),
        ]
        .into_iter()
        .map(|control| reveal(&hover, show, control))
        .collect(),
    };
    div()
        .relative()
        .group(hover)
        .h_flex()
        .items_stretch()
        .flex_shrink_0()
        .my(px(STRIP))
        .child(handle)
        .child(div().v_flex().gap_3().py_2().children(rows).child(add))
        .child(
            div()
                .w(px(BRACKET))
                .flex_shrink_0()
                .border_r_2()
                .border_t_2()
                .border_b_2()
                .rounded_r_lg()
                .border_color(color),
        )
        .children(controls)
}

/// A branch's volume, a stepper tile at the end of the branch's strip, on
/// its wire, so it reads as that branch's level:
/// a speaker, a "−", the level, and a "+". Hovered, the "×" that removes the
/// branch comes in on the wire after it, which runs to the strip's end.
fn volume(
    hover: &SharedString,
    group: StepId,
    branch: usize,
    db: f32,
    cx: &mut Context<AppView>,
) -> Div {
    let nudge = move |direction: &str, icon: IconName, step: f32, cx: &mut Context<AppView>| {
        let label = format!("{} {step:+.0} dB", rust_i18n::t!("routing.branch_volume"));
        a11y::button(format!("volume-{direction}-{group}-{branch}"))
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(label.clone())
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let request = this.routing.nudge_volume(group, branch, step);
                this.send_audio(request);
                cx.notify();
            }))
    };
    let (down, up) = (
        nudge("down", IconName::Minus, -1., cx),
        nudge("up", IconName::Plus, 1., cx),
    );
    let remove = rust_i18n::t!("routing.remove_branch").to_string();
    let cross = a11y::button(format!("remove-branch-{group}-{branch}"))
        .xsmall()
        .rounded(px(10.))
        .icon(IconName::Close)
        .tooltip(remove.clone())
        .accessibility_label(remove)
        .on_click(cx.listener(move |this, _, _, cx| {
            let request = this.routing.remove_branch(group, branch);
            this.send_audio(request);
            cx.notify();
        }));
    let theme = cx.theme();
    let level = format!("{db:+.0} dB");
    let id = SharedString::from(format!("volume-{group}-{branch}"));
    let stepper = div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .gap_0p5()
        .h(px(28.))
        .pl_2()
        .pr_0p5()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            Icon::new(IconName::Volume2)
                .xsmall()
                .text_color(theme.muted_foreground),
        )
        .child(down)
        .child(
            div()
                .id(id.clone())
                .test_support()
                .accessibility_id(id)
                .role(Role::Label)
                .aria_label(level.clone())
                .min_w(px(40.))
                .flex()
                .justify_center()
                .text_size(rems(CAPTION))
                .font_medium()
                .text_color(theme.foreground)
                .child(level),
        )
        .child(up);
    let tail = div()
        .relative()
        .w(px(28.))
        .h(px(20.))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .child(wire(cx))
        .child(reveal(
            hover,
            false,
            div().absolute().top_0().left(px(4.)).child(cross),
        ));
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .child(stepper)
        .child(tail)
}
