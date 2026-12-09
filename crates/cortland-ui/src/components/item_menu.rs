use crate::{
    app::CortlandApp,
    artwork::CoverImage,
    assets::CortlandIcon,
    components::{
        favorite_glyph::favorite_glyph,
        glass::icon,
        liquid_glass::{GlassClarity, GlassKind, LiquidGlass},
        playback_glyph::{queue_action_emphasis, queue_action_glyph},
        scroll_edge_blur::{ScrollEdgeSurface, vertical_scroll_viewport},
        tooltip::{TooltipHint, hover_with_tooltip},
    },
    theme::{
        COMPACT_SCROLL_EDGE_LENGTHS, CortlandTheme, ITEM_MENU_ARTWORK_SIZE,
        ITEM_MENU_DIVIDER_PADDING, ITEM_MENU_DIVIDER_THICKNESS, ITEM_MENU_ICON_GAP,
        ITEM_MENU_ICON_SIZE, ITEM_MENU_INSET, ITEM_MENU_MAX_WIDTH, ITEM_MENU_QUICK_SIZE,
        ITEM_MENU_RADIUS, ITEM_MENU_ROW_HEIGHT, ITEM_MENU_ROW_PADDING, ITEM_MENU_SUBMENU_GAP,
        ITEM_MENU_SUBTITLE_LINE_HEIGHT, ITEM_MENU_SUBTITLE_ROW_HEIGHT, ITEM_MENU_SUBTITLE_SIZE,
        ITEM_MENU_TEXT_LINE_HEIGHT, ITEM_MENU_TEXT_SIZE, ITEM_MENU_VERTICAL_INSET, ui_font,
    },
};
use cortland_core::{ArtistTopSong, Collection, DiscoveryLink, QueuePlacement, SearchResultId};
use gpui_kit::{
    base::{ElementExt, Placement, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;
use std::{cell::Cell, rc::Rc};

const OPEN_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.84);
const CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(120)).with_damping(0.94);
const SUBMENU_CLOSE_DELAY: Duration = Duration::from_millis(180);
const ROW_SPRING: Spring = Spring::new(Duration::from_millis(150)).with_damping(0.9);

#[derive(Clone)]
pub(crate) struct MenuTarget {
    pub item: SearchResultId,
    pub queue_row: Option<(u64, usize)>,
    pub collection_row: Option<(String, usize)>,
    pub now_playing: bool,
    pub artist_song: Option<(String, ArtistTopSong)>,
    pub music_video: Option<DiscoveryLink>,
}

