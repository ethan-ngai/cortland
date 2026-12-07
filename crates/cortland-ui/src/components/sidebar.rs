use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{ArtworkReveal, icon},
        item_menu::{MenuTarget, MenuTrigger, menu_trigger},
        scroll_edge_blur::{scroll_handle, vertical_scroll_viewport},
        tooltip::{TooltipHint, hover_with_tooltip},
    },
    theme::{CortlandTheme, RADIUS_FULL, STAGE_SCROLL_EDGE_LENGTHS},
    views::search::render_search_box,
};
use cortland_core::{Collection, SidebarPin};
use gpui_kit::{
    base::{Placement, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{sync::Arc, time::Duration};

#[cfg(target_os = "macos")]
use crate::theme::{TRAFFIC_LIGHT_CLEAR_BOTTOM, TRAFFIC_LIGHT_CLEAR_GAP};

const PINS_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(0.84);
const ITEM_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const ITEM_ACTIVE_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.84);
pub(crate) const SIDEBAR_CONTENT_TOP: Pixels = px(48.);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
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
    let expansion = app.sidebar_expansion();
    let active_nav = app.active_nav();
    let visibility = &app.app_settings().appearance.sidebar_entries;
    let active_collection_id = app
        .active_collection()
        .map(|collection| collection.id.clone())
        .unwrap_or_default();
    let pins_expanded = app.pins_expanded();
    let pins_action = if pins_expanded {
        "Hide pins"
    } else {
        "Show pins"
    };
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
    let playlists = app.playlist_list();
    let scroll = scroll_handle("sidebar-scroll-handle", window, cx);

    let metrics = app.viewport_metrics(window);
    #[cfg(target_os = "macos")]
    let chrome = sidebar_chrome_near_traffic_lights(expansion, window, &theme);
    #[cfg(not(target_os = "macos"))]
    let chrome = None::<(Background, Background)>;

    div()
        .w(px(metrics.sidebar_w))
        .h_full()
        .flex_none()
        .relative()
        .flex()
        // Paint Search after the blur so its shadow crosses the scroll edge.
        .flex_col_reverse()
        .overflow_hidden()
        .when(chrome.is_none(), |sidebar| {
            sidebar
                .bg(theme.sidebar_surface)
                .border_r_1()
                .border_color(theme.sidebar_border)
        })
        .when_some(chrome, |sidebar, (surface, divider)| {
            sidebar.bg(surface).pr(px(1.)).child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(1.))
                    .bg(divider),
            )
        })
        .child(
            div()
                .px_3p5()
                .pl(px(14.0 + (1.0 - expansion) * 6.0))
                .py_3()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .rounded(RADIUS_FULL)
                        .bg(theme.sidebar_item_active)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(CortlandIcon::User, px(13.), theme.text_secondary)),
                )
                .child(
                    div()
                        .opacity(expansion)
                        .whitespace_nowrap()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary.alpha(0.88))
                        .child("Ethan Ngai"),
                ),
        )
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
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
                        .children(
                            SpringNavRow::new(
                                "nav-home",
                                "Home",
                                CortlandIcon::Home,
                                active_nav == SidebarNav::Home,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Home, cx)),
                            )
                            .visible(visibility.home, window, cx),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-new",
                                "New",
                                CortlandIcon::NewGrid,
                                active_nav == SidebarNav::New,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::New, cx)),
                            )
                            .visible(visibility.new, window, cx),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-radio",
                                "Radio",
                                CortlandIcon::Radio,
                                active_nav == SidebarNav::Radio,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::Radio, cx)
                                }),
                            )
                            .visible(visibility.radio, window, cx),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(section_label("Library", &theme, expansion))
                        .child(
                            div()
                                .id("pins-toggle")
                                .aria_label(pins_action)
                                .flex()
                                .items_center()
                                .gap(px(5.0 + 3.0 * expansion))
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
                                .map(|row| {
                                    hover_with_tooltip(
                                        row,
                                        (expansion == 0.0).then(|| {
                                            TooltipHint::new(pins_action, theme, Placement::Right)
                                        }),
                                        pins_hovered,
                                        move |entered, _, cx| {
                                            pins_hover_state.update(cx, |h, cx| {
                                                if *h != *entered {
                                                    *h = *entered;
                                                    cx.notify();
                                                }
                                            });
                                        },
                                    )
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pins(cx)))
                                .child(
                                    div()
                                        .w(px(12. * expansion))
                                        .flex_none()
                                        .overflow_hidden()
                                        .opacity(expansion)
                                        .child(icon(
                                            if pins_expanded {
                                                CortlandIcon::ChevronDown
                                            } else {
                                                CortlandIcon::ChevronRight
                                            },
                                            px(12.),
                                            theme.text_muted,
                                        )),
                                )
                                .child(
                                    icon(CortlandIcon::Pin, px(13.5), theme.accent_text)
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .opacity(expansion)
                                        .whitespace_nowrap()
                                        .child(if app.is_live() { "Top Albums" } else { "Pins" }),
                                ),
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
                                    .pl(px(12. * expansion))
                                    .children(pins.into_iter().map(|pin| {
                                        let is_active = active_nav == SidebarNav::Collection
                                            && active_collection_id == pin.collection_id;
                                        let pin_id = pin.collection_id.clone();
                                        let cover = app.cover_for(&pin.collection_id);

                                        SidebarCoverRow::new(
                                            SharedString::from(format!(
                                                "pin-{}",
                                                pin.collection_id
                                            )),
                                            pin.label,
                                            (cover, app.placeholder_cover()),
                                            is_active,
                                            theme,
                                            expansion,
                                            cx.listener(move |this, _, _, cx| {
                                                this.select_collection(&pin_id, cx);
                                            }),
                                        )
                                        .for_collection(app.library().collection(&pin.collection_id), cx.weak_entity())
                                    })),
                            )
                        })
                        .children(
                            SpringNavRow::new(
                                "nav-recent",
                                "Recently Added",
                                CortlandIcon::Clock,
                                active_nav == SidebarNav::RecentlyAdded,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::RecentlyAdded, cx)
                                }),
                            )
                            .visible(
                                visibility.recently_added,
                                window,
                                cx,
                            ),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-artists",
                                "Artists",
                                CortlandIcon::Artists,
                                active_nav == SidebarNav::Artists,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::Artists, cx)
                                }),
                            )
                            .visible(visibility.artists, window, cx),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-albums",
                                "Albums",
                                CortlandIcon::Albums,
                                active_nav == SidebarNav::Albums,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::Albums, cx)
                                }),
                            )
                            .visible(visibility.albums, window, cx),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-songs",
                                "Songs",
                                CortlandIcon::Songs,
                                active_nav == SidebarNav::Songs,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::Songs, cx)
                                }),
                            )
                            .visible(visibility.songs, window, cx),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-made-for-you",
                                "Made for You",
                                CortlandIcon::MadeForYou,
                                active_nav == SidebarNav::MadeForYou,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::MadeForYou, cx)
                                }),
                            )
                            .visible(
                                visibility.made_for_you,
                                window,
                                cx,
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(section_label("Playlists", &theme, expansion))
                        .when_some(app.personal_playlists_error(), |list, message| {
                            list.when(expansion > 0.5, |list| {
                                list.child(
                                    div()
                                        .px_3()
                                        .text_xs()
                                        .text_color(theme.text_secondary)
                                        .child(message),
                                )
                            })
                        })
                        .children(
                            SpringNavRow::new(
                                "nav-all-playlists",
                                "All Playlists",
                                CortlandIcon::AllPlaylists,
                                active_nav == SidebarNav::AllPlaylists,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::AllPlaylists, cx)
                                }),
                            )
                            .visible(
                                visibility.all_playlists,
                                window,
                                cx,
                            ),
                        )
                        .children(
                            SpringNavRow::new(
                                "nav-favorites",
                                "Favorite Songs",
                                CortlandIcon::StarSquare,
                                active_nav == SidebarNav::FavoriteSongs,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| {
                                    this.select_nav(SidebarNav::FavoriteSongs, cx)
                                }),
                            )
                            .visible(
                                visibility.favorite_songs,
                                window,
                                cx,
                            ),
                        )
                        .children(playlists.into_iter().map(|(id, title)| {
                            let is_active =
                                active_nav == SidebarNav::Collection && active_collection_id == id;
                            let target_id = id.clone();
                            SidebarCoverRow::new(
                                SharedString::from(format!("pl-{id}")),
                                title,
                                (app.cover_for(&id), app.placeholder_cover()),
                                is_active,
                                theme,
                                expansion,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_collection(&target_id, cx);
                                }),
                            )
                            .for_collection(app.library().collection(&id), cx.weak_entity())
                        })),
                )
                .map(|viewport| {
                    vertical_scroll_viewport(
                        viewport,
                        &scroll,
                        app.displayed_ambient_stops()
                            .map(|stop| stop.blend(theme.sidebar_surface)),
                        STAGE_SCROLL_EDGE_LENGTHS,
                    )
                    .flex_1()
                }),
        )
        .child(
            div()
                .pt(SIDEBAR_CONTENT_TOP)
                .px_2p5()
                .pb_2()
                .child(render_search_box(app, window, cx)),
        )
}

