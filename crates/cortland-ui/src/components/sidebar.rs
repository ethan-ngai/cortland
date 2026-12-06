use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::glass::{cover_image, icon},
    theme::{CortlandTheme, RADIUS_FULL, ViewportMetrics},
};
use cortland_core::{CollectionKind, SidebarPin};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{sync::Arc, time::Duration};

const PINS_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(0.84);
const ITEM_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const ITEM_ACTIVE_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.84);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarNav {
    Home,
    New,
    Radio,
    RecentlyAdded,
    Artists,
    Albums,
    Songs,
    MadeForYou,
    AllPlaylists,
    FavoriteSongs,
    Collection,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Flush full-height translucent sidebar (no floating card), subtly tinted by
/// the living album-art canvas with spring-animated hover & selection motion.
pub fn render_sidebar(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let active_nav = app.active_nav();
    let active_collection_id = app.active_collection().id.clone();
    let pins_expanded = app.pins_expanded();
    let pins: Vec<SidebarPin> = app.library().pins.clone();
    let pins_count = pins.len() as f32;
    let pins_open_t = spring(
        "sidebar-pins-open",
        if pins_expanded { 1.0_f32 } else { 0.0 },
        PINS_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let pins_hover_state = window.use_keyed_state("sidebar-pins-hover-st", cx, |_, _| false);
    let pins_hovered = *pins_hover_state.read(cx);
    let pins_hover_t = spring(
        "sidebar-pins-hover",
        if pins_hovered { 1.0_f32 } else { 0.0 },
        ITEM_HOVER_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let playlists: Vec<(String, String)> = app
        .library()
        .collections
        .iter()
        .filter(|c| c.kind == CollectionKind::Playlist)
        .map(|c| (c.id.clone(), c.title.clone()))
        .collect();

    let metrics = ViewportMetrics::from_window(window, app.companion_open());

    div()
        .w(px(metrics.sidebar_w))
        .h_full()
        .flex_none()
        .bg(theme.sidebar_surface)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .overflow_y_scroll()
                .pt(px(48.))
                .px_2p5()
                .pb_3()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(SpringNavRow::new(
                            "nav-home",
                            "Home",
                            CortlandIcon::Home,
                            active_nav == SidebarNav::Home,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Home, cx)),
                        ))
                        .child(SpringNavRow::new(
                            "nav-new",
                            "New",
                            CortlandIcon::NewGrid,
                            active_nav == SidebarNav::New,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::New, cx)),
                        ))
                        .child(SpringNavRow::new(
                            "nav-radio",
                            "Radio",
                            CortlandIcon::Radio,
                            active_nav == SidebarNav::Radio,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Radio, cx)),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(section_label("Library", &theme))
                        .child(
                            div()
                                .id("pins-toggle")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py(px(5.))
                                .rounded(px(9.))
                                .cursor_pointer()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary.alpha(0.9))
                                .bg(theme
                                    .sidebar_item_hover
                                    .alpha(theme.sidebar_item_hover.a * pins_hover_t))
                                .on_hover(move |entered, _, cx| {
                                    let entered = *entered;
                                    pins_hover_state.update(cx, |h, cx| {
                                        if *h != entered {
                                            *h = entered;
                                            cx.notify();
                                        }
                                    });
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pins(cx)))
                                .child(icon(
                                    if pins_expanded {
                                        CortlandIcon::ChevronDown
                                    } else {
                                        CortlandIcon::ChevronRight
                                    },
                                    px(12.),
                                    theme.text_muted,
                                ))
                                .child(icon(CortlandIcon::Pin, px(13.5), theme.accent_text))
                                .child("Pins"),
                        )
                        .when(pins_open_t > 0.01, |parent| {
                            parent.child(
                                div()
                                    .overflow_hidden()
                                    .h(px(pins_count * 34.0 * pins_open_t))
                                    .opacity(pins_open_t)
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .pl_3()
                                    .children(pins.into_iter().map(|pin| {
                                        let is_active = active_nav == SidebarNav::Collection
                                            && active_collection_id == pin.collection_id;
                                        let pin_id = pin.collection_id.clone();
                                        let cover = app.cover_for(&pin.collection_id);

                                        SpringPinRow::new(
                                            SharedString::from(format!(
                                                "pin-{}",
                                                pin.collection_id
                                            )),
                                            pin.label,
                                            cover,
                                            is_active,
                                            theme,
                                            cx.listener(move |this, _, _, cx| {
                                                this.select_collection(&pin_id, cx);
                                            }),
                                        )
                                    })),
                            )
                        })
                        .child(SpringNavRow::new(
                            "nav-recent",
                            "Recently Added",
                            CortlandIcon::Clock,
                            active_nav == SidebarNav::RecentlyAdded,
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.select_nav(SidebarNav::RecentlyAdded, cx)
                            }),
                        ))
                        .child(SpringNavRow::new(
                            "nav-artists",
                            "Artists",
                            CortlandIcon::Artists,
                            active_nav == SidebarNav::Artists,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Artists, cx)),
                        ))
                        .child(SpringNavRow::new(
                            "nav-albums",
                            "Albums",
                            CortlandIcon::Albums,
                            active_nav == SidebarNav::Albums,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Albums, cx)),
                        ))
                        .child(SpringNavRow::new(
                            "nav-songs",
                            "Songs",
                            CortlandIcon::Songs,
                            active_nav == SidebarNav::Songs,
                            theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Songs, cx)),
                        ))
                        .child(SpringNavRow::new(
                            "nav-made-for-you",
                            "Made for You",
                            CortlandIcon::MadeForYou,
                            active_nav == SidebarNav::MadeForYou,
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.select_nav(SidebarNav::MadeForYou, cx)
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(section_label("Playlists", &theme))
                        .child(SpringNavRow::new(
                            "nav-all-playlists",
                            "All Playlists",
                            CortlandIcon::AllPlaylists,
                            active_nav == SidebarNav::AllPlaylists,
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.select_nav(SidebarNav::AllPlaylists, cx)
                            }),
                        ))
                        .child(SpringNavRow::new(
                            "nav-favorites",
                            "Favorite Songs",
                            CortlandIcon::StarSquare,
                            active_nav == SidebarNav::FavoriteSongs,
                            theme,
                            cx.listener(|this, _, _, cx| {
                                this.select_nav(SidebarNav::FavoriteSongs, cx)
                            }),
                        ))
                        .children(playlists.into_iter().map(|(id, title)| {
                            let is_active =
                                active_nav == SidebarNav::Collection && active_collection_id == id;
                            let target_id = id.clone();
                            SpringNavRow::new(
                                SharedString::from(format!("pl-{id}")),
                                title,
                                CortlandIcon::Folder,
                                is_active,
                                theme,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_collection(&target_id, cx);
                                }),
                            )
                        })),
                ),
        )
        .child(
            div()
                .px_3p5()
                .py_3()
                .border_t_1()
                .border_color(theme.row_divider)
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(24.))
                        .rounded(RADIUS_FULL)
                        .bg(theme.sidebar_item_active)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(CortlandIcon::User, px(13.), theme.text_secondary)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary.alpha(0.88))
                        .child("Ethan Ngai"),
                ),
        )
}

