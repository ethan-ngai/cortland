use super::*;
use crate::{
    components::{
        destination_link::destination_link, shelf::ShelfHeading,
        song_row_text::style_song_row_subtitle,
    },
    metadata::METADATA,
    theme::{
        BROWSE_PAGE_TITLE_SIZE, SHELF_HEADING_ARTWORK_SIZE, SHELF_HEADING_ARTWORK_TITLE_SIZE,
        SONG_ROW_SUBTITLE_SIZE, SONG_ROW_TEXT_LINE_HEIGHT, SONG_ROW_TITLE_SIZE, tabular_sans_font,
    },
};
use chrono::{Datelike, NaiveDate};
use cortland_core::ConcertSchedule;
use std::rc::Rc;

pub(super) fn header(
    app: &CortlandApp,
    artist: &Artist,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    let id = artist.id.clone();
    let artist_link = destination_link(
        "concert-artist",
        div()
            .truncate()
            .text_color(theme.accent_text)
            .child(artist.name.clone()),
        Some((
            Rc::new(cx.listener(move |app, _, _, cx| app.select_artist(&id, cx))),
            format!("Open {}", artist.name),
        )),
        &theme,
        window,
        cx,
    );
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .py_3()
        .child(artist_portrait(
            app.cover_for(&artist.portrait_id),
            SHELF_HEADING_ARTWORK_SIZE.to_pixels(window.rem_size()),
            &theme,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    div()
                        .font(display_font())
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.1))
                        .text_size(BROWSE_PAGE_TITLE_SIZE)
                        .child(UPCOMING_CONCERTS)
                        .id("concert-heading")
                        .role(Role::Heading)
                        .aria_label(UPCOMING_CONCERTS),
                )
                .child(artist_link),
        )
}

pub(super) fn shelf(
    app: &CortlandApp,
    artist_id: &str,
    concerts: &[ArtistConcert],
    layout: ShelfLayout,
    viewport: &SectionViewport,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    let id = SharedString::from(format!("artist-{artist_id}-concerts"));
    // Undated events have a different row height.
    let key = SectionKey {
        variant: concerts.len(),
        ..SectionKey::cards(&layout, window)
    };
    viewport.shelf(&id, key, window, cx, |window, cx| {
        Shelf::render_lazy_optional(
            id.clone(),
            ShelfHeading::from(UPCOMING_CONCERTS).with_full_listing(),
            layout,
            concerts.len().div_ceil(3),
            |column, _, _| {
                let start = column * 3;
                let events = &concerts[start..(start + 3).min(concerts.len())];
                div()
                    .flex()
                    .flex_col()
                    .children(
                        events
                            .iter()
                            .enumerate()
                            .map(|(i, event)| row(event, theme, true, i + 1 < events.len())),
                    )
                    .into_any_element()
            },
            theme,
            app.displayed_ambient_stops(),
            Some(cx.listener(|app, _, _, cx| app.open_section(StageView::UpcomingConcerts, cx))),
            window,
            cx,
        )
    })
}

fn dated(event: &ArtistConcert) -> Option<(&ConcertSchedule, NaiveDate)> {
    let schedule = event.schedule.as_ref()?;
    Some((schedule, schedule.local_date.parse().ok()?))
}

pub(super) fn schedule(
    events: &[ArtistConcert],
    page_width: f32,
    theme: CortlandTheme,
    viewport: &SectionViewport,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let mut list = div().flex_none().flex().flex_col();
    if events.is_empty() {
        return list
            .py_8()
            .text_center()
            .text_color(theme.text_secondary)
            .child("No upcoming concerts to display.");
    }
    let month = |event: &ArtistConcert| dated(event).map(|(_, date)| (date.year(), date.month()));
    for group in events.chunk_by(|a, b| month(a) == month(b)) {
        let key = SectionKey {
            rem: window.rem_size(),
            page_width,
            variant: group.len(),
            ..Default::default()
        };
        let id = SharedString::from(format!("concert-month:{}", group[0].id));
        list = list.child(viewport.section(&id, key, None, window, cx, |_, _| {
            let heading = dated(&group[0]).map(|(_, date)| {
                section_heading(METADATA.concert_date(date, "%B %Y"), &theme)
                    .pt_4()
                    .pb_1()
            });
            div()
                .flex_none()
                .flex()
                .flex_col()
                .children(heading)
                .children(
                    group
                        .iter()
                        .enumerate()
                        .map(|(i, event)| row(event, theme, false, i + 1 < group.len())),
                )
        }));
    }
    list
}

fn row(
    event: &ArtistConcert,
    theme: CortlandTheme,
    compact: bool,
    divider: bool,
) -> impl IntoElement {
    let mut row = div()
        .id(format!("concert-{}", event.id))
        .role(Role::Group)
        .aria_label(format!("{}, {}", event.city, event.details))
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .min_h(rems(SONG_ROW_HEIGHT));
    let mut body = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .min_h(rems(SONG_ROW_HEIGHT))
        .when(divider, |el| {
            el.border_b_1().border_color(theme.row_divider)
        });
    let Some((show, date)) = dated(event) else {
        return row.child(
            body.flex_col()
                .items_start()
                .justify_center()
                .gap_0()
                .py_2()
                .child(
                    div()
                        .text_size(rems(SONG_ROW_TITLE_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .child(event.city.clone()),
                )
                .child(style_song_row_subtitle(
                    div().child(event.details.clone()),
                    &theme,
                )),
        );
    };
    let weekday = METADATA.concert_date(date, "%a");
    let label = if compact {
        METADATA.concert_date(date, "%b")
    } else {
        weekday.clone()
    };
    row = row.child(
        div()
            .flex_none()
            .w(rems(SONG_ROW_HEIGHT - SONG_ROW_ARTWORK_INSET))
            .flex()
            .flex_col()
            .items_center()
            .line_height(relative(1.))
            .child(
                div()
                    .text_size(rems(SONG_ROW_SUBTITLE_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .child(label),
            )
            .child(
                div()
                    .font(tabular_sans_font())
                    .text_size(SHELF_HEADING_ARTWORK_TITLE_SIZE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(date.day().to_string()),
            ),
    );
    let time = div()
        .flex_none()
        .flex()
        .flex_col()
        .items_end()
        .line_height(relative(SONG_ROW_TEXT_LINE_HEIGHT))
        .font(tabular_sans_font())
        .text_size(rems(SONG_ROW_TITLE_SIZE))
        .text_color(theme.text_primary)
        .when(compact, |el| {
            el.child(
                div()
                    .text_color(theme.text_secondary)
                    .text_size(rems(SONG_ROW_SUBTITLE_SIZE))
                    .child(weekday),
            )
        })
        .child(show.local_time.clone());
    let location = if compact {
        SongRowText {
            title: event.city.clone().into(),
            title_weight: FontWeight::MEDIUM,
            title_color: theme.text_primary,
            explicit: false,
            title_accessory: None,
            subtitle: Some(song_row_subtitle(show.venue.clone(), &theme).into_any_element()),
        }
        .into_div(&theme)
    } else {
        div()
            .flex_1()
            .min_w_0()
            .py_2()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(event.city.clone()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(show.venue.clone()),
            )
    };
    body = body.child(location).child(time);
    row.child(body)
}
