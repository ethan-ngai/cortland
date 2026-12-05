use crate::{
    app::CortlandApp,
    components::glass::{artwork_tile, icon, specular_rim},
    theme::{CortlandTheme, RADIUS_FULL, metadata_font},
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
    let fav_count = app.favorite_count();

    div()
        .w(px(238.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(theme.sidebar_surface)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .shadow(vec![specular_rim(theme.glass_specular.alpha(0.35))])
        // Top breathing room for seamless macOS traffic lights & brand mark
        .child(
            div()
                .pt(px(40.))
                .px_4()
                .pb_3()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(8.))
                                .rounded(RADIUS_FULL)
                                .bg(theme.accent)
                                .shadow(vec![
                                    BoxShadow::new(Pixels::ZERO, Pixels::ZERO, theme.accent.alpha(0.75))
                                        .blur_radius(px(8.)),
                                ]),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child("Cortland"),
                        ),
                )
                .child(
                    div()
                        .font(metadata_font())
                        .text_size(rems(0.65))
                        .text_color(theme.text_muted)
                        .child("HI-RES"),
                ),
        )
        // Scrollable navigation body
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .overflow_y_scroll()
                .px_2p5()
                .pb_4()
                .flex()
                .flex_col()
                .gap_4()
                // Primary discover items
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(nav_row(
                            "nav-home",
                            "Home",
                            IconName::House,
                            active_nav == SidebarNav::Home,
                            &theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Home, cx)),
                        ))
                        .child(nav_row(
                            "nav-new",
                            "New",
                            IconName::Sparkles,
                            active_nav == SidebarNav::New,
                            &theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::New, cx)),
                        ))
                        .child(nav_row(
                            "nav-radio",
                            "Radio",
                            IconName::Radio,
                            active_nav == SidebarNav::Radio,
                            &theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Radio, cx)),
                        )),
                )
                // Library & Pins
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(section_label("Library", &theme))
                        .child(
                            div()
                                .id("pins-toggle")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2p5()
                                .py_1p5()
                                .rounded_lg()
                                .cursor_pointer()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .hover(move |s| s.bg(theme.sidebar_item_hover))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pins(cx)))
                                .child(icon(
                                    if pins_expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    },
                                    px(13.),
                                    theme.text_muted,
                                ))
                                .child(icon(IconName::Pin, px(14.), theme.accent_text))
                                .child("Pins"),
                        )
                        .when(pins_expanded, |parent| {
                            parent.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .pl_3()
                                    .children(pins.into_iter().map(|pin| {
                                        let is_active = active_nav == SidebarNav::Collection
                                            && active_collection_id == pin.collection_id;
                                        let pin_id = pin.collection_id.clone();
                                        let hover_bg = theme.sidebar_item_hover;
                                        let active_bg = theme.sidebar_item_active;
                                        let active_border = theme.accent.alpha(0.32);

                                        div()
                                            .id(SharedString::from(format!(
                                                "pin-{}",
                                                pin.collection_id
                                            )))
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .px_2()
                                            .py_1p5()
                                            .rounded_xl()
                                            .cursor_pointer()
                                            .when(is_active, |el| {
                                                el.bg(active_bg)
                                                    .border_1()
                                                    .border_color(active_border)
                                                    .shadow(vec![specular_rim(
                                                        theme.glass_specular.alpha(0.45),
                                                    )])
                                            })
                                            .when(!is_active, |el| {
                                                el.border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .hover(move |s| s.bg(hover_bg))
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.select_collection(&pin_id, cx);
                                            }))
                                            .child(artwork_tile(
                                                pin.palette,
                                                px(22.),
                                                px(6.),
                                                &theme,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_sm()
                                                    .font_weight(if is_active {
                                                        FontWeight::SEMIBOLD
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
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Artists, cx)),
                        ))
                        .child(nav_row(
                            "nav-albums",
                            "Albums",
                            IconName::DiscAlbum,
                            active_nav == SidebarNav::Albums,
                            &theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Albums, cx)),
                        ))
                        .child(nav_row(
                            "nav-songs",
                            "Songs",
                            IconName::Music,
                            active_nav == SidebarNav::Songs,
                            &theme,
                            cx.listener(|this, _, _, cx| this.select_nav(SidebarNav::Songs, cx)),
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
                // Playlists section
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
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
                            format!("Favorite Songs ({fav_count})"),
                            IconName::Heart,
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
        // Bottom Alcove-style profile capsule
        .child(
            div().p_3().child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(RADIUS_FULL)
                    .bg(theme.glass_pill)
                    .border_1()
                    .border_color(theme.glass_border)
                    .shadow(vec![specular_rim(theme.glass_specular.alpha(0.6))])
                    .child(
                        div()
                            .size(px(28.))
                            .rounded(RADIUS_FULL)
                            .bg(theme.accent_soft)
                            .border_1()
                            .border_color(theme.accent.alpha(0.45))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::User, px(14.), theme.accent_text)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .whitespace_nowrap()
                                    .child("Ethan Ngai"),
                            )
                            .child(
                                div()
                                    .font(metadata_font())
                                    .text_size(rems(0.64))
                                    .text_color(theme.text_muted)
                                    .whitespace_nowrap()
                                    .child("Lossless · Atmos"),
                            ),
                    ),
            ),
        )
}

fn section_label(label: &'static str, theme: &CortlandTheme) -> Div {
    div()
        .px_2p5()
        .pb_1()
        .text_xs()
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
        theme.text_secondary
    };
    let text_color = if active {
        theme.text_primary
    } else {
        theme.text_secondary
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2p5()
        .px_2p5()
        .py_1p5()
        .rounded_xl()
        .cursor_pointer()
        .when(active, |el| {
            el.bg(active_bg)
                .shadow(vec![specular_rim(theme.glass_specular.alpha(0.35))])
        })
        .when(!active, |el| el.hover(move |s| s.bg(hover_bg)))
        .on_click(on_click)
        .child(icon(glyph, px(15.), icon_color))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_sm()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(text_color)
                .child(label.into()),
        )
}