#[cfg(target_os = "macos")]
fn sidebar_chrome_near_traffic_lights(
    expansion: f32,
    window: &Window,
    theme: &CortlandTheme,
) -> Option<(Background, Background)> {
    if expansion == 1.0 {
        return None;
    }

    // Follow the entire sidebar spring so the tint does not snap near the corner.
    let gap = f32::from(TRAFFIC_LIGHT_CLEAR_GAP);
    let height = f32::from(window.viewport_size().height).max(1.0);
    let clear_bottom = f32::from(TRAFFIC_LIGHT_CLEAR_BOTTOM);
    let fade_start = (clear_bottom / height).clamp(0.0, 1.0);
    let fade_end = ((clear_bottom + 2.0 * gap) / height).clamp(0.0, 1.0);
    let gradient = |color: Hsla| {
        linear_gradient(
            180.0,
            linear_color_stop(color.opacity(expansion), fade_start),
            linear_color_stop(color, fade_end),
        )
    };
    Some((
        gradient(theme.sidebar_surface),
        gradient(theme.sidebar_border),
    ))
}

fn section_label(label: &'static str, theme: &CortlandTheme, labels: f32) -> Div {
    div()
        .opacity(labels)
        .h(px(18. * labels))
        .overflow_hidden()
        .px_2p5()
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
    labels: f32,
    on_click: ClickHandler,
}

