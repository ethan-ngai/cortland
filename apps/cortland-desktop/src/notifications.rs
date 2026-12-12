use cortland_core::NotificationMode;
use cortland_ui::CortlandApp;
use gpui_kit::*;

const TAG: &str = "cortland-current-song";

#[derive(Default)]
struct Banners {
    last: Option<String>,
    posted: bool,
}

#[derive(Debug, PartialEq)]
enum Change {
    Show,
    Dismiss,
    None,
}

impl Banners {
    fn change(
        &mut self,
        playing: Option<&str>,
        mode: NotificationMode,
        focused: bool,
        private: bool,
    ) -> Change {
        // Remember suppressed songs too. Focus changes, resuming and leaving
        // a private session must never announce a song already in progress.
        let changed = if let Some(id) = playing
            && self.last.as_deref() != Some(id)
        {
            self.last = Some(id.to_owned());
            true
        } else {
            false
        };
        if private
            || mode == NotificationMode::Off
            || (mode == NotificationMode::WhenUnfocused && focused)
        {
            if std::mem::take(&mut self.posted) {
                return Change::Dismiss;
            }
        } else if changed {
            self.posted = true;
            return Change::Show;
        }
        Change::None
    }
}

pub(super) fn attach(app: &Entity<CortlandApp>, window: &mut Window, cx: &mut App) {
    let mut banners = Banners::default();
    app.update(cx, |_, cx| {
        cx.observe_in(app, window, move |app, _, window, cx| {
            let playback = app.playback_state();
            let song = (playback.is_playing && !playback.is_buffering)
                .then(|| app.current_track())
                .flatten();
            match banners.change(
                song.map(|s| s.id.as_str()),
                app.general_settings().track_notifications,
                window.is_window_active(),
                app.private_session(),
            ) {
                Change::Show => {
                    if let Some(song) = song {
                        cx.show_system_notification(SystemNotification {
                            tag: TAG.into(),
                            title: song.title.clone().into(),
                            body: song.artist.clone().into(),
                            actions: Vec::new(),
                        });
                    }
                }
                Change::Dismiss => cx.dismiss_system_notification(TAG).detach(),
                Change::None => {}
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{Banners, Change, NotificationMode};
    use NotificationMode::*;
    #[test]
    fn playback_reports_once_and_never_replays_suppressed_metadata() {
        let mut banners = Banners::default();
        assert_eq!(
            banners.change(Some("a"), WhenUnfocused, true, false),
            Change::None
        );
        assert_eq!(
            banners.change(Some("a"), WhenUnfocused, false, false),
            Change::None
        );
        assert_eq!(
            banners.change(Some("b"), WhenUnfocused, false, false),
            Change::Show
        );
        assert_eq!(banners.change(None, Always, true, false), Change::None);
        assert_eq!(banners.change(Some("b"), Always, true, false), Change::None);
        assert_eq!(
            banners.change(Some("c"), Always, false, true),
            Change::Dismiss
        );
        assert_eq!(
            banners.change(Some("c"), Always, false, false),
            Change::None
        );
        assert_eq!(banners.change(Some("d"), Always, true, false), Change::Show);
        assert_eq!(
            banners.change(Some("e"), Off, false, false),
            Change::Dismiss
        );
        assert_eq!(banners.change(Some("f"), Off, false, false), Change::None);
    }
}
