use crate::{
    app::{
        CortlandApp,
        song_drag::{SongDropTarget, drop_highlight, song_drop_zone},
    },
    artwork::CoverImage,
    assets::CortlandIcon,
    components::{
        artwork_intent::ArtworkIntentTarget,
        favorite_glyph::favorite_glyph,
        glass::{ArtworkReveal, SpringIconButton, icon},
        image_replacement::image_replacement,
        item_menu::MenuTarget,
        loading_indicator::loading_indicator,
        scroll_edge_blur::{scroll_handle, vertical_scroll_viewport},
        tooltip::{TooltipHint, hover_with_tooltip},
        viewport_run::viewport_run,
    },
    theme::{CortlandTheme, RADIUS_FULL, STAGE_SCROLL_EDGE_LENGTHS},
    views::search::render_search_box,
};
use cortland_core::{Collection, SidebarItem};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{cell::Cell, rc::Rc, time::Duration};

#[cfg(target_os = "macos")]
use crate::theme::{TRAFFIC_LIGHT_CLEAR_BOTTOM, TRAFFIC_LIGHT_CLEAR_GAP};

const COVER_ROW_HEIGHT: Pixels = px(32.);
const ROW_GAP: Pixels = px(2.);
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
    let active_collection_id = app
        .active_collection()
        .filter(|_| app.stage_view() == crate::app::StageView::Collection)
        .map(|collection| collection.id.clone())
        .unwrap_or_default();
    let pins_expanded = app.pins_expanded();
    let pins: Vec<_> = app.pinned_playlists().collect();
    let pin_motion = PINS_SPRING.with_travel(!theme.reduce_motion);
    let pins_open_t = spring(
        "sidebar-pins-open",
        f32::from(pins_expanded),
        pin_motion,
        window,
        cx,
    )
    .clamp(0., 1.);
    let pins_height = spring(
        "sidebar-pins-height",
        if pins_expanded {
            if pins.is_empty() {
                28. * expansion
            } else {
                pins.len() as f32 * 34.
            }
        } else {
            0.
        },
        pin_motion,
        window,
        cx,
    )
    .max(0.);
    let scroll = scroll_handle("sidebar-scroll-handle", window, cx);
    app.scroll_during_drag(&scroll, Edges::default());
    let new_playlist = SongDropTarget::NewPlaylist;
    let new_playlist_highlight = drop_highlight(
        app,
        "sidebar-new-playlist",
        &new_playlist,
        px(9.),
        window,
        cx,
    );

    let metrics = app.viewport_metrics(window);
    let menu_inset = app.app_menu_inset(window);
    let chrome = sidebar_chrome(expansion, menu_inset, window, &theme);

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
        .child(render_account_footer(app, window, cx))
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
                        .gap(ROW_GAP)
                        .children(navigation_rows(0,app,window,cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ROW_GAP)
                        .child(section_label(crate::labels::LIBRARY.text(), &theme, expansion))
                        .child(
                            SpringNavRow::new(
                                "pins-toggle",
                                crate::labels::PINS.text(),
                                CortlandIcon::Pin,
                                false,
                                theme,
                                expansion,
                                cx.listener(|this, _, _, cx| this.toggle_pins(cx)),
                            )
                            .with_disclosure(pins_open_t),
                        )
                        .when(pins_height > 0. && pins_open_t > 0., |parent| {
                            parent.child(
                                div()
                                    .overflow_hidden()
                                    .h(px(pins_height))
                                    .opacity(pins_open_t)
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .when(pins.is_empty(), |panel| {
                                        panel.child(
                                            div().pl_2().py_1().text_xs().text_color(theme.text_secondary)
                                                .child(if app.pins_loading() {
                                                    loading_indicator(&theme, theme.text_secondary)
                                                } else if app.pins_failed() {
                                                    gpui_kit::base::Link::new("retry-pins")
                                                        .child(crate::labels::RETRY_PINS.text())
                                                        .on_activate(cx.listener(|this, _, _, cx| this.load_playlist_pins(cx)))
                                                        .into_any_element()
                                                } else {
                                                    div().child(crate::labels::EMPTY_PINS.text()).into_any_element()
                                                }),
                                        )
                                    })
                                    .children(pins.into_iter().map(|pin| {
                                        sidebar_playlist(app, pin, "pin", active_collection_id == pin.id, window, cx)
                                    })),
                            )
                        })
                        .children(navigation_rows(1,app,window,cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ROW_GAP)
                        .child(
                            song_drop_zone(div(), new_playlist, cx.weak_entity())
                                .relative()
                                .flex()
                                .items_center()
                                .children(new_playlist_highlight)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(section_label(crate::labels::PLAYLISTS.text(), &theme, expansion)),
                                )
                                .when(app.can_create_playlist(), |header| {
                                    header
                                        .child(
                                            SpringIconButton::new(
                                                "nav-new-playlist",
                                                CortlandIcon::Plus,
                                                24.,
                                                13.,
                                                false,
                                                theme.text_secondary,
                                                theme.sidebar_item_active,
                                                theme.sidebar_item_hover,
                                                cx.listener(|app, _, window, cx| {
                                                    app.open_new_playlist(Vec::new(), window, cx);
                                                }),
                                            )
                                            .tooltip(crate::labels::NEW_PLAYLIST.text(), theme),
                                        )
                                        .child(div().flex_basis(px(0.)).flex_grow(1. - expansion))
                                }),
                        )
                        .children(navigation_rows(2,app,window,cx))
                        .children(playlist_rows(app, &active_collection_id, window, cx))
                        .when(expansion > 0.5 && app.personal_playlists_error().is_some(), |list| {
                            list.child(gpui_kit::base::Link::new("retry-sidebar-playlists")
                                .px_2().py_1().text_xs().text_color(theme.text_secondary)
                                .child(crate::labels::RETRY_PLAYLISTS.text())
                                .on_activate(cx.listener(|app, _, _, cx| app.load_personal_playlists(cx))))
                        })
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
                .pt(menu_inset + SIDEBAR_CONTENT_TOP)
                .px_2p5()
                .pb_2()
                .child(render_search_box(app, window, cx)),
        )
}

