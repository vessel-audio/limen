//! A parallel group on the diagram, boxed as DESIGN.md boxes what belongs
//! together: a header with the grip it is dragged by, its name, which
//! selects it, and its wrench and "×"; its branches one under another, each a strip of its own
//! ending in its volume, between the bus that splits the signal into them and
//! the one that merges them again; and the "+" that adds a branch. All of
//! these are always there; only the "+" before and after the group, on its
//! wires, come with hovering, as a step's do.
//!
//! The wire into the group meets the split bus at the box's middle, and the
//! bus runs from the first branch's wire to the last one's, with a wire into
//! each branch; the merge bus mirrors it. Each branch row draws its own share
//! of both buses, so they meet its wire however tall the branch is.

use gpui_kit::accesskit::Toggled;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::*;
use plugin_graph::{Branch, ChainRef, Place, Step, StepId};

use super::card::{corner, grip, lifted, ring};
use super::diagram::{CAPTION, PLUS, STRIP, reveal, series, shown};
use super::drop::target;
use super::flow::{LINE, wire};
use super::level::fader;
use super::picker::add_button;
use super::setting::Level;
use crate::a11y;
use crate::app::AppView;

/// How wide a branch's slider and its level are together.
const VOLUME_WIDTH: f32 = 144.;
/// How wide the room beside the branches is for each bus, which runs down
/// its middle.
const FORK: f32 = 24.;
/// How far apart the branches are, half above and half below each.
const BETWEEN: f32 = 12.;
/// How tall the box's header and its footer are: as tall as each other, so
/// that the box's middle, where its wires enter and leave, stays between
/// the first branch's wire and the last one's.
const EDGE: f32 = 32.;

/// Which side of a group's branches a bus runs down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bus {
    /// Before them, where the signal splits into every branch.
    Split,
    /// After them, where the branches merge into one again.
    Merge,
}

/// A parallel group, as a box: its header, its branches between the split
/// and the merge, and its footer, whose "+" adds a branch and which takes a
/// dragged step as a new branch; hovered, a "+" before and after it.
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
    // Lifted while its header, which picks it up, is hovered, as a card is.
    let border = match (selected, view.routing.lifted == Some(id)) {
        (true, _) => theme.primary,
        (false, true) => lifted(cx),
        (false, false) => theme.border,
    };
    let (canvas, muted, lane, edge) = (
        theme.background,
        theme.muted_foreground,
        theme.muted,
        theme.border,
    );
    let label = rust_i18n::t!("routing.group").to_string();
    let step = Step::Parallel {
        id,
        branches: branches.to_vec(),
    };
    let select =
        move |this: &mut AppView, _: &ClickEvent, _: &mut Window, cx: &mut Context<AppView>| {
            cx.stop_propagation();
            this.routing.selection = Some(id);
            cx.notify();
        };
    // The group's name, which selects it as a card's body does.
    let name_id = SharedString::from(format!("step-{id}"));
    let name = div()
        .id(name_id.clone())
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .text_size(rems(CAPTION))
        .font_medium()
        .text_color(muted)
        .child(label.clone())
        .on_click(cx.listener(select))
        .test_support()
        .accessibility_id(name_id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(match selected {
            true => Toggled::True,
            false => Toggled::False,
        });
    // Hovered, the header lifts the box, which its grip would pick up.
    let header = div()
        .id(SharedString::from(format!("group-{id}-header")))
        .h_flex()
        .items_center()
        .gap_1()
        .h(px(EDGE))
        .px(px(6.))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            this.routing.lifted = match hovered {
                true => Some(id),
                false => this.routing.lifted.filter(|lifted| *lifted != id),
            };
            cx.notify();
        }))
        .child(grip(id, label.clone(), cx))
        .child(name)
        .child(corner(view, &step, cx));
    // Each branch is a strip of its own, as a rack's chains are: its steps
    // and, at its end, its volume, so the volume plainly belongs to it. Its
    // row holds its share of the buses on either side, which reach the rows
    // above and below it through the room between the strips.
    let count = branches.len();
    let rows = branches
        .iter()
        .enumerate()
        .map(|(branch, inner)| {
            let strip = div()
                .id(SharedString::from(format!("lane-{id}-{branch}")))
                .flex_1()
                .my(px(BETWEEN / 2.))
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
                .child(div().min_w(px(12.)).flex_1().child(wire(view, cx)))
                .child(volume(view, id, branch, cx));
            div()
                .h_flex()
                .items_stretch()
                .child(fork(view, Bus::Split, (branch, count), cx))
                .child(strip)
                .child(fork(view, Bus::Merge, (branch, count), cx))
        })
        .collect::<Vec<_>>();
    // The wire into the box, from its edge to the split at its middle, and
    // the one out of it from the merge.
    let ends = [Bus::Split, Bus::Merge].map(|bus| {
        let end = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(FORK / 2.))
            .flex()
            .items_center()
            .child(wire(view, cx));
        match bus {
            Bus::Split => end.left_0(),
            Bus::Merge => end.right_0(),
        }
    });
    let (before, after, new_branch) = (
        Place::Series { chain, index },
        Place::Series {
            chain,
            index: index + 1,
        },
        Place::NewBranch(id),
    );
    // While a step is dragged, the footer marks where it would go instead.
    let footer = target(
        div()
            .id(SharedString::from(format!("branch-{id}")))
            .h(px(EDGE))
            .mx(px(FORK))
            .rounded_sm()
            .flex()
            .items_center()
            .child(match dragging {
                true => div()
                    .h(px(2.))
                    .w_full()
                    .rounded_full()
                    .bg(muted.opacity(0.45))
                    .into_any_element(),
                false => add_button(
                    view,
                    format!("add-branch-{id}"),
                    rust_i18n::t!("routing.add_branch").to_string(),
                    new_branch,
                    cx,
                )
                .into_any_element(),
            }),
        new_branch,
        cx,
    );
    let hover = SharedString::from(format!("step-{id}-hover"));
    let show = shown(view, id, &[before, after, new_branch]);
    // On the box's edges at its middle, on the wires in and out.
    let sides = match dragging {
        true => Vec::new(),
        false => [
            ("add-before", "routing.add_before", before),
            ("add-after", "routing.add_after", after),
        ]
        .into_iter()
        .map(|(slug, key, place)| {
            let side = div().absolute().top_0().bottom_0().flex().items_center();
            let side = match place == before {
                true => side.left(px(-PLUS / 2.)),
                false => side.right(px(-PLUS / 2.)),
            };
            reveal(
                &hover,
                show,
                side.child(add_button(
                    view,
                    format!("{slug}-{id}"),
                    rust_i18n::t!(key, name = label.clone()).to_string(),
                    place,
                    cx,
                )),
            )
        })
        .collect(),
    };
    let body = div()
        .id(SharedString::from(format!("group-{id}")))
        .relative()
        .v_flex()
        .rounded_xl()
        .border_1()
        .border_color(border)
        .shadow(ring(selected, cx))
        .bg(canvas)
        .on_click(cx.listener(select))
        .child(header)
        .children(rows)
        .child(footer)
        .children(ends);
    div()
        .relative()
        .group(hover)
        .flex_shrink_0()
        .my(px(STRIP))
        .child(body)
        .children(sides)
}

