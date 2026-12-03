//! Root GPUI view and connection/status presentation.

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::component::{ActiveTheme, StyledExt, Theme, ThemeMode, button::ButtonVariants};
use gpui_kit::*;
use std::time::Instant;
use tokio::sync::mpsc;

use limen_core::{Backend, DictationState, ModelRole, Paths};

use crate::a11y;
use crate::bridge::{BridgeCommand, BridgeEvent};
use crate::model::{Action, GuiState, Msg, Toast};
use crate::pages::{self, ModelForms};
use crate::recorder::RecorderState;
use crate::settings::{
    Accent, AppearancePreference, FontChoice, FontScale, LanguagePreference, LightweightMode,
    NetworkForm, PluginsForm, SettingsPage,
};
use crate::smooth_scroll::SmoothScroll;
use gpui_kit::component::command::CommandState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{SelectEvent, SelectState};

/// Recording levels kept for the live waveform.
pub const LEVEL_BARS: usize = 64;

/// Root application state owned by the GPUI thread.
pub struct AppView {
    pub model: GuiState,
    pub commands: mpsc::Sender<BridgeCommand>,
    /// Where the bands an equalizer is dragged to go, for a running take.
    pub retunes: crate::bridge::Retunes,
    pub paths: Paths,
    pub page: Page,
    pub selected_backend: Backend,
    pub backend_selected: bool,
    pub recorder: RecorderState,
    pub recorder_focus: FocusHandle,
    pub toggle_input: Entity<InputState>,
    pub hold_input: Entity<InputState>,
    pub toggle_touched: bool,
    pub hold_touched: bool,
    pub toggle_focused: bool,
    pub hold_focused: bool,
    pub models: ModelForms,
    pub network: NetworkForm,
    /// The Plugins settings page, and the plugin library the routing page
    /// adds from.
    pub plugins: PluginsForm,
    _subscriptions: Vec<Subscription>,
    pub sidebar_mode: crate::sidebar::SidebarMode,
    /// The expanded sidebar's width, as its edge was last dragged.
    pub sidebar_width: Pixels,
    /// The last press on the sidebar's edge, and the drag from it.
    pub sidebar_press: Option<crate::sidebar::EdgePress>,
    pub appearance: AppearancePreference,
    pub language: LanguagePreference,
    pub font_scale: FontScale,
    pub accent: Accent,
    /// The colour last committed in the custom accent panel, shown as a
    /// swatch beside the presets.
    pub custom_accent: Option<Hsla>,
    /// The custom accent panel's state.
    pub accent_picker: Entity<gpui_kit::component::color_picker::ColorPickerState>,
    pub font_family: SharedString,
    pub font_select: Entity<SelectState<SearchableVec<FontChoice>>>,
    pub lightweight: LightweightMode,
    pub confirm_clear: bool,
    pub confirm_shutdown: Option<ShutdownAction>,
    pub toast: Option<(String, Instant)>,
    pub offer_terminate: bool,
    pub level_history: Vec<f32>,
    pub silent_since: Option<Instant>,
    pub shortcut_report: Option<Result<limen_core::Report, crate::bridge::ShortcutFailure>>,
    pub settings_scroll: SmoothScroll,
    pub shortcuts_scroll: SmoothScroll,
    /// The dictation page's list of takes.
    pub takes_scroll: SmoothScroll,
    /// The Providers and Usage pages, each scrolled on its own.
    pub providers_scroll: SmoothScroll,
    pub usage_scroll: SmoothScroll,
    pub network_scroll: SmoothScroll,
    pub plugins_scroll: SmoothScroll,
    /// The list of plugins on the Plugins page, scrolled inside its box.
    pub plugins_list_scroll: SmoothScroll,
    pub routing_scroll: SmoothScroll,
    /// How far the routing diagram is scrolled sideways.
    pub routing_diagram: ScrollHandle,
    /// The Audio routing page's rack and what it is waiting for.
    pub routing: crate::routing::RoutingState,
    /// The routing page's picker of plugins to add: its search and the
    /// item it has highlighted.
    pub routing_picker: Entity<CommandState>,
    /// The sliders of the routing's gains and branch volumes.
    pub routing_levels: crate::routing::Levels,
    /// Where the equalizers are edited: their windows, and the panel.
    pub routing_editors: crate::routing::Editors,
    /// What the equalizers of a running take hear, as their editors show it.
    pub routing_analyzers: crate::routing::Analyzers,
    /// The routing page's text fields: a step's name, and a preset's.
    pub routing_inputs: crate::routing::Inputs,
    /// The test recording being played, if any.
    pub playing: Option<crate::routing::Playing>,
    pub usage: crate::pages::UsageState,
    /// The newest transcript on the dictation page, and its reveal.
    pub transcript: crate::pages::TranscriptState,
    /// The failed request whose full error is shown.
    pub expanded_request: Option<crate::pages::RequestKey>,
}

