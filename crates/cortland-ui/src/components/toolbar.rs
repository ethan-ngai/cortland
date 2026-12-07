use crate::{
    app::{CortlandApp, StageView},
    assets::CortlandIcon,
    components::{
        glass::SpringIconButton,
        liquid_glass::{GlassKind, LiquidGlass},
    },
};
use gpui_kit::{base::Placement, *};

#[cfg(target_os = "macos")]
use crate::theme::{TRAFFIC_LIGHT_CLEAR_GAP, TRAFFIC_LIGHT_CLEAR_RIGHT};

pub fn render_toolbar(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let can_go_back = app.can_go_back();
    let stage = app.stage_view();
    let browse = stage.is_browse();
    let metrics = app.viewport_metrics(window);
    #[cfg(target_os = "macos")]
    let navigation_offset = (TRAFFIC_LIGHT_CLEAR_RIGHT + TRAFFIC_LIGHT_CLEAR_GAP
        - px(metrics.sidebar_w)
        - rems(1.0).to_pixels(window.rem_size()))
    .max(Pixels::ZERO);
    #[cfg(not(target_os = "macos"))]
    let navigation_offset = Pixels::ZERO;

    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .px_4()
        .pt_4()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div().ml(navigation_offset).flex_none().child(
                LiquidGlass::new("navigation-controls", GlassKind::Pill, theme)
                    .glass_size(68., 34.)
                    .backdrop(backdrop.clone(), backdrop_id)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_around()
                    .child(
                        SpringIconButton::new(
                            "sidebar-toggle",
                            CortlandIcon::Sidebar,
                            28.,
                            16.,
                            !app.sidebar_expanded(),
                            theme.text_primary,
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)),
                        )
                        .tooltip(
                            if app.sidebar_expanded() {
                                "Hide sidebar"
                            } else {
                                "Show sidebar"
                            },
                            theme,
                            Placement::Bottom,
                        ),
                    )
                    .child(
                        SpringIconButton::new(
                            "toolbar-back",
                            CortlandIcon::ChevronLeft,
                            28.,
                            16.,
                            false,
                            if can_go_back {
                                theme.text_primary
                            } else {
                                theme.text_muted.opacity(0.5)
                            },
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, window, cx| this.navigate_back(window, cx)),
                        )
                        .tooltip("Back", theme, Placement::Bottom)
                        .disabled(!can_go_back),
                    ),
            ),
        )
        .child(
            LiquidGlass::new("toolbar-actions", GlassKind::Pill, theme)
                .glass_size(if browse { 34. } else { 98. }, 34.)
                .backdrop(backdrop.clone(), backdrop_id)
                .flex_none()
                .flex()
                .items_center()
                .justify_around()
                .children((!browse).then(|| {
                    SpringIconButton::new(
                        "toolbar-share",
                        CortlandIcon::Share,
                        26.,
                        14.,
                        false,
                        theme.text_primary,
                        theme.accent_soft,
                        theme.row_hover,
                        cx.listener(move |this, _, _, cx| {
                            if stage == StageView::Artist {
                                this.toggle_artist_bio(cx);
                            } else {
                                this.cycle_collection(true, cx);
                            }
                        }),
                    )
                }))
                .children((!browse).then(|| {
                    SpringIconButton::new(
                        "toolbar-more",
                        CortlandIcon::Ellipsis,
                        26.,
                        14.,
                        false,
                        theme.text_primary,
                        theme.accent_soft,
                        theme.row_hover,
                        cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
                    )
                }))
                .child(
                    SpringIconButton::new(
                        "toolbar-settings",
                        CortlandIcon::Settings,
                        26.,
                        14.,
                        app.settings_open(),
                        theme.text_primary,
                        theme.accent_soft,
                        theme.row_hover,
                        cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                    )
                    .tooltip("Settings", theme, Placement::Bottom),
                ),
        )
}
