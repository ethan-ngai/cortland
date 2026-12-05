use crate::{
    app::CortlandApp,
    components::glass::{cover_image, icon, specular_rim},
    theme::{CortlandTheme, RADIUS_FULL},
};
use cortland_core::{CollectionKind, SidebarPin};
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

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

pub fn render_sidebar(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> impl IntoElement {
    let theme = app.theme();
    let active_nav = app.active_nav();
    let active_collection_id = app.active_collection().id.clone();
    let pins_expanded = app.pins_expanded();
    let pins: Vec<SidebarPin> = app.library().pins.clone();
    let playlists: Vec<(String, String)> = app
        .library()
        .collections
        .iter()
        .filter(|c| c.kind == CollectionKind::Playlist)
        .map(|c| (c.id.clone(), c.title.clone()))
        .collect();

    // Floating inset Liquid Glass sidebar (macOS 26 / Alcove style)
    div().w(px(228.)).h_full().flex_none().p(px(10.)).child(
        div()
                .size_full()
                .rounded(px(18.))
                .bg(theme.sidebar_surface)
                .border_1()
                .border_color(theme.sidebar_border)
                .shadow(vec![
                    theme.sidebar_shadow(),
                    specular_rim(theme.sidebar_specular),
                ])
                .flex()
                .flex_col()
                .overflow_hidden()
                // Scrollable navigation body with clean traffic-light clearance at top
                .child(
                    div()
                        .id("sidebar-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .pt(px(42.))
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
                                .child(nav_row(
                                    "nav-home",
                                    "Home",
                                    IconName::House,
                                    active_nav == SidebarNav::Home,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::Home, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-new",
                                    "New",
                                    IconName::Sparkles,
                                    active_nav == SidebarNav::New,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::New, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-radio",
                                    "Radio",
                                    IconName::Radio,
                                    active_nav == SidebarNav::Radio,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::Radio, cx)
                                    }),
                                )),
                        )
                        // Library + Pins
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
                                        .py_1()
                                        .rounded(px(10.))
                                        .cursor_pointer()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary.alpha(0.9))
                                        .hover(move |s| s.bg(theme.sidebar_item_hover))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.toggle_pins(cx)),
                                        )
                                        .child(icon(
                                            if pins_expanded {
                                                IconName::ChevronDown
                                            } else {
                                                IconName::ChevronRight
                                            },
                                            px(12.),
                                            theme.text_muted,
                                        ))
                                        .child(icon(IconName::Pin, px(13.5), theme.accent_text))
                                        .child("Pins"),
                                )
                                .when(pins_expanded, |parent| {
                                    parent.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .pl_3()
                                            .children(pins.into_iter().map(|pin| {
                                                let is_active = active_nav
                                                    == SidebarNav::Collection
                                                    && active_collection_id == pin.collection_id;
                                                let pin_id = pin.collection_id.clone();
                                                let cover = app.cover_for(&pin.collection_id);
                                                let hover_bg = theme.sidebar_item_hover;
                                                let active_bg = theme.sidebar_item_active;

                                                div()
                                                    .id(SharedString::from(format!(
                                                        "pin-{}",
                                                        pin.collection_id
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .gap_2p5()
                                                    .px_2()
                                                    .py(px(5.))
                                                    .rounded(px(10.))
                                                    .cursor_pointer()
                                                    .when(is_active, |el| el.bg(active_bg))
                                                    .when(!is_active, |el| {
                                                        el.hover(move |s| s.bg(hover_bg))
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.select_collection(&pin_id, cx);
                                                    }))
                                                    .child(cover_image(
                                                        cover,
                                                        px(22.),
                                                        px(5.),
                                                        &theme,
                                                        false,
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .whitespace_nowrap()
                                                            .text_size(px(13.))
                                                            .font_weight(if is_active {
                                                                FontWeight::MEDIUM
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(if is_active {
                                                                theme.text_primary
                                                            } else {
                                                                theme.text_secondary
                                                            })
                                                            .child(pin.label),
                                                    )
                                            })),
                                    )
                                })
                                .child(nav_row(
                                    "nav-recent",
                                    "Recently Added",
                                    IconName::Clock,
                                    active_nav == SidebarNav::RecentlyAdded,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::RecentlyAdded, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-artists",
                                    "Artists",
                                    IconName::MicVocal,
                                    active_nav == SidebarNav::Artists,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::Artists, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-albums",
                                    "Albums",
                                    IconName::DiscAlbum,
                                    active_nav == SidebarNav::Albums,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::Albums, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-songs",
                                    "Songs",
                                    IconName::Music,
                                    active_nav == SidebarNav::Songs,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::Songs, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-made-for-you",
                                    "Made for You",
                                    IconName::User,
                                    active_nav == SidebarNav::MadeForYou,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::MadeForYou, cx)
                                    }),
                                )),
                        )
                        // Playlists
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(section_label("Playlists", &theme))
                                .child(nav_row(
                                    "nav-all-playlists",
                                    "All Playlists",
                                    IconName::ListMusic,
                                    active_nav == SidebarNav::AllPlaylists,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::AllPlaylists, cx)
                                    }),
                                ))
                                .child(nav_row(
                                    "nav-favorites",
                                    "Favorite Songs",
                                    IconName::Star,
                                    active_nav == SidebarNav::FavoriteSongs,
                                    &theme,
                                    cx.listener(|this, _, _, cx| {
                                        this.select_nav(SidebarNav::FavoriteSongs, cx)
                                    }),
                                ))
                                .children(playlists.into_iter().map(|(id, title)| {
                                    let is_active = active_nav == SidebarNav::Collection
                                        && active_collection_id == id;
                                    let target_id = id.clone();
                                    nav_row(
                                        SharedString::from(format!("pl-{id}")),
                                        title,
                                        IconName::Folder,
                                        is_active,
                                        &theme,
                                        cx.listener(move |this, _, _, cx| {
                                            this.select_collection(&target_id, cx);
                                        }),
                                    )
                                })),
                        ),
                )
                // Quiet unboxed user row at bottom left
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
                                .child(icon(IconName::User, px(13.), theme.text_secondary)),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary.alpha(0.88))
                                .child("Ethan Ngai"),
                        ),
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

fn nav_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: IconName,
    active: bool,
    theme: &CortlandTheme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover_bg = theme.sidebar_item_hover;
    let active_bg = theme.sidebar_item_active;
    let icon_color = if active {
        theme.accent_text
    } else {
        theme.accent_text.alpha(0.78)
    };
    let text_color = if active {
        theme.text_primary
    } else {
        theme.text_primary.alpha(0.82)
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2p5()
        .px_2p5()
        .py(px(6.))
        .rounded(px(10.))
        .cursor_pointer()
        .when(active, |el| el.bg(active_bg))
        .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
        .on_click(on_click)
        .child(icon(glyph, px(15.), icon_color))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(13.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(text_color)
                .child(label.into()),
        )
}
