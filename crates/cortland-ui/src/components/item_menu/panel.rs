use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::components::{
    favorite_glyph::favorite_glyph,
    glass::{ArtworkShape, icon},
    playback_glyph::{queue_action_emphasis, queue_action_glyph},
};

pub(crate) fn render_item_menu(
    app: &CortlandApp,
    avoid: &[Option<Bounds<Pixels>>],
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<AnyElement> {
    let menu = &app.item_menu;
    let subject = menu.subject.as_ref()?;
    let theme = app.theme();
    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    let motion = if menu.open { OPEN_SPRING } else { CLOSE_SPRING };
    let id = (("item-menu", menu.serial), "open");
    if !menu.rendered.replace(true) && menu.open && !reduce_motion {
        // A new spring adopts its first target immediately, so start it closed.
        spring(id, 0., motion.with_travel(false), window, cx);
    }
    let progress = spring(
        id,
        f32::from(menu.open),
        motion.with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    if !menu.open && progress <= 0.01 {
        return None;
    }
    let mut bands = menu_bands(app.item_menu_rows(subject, cx));
    if bands.is_empty() {
        return None;
    }
    let has_playlists = bands.iter().any(|band| {
        band.rows
            .iter()
            .any(|row| row.command == MenuAction::Playlists)
    });
    let account_anchor = match subject {
        MenuSubject::Account(bounds) => Some(bounds.get()),
        _ => None,
    };
    let rem = window.rem_size();
    let inset = ITEM_MENU_INSET.to_pixels(rem);
    let gap = ITEM_MENU_SUBMENU_GAP.to_pixels(rem);
    let viewport = window.viewport_size();
    let client_inset = window.client_inset().unwrap_or_default();
    let room = Bounds::new(Point::default(), viewport).inset(client_inset);
    let available_width = viewport.width - 2. * (inset + client_inset);
    let available_height = viewport.height - 2. * (inset + client_inset);
    let width_limit = if has_playlists {
        (available_width - gap) / 2.
    } else {
        available_width
    }
    .min(ITEM_MENU_MAX_WIDTH.to_pixels(rem));
    let content_size = menu_content_size(&bands, rem, window);
    let (anchor, height_limit) = if let Some(bounds) = account_anchor {
        let travel = if reduce_motion {
            0.
        } else {
            (1. - progress) * 4.
        };
        (
            anchored()
                .anchor(Anchor::BottomLeft)
                .attach(bounds, Anchor::TopLeft)
                .offset(point(px(0.), -inset + px(travel))),
            available_height,
        )
    } else {
        let preferred = size(
            (content_size.width + 2. * inset).min(width_limit),
            content_size.height + 2. * ITEM_MENU_VERTICAL_INSET.to_pixels(rem),
        );
        let (corner, height_limit) = context_menu_placement(menu.position, preferred, room, avoid);
        let opens_up = matches!(corner, Anchor::BottomLeft | Anchor::BottomRight);
        if opens_up {
            bands.reverse();
        }
        if menu.opens_up.replace(opens_up) != opens_up {
            // Keep the priority end visible when the menu needs its own scrollbar.
            if opens_up {
                menu.scroll.scroll_to_bottom();
            } else {
                menu.scroll.set_offset(Point::default());
            }
        }
        (
            anchored().anchor(corner).position(menu.position),
            height_limit,
        )
    };
    let main = MenuPanel {
        app,
        subject,
        theme,
        bands,
        content_size,
        playlist: false,
        width_limit,
        height_limit,
        progress,
    }
    .render(window, cx);
    let main = deferred(anchor.snap_to_window_with_margin(inset).child(main)).with_priority(3);

    let side_progress = spring(
        (("item-menu", menu.serial), "playlists-open"),
        f32::from(menu.playlists && menu.open),
        if menu.playlists {
            OPEN_SPRING
        } else {
            CLOSE_SPRING
        }
        .with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let side = menu
        .panel_bounds
        .get()
        .zip(menu.playlist_trigger.get())
        .filter(|_| has_playlists && (menu.playlists || side_progress > 0.01))
        .map(|(panel, trigger)| {
            let rows = app.playlist_menu_rows();
            let content_size = playlist_content_size(&menu.playlist_width, &rows, rem, window);
            let bands = menu_bands(rows);
            let max_width = ITEM_MENU_MAX_WIDTH.to_pixels(rem);
            let preferred = size(
                (content_size.width + 2. * inset).min(max_width),
                content_size.height + 2. * ITEM_MENU_VERTICAL_INSET.to_pixels(rem),
            );
            let placement = submenu_placement(
                preferred,
                panel,
                trigger,
                room.inset(inset),
                gap,
                ITEM_MENU_VERTICAL_INSET.to_pixels(rem),
                avoid,
            );
            let side = MenuPanel {
                app,
                subject,
                theme,
                bands,
                content_size,
                playlist: true,
                width_limit: placement.bounds.size.width,
                height_limit: placement.bounds.size.height,
                progress: side_progress * progress,
            }
            .render(window, cx);
            deferred(
                anchored()
                    .anchor(placement.anchor)
                    .position(placement.bounds.corner(placement.anchor))
                    .snap_to_window_with_margin(inset)
                    .child(side),
            )
            .with_priority(4)
        });
    Some(
        div()
            .child(main)
            .children(side)
            .when(menu.open, |overlay| {
                let serial = menu.serial;
                let on_scroll = cx.listener(move |app, event: &ScrollEvent, window, cx| {
                    let menu = &app.item_menu;
                    let delta = event.delta.pixel_delta(px(1.));
                    if !menu.open || menu.serial != serial || delta == Point::default() {
                        return;
                    }
                    let scrolls_menu = delta.y.abs() >= delta.x.abs()
                        && [&menu.scroll, &menu.playlist_scroll]
                            .into_iter()
                            .take(if menu.playlists { 2 } else { 1 })
                            .any(|scroll| {
                                scroll.max_offset().y > px(0.)
                                    && scroll.bounds().contains(&event.position)
                            });
                    if !scrolls_menu {
                        app.close_item_menu(window, cx);
                    }
                });
                // Observe scroll before a shelf or another control consumes it.
                overlay.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, _| {
                            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                                if phase.capture() {
                                    on_scroll(event, window, cx);
                                }
                            });
                        },
                    )
                    .absolute(),
                )
            })
            .into_any_element(),
    )
}