pub(crate) fn sidebar_item(
    item: SidebarItem,
) -> (&'static str, &'static str, CortlandIcon, SidebarNav) {
    match item {
        SidebarItem::Home => (
            "nav-home",
            crate::labels::HOME.text(),
            CortlandIcon::Home,
            SidebarNav::Home,
        ),
        SidebarItem::New => (
            "nav-new",
            crate::labels::NEW_MUSIC.text(),
            CortlandIcon::NewGrid,
            SidebarNav::New,
        ),
        SidebarItem::Radio => (
            "nav-radio",
            crate::labels::RADIO.text(),
            CortlandIcon::Radio,
            SidebarNav::Radio,
        ),
        SidebarItem::RecentlyAdded => (
            "nav-recent",
            crate::labels::RECENT.text(),
            CortlandIcon::Clock,
            SidebarNav::RecentlyAdded,
        ),
        SidebarItem::Artists => (
            "nav-artists",
            crate::labels::ARTISTS.text(),
            CortlandIcon::Artists,
            SidebarNav::Artists,
        ),
        SidebarItem::Albums => (
            "nav-albums",
            crate::labels::ALBUMS.text(),
            CortlandIcon::Albums,
            SidebarNav::Albums,
        ),
        SidebarItem::Songs => (
            "nav-songs",
            crate::labels::SONGS.text(),
            CortlandIcon::Songs,
            SidebarNav::Songs,
        ),
        SidebarItem::MadeForYou => (
            "nav-made-for-you",
            crate::labels::MADE_FOR_YOU.text(),
            CortlandIcon::MadeForYou,
            SidebarNav::MadeForYou,
        ),
        SidebarItem::AllPlaylists => (
            "nav-all-playlists",
            crate::labels::ALL_PLAYLISTS.text(),
            CortlandIcon::AllPlaylists,
            SidebarNav::AllPlaylists,
        ),
        SidebarItem::FavoriteSongs => (
            "nav-favorites",
            crate::labels::FAVORITES.text(),
            CortlandIcon::StarOutline,
            SidebarNav::FavoriteSongs,
        ),
    }
}
fn navigation_rows(
    group: usize,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Vec<Div> {
    let appearance = &app.app_settings().appearance;
    appearance
        .ordered_items(SidebarItem::GROUPS[group])
        .into_iter()
        .filter_map(|item| {
            let (id, label, icon, nav) = sidebar_item(item);
            let glyph = if item == SidebarItem::FavoriteSongs {
                NavGlyph::Favorite
            } else {
                NavGlyph::Icon(icon)
            };
            let row = SpringNavRow::navigation(id, label, glyph, nav, app, cx).visible(
                item.visible(&appearance.sidebar_entries),
                window,
                cx,
            )?;
            let target = match item {
                SidebarItem::Songs => SongDropTarget::Library,
                SidebarItem::FavoriteSongs => SongDropTarget::Favorites,
                _ => return Some(row),
            };
            let highlight = drop_highlight(app, id, &target, px(9.), window, cx);
            Some(
                song_drop_zone(row, target, cx.weak_entity())
                    .relative()
                    .children(highlight),
            )
        })
        .collect()
}

pub(crate) fn account_avatar(
    id: &'static str,
    image: Option<crate::artwork::ArtworkWithBleed>,
    avatar_size: Pixels,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let avatar = image_replacement(
        id,
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(
                CortlandIcon::User,
                rems(0.8125).to_pixels(window.rem_size()),
                theme.text_secondary,
            )),
        image,
        size(avatar_size, avatar_size),
        theme.reduce_motion,
        window,
        cx,
    );

    div()
        .size(avatar_size)
        .flex_none()
        .rounded(RADIUS_FULL)
        .overflow_hidden()
        .bg(theme.sidebar_item_active)
        .child(avatar.size_full())
}