impl MenuTarget {
    pub fn new(item: SearchResultId) -> Self {
        Self {
            item,
            queue_row: None,
            collection_row: None,
            now_playing: false,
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

    pub fn playing_song(id: &str) -> Self {
        let mut target = Self::song(id);
        target.now_playing = true;
        target
    }

    pub fn collection_song(id: &str, collection: &str, index: usize) -> Self {
        let mut target = Self::song(id);
        target.collection_row = Some((collection.to_owned(), index));
        target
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

    pub fn id(&self) -> &str {
        match &self.item {
            SearchResultId::Album(id)
            | SearchResultId::Playlist(id)
            | SearchResultId::Song(id)
            | SearchResultId::Artist(id)
            | SearchResultId::MusicVideo(id) => id,
        }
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

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Play,
    ToggleMedia { playing: bool },
    GoToAlbum(String),
    GoToArtist { id: Option<String>, name: String },
    ShowPlayingContext,
    Share,
    CopyLink,
    OpenInAppleMusic,
    Queue(QueuePlacement),
    MoveQueue(QueuePlacement),
    RemoveFromQueue,
    Shuffle,
    AddToLibrary,
    Playlists,
    AppendTo(String),
    RemoveFromPlaylist,
    PinPlaylist(bool),
    SuggestLess(bool),
    Favorite(bool),
    Settings,
}

impl MenuAction {
    fn render_icon(
        &self,
        id: SharedString,
        size: Pixels,
        color: Hsla,
        theme: CortlandTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let glyph = match self {
            Self::ToggleMedia { playing: true } => CortlandIcon::Pause,
            Self::Play | Self::ToggleMedia { playing: false } => CortlandIcon::Play,
            Self::GoToAlbum(_) => CortlandIcon::Albums,
            Self::GoToArtist { .. } => CortlandIcon::Artists,
            Self::ShowPlayingContext => CortlandIcon::Songs,
            Self::Share => CortlandIcon::Share,
            Self::CopyLink => CortlandIcon::Link,
            Self::OpenInAppleMusic => CortlandIcon::ExternalLink,
            Self::Queue(placement) | Self::MoveQueue(placement) => {
                return queue_action_glyph(size, queue_action_emphasis(*placement), color)
                    .into_any_element();
            }
            Self::Shuffle => CortlandIcon::Shuffle,
            Self::AddToLibrary => CortlandIcon::AddToLibrary,
            Self::Playlists => CortlandIcon::AddToPlaylist,
            Self::AppendTo(_) => CortlandIcon::AllPlaylists,
            Self::RemoveFromPlaylist | Self::RemoveFromQueue => CortlandIcon::ListMinus,
            Self::PinPlaylist(true) => CortlandIcon::Pin,
            Self::PinPlaylist(false) => CortlandIcon::PinOff,
            Self::SuggestLess(_) => CortlandIcon::ThumbsDown,
            Self::Favorite(favorite) => {
                return favorite_glyph(id, !favorite, size, theme, window, cx).into_any_element();
            }
            Self::Settings => CortlandIcon::Settings,
        };
        icon(glyph, size, color).flex_none().into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuGroup {
    Playback,
    Main,
    Feedback,
}

pub(crate) struct MenuRow {
    label: SharedString,
    subtitle: Option<SharedString>,
    command: MenuAction,
    enabled: bool,
}

impl MenuRow {
    fn content_width(&self, font: &Font, rem: Pixels, window: &Window) -> Pixels {
        let text_width = |text: &SharedString, size: Rems| {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                ..Default::default()
            };
            window
                .text_system()
                .shape_line(text.clone(), size.to_pixels(rem), &[run], None)
                .width
                .ceil()
        };
        let mut label_width = text_width(&self.label, ITEM_MENU_TEXT_SIZE);
        if let Some(subtitle) = &self.subtitle {
            label_width = label_width.max(text_width(subtitle, ITEM_MENU_SUBTITLE_SIZE));
        }
        let leading = if matches!(
            self.command,
            MenuAction::GoToAlbum(_)
                | MenuAction::GoToArtist { .. }
                | MenuAction::AppendTo(_)
                | MenuAction::Queue(QueuePlacement::AfterSource)
                | MenuAction::MoveQueue(QueuePlacement::AfterSource)
        ) {
            ITEM_MENU_ARTWORK_SIZE
        } else {
            ITEM_MENU_ICON_SIZE
        };
        let trailing = if self.command == MenuAction::Playlists {
            ITEM_MENU_ICON_SIZE + ITEM_MENU_ICON_GAP
        } else {
            rems(0.)
        };
        label_width + (leading + trailing + ITEM_MENU_ICON_GAP).to_pixels(rem)
    }

    fn height(&self) -> Rems {
        if self.subtitle.is_some() {
            ITEM_MENU_SUBTITLE_ROW_HEIGHT
        } else {
            ITEM_MENU_ROW_HEIGHT
        }
    }

    pub fn new(label: impl Into<SharedString>, command: MenuAction) -> Self {
        Self::action(label, command, true)
    }

    pub fn action(label: impl Into<SharedString>, command: MenuAction, enabled: bool) -> Self {
        Self {
            label: label.into(),
            subtitle: None,
            command,
            enabled,
        }
    }

    pub fn subtitle(mut self, subtitle: &str) -> Self {
        self.subtitle = Some(subtitle.trim())
            .filter(|subtitle| !subtitle.is_empty())
            .map(SharedString::from);
        self
    }

    pub fn enables(&self, action: &MenuAction) -> bool {
        self.enabled && self.command == *action
    }

    pub fn enabled_action(self) -> Option<MenuAction> {
        self.enabled.then_some(self.command)
    }

    fn group(&self) -> MenuGroup {
        match self.command {
            MenuAction::Queue(QueuePlacement::AfterSource)
            | MenuAction::MoveQueue(QueuePlacement::AfterSource) => MenuGroup::Main,
            MenuAction::Play
            | MenuAction::ToggleMedia { .. }
            | MenuAction::Shuffle
            | MenuAction::Queue(_)
            | MenuAction::MoveQueue(_) => MenuGroup::Playback,
            MenuAction::SuggestLess(_)
            | MenuAction::Favorite(_)
            | MenuAction::Share
            | MenuAction::CopyLink
            | MenuAction::OpenInAppleMusic => MenuGroup::Feedback,
            _ => MenuGroup::Main,
        }
    }

    fn destructive(&self) -> bool {
        matches!(
            self.command,
            MenuAction::RemoveFromPlaylist | MenuAction::RemoveFromQueue
        )
    }
}

struct MenuBand {
    group: MenuGroup,
    rows: Vec<MenuRow>,
}

fn menu_bands(rows: Vec<MenuRow>) -> Vec<MenuBand> {
    let mut top = Vec::new();
    let mut body = Vec::new();
    let mut bottom = Vec::new();
    for row in rows {
        match row.group() {
            MenuGroup::Playback => top.push(row),
            MenuGroup::Main => body.push(MenuBand {
                group: MenuGroup::Main,
                rows: vec![row],
            }),
            MenuGroup::Feedback => bottom.push(row),
        }
    }
    if !top.is_empty() {
        body.insert(
            0,
            MenuBand {
                group: MenuGroup::Playback,
                rows: top,
            },
        );
    }
    if !bottom.is_empty() {
        body.push(MenuBand {
            group: MenuGroup::Feedback,
            rows: bottom,
        });
    }
    body
}

pub(crate) struct MenuArtwork {
    pub image: Option<CoverImage>,
    pub demand: Option<AnyElement>,
    pub round: bool,
}

#[derive(Clone)]
pub(crate) enum MenuSubject {
    Item(Rc<MenuTarget>),
    Station(Rc<DiscoveryLink>),
    Account(Rc<Cell<Bounds<Pixels>>>),
}

#[derive(Default)]
pub(crate) struct ItemMenu {
    pub subject: Option<MenuSubject>,
    pub position: Point<Pixels>,
    pub previous_focus: Option<FocusHandle>,
    pub open: bool,
    pub playlists: bool,
    pub selected: Option<MenuAction>,
    pub serial: u64,
    pub scroll: ScrollHandle,
    pub(crate) playlist_scroll: ScrollHandle,
    pub(crate) panel_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) playlist_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) playlist_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) playlist_close: Option<Task<()>>,
}

pub(crate) type MenuTrigger = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;

pub(crate) fn menu_trigger(app: WeakEntity<CortlandApp>, target: MenuTarget) -> MenuTrigger {
    subject_menu_trigger(app, MenuSubject::Item(Rc::new(target)))
}

pub(crate) fn subject_menu_trigger(
    app: WeakEntity<CortlandApp>,
    subject: MenuSubject,
) -> MenuTrigger {
    Box::new(move |event, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        let _ = app.update(cx, |app, cx| {
            app.open_menu(subject.clone(), event.position, window, cx)
        });
    })
}

impl CortlandApp {
    pub(crate) fn set_playlist_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.item_menu.playlist_close = None;
        if !self.item_menu.open || self.item_menu.playlists == open {
            return;
        }
        self.item_menu.playlists = open;
        self.item_menu.selected = None;
        if open {
            self.tooltips().dismiss(cx);
            self.item_menu
                .playlist_scroll
                .set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    fn schedule_playlist_menu_close(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.item_menu.playlists || self.item_menu.playlist_close.is_some() {
            return;
        }
        let app = cx.weak_entity();
        let serial = self.item_menu.serial;
        self.item_menu.playlist_close = Some(window.spawn(cx, async move |cx| {
            cx.background_executor().timer(SUBMENU_CLOSE_DELAY).await;
            let _ = cx.update(|window, cx| {
                let _ = app.update(cx, |app, cx| {
                    if app.item_menu.serial != serial {
                        return;
                    }
                    app.item_menu.playlist_close = None;
                    let mouse = window.mouse_position();
                    if ![
                        app.item_menu.playlist_trigger.get(),
                        app.item_menu.playlist_bounds.get(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|bounds| bounds.contains(&mouse))
                    {
                        app.set_playlist_menu_open(false, cx);
                    }
                });
            });
        }));
    }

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
        let in_playlist = self.item_menu.playlists;
        let bands = menu_bands(if in_playlist {
            self.playlist_menu_rows()
        } else {
            self.item_menu_rows(&subject, cx)
        });
        let entries: Vec<_> = bands
            .iter()
            .enumerate()
            .flat_map(|(band, group)| {
                group
                    .rows
                    .iter()
                    .filter(|row| row.enabled)
                    .map(move |row| (band, &row.command))
            })
            .collect();
        let selected = entries
            .iter()
            .position(|(_, action)| Some(*action) == self.item_menu.selected.as_ref());
        let key = event.keystroke.key.as_str();
        match key {
            "escape" | "left" if in_playlist => {
                self.set_playlist_menu_open(false, cx);
                self.item_menu.selected = Some(MenuAction::Playlists);
            }
            "escape" => self.close_item_menu(window, cx),
            "enter" | "space" => {
                if let Some((_, action)) = selected.and_then(|index| entries.get(index)) {
                    self.run_menu_action((*action).clone(), &subject, window, cx);
                }
            }
            "right" if self.item_menu.selected == Some(MenuAction::Playlists) => {
                self.run_menu_action(MenuAction::Playlists, &subject, window, cx);
            }
            "up" | "down" | "left" | "right" if !entries.is_empty() => {
                let reverse = matches!(key, "up" | "left");
                let next = match selected {
                    Some(index) if reverse => (index + entries.len() - 1) % entries.len(),
                    Some(index) => (index + 1) % entries.len(),
                    None if reverse => entries.len() - 1,
                    None => 0,
                };
                let (band, action) = entries[next];
                if matches!(key, "left" | "right")
                    && selected.is_none_or(|index| entries[index].0 != band)
                {
                    return true;
                }
                self.item_menu.selected = Some(action.clone());
                let scroll = if in_playlist {
                    &self.item_menu.playlist_scroll
                } else {
                    &self.item_menu.scroll
                };
                scroll.scroll_to_item(band);
                cx.notify();
            }
            _ => {}
        }
        true
    }
}

mod panel;
pub(crate) use panel::render_item_menu;
