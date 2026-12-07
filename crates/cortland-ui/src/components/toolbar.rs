use crate::{
    app::{CortlandApp, StageView},
    assets::CortlandIcon,
    components::{
        glass::SpringIconButton,
        liquid_glass::{GlassKind, LiquidGlass},
    },
};
use gpui_kit::{
    base::{Placement, Spring, spring},
    *,
};
use std::time::Duration;

#[cfg(target_os = "macos")]
use crate::theme::{TRAFFIC_LIGHT_CLEAR_GAP, TRAFFIC_LIGHT_CLEAR_RIGHT};

pub fn render_toolbar(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let stage = app.stage_view();
    #[cfg(target_os = "macos")]
    let metrics = app.viewport_metrics(window);
    #[cfg(target_os = "macos")]
    let navigation_offset = (TRAFFIC_LIGHT_CLEAR_RIGHT + TRAFFIC_LIGHT_CLEAR_GAP
        - px(metrics.sidebar_w)
        - rems(1.0).to_pixels(window.rem_size()))
    .max(Pixels::ZERO);
    #[cfg(not(target_os = "macos"))]
    let navigation_offset = Pixels::ZERO;

    let history_buttons = [
        (
            "toolbar-back",
            "Back",
            CortlandIcon::ChevronLeft,
            app.can_go_back(),
            CortlandApp::navigate_back
                as fn(&mut CortlandApp, &mut Window, &mut Context<CortlandApp>),
        ),
        (
            "toolbar-forward",
            "Forward",
            CortlandIcon::ChevronRight,
            app.can_go_forward(),
            CortlandApp::navigate_forward,
        ),
    ]
    .map(|(id, label, icon, enabled, navigate)| {
        let opacity = spring(
            ("navigation-button-opacity", id),
            if enabled { 1.0_f32 } else { 0.5 },
            Spring::new(Duration::from_millis(160)).with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.5, 1.0);
        SpringIconButton::new(
            id,
            icon,
            28.,
            16.,
            false,
            theme.text_primary.opacity(opacity),
            theme.accent_soft,
            theme.row_hover,
            cx.listener(move |this, _, window, cx| navigate(this, window, cx)),
        )
        .tooltip(label, theme, Placement::Bottom)
        .disabled(!enabled)
    });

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
                    .glass_size(98., 34.)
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
                    .children(history_buttons),
            ),
        )
        .children((!stage.is_browse()).then(|| {
            LiquidGlass::new("toolbar-actions", GlassKind::Pill, theme)
                .glass_size(68., 34.)
                .backdrop(backdrop, backdrop_id)
                .flex_none()
                .flex()
                .items_center()
                .justify_around()
                .child(SpringIconButton::new(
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
                ))
                .child(SpringIconButton::new(
                    "toolbar-more",
                    CortlandIcon::Ellipsis,
                    26.,
                    14.,
                    false,
                    theme.text_primary,
                    theme.accent_soft,
                    theme.row_hover,
                    cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
                ))
        }))
}