/// The share of `bus` in the row of branch `index` of `count`: the bus down
/// the row's side, from its middle toward the branches above and below, and
/// the wire between the bus and the branch.
fn fork(view: &AppView, bus: Bus, (index, count): (usize, usize), cx: &App) -> Div {
    let line = cx.theme().muted_foreground.opacity(0.45);
    let rail = || {
        div()
            .absolute()
            .left(px((FORK - LINE) / 2.))
            .w(px(LINE))
            .bg(line)
    };
    let up = (index > 0).then(|| rail().top_0().h(relative(0.5)));
    let down = (index + 1 < count).then(|| rail().top(relative(0.5)).bottom_0());
    let reach = div()
        .absolute()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(wire(view, cx));
    let reach = match bus {
        Bus::Split => reach.left(px(FORK / 2.)).right_0(),
        Bus::Merge => reach.left_0().right(px(FORK / 2.)),
    };
    div()
        .relative()
        .w(px(FORK))
        .flex_shrink_0()
        .children(up)
        .children(down)
        .child(reach)
}

/// A branch's volume, a tile at the end of the branch's strip, on its wire,
/// so it reads as that branch's level: a speaker, a slider, and the level,
/// whose hairline darkens when hovered; and the "×" that removes the branch,
/// on the wire after it, which runs to the strip's end.
fn volume(view: &AppView, group: StepId, branch: usize, cx: &mut Context<AppView>) -> Div {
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
    let hovered = lifted(cx);
    let tile = div()
        .id(SharedString::from(format!("volume-tile-{group}-{branch}")))
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .gap_2()
        .h(px(28.))
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        // Hovered, its hairline darkens as a step's does.
        .hover(move |style| style.border_color(hovered))
        .bg(theme.background)
        .child(
            Icon::new(IconName::Volume2)
                .xsmall()
                .text_color(theme.muted_foreground),
        )
        .child(
            fader(
                view,
                Level::Branch(group, branch),
                rust_i18n::t!("routing.branch_volume").to_string(),
                cx,
            )
            .w(px(VOLUME_WIDTH)),
        );
    let tail = div()
        .relative()
        .w(px(28.))
        .h(px(20.))
        .flex_shrink_0()
        .h_flex()
        .items_center()
        .child(wire(view, cx))
        .child(div().absolute().top_0().left(px(4.)).child(cross));
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .child(tile)
        .child(tail)
}
