use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::icon,
        liquid_glass::{GlassClarity, GlassKind, LiquidGlass},
        loading_indicator::{delayed_loading_opacity, loading_indicator},
        scroll_edge_blur::{ScrollEdgeSurface, vertical_scroll_viewport},
    },
    theme::{
        COMPACT_SCROLL_EDGE_LENGTHS, CortlandTheme, ITEM_MENU_ICON_SIZE, ITEM_MENU_INSET,
        ITEM_MENU_RADIUS,
    },
};
use cortland_core::{ArtistTopSong, Collection, DiscoveryLink, QueuePlacement, SearchResultId};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;
use std::{cell::Cell, rc::Rc};

const OPEN_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.84);
const CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(120)).with_damping(0.94);
const ROW_SPRING: Spring = Spring::new(Duration::from_millis(150)).with_damping(0.9);
const ROW_HEIGHT: Rems = rems(1.95);
const WIDTH: Rems = rems(17.);

#[derive(Clone)]
pub(crate) struct MenuTarget {
    pub item: SearchResultId,
    pub queue_row: Option<(u64, usize)>,
    pub playlist_row: Option<(String, usize)>,
    pub artist_song: Option<(String, ArtistTopSong)>,
    pub music_video: Option<DiscoveryLink>,
}

impl MenuTarget {
    pub fn new(item: SearchResultId) -> Self {
        Self {
            item,
            queue_row: None,
            playlist_row: None,
            artist_song: None,
            music_video: None,
        }
    }

    pub fn collection(collection: &Collection) -> Self {
        Self::new(SearchResultId::collection(collection))
    }

    pub fn artist(id: &str) -> Self {
        Self::new(SearchResultId::Artist(id.to_owned()))
    }

    pub fn song(id: &str) -> Self {
        Self::new(SearchResultId::Song(id.to_owned()))
    }

    pub fn queue_song(id: &str, generation: u64, occurrence: usize) -> Self {
        let mut target = Self::song(id);
        target.queue_row = Some((generation, occurrence));
        target
    }

    pub fn artist_song(artist: &str, song: &ArtistTopSong) -> Self {
        let mut target = Self::song(song.playback_id());
        target.artist_song = Some((artist.to_owned(), song.clone()));
        target
    }

    pub fn collection_id(&self) -> Option<&str> {
        match &self.item {
            SearchResultId::Album(id) | SearchResultId::Playlist(id) => Some(id),
            _ => None,
        }
    }

    pub fn music_video(video: &DiscoveryLink) -> Self {
        let mut target = Self::new(SearchResultId::MusicVideo(video.id.clone()));
        target.music_video = Some(video.clone());
        target
    }

    pub fn bind<E: InteractiveElement>(self, element: E, app: WeakEntity<CortlandApp>) -> E {
        element.on_mouse_down(MouseButton::Right, menu_trigger(app, self))
    }
}

#[derive(Clone)]
pub(crate) enum MenuAction {
    ToggleVideo { playing: bool },
    Queue(QueuePlacement),
    MoveQueue(QueuePlacement),
    RemoveFromQueue,
    Shuffle,
    AddToLibrary,
    Playlists,
    AppendTo(String),
    Back,
    RemoveFromPlaylist,
    PinPlaylist(bool),
    SuggestLess,
    Favorite,
    Settings,
}

impl MenuAction {
    fn icon(&self) -> CortlandIcon {
        match self {
            Self::ToggleVideo { playing: true } => CortlandIcon::Pause,
            Self::ToggleVideo { playing: false } => CortlandIcon::Play,
            Self::Queue(QueuePlacement::Next) | Self::MoveQueue(QueuePlacement::Next) => {
                CortlandIcon::ListStart
            }
            Self::Queue(QueuePlacement::Last) | Self::MoveQueue(QueuePlacement::Last) => {
                CortlandIcon::ListEnd
            }
            Self::Shuffle => CortlandIcon::Shuffle,
            Self::AddToLibrary => CortlandIcon::Plus,
            Self::Playlists => CortlandIcon::ListPlus,
            Self::AppendTo(_) => CortlandIcon::AllPlaylists,
            Self::Back => CortlandIcon::ChevronLeft,
            Self::RemoveFromPlaylist | Self::RemoveFromQueue => CortlandIcon::ListMinus,
            Self::PinPlaylist(true) => CortlandIcon::Pin,
            Self::PinPlaylist(false) => CortlandIcon::PinOff,
            Self::SuggestLess => CortlandIcon::ThumbsDown,
            Self::Favorite => CortlandIcon::HeartOutline,
            Self::Settings => CortlandIcon::Settings,
        }
    }
}

pub(crate) struct MenuRow {
    label: SharedString,
    glyph: Option<CortlandIcon>,
    action: Option<MenuAction>,
}

impl MenuRow {
    pub fn new(label: impl Into<SharedString>, action: MenuAction) -> Self {
        Self::action(label, action, true)
    }

    pub fn action(label: impl Into<SharedString>, action: MenuAction, enabled: bool) -> Self {
        Self {
            label: label.into(),
            glyph: Some(action.icon()),
            action: enabled.then_some(action),
        }
    }