/// Top-level navigation pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dictation,
    Shortcuts,
    /// Routing the microphone through plugins, under Workspace in the
    /// sidebar.
    Routing,
    /// The ASR and polishing providers, under Models in the sidebar.
    Providers,
    /// What the providers served, under Models in the sidebar.
    Usage,
    Settings(SettingsPage),
}

/// Daemon-stop actions that require an explicit confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownAction {
    Stop,
    Terminate,
}

impl AppView {
    pub fn new(
        paths: Paths,
        commands: mpsc::Sender<BridgeCommand>,
        retunes: crate::bridge::Retunes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // macOS draws its traffic-light buttons over the title bar's top-left;
        // centre them on our 48px bar so the reserved space below lines up.
        // GPUI only has this method on macOS.
        #[cfg(target_os = "macos")]
        window.set_traffic_light_position(point(px(20.0), px(18.0)));
        let toggle_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Super+Z")
                .default_value("Super+Z")
        });
        let hold_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Super+X")
                .default_value("Super+X")
        });
        let (models, model_subscriptions) = ModelForms::new(window, cx);
        let (network, network_subscriptions) = NetworkForm::new(window, cx);
        let (plugins, plugins_subscriptions) = PluginsForm::new(window, cx);
        let (routing_inputs, routing_subscriptions) = crate::routing::Inputs::new(window, cx);
        let routing_picker = cx.new(|cx| CommandState::new(window, cx));
        let font_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(FontChoice::all(cx)),
                Some(gpui_kit::component::IndexPath::new(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        let (accent_picker, accent_subscription) = crate::settings::custom_picker(window, cx);
        let subscriptions = vec![
            accent_subscription,
            cx.subscribe_in(&toggle_input, window, |this, _, event, _, _| match event {
                InputEvent::Change => this.toggle_touched = true,
                InputEvent::Focus => this.toggle_focused = true,
                InputEvent::Blur => this.toggle_focused = false,
                _ => {}
            }),
            cx.subscribe_in(
                &font_select,
                window,
                |this, _, event: &SelectEvent<SearchableVec<FontChoice>>, _, cx| match event {
                    SelectEvent::Confirm(Some(family)) => {
                        this.font_family = family.clone();
                        this.apply_typography(cx);
                    }
                    SelectEvent::Confirm(None) => {}
                },
            ),
            cx.subscribe_in(&hold_input, window, |this, _, event, _, _| match event {
                InputEvent::Change => this.hold_touched = true,
                InputEvent::Focus => this.hold_focused = true,
                InputEvent::Blur => this.hold_focused = false,
                _ => {}
            }),
        ];
        Self {
            model: GuiState::default(),
            commands,
            retunes,
            paths,
            page: Page::Dictation,
            // The platform default until the daemon's snapshot says otherwise.
            #[cfg(target_os = "linux")]
            selected_backend: Backend::Portal,
            #[cfg(target_os = "macos")]
            selected_backend: Backend::Carbon,
            backend_selected: false,
            recorder: RecorderState::Idle { current: None },
            recorder_focus: cx.focus_handle(),
            toggle_input,
            hold_input,
            toggle_touched: false,
            hold_touched: false,
            toggle_focused: false,
            hold_focused: false,
            models,
            network,
            plugins,
            _subscriptions: subscriptions
                .into_iter()
                .chain(model_subscriptions)
                .chain(network_subscriptions)
                .chain(plugins_subscriptions)
                .chain(routing_subscriptions)
                .collect(),
            sidebar_mode: crate::sidebar::SidebarMode::Expanded,
            sidebar_width: crate::sidebar::DEFAULT_WIDTH,
            sidebar_press: None,
            appearance: AppearancePreference::System,
            language: LanguagePreference::System,
            font_scale: FontScale::DEFAULT,
            accent: Accent::DEFAULT,
            custom_accent: None,
            accent_picker,
            font_family: FontChoice::SYSTEM_FAMILY.into(),
            font_select,
            lightweight: LightweightMode::Off,
            confirm_clear: false,
            confirm_shutdown: None,
            toast: None,
            offer_terminate: false,
            level_history: Vec::new(),
            silent_since: None,
            shortcut_report: None,
            expanded_request: None,
            settings_scroll: SmoothScroll::default(),
            providers_scroll: SmoothScroll::default(),
            usage_scroll: SmoothScroll::default(),
            network_scroll: SmoothScroll::default(),
            plugins_scroll: SmoothScroll::default(),
            plugins_list_scroll: SmoothScroll::default(),
            routing_scroll: SmoothScroll::default(),
            routing_diagram: ScrollHandle::new(),
            routing: crate::routing::RoutingState::default(),
            routing_picker,
            routing_levels: crate::routing::Levels::default(),
            routing_editors: crate::routing::Editors::default(),
            routing_analyzers: crate::routing::Analyzers::default(),
            routing_inputs,
            playing: None,
            usage: crate::pages::UsageState::default(),
            transcript: crate::pages::TranscriptState::default(),
            shortcuts_scroll: SmoothScroll::default(),
            takes_scroll: SmoothScroll::default(),
        }
    }

    pub(crate) fn apply_appearance(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.appearance {
            AppearancePreference::System => Theme::sync_system_appearance(Some(window), cx),
            AppearancePreference::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            AppearancePreference::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        crate::palette::apply(self.accent, cx);
        self.apply_typography(cx);
    }

    /// Re-apply font choices, which a theme reload may reset.
    pub(crate) fn apply_typography(&self, cx: &mut App) {
        let (family, size) = (self.font_family.clone(), self.font_scale.font_size());
        Theme::update(cx, |theme| {
            theme.font_family = family;
            theme.font_size = size;
        });
    }

    /// Apply one bridge event and carry out the side effects it asks for.
    pub(crate) fn receive(&mut self, event: BridgeEvent, cx: &mut Context<Self>) {
        for action in self.apply_bridge_event(event) {
            match action {
                Action::CopyToClipboard(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                Action::Reconnect => {}
                Action::Toast(toast) => self.show_toast(toast),
            }
        }
        cx.notify();
    }

    /// Apply one bridge event and return GUI-only side effects.
    pub fn apply_bridge_event(&mut self, event: BridgeEvent) -> Vec<Action> {
        let level_event = matches!(event, BridgeEvent::Msg(Msg::Level(_)));
        if matches!(event, BridgeEvent::Msg(Msg::DaemonReplaced)) {
            self.toggle_touched = false;
            self.hold_touched = false;
            self.models.reset();
            self.backend_selected = false;
        }
        if let BridgeEvent::Msg(Msg::Snapshot(snapshot)) = &event
            && !self.backend_selected
        {
            self.selected_backend = snapshot.shortcut.backend;
        }
        let actions = self.apply_event(event);
        self.update_level_tracking(level_event);
        self.routing_analyzers
            .follow(&self.model.spectra, Instant::now());
        actions
    }

    fn apply_event(&mut self, event: BridgeEvent) -> Vec<Action> {
        match event {
            BridgeEvent::Msg(msg) => {
                let (next, actions) = std::mem::take(&mut self.model).apply(msg);
                self.model = next;
                actions
            }
            BridgeEvent::OfferTerminate => {
                self.offer_terminate = true;
                Vec::new()
            }
            BridgeEvent::ShortcutReport(report) => {
                self.shortcut_report = Some(report);
                Vec::new()
            }
            BridgeEvent::ProviderLoaded { role, id, result } => {
                self.models.loaded(role, id, result);
                Vec::new()
            }
            BridgeEvent::ProviderSaved { role, id, result } => self.models.saved(role, id, result),
            BridgeEvent::Models {
                role,
                request,
                models,
            } => {
                self.models.listed(role, request, models);
                Vec::new()
            }
            BridgeEvent::ModelChecked { role, id, result } => self.models.checked(role, id, result),
            BridgeEvent::SignedIn {
                subscription,
                signed_in,
            } => {
                self.models.signed_in(subscription, signed_in);
                Vec::new()
            }
            BridgeEvent::UsageRead(ledger) => {
                self.usage.read(ledger);
                Vec::new()
            }
            BridgeEvent::Balances(balances) => {
                self.usage.balances(balances);
                Vec::new()
            }
            BridgeEvent::SignInStep { id, step } => {
                self.models.sign_in_step(id, step);
                Vec::new()
            }
            BridgeEvent::SignInEnded { id, result } => {
                self.models.sign_in_ended(id, result);
                Vec::new()
            }
            BridgeEvent::NetworkLoaded { id, result } => {
                self.network.loaded(id, result);
                Vec::new()
            }
            BridgeEvent::NetworkSaved { id, result } => self.network.saved(id, result),
            BridgeEvent::AudioGraph { id, result } => {
                // What was edited while that request was out goes now.
                let next = self.routing.graph_reply(id, result);
                self.send_audio(next);
                Vec::new()
            }
            BridgeEvent::AudioLibrary { id, result } => {
                // A folder added is scanned as soon as it is saved.
                let next = self.plugins.library.replied(id, result);
                self.send_audio(next);
                Vec::new()
            }
            BridgeEvent::AudioPresets { id, result } => {
                crate::routing::presets_answered(self, id, result);
                Vec::new()
            }
            BridgeEvent::AudioEditor { result } => {
                self.routing.editor_opened(result);
                Vec::new()
            }
            BridgeEvent::AudioTest { id, result } => {
                self.routing.tested(id, result);
                Vec::new()
            }
            BridgeEvent::Toast(_) => Vec::new(),
        }
    }

    fn update_level_tracking(&mut self, level_event: bool) {
        let recording = self.model.snapshot.as_ref().is_some_and(|snapshot| {
            matches!(
                snapshot.state.dictation.state,
                DictationState::Recording { .. }
            )
        });
        if !recording {
            self.model.level = limen_core::Level::SILENCE;
            self.level_history.clear();
            self.silent_since = None;
            return;
        }
        if level_event {
            self.level_history.push(self.model.level.rms);
            if self.level_history.len() > LEVEL_BARS {
                self.level_history.remove(0);
            }
        }
        if self.model.level.dbfs < -50.0 {
            self.silent_since.get_or_insert_with(Instant::now);
        } else {
            self.silent_since = None;
        }
    }

    /// Whether silence has stayed below the hint threshold for three seconds.
    pub fn no_sound_detected(&self) -> bool {
        self.silent_since
            .is_some_and(|since| since.elapsed() >= std::time::Duration::from_secs(3))
    }
}

impl AppView {
    fn shutdown_overlay(&self, cx: &mut Context<Self>) -> Option<ObservedElement<Stateful<Div>>> {
        let action = self.confirm_shutdown?;
        let (message, command) = match action {
            ShutdownAction::Stop => (
                rust_i18n::t!("connection.stop_confirm").to_string(),
                BridgeCommand::ShutdownDaemon,
            ),
            ShutdownAction::Terminate => (
                rust_i18n::t!("connection.terminate_confirm").to_string(),
                BridgeCommand::TerminateDaemon,
            ),
        };
        Some(
            div()
                .id("shutdown-confirmation")
                .test_support()
                .accessibility_id("shutdown-confirmation")
                .role(Role::AlertDialog)
                .aria_label(message.clone())
                .absolute()
                .inset_0()
                .v_flex()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(cx.theme().colors.background)
                .child(message)
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            a11y::button("confirm-shutdown")
                                .primary()
                                .label(rust_i18n::t!("action.confirm").to_string())
                                .on_click(cx.listener(move |this, _, _, _| {
                                    let _ = this.commands.try_send(command.clone());
                                    this.confirm_shutdown = None;
                                })),
                        )
                        .child(
                            a11y::button("cancel-shutdown")
                                .ghost()
                                .label(rust_i18n::t!("action.cancel").to_string())
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.confirm_shutdown = None;
                                })),
                        ),
                ),
        )
    }

    /// Show a GUI-owned toast for three seconds.
    pub fn show_toast(&mut self, toast: Toast) {
        let key = match toast {
            Toast::CopiedToClipboard => "toast.copied",
            Toast::ProviderApplied(ModelRole::Asr) => "toast.asr_applied",
            Toast::ProviderSaved(ModelRole::Asr) => "toast.asr_saved",
            Toast::ProviderApplied(ModelRole::Polish) => "toast.polish_applied",
            Toast::ProviderSaved(ModelRole::Polish) => "toast.polish_saved",
            Toast::ModelWorks(ModelRole::Asr) => "toast.asr_model_works",
            Toast::ModelWorks(ModelRole::Polish) => "toast.polish_model_works",
            Toast::NetworkApplied => "toast.network_applied",
            Toast::NetworkSaved => "toast.network_saved",
        };
        self.toast = Some((rust_i18n::t!(key).to_string(), Instant::now()));
    }

    fn toast_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (message, at) = self.toast.as_ref()?;
        if at.elapsed() >= std::time::Duration::from_secs(3) {
            return None;
        }
        Some(
            div()
                .absolute()
                .bottom_16()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    a11y::status("toast", message.clone())
                        .relative()
                        .rounded_full()
                        .bg(cx.theme().foreground)
                        .text_color(cx.theme().background)
                        .text_sm()
                        .px_4()
                        .py_2()
                        .shadow_md()
                        .child(message.clone())
                        .with_animation(
                            SharedString::from(format!("toast-{at:?}")),
                            crate::motion::enter(),
                            |toast, t| toast.opacity(t).top(px(8. * (1. - t))),
                        ),
                ),
        )
    }

    pub(crate) fn snapshot_config(&self) -> Option<limen_core::ConfigSummary> {
        self.model
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.state.config.clone())
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.appearance, AppearancePreference::System) {
            let mode = ThemeMode::from(window.appearance());
            if cx.theme().mode != mode {
                Theme::change(mode, Some(window), cx);
                crate::palette::apply(self.accent, cx);
                self.apply_typography(cx);
            }
        }
        for scroll in [
            &self.settings_scroll,
            &self.shortcuts_scroll,
            &self.takes_scroll,
            &self.providers_scroll,
            &self.usage_scroll,
            &self.network_scroll,
            &self.plugins_scroll,
            &self.plugins_list_scroll,
            &self.routing_scroll,
        ] {
            scroll.step(window);
        }
        pages::follow_models(self, window, cx);
        pages::follow_usage(self);
        pages::follow_transcript(self, cx);
        crate::settings::follow_network(self, window, cx);
        crate::settings::follow_plugins(self);
        crate::routing::follow(self, window, cx);
        let page = match self.page {
            Page::Dictation => div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(pages::dictation(self, window, cx)),
            Page::Shortcuts => div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(pages::shortcuts(self, cx, window)),
            Page::Routing => div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(crate::routing::page(self, cx)),
            Page::Providers => div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(pages::providers(self, window, cx)),
            Page::Usage => div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .child(pages::usage(self, window, cx)),
            Page::Settings(page) => match page {
                SettingsPage::General => div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(crate::settings::general(self, cx)),
                SettingsPage::Network => div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(crate::settings::network(self, cx)),
                SettingsPage::Plugins => div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(crate::settings::plugins_page(self, cx)),
                SettingsPage::About => div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(crate::settings::about(self, cx)),
            },
        };
        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().muted)
            .child(self.title_bar(cx))
            .child(
                div()
                    .h_flex()
                    .flex_1()
                    .min_h_0()
                    .pr_2()
                    .pb_2()
                    .child(self.sidebar(cx))
                    .child(self.sidebar_edge(cx))
                    .child(
                        div()
                            .v_flex()
                            .h_full()
                            .min_h_0()
                            .flex_1()
                            .min_w_0()
                            .rounded_xl()
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .overflow_hidden()
                            .children(self.banners(cx))
                            .child(
                                div()
                                    .relative()
                                    .v_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .child(page)
                                    .with_animation(
                                        SharedString::from(format!("page-{:?}", self.page)),
                                        crate::motion::enter(),
                                        |page, t| page.opacity(t).top(px(8. * (1. - t))),
                                    ),
                            )
                            .child(self.footer(cx)),
                    ),
            )
            .children(crate::routing::floating(self, window, cx))
            .children(self.shutdown_overlay(cx))
            .children(self.toast_overlay(cx))
            .children(self.connection_overlay(cx))
    }
}
