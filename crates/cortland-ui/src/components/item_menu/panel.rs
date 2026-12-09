use super::*;
use crate::components::{
    favorite_glyph::favorite_glyph,
    glass::icon,
    playback_glyph::{queue_action_emphasis, queue_action_glyph},
};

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
    let bands = menu_bands(app.item_menu_rows(subject, cx));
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
    let available_width = window.viewport_size().width - 2. * inset;
    let width_limit = if has_playlists {
        (available_width - gap) / 2.
    } else {
        available_width
    }
    .min(ITEM_MENU_MAX_WIDTH.to_pixels(rem));
    let main = MenuPanel {
        app,
        subject,
        theme,
        bands,
        playlist: false,
        width_limit,
        progress,
    }
    .render(window, cx);
    let main_offset = if reduce_motion {
        px(0.)
    } else {
        px((1. - progress) * 4.)
    };
    let anchor = if let Some(bounds) = account_anchor {
        anchored()
            .anchor(Anchor::BottomLeft)
            .attach(bounds, Anchor::TopLeft)
            .offset(point(px(0.), -inset + main_offset))
    } else {
        anchored()
            .position(menu.position)
            .offset(point(px(0.), main_offset))
    };
    let main = deferred(anchor.snap_to_window_with_margin(inset).child(main)).with_priority(3);

    let side_progress = spring(
        "item-menu-playlists-open",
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
            // Use the row's height but the panel's edges so the two glass surfaces stay apart.
            let target = Bounds {
                origin: point(panel.left(), trigger.top()),
                size: size(panel.size.width, trigger.size.height),
            };
            let bands = menu_bands(app.playlist_menu_rows());
            let max_width = ITEM_MENU_MAX_WIDTH.to_pixels(rem);
            let preferred_width = (menu_content_size(&bands, &ui_font(), rem, window).width
                + 2. * inset)
                .min(max_width);
            let (left, width_limit) = submenu_side(
                preferred_width,
                panel,
                window.viewport_size().width,
                inset,
                gap,
            );
            let side = MenuPanel {
                app,
                subject,
                theme,
                bands,
                playlist: true,
                width_limit: width_limit.min(max_width),
                progress: side_progress * progress,
            }
            .render(window, cx);
            let (anchor, corner, gap) = if left {
                (Anchor::TopRight, Anchor::TopLeft, -gap)
            } else {
                (Anchor::TopLeft, Anchor::TopRight, gap)
            };
            deferred(
                anchored()
                    .anchor(anchor)
                    .attach(target, corner)
                    .offset(point(gap, -ITEM_MENU_VERTICAL_INSET.to_pixels(rem)))
                    .snap_to_window_with_margin(inset)
                    .child(side),
            )
            .with_priority(4)
        });
    Some(div().child(main).children(side).into_any_element())
}

fn submenu_side(
    preferred: Pixels,
    panel: Bounds<Pixels>,
    viewport: Pixels,
    inset: Pixels,
    gap: Pixels,
) -> (bool, Pixels) {
    let left = panel.left() - inset - gap;
    let right = viewport - panel.right() - inset - gap;
    if right < preferred && left > right {
        (true, left.max(px(1.)))
    } else {
        (false, right.max(px(1.)))
    }
}

fn menu_content_size(
    bands: &[MenuBand],
    font: &Font,
    rem: Pixels,
    window: &Window,
) -> Size<Pixels> {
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
                    row.content_width(font, rem, window)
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

struct MenuPanel<'a> {
    app: &'a CortlandApp,
    subject: &'a MenuSubject,
    theme: CortlandTheme,
    bands: Vec<MenuBand>,
    playlist: bool,
    width_limit: Pixels,
    progress: f32,
}