fn context_menu_placement(
    trigger: Point<Pixels>,
    preferred: Size<Pixels>,
    room: Bounds<Pixels>,
    avoid: &[Option<Bounds<Pixels>>],
) -> (Anchor, Pixels) {
    let above = trigger.y - room.top();
    let below = room.bottom() - trigger.y;
    let left = trigger.x - room.left();
    let right = room.right() - trigger.x;
    // Preserve the trigger and fit the whole menu before comparing what it covers.
    let (corner, _, height) = [
        (Anchor::TopLeft, right, below),
        (Anchor::TopRight, left, below),
        (Anchor::BottomLeft, right, above),
        (Anchor::BottomRight, left, above),
    ]
    .into_iter()
    .map(|candidate @ (corner, width, height)| {
        let bounds = Bounds::from_anchor_and_size(corner, trigger, preferred).intersect(&room);
        (
            candidate,
            (
                (preferred.height - height).max(px(0.)),
                (preferred.width - width).max(px(0.)),
                menu_overlap(bounds, avoid),
            ),
        )
    })
    .min_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    .expect("menu has four candidate corners")
    .0;
    (corner, height)
}

fn menu_overlap(bounds: Bounds<Pixels>, avoid: &[Option<Bounds<Pixels>>]) -> f32 {
    avoid
        .iter()
        .flatten()
        .map(|region| {
            let overlap = bounds.intersect(region).size;
            f32::from(overlap.width) * f32::from(overlap.height)
        })
        .sum()
}

struct SubmenuPlacement {
    anchor: Anchor,
    bounds: Bounds<Pixels>,
}

