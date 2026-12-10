use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::SpringIconButton,
        liquid_glass::{GlassKind, LiquidGlass},
    },
};
use gpui_kit::{
    base::{Spring, spring},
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
    let menu_target = app.page_menu_target();
    let can_share = menu_target
        .as_ref()
        .is_some_and(|target| app.page_share_link(target).is_some());
    let edit_playlist = menu_target
        .as_ref()
        .and_then(|target| target.collection_id())
        .filter(|id| app.can_manage_playlist(id))
        .map(str::to_owned);
    let motion = Spring::new(Duration::from_millis(160))
        .with_travel(!theme.reduce_motion && !cx.reduce_motion());
    let actions_opacity = spring(
        "toolbar-actions-opacity",
        f32::from(menu_target.is_some()),
        motion,
        window,
        cx,
    )
    .clamp(0., 1.);
    let share_width = spring(
        "toolbar-share-width",
        34. * f32::from(can_share),
        motion,
        window,
        cx,
    )
    .clamp(0., 34.);
    let edit_width = spring(
        "toolbar-edit-width",
        34. * f32::from(edit_playlist.is_some()),
        motion,
        window,
        cx,
    )
    .clamp(0., 34.);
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
        .tooltip(label, theme)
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
                        ),
                    )
                    .children(history_buttons),
            ),
        )
        .children((menu_target.is_some() || actions_opacity > 0.01).then(|| {
            div().opacity(actions_opacity).child(
                LiquidGlass::new("toolbar-actions", GlassKind::Pill, theme)
                    .glass_size(34. + share_width + edit_width, 34.)
                    .backdrop(backdrop, backdrop_id)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .children(edit_playlist.map(|id| {
                        div()
                            .w(px(edit_width))
                            .flex()
                            .justify_center()
                            .overflow_hidden()
                            .opacity(edit_width / 34.)
                            .child(
                                SpringIconButton::new(
                                    "toolbar-edit-playlist",
                                    CortlandIcon::SlidersHorizontal,
                                    26.,
                                    14.,
                                    false,
                                    theme.text_primary,
                                    theme.accent_soft,
                                    theme.row_hover,
                                    cx.listener(move |app, _, window, cx| {
                                        app.open_playlist_editor(&id, false, window, cx);
                                    }),
                                )
                                .tooltip("Edit Playlist", theme),
                            )
                    }))
                    .children(can_share.then(|| {
                        div()
                            .w(px(share_width))
                            .flex()
                            .justify_center()
                            .overflow_hidden()
                            .opacity(share_width / 34.)
                            .child(
                                SpringIconButton::new(
                                    "toolbar-share",
                                    CortlandIcon::Share,
                                    26.,
                                    14.,
                                    false,
                                    theme.text_primary,
                                    theme.accent_soft,
                                    theme.row_hover,
                                    cx.listener(|app, event: &ClickEvent, window, cx| {
                                        app.share_page(event.position(), window, cx);
                                    }),
                                )
                                .tooltip("Share", theme),
                            )
                    }))
                    .children(menu_target.map(|target| {
                        div().w(px(34.)).flex().justify_center().child(
                            SpringIconButton::new(
                                "toolbar-more",
                                CortlandIcon::Ellipsis,
                                26.,
                                14.,
                                false,
                                theme.text_primary,
                                theme.accent_soft,
                                theme.row_hover,
                                cx.listener(move |app, event: &ClickEvent, window, cx| {
                                    app.open_item_menu(
                                        target.clone(),
                                        event.position(),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .tooltip("More actions", theme),
                        )
                    })),
            )
        }))
}