fn section_label(label: &'static str, theme: &CortlandTheme) -> Div {
    div()
        .px_2p5()
        .pb_1()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .child(label)
}

#[derive(IntoElement)]
struct SpringNavRow {
    id: SharedString,
    label: SharedString,
    glyph: CortlandIcon,
    active: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl SpringNavRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        glyph: CortlandIcon,
        active: bool,
        theme: CortlandTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            glyph,
            active,
            theme,
            on_click: Box::new(on_click),
        }
    }
}

impl RenderOnce for SpringNavRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hovered_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("sb-nav-h-{}", self.id))),
            cx,
            |_, _| false,
        );
        let hovered = *hovered_state.read(cx);
        let hover_t = spring(
            ("sb-nav-ht", self.id.clone()),
            if hovered { 1.0_f32 } else { 0.0 },
            ITEM_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("sb-nav-at", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ITEM_ACTIVE_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let bg = self
            .theme
            .sidebar_item_hover
            .alpha(self.theme.sidebar_item_hover.a * hover_t * (1.0 - active_t))
            .blend(
                self.theme
                    .sidebar_item_active
                    .alpha(self.theme.sidebar_item_active.a * active_t),
            );
        let icon_alpha = (0.76 + 0.24 * active_t.max(hover_t * 0.65)).clamp(0.0, 1.0);
        let text_alpha = (0.82 + 0.18 * active_t.max(hover_t * 0.5)).clamp(0.0, 1.0);
        let nudge_x = hover_t * (1.0 - active_t * 0.5) * 2.0;

        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_2p5()
            .pl(px(10.0 + nudge_x))
            .pr_2p5()
            .py(px(6.))
            .rounded(px(9.))
            .bg(bg)
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hovered_state.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_click)
            .child(icon(
                self.glyph,
                px(15.),
                self.theme.accent_text.alpha(icon_alpha),
            ))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .font_weight(if self.active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(self.theme.text_primary.alpha(text_alpha))
                    .child(self.label),
            )
    }
}

#[derive(IntoElement)]
struct SpringPinRow {
    id: SharedString,
    label: SharedString,
    cover: Arc<Image>,
    active: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl SpringPinRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cover: Arc<Image>,
        active: bool,
        theme: CortlandTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            cover,
            active,
            theme,
            on_click: Box::new(on_click),
        }
    }
}

impl RenderOnce for SpringPinRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hovered_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("sb-pin-h-{}", self.id))),
            cx,
            |_, _| false,
        );
        let hovered = *hovered_state.read(cx);
        let hover_t = spring(
            ("sb-pin-ht", self.id.clone()),
            if hovered { 1.0_f32 } else { 0.0 },
            ITEM_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("sb-pin-at", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ITEM_ACTIVE_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let bg = self
            .theme
            .sidebar_item_hover
            .alpha(self.theme.sidebar_item_hover.a * hover_t * (1.0 - active_t))
            .blend(
                self.theme
                    .sidebar_item_active
                    .alpha(self.theme.sidebar_item_active.a * active_t),
            );
        let cover_size = 22.0 + hover_t * 1.5;
        let nudge_x = hover_t * (1.0 - active_t * 0.5) * 2.0;

        div()
            .id(self.id)
            .h(px(32.))
            .flex()
            .items_center()
            .gap_2p5()
            .pl(px(8.0 + nudge_x))
            .pr_2()
            .rounded(px(9.))
            .bg(bg)
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hovered_state.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_click)
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(cover_image(
                        self.cover,
                        px(cover_size),
                        px(5.),
                        &self.theme,
                        false,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.))
                    .font_weight(if self.active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if self.active || hovered {
                        self.theme.text_primary
                    } else {
                        self.theme.text_secondary
                    })
                    .child(self.label),
            )
    }
}