    pub fn disabled(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            glyph: None,
            action: None,
        }
    }
}

#[derive(Clone)]
pub(crate) enum MenuSubject {
    Item(Rc<MenuTarget>),
    Account(Rc<Cell<Bounds<Pixels>>>),
}

#[derive(Default)]
pub(crate) struct ItemMenu {
    pub subject: Option<MenuSubject>,
    pub position: Point<Pixels>,
    pub previous_focus: Option<FocusHandle>,
    pub open: bool,
    pub pending: bool,
    pub playlists: bool,
    pub selected: Option<usize>,
    pub error: Option<String>,
    pub message: Option<&'static str>,
    pub serial: u64,
    pub scroll: ScrollHandle,
}

pub(crate) type MenuTrigger = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

pub(crate) fn menu_trigger(app: WeakEntity<CortlandApp>, target: MenuTarget) -> MenuTrigger {
    Box::new(move |event, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        let _ = app.update(cx, |app, cx| {
            app.open_item_menu(target.clone(), event.position, window, cx)
        });
    })
}

impl CortlandApp {
    pub(crate) fn handle_item_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(subject) = self
            .item_menu
            .subject
            .clone()
            .filter(|_| self.item_menu.open)
        else {
            return false;
        };
        cx.stop_propagation();
        let rows = self.item_menu_rows(&subject, cx);
        let selected = self.item_menu.selected;
        match event.keystroke.key.as_str() {
            "escape" => self.close_item_menu(window, cx),
            "left" if self.item_menu.playlists => {
                self.run_menu_action(MenuAction::Back, &subject, window, cx)
            }
            key @ ("enter" | "space" | "right") => {
                if let Some(action) = selected.and_then(|index| rows.get(index)?.action.clone())
                    && (key != "right" || matches!(action, MenuAction::Playlists))
                {
                    self.run_menu_action(action, &subject, window, cx);
                }
            }
            key @ ("up" | "down") => {
                let reverse = key == "up";
                let start = selected.unwrap_or(if reverse { 0 } else { rows.len() - 1 });
                let next = (1..=rows.len())
                    .map(|offset| {
                        let offset = if reverse { rows.len() - offset } else { offset };
                        (start + offset) % rows.len()
                    })
                    .find(|&index| rows[index].action.is_some());
                self.item_menu.selected = next;
                if let Some(index) = next {
                    self.item_menu.scroll.scroll_to_item(index);
                }
                cx.notify();
            }
            _ => {}
        }
        true
    }
}