impl MenuPanel<'_> {
    fn render(self, window: &mut Window, cx: &mut Context<CortlandApp>) -> AnyElement {
        let menu = &self.app.item_menu;
        let rem = window.rem_size();
        let font = ui_font();
        let inset = ITEM_MENU_INSET.to_pixels(rem);
        let available_height = window.viewport_size().height - 2. * inset;
        let width_limit = self.width_limit;
        let content_size = menu_content_size(&self.bands, &font, rem, window);
        let width = (content_size.width + 2. * inset)
            .min(width_limit)
            .max(px(1.));
        let height = (content_size.height + 2. * ITEM_MENU_VERTICAL_INSET.to_pixels(rem))
            .min(available_height)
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
        let groups = self.bands.into_iter().map(|band| {
            let quick = band.group != MenuGroup::Main;
            let divider = previous_group
                .replace(band.group)
                .is_some_and(|group| group != band.group);
            let group = div()
                .w_full()
                .when(quick, |bar| {
                    bar.flex().items_center().h(ITEM_MENU_QUICK_SIZE)
                })
                .children(band.rows.into_iter().map(|row| {
                    let selected = interactive
                        && menu
                            .selected
                            .as_ref()
                            .is_some_and(|action| row.enables(action));
                    let opens_playlist = row.command == MenuAction::Playlists;
                    let artwork = self.app.item_menu_artwork(
                        &row.command,
                        subject,
                        ITEM_MENU_ARTWORK_SIZE.to_pixels(rem),
                        cx,
                    );
                    let enabled = row.enabled && interactive;
                    let on_click = enabled.then(|| {
                        let subject = subject.clone();
                        let command = row.command.clone();
                        let handler: ClickHandler =
                            Box::new(cx.listener(move |app, _, window, cx| {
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
                                if *entered && opens_playlist && enabled {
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
                        theme,
                        artwork,
                        submenu: opens_playlist,
                        trigger: opens_playlist.then(|| menu.playlist_trigger.clone()),
                        expanded: opens_playlist && menu.playlists,
                        on_click,
                        on_hover,
                    }
                }));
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
        });
        let content = div()
            .id(if self.playlist {
                "playlist-menu-rows"
            } else {
                "item-menu-rows"
            })
            .track_scroll(&scroll)
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .flex()
            .flex_col()
            .children(groups);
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
                        "Add to Playlist"
                    } else if account_anchor.is_some() {
                        "Account"
                    } else {
                        "Music actions"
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
                .animate_height(OPEN_SPRING, available_height)
                .radius(radius)
                .backdrop(backdrop, backdrop_id)
                .child(
                    div()
                        .size_full()
                        .px(ITEM_MENU_INSET)
                        .py(ITEM_MENU_VERTICAL_INSET)
                        .child(
                            vertical_scroll_viewport(
                                content,
                                &scroll,
                                ScrollEdgeSurface::Glass {
                                    fallback: theme.glass_tinted,
                                },
                                COMPACT_SCROLL_EDGE_LENGTHS,
                            )
                            .size_full(),
                        ),
                ),
            )
            .into_any_element()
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
            MenuAction::Playlists => CortlandIcon::AddToPlaylist,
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
        let enabled = self.on_click.is_some();
        let foreground = if !enabled {
            self.theme.text_muted
        } else if self.destructive {
            self.theme.destructive_text
        } else {
            self.theme.text_primary
        };
        let icon_size = ITEM_MENU_ICON_SIZE.to_pixels(window.rem_size());
        let travel = !self.theme.reduce_motion && !cx.reduce_motion();
        let motion = ROW_SPRING.with_travel(travel);
        let highlight = spring(
            (self.id.clone(), "highlight"),
            f32::from(enabled && (hovered || self.selected || self.expanded)),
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
        let glyph = self.render_icon(icon_size, foreground, enabled && hovered, window, cx);
        let leading = if let Some(art) = self.artwork {
            div()
                .relative()
                .flex_none()
                .size(ITEM_MENU_ARTWORK_SIZE)
                .flex()
                .items_center()
                .justify_center()
                .when(!art.round, |frame| frame.rounded_sm())
                .when(art.round, |frame| frame.rounded_full())
                .overflow_hidden()
                .bg(self.theme.row_hover)
                .child(div().opacity(1. - image_opacity).child(glyph))
                .when_some(art.image, |frame, image| {
                    frame.child(
                        img(image)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .opacity(image_opacity * if enabled { 1. } else { 0.55 }),
                    )
                })
                .children(art.demand)
                .into_any_element()
        } else if !enabled && matches!(self.command, MenuAction::Favorite(_)) {
            div()
                .flex_none()
                .opacity(0.48)
                .child(glyph)
                .into_any_element()
        } else {
            glyph
        };
        let label = self.subtitle.as_ref().map_or_else(
            || self.label.clone(),
            |subtitle| format!("{} {subtitle}", self.label).into(),
        );
        let label = if enabled {
            label
        } else {
            format!("{label}, unavailable").into()
        };
        let tip =
            (self.quick && self.interactive).then(|| TooltipHint::new(label.clone(), self.theme));
        let row = div()
            .id(self.id)
            .role(Role::MenuItem)
            .aria_label(label)
            .when(self.selected && enabled, |row| row.aria_active_descendant())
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
                                    .text_color(if enabled {
                                        self.theme.text_secondary
                                    } else {
                                        self.theme.text_muted
                                    })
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
    use super::submenu_side;
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn playlist_submenu_fits_on_the_right_or_flips_to_the_left() {
        let panel = |x| Bounds {
            origin: point(px(x), px(0.)),
            size: size(px(180.), px(200.)),
        };
        let place = |x| submenu_side(px(160.), panel(x), px(600.), px(10.), px(4.));
        assert_eq!(place(40.), (false, px(366.)));
        assert_eq!(place(400.), (true, px(386.)));
        assert_eq!(place(220.), (false, px(186.)));

        let wide_panel = Bounds {
            origin: point(px(130.), px(0.)),
            size: size(px(180.), px(200.)),
        };
        assert_eq!(
            submenu_side(px(240.), wide_panel, px(500.), px(10.), px(4.)),
            (false, px(176.))
        );
    }
}