fn render_account_footer(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    let expansion = app.sidebar_expansion();
    let open = app.account_menu_open();
    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    let state = window.use_keyed_state("sidebar-account-hover", cx, |_, _| false);
    let hovered = *state.read(cx);
    let highlight = spring(
        "sidebar-account-highlight",
        if open { 1. } else { 0.65 * f32::from(hovered) },
        ITEM_HOVER_SPRING.with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let name = app.account_name().map(SharedString::from);
    let fallback = app.account_label();
    let name_opacity = spring(
        "sidebar-account-name",
        f32::from(name.is_some()),
        ITEM_ACTIVE_SPRING.with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let bounds = window
        .use_keyed_state("sidebar-account-bounds", cx, |_, _| {
            Rc::new(Cell::new(Bounds::<Pixels>::default()))
        })
        .read(cx)
        .clone();
    let trigger_bounds = bounds.clone();
    let keyboard_bounds = bounds.clone();
    let avatar_size = rems(1.5).to_pixels(window.rem_size());

    div()
        .flex_none()
        .px_2p5()
        .py_1p5()
        .on_children_prepainted(move |children, _, _| bounds.set(children[0]))
        .child(
            div()
                .id("sidebar-account")
                .role(Role::Button)
                .aria_label(name.clone().unwrap_or_else(|| fallback.into()))
                .aria_expanded(open)
                .focusable()
                .tab_stop(true)
                .focus_visible(|row| row.opacity(0.76))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2p5()
                .pl(rems(0.25 + (1. - expansion) * 0.375))
                .pr_1()
                .py_1p5()
                .rounded_md()
                .bg(theme.sidebar_item_active.opacity(highlight))
                .map(|row| {
                    hover_with_tooltip(
                        row,
                        (expansion == 0. && !open)
                            .then(|| TooltipHint::new(crate::labels::ACCOUNT.text(), theme)),
                        hovered,
                        move |entered, _, cx| {
                            state.update(cx, |value, cx| {
                                *value = *entered;
                                cx.notify();
                            })
                        },
                    )
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.toggle_account_menu(trigger_bounds.clone(), window, cx);
                }))
                .on_key_down(cx.listener(move |app, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space")
                        && !event.keystroke.modifiers.modified()
                    {
                        cx.stop_propagation();
                        window.prevent_default();
                        if !event.is_held {
                            app.toggle_account_menu(keyboard_bounds.clone(), window, cx);
                        }
                    }
                }))
                .child(account_avatar(
                    "sidebar-account-avatar",
                    app.account_avatar(),
                    avatar_size,
                    theme,
                    window,
                    cx,
                ))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .opacity(expansion)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary.alpha(0.88))
                        .child(div().truncate().opacity(1. - name_opacity).child(fallback))
                        .when_some(name, |label, name| {
                            label.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .truncate()
                                    .opacity(name_opacity)
                                    .child(name),
                            )
                        }),
                ),
        )
}

/// Playlists listed below their heading. Favorites has a row of its own when visible.
fn listed_playlists(app: &CortlandApp) -> impl Iterator<Item = &Collection> {
    let favorite = app
        .favorite_playlist_id()
        .filter(|_| app.app_settings().appearance.sidebar_entries.favorite_songs);
    app.personal_playlists()
        .into_iter()
        .filter(move |playlist| favorite != Some(playlist.id.as_str()))
}