pub(crate) fn render_item_menu(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<AnyElement> {
    let menu = &app.item_menu;
    let theme = app.theme();
    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    let motion = if menu.open { OPEN_SPRING } else { CLOSE_SPRING };
    let progress = spring(
        "item-menu-open",
        f32::from(menu.open),
        motion.with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let subject = menu
        .subject
        .as_ref()
        .filter(|_| menu.open || progress > 0.01)?;
    let rows = app.item_menu_rows(subject, cx);
    let account_anchor = match subject {
        MenuSubject::Account(bounds) => Some(bounds.clone()),
        MenuSubject::Item(_) => None,
    };
    let loading = menu.open && app.item_menu_loading(subject);
    let rem = window.rem_size();
    let row_height = ROW_HEIGHT.to_pixels(rem);
    let inset = ITEM_MENU_INSET.to_pixels(rem);
    let width = (if account_anchor.is_some() {
        rems(10.)
    } else {
        WIDTH
    })
    .to_pixels(rem)
    .min(window.viewport_size().width - 2. * inset)
    .max(px(1.));
    let footer = menu.error.as_deref().or(menu.message);
    let extra_rows = f32::from(loading) + if footer.is_some() { 2. } else { 0. };
    let height = (row_height * (rows.len() as f32 + extra_rows) + 2. * inset)
        .min(window.viewport_size().height - 2. * inset)
        .max(px(1.));
    let radius = ITEM_MENU_RADIUS
        .to_pixels(rem)
        .min(width.min(height) * 0.25);
    let loading_alpha = if loading {
        delayed_loading_opacity(
            "item-menu-loading-delay".into(),
            Duration::from_millis(180),
            reduce_motion,
            window,
            cx,
        )
    } else {
        0.
    };
    let (backdrop, backdrop_id) = app.active_backdrop();
    let content = div()
        .id("item-menu-rows")
        .track_scroll(&menu.scroll)
        .size_full()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            let action = row
                .action
                .filter(|_| menu.open && (!menu.pending || account_anchor.is_some()));
            let on_click = action.map(|action| {
                let subject = subject.clone();
                cx.listener(move |app, _, window, cx| {
                    app.run_menu_action(action.clone(), &subject, window, cx);
                })
            });
            ItemMenuRow {
                id: format!(
                    "item-menu-{}-{}-{index}-{}",
                    menu.serial, menu.playlists, row.label
                )
                .into(),
                label: row.label,
                glyph: row.glyph,
                selected: menu.selected == Some(index),
                theme,
                on_click: on_click.map(|handler| Box::new(handler) as _),
            }
        }))
        .when(loading, |content| {
            content.child(
                div()
                    .id("item-menu-loading")
                    .role(Role::Status)
                    .aria_label("Working")
                    .h(ROW_HEIGHT)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(loading_alpha)
                    .child(loading_indicator(&theme, theme.text_secondary)),
            )
        })
        .when_some(footer, |content, message| {
            content.child(
                div()
                    .id("item-menu-status")
                    .role(Role::Status)
                    .min_h(row_height)
                    .px_2()
                    .py_1()
                    .flex_none()
                    .text_color(if menu.error.is_some() {
                        theme.accent_text
                    } else {
                        theme.text_secondary
                    })
                    .child(message.to_owned()),
            )
        });
    let outside_anchor = account_anchor.clone();
    let panel = div()
        .id("item-context-menu")
        .opacity(progress)
        .text_sm()
        .when(menu.open, |panel| {
            panel
                .role(Role::Menu)
                .aria_label(if account_anchor.is_some() {
                    "Account"
                } else {
                    "Music actions"
                })
                .occlude()
                .on_mouse_down_out(cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                    if !outside_anchor.as_ref().is_some_and(|bounds| {
                        event.button == MouseButton::Left && bounds.get().contains(&event.position)
                    }) {
                        app.close_item_menu(window, cx);
                    }
                }))
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        })
        .child(
            LiquidGlass::new("item-menu-glass", GlassKind::Menu, theme)
                .clarity(GlassClarity::Tinted)
                .glass_size(width.into(), height.into())
                .animate_height(OPEN_SPRING, window.viewport_size().height - 2. * inset)
                .radius(radius)
                .backdrop(backdrop, backdrop_id)
                .child(
                    div().size_full().p(ITEM_MENU_INSET).child(
                        vertical_scroll_viewport(
                            content,
                            &menu.scroll,
                            ScrollEdgeSurface::Glass {
                                fallback: theme.glass_tinted,
                            },
                            COMPACT_SCROLL_EDGE_LENGTHS,
                        )
                        .size_full(),
                    ),
                ),
        );

    let anchor = if let Some(bounds) = account_anchor {
        anchored()
            .anchor(Anchor::BottomLeft)
            .attach(bounds.get(), Anchor::TopLeft)
            .offset(point(px(0.), -inset + px((1. - progress) * 4.)))
    } else {
        anchored()
            .position(menu.position)
            .offset(point(px(0.), px((1. - progress) * 4.)))
    };
    Some(
        deferred(anchor.snap_to_window_with_margin(inset).child(panel))
            .with_priority(3)
            .into_any_element(),
    )
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
struct ItemMenuRow {
    id: SharedString,
    label: SharedString,
    glyph: Option<CortlandIcon>,
    selected: bool,
    theme: CortlandTheme,
    on_click: Option<ClickHandler>,
}

impl RenderOnce for ItemMenuRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "interaction"),
            cx,
            |_, _| (false, false),
        );
        let (hovered, pressed) = *state.read(cx);
        let enabled = self.on_click.is_some();
        let foreground = if enabled {
            self.theme.text_primary
        } else {
            self.theme.text_muted
        };
        let icon_size = ITEM_MENU_ICON_SIZE.to_pixels(window.rem_size());
        let travel = !self.theme.reduce_motion && !cx.reduce_motion();
        let motion = ROW_SPRING.with_travel(travel);
        let highlight = spring(
            (self.id.clone(), "highlight"),
            f32::from(enabled && (hovered || self.selected)),
            motion,
            window,
            cx,
        );
        let press = spring(
            (self.id.clone(), "press"),
            f32::from(enabled && pressed),
            motion,
            window,
            cx,
        );
        let hover_state = state.clone();
        let down_state = state.clone();
        div()
            .id(self.id)
            .role(Role::MenuItem)
            .aria_label(self.label.clone())
            .when(self.selected && enabled, |row| row.aria_active_descendant())
            .h(ROW_HEIGHT)
            .flex_none()
            .px_2()
            .rounded_md()
            .flex()
            .items_center()
            .gap_2()
            .bg(self
                .theme
                .row_hover
                .opacity((highlight + 0.35 * press).clamp(0., 1.)))
            .text_color(foreground)
            .when_some(self.on_click, |row, click| {
                row.cursor_pointer()
                    .on_hover(move |hovered, _, cx| {
                        hover_state.update(cx, |state, cx| {
                            state.0 = *hovered;
                            if !hovered {
                                state.1 = false;
                            }
                            cx.notify();
                        })
                    })
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        down_state.update(cx, |state, cx| {
                            state.1 = true;
                            cx.notify();
                        })
                    })
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                        state.update(cx, |state, cx| {
                            state.1 = false;
                            cx.notify();
                        })
                    })
                    .on_click(click)
            })
            .when_some(self.glyph, |row, glyph| {
                row.child(icon(glyph, icon_size, foreground).flex_none())
            })
            .child(div().min_w_0().truncate().child(self.label))
    }
}