fn submenu_placement(
    preferred: Size<Pixels>,
    panel: Bounds<Pixels>,
    trigger: Bounds<Pixels>,
    room: Bounds<Pixels>,
    gap: Pixels,
    padding: Pixels,
    avoid: &[Option<Bounds<Pixels>>],
) -> SubmenuPlacement {
    let right = panel.right() + gap;
    let left = panel.left() - gap;
    let trigger_top = trigger.top() - padding;
    [
        (Anchor::TopLeft, right, room.right() - right),
        (Anchor::TopRight, left, left - room.left()),
    ]
    .into_iter()
    .flat_map(|(anchor, edge, room_width)| {
        let width = preferred.width.min(room_width).max(px(1.));
        let at = |top, bottom: Pixels| {
            let height = preferred.height.min(bottom - top).max(px(1.));
            let y = trigger_top.clamp(top, (bottom - height).max(top));
            SubmenuPlacement {
                anchor,
                bounds: Bounds::from_anchor_and_size(anchor, point(edge, y), size(width, height)),
            }
        };
        let normal = at(room.top(), room.bottom());
        // Keep the submenu next to its triggering row while finding room above or below obstacles.
        let clear = avoid
            .iter()
            .flatten()
            .filter(|region| {
                region.left() < normal.bounds.right() && region.right() > normal.bounds.left()
            })
            .try_fold((room.top(), room.bottom()), |(top, bottom), region| {
                if region.bottom() <= trigger.top() {
                    Some((top.max(region.bottom() + gap), bottom))
                } else if region.top() >= trigger.bottom() {
                    Some((top, bottom.min(region.top() - gap)))
                } else {
                    None
                }
            })
            .filter(|&(top, bottom)| {
                bottom - top >= preferred.height.min(trigger.size.height + 2. * padding)
                    && top < trigger.bottom()
                    && bottom > trigger.top()
            })
            .map(|(top, bottom)| at(top, bottom));
        std::iter::once(normal).chain(clear)
    })
    .min_by(|a, b| {
        let score = |placement: &SubmenuPlacement| {
            let bounds = placement.bounds;
            (
                preferred.width - bounds.size.width,
                menu_overlap(bounds, avoid),
                preferred.height - bounds.size.height,
                placement.anchor == Anchor::TopRight,
                (bounds.top() - trigger_top).abs(),
            )
        };
        score(a)
            .partial_cmp(&score(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
    .expect("submenu has two candidate sides")
}

fn menu_content_size(bands: &[MenuBand], rem: Pixels, window: &Window) -> Size<Pixels> {
    let font = ui_font();
    let divider_count = bands
        .windows(2)
        .filter(|pair| pair[0].group != pair[1].group)
        .count();
    let divider_height =
        2. * ITEM_MENU_DIVIDER_PADDING.to_pixels(rem) + ITEM_MENU_DIVIDER_THICKNESS;
    let initial_size = size(px(0.), divider_height * divider_count as f32);
    bands.iter().fold(initial_size, |layout, band| {
        if band.group == MenuGroup::Main {
            let row = &band.rows[0];
            size(
                layout.width.max(
                    row.content_width(&font, rem, window)
                        + 2. * ITEM_MENU_ROW_PADDING.to_pixels(rem),
                ),
                layout.height + row.height().to_pixels(rem),
            )
        } else {
            let side = ITEM_MENU_QUICK_SIZE.to_pixels(rem);
            size(
                layout.width.max(side * band.rows.len() as f32),
                layout.height + side,
            )
        }
    })
}

/// Playlist rows share one height, so only a changed label needs measuring.
fn playlist_content_size(
    cache: &Cell<Option<(u64, Pixels)>>,
    rows: &[MenuRow],
    rem: Pixels,
    window: &Window,
) -> Size<Pixels> {
    let mut hasher = DefaultHasher::new();
    f32::from(rem).to_bits().hash(&mut hasher);
    for row in rows {
        row.label.hash(&mut hasher);
    }
    let key = hasher.finish();
    let width = cache
        .get()
        .filter(|(measured, _)| *measured == key)
        .map_or_else(
            || {
                let font = ui_font();
                rows.iter()
                    .map(|row| row.content_width(&font, rem, window))
                    .fold(Pixels::ZERO, Pixels::max)
                    + 2. * ITEM_MENU_ROW_PADDING.to_pixels(rem)
            },
            |(_, width)| width,
        );
    cache.set(Some((key, width)));
    size(
        width,
        ITEM_MENU_ROW_HEIGHT.to_pixels(rem) * rows.len() as f32,
    )
}

struct MenuPanel<'a> {
    app: &'a CortlandApp,
    subject: &'a MenuSubject,
    theme: CortlandTheme,
    bands: Vec<MenuBand>,
    content_size: Size<Pixels>,
    playlist: bool,
    width_limit: Pixels,
    height_limit: Pixels,
    progress: f32,
}

impl MenuPanel<'_> {
    fn render(self, window: &mut Window, cx: &mut Context<CortlandApp>) -> AnyElement {
        let menu = &self.app.item_menu;
        let rem = window.rem_size();
        let font = ui_font();
        let inset = ITEM_MENU_INSET.to_pixels(rem);
        let width_limit = self.width_limit;
        let content_size = self.content_size;
        let width = (content_size.width + 2. * inset)
            .min(width_limit)
            .max(px(1.));
        let height = (content_size.height + 2. * ITEM_MENU_VERTICAL_INSET.to_pixels(rem))
            .min(self.height_limit)
            .max(px(1.));
        let radius = ITEM_MENU_RADIUS
            .to_pixels(rem)
            .min(width.min(height) * 0.25);
        let (backdrop, backdrop_id) = self.app.active_backdrop();
        let scroll = if self.playlist {
            menu.playlist_scroll.clone()
        } else {
            menu.scroll.clone()
        };
        let bounds_slot = if self.playlist {
            menu.playlist_bounds.clone()
        } else {
            menu.panel_bounds.clone()
        };
        let interactive = menu.open && (!self.playlist || menu.playlists);
        let account_anchor = match self.subject {
            MenuSubject::Account(bounds) => Some(bounds.clone()),
            _ => None,
        };
        let sibling_bounds = menu.playlist_bounds.clone();
        let serial = menu.serial;
        let playlist = self.playlist;
        let subject = self.subject;
        let theme = self.theme;
        let mut previous_group = None;
        let mut group = |band: MenuBand, window: &mut Window, cx: &mut Context<CortlandApp>| {
            let quick = band.group != MenuGroup::Main;
            let divider = previous_group
                .replace(band.group)
                .is_some_and(|group| group != band.group);
            let group = div()
                .w_full()
                .when(quick, |bar| {
                    bar.flex().items_center().h(ITEM_MENU_QUICK_SIZE)
                })
                .children(
                    band.rows
                        .into_iter()
                        .map(|row| menu_row(self.app, row, subject, quick, playlist, window, cx)),
                );
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .when(divider, |band| {
                    band.child(
                        div()
                            .flex_none()
                            .my(ITEM_MENU_DIVIDER_PADDING)
                            .h(ITEM_MENU_DIVIDER_THICKNESS)
                            .bg(theme.row_divider),
                    )
                })
                .child(group)
        };
        let rows: Vec<AnyElement> = if playlist && !window.is_a11y_active() {
            vec![playlist_run(
                self.bands,
                subject.clone(),
                window,
                cx.weak_entity(),
            )]
        } else {
            let groups = self
                .bands
                .into_iter()
                .map(|band| group(band, window, cx).into_any_element());
            if playlist {
                // Keyboard scrolling measures from a single run of rows.
                vec![
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .flex_col()
                        .children(groups)
                        .into_any_element(),
                ]
            } else {
                groups.collect()
            }
        };
        let content = div()
            .id(if self.playlist {
                "playlist-menu-rows"
            } else {
                "item-menu-rows"
            })
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .flex()
            .flex_col()
            .children(rows);
        div()
            .id(if self.playlist {
                "playlist-context-menu"
            } else {
                "item-context-menu"
            })
            .opacity(self.progress)
            .font(font)
            .text_size(ITEM_MENU_TEXT_SIZE)
            .on_prepaint(move |bounds, _, _| bounds_slot.set(Some(bounds)))
            .when(interactive, |panel| {
                panel
                    .role(Role::Menu)
                    .aria_label(if playlist {
                        crate::labels::ADD_PLAYLIST.text()
                    } else if account_anchor.is_some() {
                        crate::labels::ACCOUNT.text()
                    } else {
                        crate::labels::MUSIC_ACTIONS.text()
                    })
                    .occlude()
                    .when(playlist, |panel| {
                        panel.on_hover(cx.listener(|app, entered: &bool, window, cx| {
                            if *entered {
                                app.item_menu.playlist_close = None;
                            } else {
                                app.schedule_playlist_menu_close(window, cx);
                            }
                        }))
                    })
                    .when(!playlist, |panel| {
                        panel.on_mouse_down_out(cx.listener(
                            move |app, event: &MouseDownEvent, window, cx| {
                                let inside_submenu = app.item_menu.playlists
                                    && sibling_bounds
                                        .get()
                                        .is_some_and(|bounds| bounds.contains(&event.position));
                                let inside_account = event.button == MouseButton::Left
                                    && account_anchor.as_ref().is_some_and(|bounds| {
                                        bounds.get().contains(&event.position)
                                    });
                                if !inside_submenu && !inside_account {
                                    app.close_item_menu(window, cx);
                                }
                            },
                        ))
                    })
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            })
            .child(
                LiquidGlass::new(
                    format!("item-menu-glass-{serial}-{playlist}"),
                    GlassKind::Menu,
                    theme,
                )
                .clarity(GlassClarity::Tinted)
                .glass_size(width.into(), height.into())
                .animate_width(OPEN_SPRING, width_limit)
                .animate_height(OPEN_SPRING, self.height_limit)
                .radius(radius)
                .backdrop(backdrop, backdrop_id)
                .child(
                    div()
                        .size_full()
                        .px(ITEM_MENU_INSET)
                        .py(ITEM_MENU_VERTICAL_INSET)
                        .child(
                            vertical_scroll_viewport_with_edge_input(
                                content,
                                &scroll,
                                ScrollEdgeSurface::Glass {
                                    fallback: theme.glass_tinted,
                                },
                                COMPACT_SCROLL_EDGE_LENGTHS,
                                interactive,
                            )
                            .size_full(),
                        ),
                ),
            )
            .into_any_element()
    }
}

fn playlist_run(
    bands: Vec<MenuBand>,
    subject: MenuSubject,
    window: &Window,
    app: WeakEntity<CortlandApp>,
) -> AnyElement {
    let rows: Vec<_> = bands.into_iter().flat_map(|band| band.rows).collect();
    let len = rows.len();
    let height = window.pixel_snap(ITEM_MENU_ROW_HEIGHT.to_pixels(window.rem_size()));
    viewport_run(
        len,
        height,
        Pixels::ZERO,
        height * 3.,
        move |nearby, window, cx| {
            app.update(cx, |app, cx| {
                rows.into_iter()
                    .enumerate()
                    // Arrow keys wrap between the ends. Keep both mounted so the
                    // highlight can move from its resting state.
                    .filter(|(row, _)| nearby.contains(row) || *row == 0 || row + 1 == len)
                    .map(|(slot, row)| {
                        let row = menu_row(app, row, &subject, false, true, window, cx);
                        let row = div().w_full().flex().flex_col().child(row);
                        (slot, row.into_any_element())
                    })
                    .collect::<RunContent>()
            })
            .unwrap_or_default()
        },
    )
    .into_any_element()
}

fn menu_row(
    app: &CortlandApp,
    row: MenuRow,
    subject: &MenuSubject,
    quick: bool,
    playlist: bool,
    window: &Window,
    cx: &mut Context<CortlandApp>,
) -> ItemMenuRow {
    let menu = &app.item_menu;
    let interactive = menu.open && (!playlist || menu.playlists);
    let serial = menu.serial;
    let selected = interactive
        && menu
            .selected
            .as_ref()
            .is_some_and(|action| row.command == *action);
    let opens_playlist = row.command == MenuAction::Playlists;
    let artwork = app.item_menu_artwork(
        &row.command,
        subject,
        ITEM_MENU_ARTWORK_SIZE.to_pixels(window.rem_size()),
        cx,
    );
    let on_click = interactive.then(|| {
        let subject = subject.clone();
        let command = row.command.clone();
        let handler: ClickHandler = Box::new(cx.listener(move |app, _, window, cx| {
            if app.item_menu.serial == serial {
                app.run_menu_action(command.clone(), &subject, window, cx);
            }
        }));
        handler
    });
    let on_hover = (!playlist && interactive).then(|| {
        let handler: HoverHandler =
            Box::new(cx.listener(move |app, entered: &bool, window, cx| {
                if app.item_menu.serial != serial {
                    return;
                }
                if *entered && opens_playlist {
                    app.set_playlist_menu_open(true, cx);
                } else if *entered || opens_playlist {
                    app.schedule_playlist_menu_close(window, cx);
                }
            }));
        handler
    });
    ItemMenuRow {
        id: format!(
            "item-menu-{serial}-{playlist}-{}",
            match &row.command {
                MenuAction::AppendTo(id) => id.as_str(),
                _ => row.label.as_ref(),
            }
        )
        .into(),
        destructive: row.destructive(),
        height: row.height(),
        command: row.command,
        label: row.label,
        subtitle: row.subtitle,
        quick,
        interactive,
        selected,
        theme: app.theme(),
        artwork,
        submenu: opens_playlist,
        trigger: opens_playlist.then(|| menu.playlist_trigger.clone()),
        expanded: opens_playlist && menu.playlists,
        on_click,
        on_hover,
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
struct ItemMenuRow {
    id: SharedString,
    label: SharedString,
    subtitle: Option<SharedString>,
    height: Rems,
    command: MenuAction,
    destructive: bool,
    quick: bool,
    interactive: bool,
    selected: bool,
    theme: CortlandTheme,
    artwork: Option<MenuArtwork>,
    submenu: bool,
    trigger: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    expanded: bool,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl ItemMenuRow {
    fn render_icon(
        &self,
        size: Pixels,
        color: Hsla,
        target_hovered: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let glyph = match &self.command {
            MenuAction::ToggleMedia { playing: true } => CortlandIcon::Pause,
            MenuAction::Play | MenuAction::ToggleMedia { playing: false } => CortlandIcon::Play,
            MenuAction::GoToAlbum(_) => CortlandIcon::Albums,
            MenuAction::GoToArtist { .. } => CortlandIcon::Artists,
            MenuAction::ShowPlayingContext => CortlandIcon::Songs,
            MenuAction::Share => CortlandIcon::Share,
            MenuAction::CopyLink => CortlandIcon::Link,
            MenuAction::OpenInAppleMusic => CortlandIcon::ExternalLink,
            MenuAction::Queue(placement) | MenuAction::MoveQueue(placement) => {
                return queue_action_glyph(size, queue_action_emphasis(*placement), color)
                    .into_any_element();
            }
            MenuAction::Shuffle => CortlandIcon::Shuffle,
            MenuAction::AddToLibrary => CortlandIcon::AddToLibrary,
            MenuAction::Playlists | MenuAction::NewPlaylist => CortlandIcon::AddToPlaylist,
            MenuAction::EditPlaylistTracks => CortlandIcon::AllPlaylists,
            MenuAction::EditPlaylist => CortlandIcon::Pencil,
            MenuAction::DeletePlaylist => CortlandIcon::Trash,
            MenuAction::MovePlaylistTrack(-1) => CortlandIcon::ChevronUp,
            MenuAction::MovePlaylistTrack(_) => CortlandIcon::ChevronDown,
            MenuAction::AppendTo(_) => CortlandIcon::AllPlaylists,
            MenuAction::RemoveFromPlaylist | MenuAction::RemoveFromQueue => CortlandIcon::ListMinus,
            MenuAction::PinPlaylist(true) => CortlandIcon::Pin,
            MenuAction::PinPlaylist(false) => CortlandIcon::PinOff,
            MenuAction::SuggestLess(_) => CortlandIcon::ThumbsDown,
            MenuAction::Favorite(favorite) => {
                return favorite_glyph(
                    self.id.clone(),
                    !favorite,
                    target_hovered,
                    size,
                    self.theme,
                    window,
                    cx,
                )
                .into_any_element();
            }
            MenuAction::ConnectAppleMusic => CortlandIcon::User,
            MenuAction::Settings => CortlandIcon::Settings,
        };
        icon(glyph, size, color).flex_none().into_any_element()
    }
}

impl RenderOnce for ItemMenuRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "interaction"),
            cx,
            |_, _| (false, false),
        );
        let (hovered, pressed) = *state.read(cx);
        let foreground = if self.destructive {
            self.theme.destructive_text
        } else {
            self.theme.text_primary
        };
        let icon_size = ITEM_MENU_ICON_SIZE.to_pixels(window.rem_size());
        let travel = !self.theme.reduce_motion && !cx.reduce_motion();
        let motion = ROW_SPRING.with_travel(travel);
        let highlight = spring(
            (self.id.clone(), "highlight"),
            f32::from(self.interactive && (hovered || self.selected || self.expanded)),
            motion,
            window,
            cx,
        );
        let press = spring(
            (self.id.clone(), "press"),
            f32::from(self.interactive && pressed),
            motion,
            window,
            cx,
        );
        let image_opacity = spring(
            (self.id.clone(), "artwork"),
            f32::from(self.artwork.as_ref().is_some_and(|art| art.image.is_some())),
            motion,
            window,
            cx,
        )
        .clamp(0., 1.);
        let hover_state = state.clone();
        let down_state = state.clone();
        let glyph = self.render_icon(
            icon_size,
            foreground,
            self.interactive && hovered,
            window,
            cx,
        );
        let leading = if self.quick && self.artwork.is_none() {
            glyph
        } else {
            div()
                .flex_none()
                .size(ITEM_MENU_ARTWORK_SIZE)
                .flex()
                .items_center()
                .justify_center()
                .child(div().opacity(1. - image_opacity).child(glyph))
                .when_some(self.artwork, |frame, art| {
                    let side = ITEM_MENU_ARTWORK_SIZE.to_pixels(window.rem_size());
                    let shape = if art.round {
                        ArtworkShape::Artist
                    } else {
                        ArtworkShape::Cover(Pixels::ZERO)
                    };
                    frame
                        .relative()
                        .when(!art.round, |frame| frame.rounded_sm())
                        .when(art.round, |frame| frame.rounded(shape.radius(side)))
                        .overflow_hidden()
                        .bg(self.theme.row_hover)
                        .when_some(art.image, |frame, image| {
                            frame.child(
                                shape
                                    .image(image, side)
                                    .absolute()
                                    .inset_0()
                                    .opacity(image_opacity),
                            )
                        })
                        .children(art.demand)
                })
                .into_any_element()
        };
        let label = self.subtitle.as_ref().map_or_else(
            || self.label.clone(),
            |subtitle| format!("{} {subtitle}", self.label).into(),
        );
        let tip =
            (self.quick && self.interactive).then(|| TooltipHint::new(label.clone(), self.theme));
        let row = div()
            .id(self.id)
            .role(Role::MenuItem)
            .aria_label(label)
            .when(self.selected, |row| row.aria_active_descendant())
            .when(self.quick, |row| {
                row.flex_1().min_w_0().h_full().justify_center()
            })
            .when(!self.quick, |row| {
                row.h(self.height)
                    .flex_none()
                    .px(ITEM_MENU_ROW_PADDING)
                    .gap(ITEM_MENU_ICON_GAP)
            })
            .rounded_md()
            .flex()
            .items_center()
            .bg(self
                .theme
                .row_hover
                .opacity((highlight + 0.35 * press).clamp(0., 1.)))
            .text_color(foreground)
            .when_some(self.trigger, |row, trigger| {
                row.on_prepaint(move |bounds, _, _| trigger.set(Some(bounds)))
            })
            .when_some(self.on_click, |row, click| {
                row.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        down_state.update(cx, |state, cx| {
                            state.1 = true;
                            cx.notify();
                        });
                    })
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                        state.update(cx, |state, cx| {
                            state.1 = false;
                            cx.notify();
                        });
                    })
                    .on_click(click)
            })
            .child(leading)
            .when(!self.quick, |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .line_height(ITEM_MENU_TEXT_LINE_HEIGHT)
                                .child(self.label),
                        )
                        .when_some(self.subtitle, |text, subtitle| {
                            text.child(
                                div()
                                    .truncate()
                                    .text_size(ITEM_MENU_SUBTITLE_SIZE)
                                    .line_height(ITEM_MENU_SUBTITLE_LINE_HEIGHT)
                                    .text_color(self.theme.text_secondary)
                                    .child(subtitle),
                            )
                        }),
                )
            })
            .when(self.submenu, |row| {
                row.child(icon(CortlandIcon::ChevronRight, icon_size, foreground).flex_none())
            });
        hover_with_tooltip(row, tip, hovered, move |entered, window, cx| {
            hover_state.update(cx, |state, cx| {
                state.0 = *entered;
                if !entered {
                    state.1 = false;
                }
                cx.notify();
            });
            if let Some(hover) = &self.on_hover {
                hover(entered, window, cx);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{context_menu_placement, submenu_placement};
    use gpui_kit::{Anchor, Bounds, point, px, size};

    #[test]
    fn context_menu_flips_at_the_trigger_and_limits_height_to_that_side() {
        let room = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.)));
        let preferred = size(px(160.), px(140.));
        let place = |x, y| context_menu_placement(point(px(x), px(y)), preferred, room, &[]);
        assert_eq!(place(100., 250.), (Anchor::TopLeft, px(150.)));
        assert_eq!(place(100., 350.), (Anchor::BottomLeft, px(350.)));
        assert_eq!(place(550., 100.), (Anchor::TopRight, px(300.)));
        assert_eq!(place(550., 350.), (Anchor::BottomRight, px(350.)));

        let tall_menu = size(px(160.), px(340.));
        assert_eq!(
            context_menu_placement(point(px(100.), px(220.)), tall_menu, room, &[]),
            (Anchor::BottomLeft, px(220.)),
        );
        assert_eq!(
            context_menu_placement(point(px(100.), px(180.)), tall_menu, room, &[]),
            (Anchor::TopLeft, px(220.)),
        );
    }

    #[test]
    fn context_menu_preserves_visible_companion_content_when_it_fits() {
        let room = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(600.)));
        let preferred = size(px(180.), px(200.));
        let lyrics = Bounds::new(point(px(450.), px(0.)), size(px(450.), px(600.)));
        assert_eq!(
            context_menu_placement(point(px(420.), px(100.)), preferred, room, &[Some(lyrics)]),
            (Anchor::TopRight, px(500.)),
        );
        assert_eq!(
            context_menu_placement(point(px(420.), px(500.)), preferred, room, &[Some(lyrics)]),
            (Anchor::BottomRight, px(500.)),
        );

        let stacked = Bounds::new(point(px(0.), px(360.)), size(px(900.), px(240.)));
        assert_eq!(
            context_menu_placement(point(px(420.), px(300.)), preferred, room, &[Some(stacked)]),
            (Anchor::BottomLeft, px(300.)),
        );
        let near_edge = Bounds::new(point(px(90.), px(0.)), size(px(180.), px(600.)));
        assert_eq!(
            context_menu_placement(
                point(px(80.), px(100.)),
                preferred,
                room,
                &[Some(near_edge)]
            ),
            (Anchor::TopLeft, px(500.)),
        );
    }

    #[test]
    fn submenu_uses_the_side_with_room_and_avoids_covered_content() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let room = rect(10., 0., 580., 400.);
        let trigger = rect(0., 70., 180., 30.);
        let preferred = size(px(160.), px(120.));
        let place = |x, avoid: &[Option<Bounds<_>>]| {
            submenu_placement(
                preferred,
                rect(x, 20., 180., 200.),
                trigger,
                room,
                px(4.),
                px(6.),
                avoid,
            )
        };
        assert_eq!(place(40., &[]).bounds, rect(224., 64., 160., 120.));
        assert_eq!(place(400., &[]).bounds, rect(236., 64., 160., 120.));
        assert_eq!(place(220., &[]).anchor, Anchor::TopLeft);

        let companion = rect(420., 0., 170., 400.);
        assert_eq!(place(220., &[Some(companion)]).anchor, Anchor::TopRight);
    }

    #[test]
    fn submenu_moves_above_protected_controls_and_caps_overflow_to_clear_space() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let room = rect(10., 10., 680., 580.);
        let panel = rect(230., 230., 160., 150.);
        let trigger = rect(235., 300., 150., 30.);
        let dock = rect(390., 502., 300., 68.);
        let place = |height, avoid: &[Option<Bounds<_>>]| {
            submenu_placement(
                size(px(160.), px(height)),
                panel,
                trigger,
                room,
                px(4.),
                px(6.),
                avoid,
            )
        };
        assert_eq!(place(250., &[]).bounds, rect(394., 294., 160., 250.));
        assert_eq!(
            place(250., &[Some(dock)]).bounds,
            rect(394., 248., 160., 250.)
        );
        assert_eq!(
            place(620., &[Some(rect(0., 502., 700., 68.))]).bounds,
            rect(394., 10., 160., 488.)
        );
        assert_eq!(place(620., &[]).bounds, rect(394., 10., 160., 580.));

        let controls_at_trigger = rect(0., 310., 700., 290.);
        assert_eq!(
            place(620., &[Some(controls_at_trigger)]).bounds,
            rect(394., 10., 160., 580.)
        );
    }
}