fn playlist_rows(
    app: &CortlandApp,
    active: &str,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Vec<AnyElement> {
    if window.is_a11y_active() {
        return listed_playlists(app)
            .map(|playlist| {
                sidebar_playlist(app, playlist, "playlist", playlist.id == active, window, cx)
                    .into_any_element()
            })
            .collect();
    }
    let mut len = 0;
    let mut selected = None;
    for (row, playlist) in listed_playlists(app).enumerate() {
        if playlist.id == active {
            selected = Some(row);
        }
        len = row + 1;
    }
    if len == 0 {
        return Vec::new();
    }
    let gap = window.pixel_snap(ROW_GAP);
    let pitch = window.pixel_snap(COVER_ROW_HEIGHT) + gap;
    let entity = cx.weak_entity();
    let run = viewport_run(len, pitch, gap, px(96.), move |nearby, window, cx| {
        entity
            .update(cx, |app, cx| {
                // Keep the active row mounted so its selection motion survives scrolling.
                let last = selected.map_or(nearby.end, |row| nearby.end.max(row + 1));
                listed_playlists(app)
                    .enumerate()
                    .take(last)
                    .filter(|(row, _)| nearby.contains(row) || selected == Some(*row))
                    .map(|(row, playlist)| {
                        let active = selected == Some(row);
                        let element =
                            sidebar_playlist(app, playlist, "playlist", active, window, cx);
                        (row, element.into_any_element())
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    vec![run.into_any_element()]
}

fn sidebar_playlist(
    app: &CortlandApp,
    playlist: &Collection,
    group: &str,
    active: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let id = playlist.id.clone();
    let row_id = SharedString::from(format!("{group}-{id}"));
    let target = SongDropTarget::Playlist(id.clone());
    let highlight = drop_highlight(app, row_id.clone(), &target, px(9.), window, cx);
    let dimmed = spring(
        ("sidebar-drop-unavailable", row_id.clone()),
        f32::from(app.drop_unavailable(&target)),
        ITEM_ACTIVE_SPRING.with_travel(!app.theme().reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    song_drop_zone(div(), target, cx.weak_entity())
        .relative()
        .flex_none()
        .opacity(1. - 0.55 * dimmed)
        .children(app.demand_cover(
            &id,
            playlist.artwork_url.as_deref(),
            rems(1.5).to_pixels(window.rem_size()),
            cx,
        ))
        .children(
            playlist
                .artwork_url
                .is_none()
                .then(|| app.demand_registered_cover(&id, cx))
                .flatten(),
        )
        .child(
            SidebarCoverRow::new(
                row_id,
                playlist.title.clone(),
                (app.cover_for(&id), app.placeholder_cover()),
                active,
                app.theme(),
                app.sidebar_expansion(),
                cx.listener(move |app, _, _, cx| app.select_collection(&id, cx)),
            )
            .for_collection(Some(playlist), cx.weak_entity()),
        )
        .children(highlight)
}

fn sidebar_chrome(
    expansion: f32,
    menu_inset: Pixels,
    window: &Window,
    theme: &CortlandTheme,
) -> Option<(Background, Background)> {
    let (top_opacity, start, end) = if menu_inset > Pixels::ZERO {
        (
            0.,
            Pixels::ZERO,
            menu_inset + rems(1.).to_pixels(window.rem_size()),
        )
    } else {
        #[cfg(target_os = "macos")]
        {
            if expansion == 1.0 {
                return None;
            }
            (
                expansion,
                TRAFFIC_LIGHT_CLEAR_BOTTOM,
                TRAFFIC_LIGHT_CLEAR_BOTTOM + TRAFFIC_LIGHT_CLEAR_GAP * 2.,
            )
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = expansion;
            return None;
        }
    };

    let height = f32::from(window.viewport_size().height).max(1.0);
    let fade_start = (f32::from(start) / height).clamp(0.0, 1.0);
    let fade_end = (f32::from(end) / height).clamp(0.0, 1.0);
    let gradient = |color: Hsla| {
        linear_gradient(
            180.0,
            linear_color_stop(color.opacity(top_opacity), fade_start),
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

enum NavGlyph {
    Icon(CortlandIcon),
    Favorite,
}

impl From<CortlandIcon> for NavGlyph {
    fn from(icon: CortlandIcon) -> Self {
        Self::Icon(icon)
    }
}

#[derive(IntoElement)]
struct SpringNavRow {
    id: SharedString,
    label: SharedString,
    glyph: NavGlyph,
    active: bool,
    theme: CortlandTheme,
    labels: f32,
    on_click: Option<ClickHandler>,
    disclosure: Option<f32>,
    destination: Option<(WeakEntity<CortlandApp>, SidebarNav)>,
}

impl SpringNavRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        glyph: impl Into<NavGlyph>,
        active: bool,
        theme: CortlandTheme,
        labels: f32,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            glyph: glyph.into(),
            active,
            theme,
            labels,
            on_click: Some(Box::new(on_click)),
            disclosure: None,
            destination: None,
        }
    }

    fn navigation(
        id: &'static str,
        label: &'static str,
        glyph: NavGlyph,
        nav: SidebarNav,
        app: &CortlandApp,
        cx: &Context<CortlandApp>,
    ) -> Self {
        let mut row = Self::new(
            id,
            label,
            glyph,
            app.active_nav() == nav,
            app.theme(),
            app.sidebar_expansion(),
            cx.listener(move |app, _, _, cx| app.select_nav(nav, cx)),
        );
        if !row.active {
            row.destination = Some((cx.weak_entity(), nav));
        }
        row
    }

    fn with_disclosure(mut self, open: f32) -> Self {
        self.disclosure = Some(open);
        self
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
                self.on_click = None;
                self.destination = None;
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
            ITEM_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("sb-nav-at", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ITEM_ACTIVE_SPRING.with_travel(!self.theme.reduce_motion),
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
        let glyph = match self.glyph {
            NavGlyph::Icon(glyph) => icon(glyph, px(15.), self.theme.accent_text.alpha(icon_alpha))
                .flex_none()
                .into_any_element(),
            NavGlyph::Favorite => favorite_glyph(
                "sidebar-favorites-glyph",
                true,
                hovered && self.on_click.is_some(),
                px(15.),
                self.theme,
                window,
                cx,
            )
            .opacity(icon_alpha)
            .into_any_element(),
        };

        div()
            .id(self.id)
            .role(Role::Button)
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
                    (self.labels == 0.0).then(|| TooltipHint::new(self.label.clone(), self.theme)),
                    hovered,
                    move |entered, _, cx| {
                        if let Some((app, nav)) = &self.destination {
                            let _ =
                                app.update(cx, |app, cx| app.sidebar_intent(*nav, *entered, cx));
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
            .when_some(self.on_click, |row, click| row.on_click(click))
            .when_some(self.disclosure, |row, open| {
                row.relative().child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .flex()
                        .items_center()
                        .opacity(self.labels)
                        .child(
                            div()
                                .relative()
                                .size(px(9.))
                                .child(div().absolute().opacity(1. - open).child(icon(
                                    CortlandIcon::ChevronRight,
                                    px(9.),
                                    self.theme.text_muted,
                                )))
                                .child(div().absolute().opacity(open).child(icon(
                                    CortlandIcon::ChevronDown,
                                    px(9.),
                                    self.theme.text_muted,
                                ))),
                        ),
                )
            })
            .child(glyph)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .opacity(self.labels)
                    .truncate()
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
    cover: (CoverImage, CoverImage),
    active: bool,
    theme: CortlandTheme,
    labels: f32,
    on_click: ClickHandler,
    prefetch: Option<ArtworkIntentTarget>,
    menu: Option<(MenuTarget, WeakEntity<CortlandApp>)>,
}

impl SidebarCoverRow {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cover: (CoverImage, CoverImage),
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
            menu: None,
        }
    }

    fn for_collection(
        mut self,
        collection: Option<&Collection>,
        app: WeakEntity<CortlandApp>,
    ) -> Self {
        if let Some(collection) = collection {
            self.menu = Some((MenuTarget::collection(collection), app.clone()));
            self.prefetch = Some(ArtworkIntentTarget::new(app, &collection.id));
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
            ITEM_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("sb-pin-at", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ITEM_ACTIVE_SPRING.with_travel(!self.theme.reduce_motion),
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
            .role(Role::Button)
            .aria_label(self.label.clone())
            .h(COVER_ROW_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.5))
            .pl(px(5.5 + (1.0 - self.labels) * 4.0 + nudge_x))
            .pr_2p5()
            .rounded(px(9.))
            .bg(bg)
            .cursor_pointer()
            .when_some(self.prefetch.as_ref(), |row, target| {
                target.track_pointer(row)
            })
            .map(|row| {
                hover_with_tooltip(
                    row,
                    (self.labels == 0.0).then(|| TooltipHint::new(self.label.clone(), self.theme)),
                    hovered,
                    move |entered, _, cx| {
                        if let Some(target) = &self.prefetch {
                            target.hover_changed(*entered, cx);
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
            .when_some(self.menu, |row, (target, app)| target.bind(row, app))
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
                    .truncate()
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