impl SpringNavRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        glyph: CortlandIcon,
        active: bool,
        theme: CortlandTheme,
        labels: f32,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            glyph,
            active,
            theme,
            labels,
            on_click: Box::new(on_click),
        }
    }
    fn visible(mut self, visible: bool, window: &mut Window, cx: &mut App) -> Option<Div> {
        let progress = spring(
            ("sidebar-row-visibility", self.id.clone()),
            f32::from(visible),
            ITEM_ACTIVE_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        (progress > 0.001).then(|| {
            if !visible {
                self.on_click = Box::new(|_, _, _| {});
            }
            div()
                .max_h(rems(2.25 * progress))
                .opacity(progress)
                .overflow_hidden()
                .child(self)
        })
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
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .gap_2p5()
            .pl(px(10.0 + (1.0 - self.labels) * 4.0 + nudge_x))
            .pr_2p5()
            .py(px(6.))
            .rounded(px(9.))
            .bg(bg)
            .cursor_pointer()
            .map(|row| {
                hover_with_tooltip(
                    row,
                    (self.labels == 0.0).then(|| {
                        TooltipHint::new(self.label.clone(), self.theme, Placement::Right)
                    }),
                    hovered,
                    move |entered, _, cx| {
                        hovered_state.update(cx, |h, cx| {
                            if *h != *entered {
                                *h = *entered;
                                cx.notify();
                            }
                        });
                    },
                )
            })
            .on_click(self.on_click)
            .child(
                icon(
                    self.glyph,
                    px(15.),
                    self.theme.accent_text.alpha(icon_alpha),
                )
                .flex_none(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .opacity(self.labels)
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
struct SidebarCoverRow {
    id: SharedString,
    label: SharedString,
    cover: (Arc<Image>, Arc<Image>),
    active: bool,
    theme: CortlandTheme,
    labels: f32,
    on_click: ClickHandler,
    prefetch: Option<(String, WeakEntity<CortlandApp>)>,
    on_menu: Option<MenuTrigger>,
}

impl SidebarCoverRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cover: (Arc<Image>, Arc<Image>),
        active: bool,
        theme: CortlandTheme,
        labels: f32,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            cover,
            active,
            theme,
            labels,
            on_click: Box::new(on_click),
            prefetch: None,
            on_menu: None,
        }
    }

    fn for_collection(
        mut self,
        collection: Option<&Collection>,
        app: WeakEntity<CortlandApp>,
    ) -> Self {
        if let Some(collection) = collection {
            self.on_menu = Some(menu_trigger(
                app.clone(),
                MenuTarget::collection(collection),
            ));
            self.prefetch = Some((collection.id.clone(), app));
        }
        self
    }
}

impl RenderOnce for SidebarCoverRow {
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

        let artwork = ArtworkReveal::new(
            self.id.clone(),
            self.cover.0,
            self.cover.1,
            px(cover_size),
            px(5.),
            self.theme,
        );
        div()
            .id(self.id)
            .aria_label(self.label.clone())
            .h(px(32.))
            .flex()
            .items_center()
            .gap_2p5()
            .pl(px(8.0 + (1.0 - self.labels) * 1.0 + nudge_x))
            .pr_2()
            .rounded(px(9.))
            .bg(bg)
            .cursor_pointer()
            .map(|row| {
                hover_with_tooltip(
                    row,
                    (self.labels == 0.0).then(|| {
                        TooltipHint::new(self.label.clone(), self.theme, Placement::Right)
                    }),
                    hovered,
                    move |entered, _, cx| {
                        if let Some((id, app)) = &self.prefetch {
                            let _ = app.update(cx, |app, cx| {
                                app.collection_artwork_intent(id, *entered, cx)
                            });
                        }
                        hovered_state.update(cx, |h, cx| {
                            if *h != *entered {
                                *h = *entered;
                                cx.notify();
                            }
                        });
                    },
                )
            })
            .when_some(self.on_menu, |row, menu| {
                row.on_mouse_down(MouseButton::Right, menu)
            })
            .on_click(self.on_click)
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(artwork),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .opacity(self.labels)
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
