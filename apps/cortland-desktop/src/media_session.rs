use cortland_core::media_session::MediaCommand;
use cortland_platform::media_session::MediaSession;
use cortland_ui::CortlandApp;
use gpui_kit::*;

pub(super) fn attach(app: &Entity<CortlandApp>, window: &mut Window, cx: &mut App) {
    let (commands, receiver) = async_channel::unbounded();
    let session = MediaSession::new(
        #[cfg(target_os = "windows")]
        window,
        move |command| {
            // Native callbacks may run off the GPUI thread.
            let _ = commands.try_send(command);
        },
    );
    let mut session = match session {
        Ok(session) => session,
        Err(error) => {
            eprintln!("Cortland could not register system media controls: {error}");
            return;
        }
    };
    let window = window.window_handle();
    app.update(cx, |app, cx| {
        let mut reported_error = false;
        let mut publish = move |app: &CortlandApp| match session.publish(app.media_session_state())
        {
            Ok(()) => reported_error = false,
            Err(error) if !reported_error => {
                eprintln!("Cortland could not update system media controls: {error}");
                reported_error = true;
            }
            Err(_) => {}
        };
        publish(app);
        cx.observe_self(move |app, _| publish(app)).detach();
        cx.spawn(async move |app, cx| {
            while let Ok(command) = receiver.recv().await {
                let result = match command {
                    MediaCommand::Raise => window.update(cx, |_, window, cx| {
                        cx.activate(true);
                        window.activate_window();
                    }),
                    MediaCommand::Quit => window.update(cx, |_, _, cx| cx.quit()),
                    command => app.update(cx, |app, cx| app.handle_media_command(command, cx)),
                };
                if result.is_err() {
                    break;
                }
            }
        })
        .detach();
    });
}
