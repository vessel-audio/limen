# AGENTS.md

- Prefer to use point-free and pure functional programming code style
- Prefer to use `match` instead of `if else`
- When using format! and you can inline variables into {}, always do that.
- Avoid bool or ambiguous Option parameters that force callers to write hard-to-read code such as `foo(false)` or `bar(None)`. Prefer enums, named methods, newtypes, or other idiomatic Rust API shapes when they keep the callsite self-documenting.
- When possible, make match statements exhaustive and avoid wildcard arms.
- Newly added traits should include doc comments that explain their role and how implementations are expected to use them.
- Discourage both `#[async_trait]` and `#[allow(async_fn_in_trait)]` in Rust traits.
  - Prefer native RPITIT trait methods with explicit Send bounds on the returned future.
  - Preferred trait shape: `fn foo(&self, ...) -> impl std::future::Future<Output = T> + Send`;
  - Implementations may still use `async fn foo(&self, ...) -> T` when they satisfy that contract.
  - Do not use `#[allow(async_fn_in_trait)]` as a shortcut around spelling the future contract explicitly.

- When writing tests, prefer comparing the equality of entire objects over fields one by one.
- Do not add tests for values that are statically defined.
- Do not add negative tests for logic that was removed.
- Do not add general product or user-facing documentation to the docs/ folder.
- Prefer private modules and explicitly exported public crate API.
- Do not create small helper methods that are referenced only once.
- For tracing async work, instrument the function or method definition with
  `#[tracing::instrument(...)]` instead of attaching spans to futures with
  `.instrument(...)` at call sites. Before adding instrumentation, check whether the callee—or
  the implementation method it immediately delegates to—is already instrumented.
- Avoid large modules:
  - Prefer adding new modules instead of growing existing ones.
  - Target Rust modules under 500 LoC, excluding tests.
  - If a file exceeds roughly 800 LoC, add new functionality in a new module instead of extending
    the existing file unless there is a strong documented reason not to.
  - This rule applies especially to high-touch files that already attract unrelated changes.
  - When extracting code from a large module, move the related tests and module/type docs toward
    the new implementation so the invariants stay close to the code that owns them.

## UI Style

@DESIGN.md

### GUI components

Build `limen-gui` controls from gpui-kit's components themed by `limen-gui/src/palette.rs`. Don't
hand-roll a control the kit already has, and don't restyle one at a single call site.

- Colors come from `cx.theme()`, never hex in a view. `palette.rs` maps DESIGN.md onto the kit:
  `background` and `popover` = canvas, `muted` = surface-soft, `accent` = surface-card (also the
  hovered or highlighted row), `border` and `input` = hairline, `primary` = coral. Add a missing
  mapping there.
- On a `muted` surface, such as the routing diagram, draw a box as canvas (`background`) plus a
  1px `border`, never `accent`: in dark mode `accent` equals `muted`, so an `accent` box vanishes.
- Buttons: `.primary()` for a section's one main action. The default variant for a standalone
  control: its fill is opaque. `.ghost()` for icon actions on a card (the wrench, `×`). Avoid `.outline()`
  over wires or edges, because its fill is translucent in dark mode. A circular icon button is the
  default variant, 36px square, `rounded(px(18.))` (`add_button` in `routing/picker.rs`).
- On/off state that should be visible at a glance: a kit `Switch` (`.xsmall()` on a card), always
  shown rather than revealed on hover (the plugin switch in `routing/card.rs`).
- Make every control's owner obvious. Box what belongs together, as the routing diagram draws each
  parallel branch as a bordered strip that holds its steps and ends in its own volume
  (`routing/group.rs`). A control floating on its own is unclear.
- Content wider than its card scrolls sideways with a kit `Scrollbar` laid over it, as the routing
  diagram does (`routing/diagram.rs`). Give the scroll area a flex layout and a `flex_shrink_0`
  child, or GPUI sees no overflow and clips it.
- Menu of actions behind a button (the routing cards' wrench): `Button::dropdown_menu` with `PopupMenuItem`s,
  `.checked()` for switches, `separator()` between sections. Leave out actions that don't apply
  rather than disabling them (`routing/menu.rs`).
- Searchable pick list anchored to a button: a controlled `Popover` (`.p_0()`, a width,
  `track_focus` on the state) around a `Command` with `.bordered(false)`. Put actions that must
  survive filtering in `.footer(...)` (`routing/picker.rs`). A form field that picks a value is a
  `Select` (`settings.rs`).
- `Popover`'s own style calls (`.w`, `.p_0`, `.bg`, `.rounded_*`) style the floating panel, not
  the trigger. Style the trigger element itself.
- Page titles use `crate::pages::title`. Settings rows and cards use `card` and `setting` in
  `settings.rs`.
- UI tests can't see the rows of kit menus and lists. Give a row's content an id with
  `.test_support().accessibility_id(id)`, as `routing/menu.rs` and `routing/picker.rs` do, or
  drive a `Select` by keyboard (`choose` in `ui_tests/model_support.rs`).
