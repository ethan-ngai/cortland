#[cfg(legacy_account)]
mod account_check;
#[cfg(legacy_account)]
mod connect;
#[cfg(legacy_account)]
mod connection;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod media_session;
#[cfg(all(target_os = "macos", legacy_account))]
mod music_video;
mod playhead;
mod preferences;
#[cfg(legacy_account)]
mod profiles;
mod session;
#[cfg(target_os = "macos")]
mod spatial;
#[cfg(target_os = "windows")]
mod windows_shortcut;

use cortland_apple::{AppleCatalog, MusicSession};
use cortland_audio::native::NativePlaybackEngine;
use cortland_audio::streaming::StreamConfig;
use cortland_core::{AppSettings, CoreError, CoreResult, PlaybackEngine, TokenProvider};
use cortland_ui::{CortlandApp, CortlandAssets, register_fonts, theme::TRAFFIC_LIGHT_INSET};
use gpui_kit::*;
#[cfg(legacy_account)]
use profiles::{AppleSetup, ConnectLaunch, configure_services, with_bundled_runtime};
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
#[cfg(not(legacy_account))]
use token_startup as configure_services;

struct LinkInbox(async_channel::Receiver<cortland_core::MusicLink>);
impl Global for LinkInbox {}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn check_web_access(directory: &Path, port: Option<&std::ffi::OsStr>) -> ExitCode {
    const MINUTES: u64 = 15;
    let lifetime = std::time::Duration::from_secs(60 * MINUTES);
    let result = cortland_web_auth::run_local(directory, port, Some(lifetime), |port| {
        if cortland_platform::open_authorization_browser(port).is_err() {
            eprintln!(
                "Could not launch the system browser. Open the address directly on this device."
            );
        }
        println!("http://127.0.0.1:{port}/");
        eprintln!(
            "Your desktop account stays unchanged. The local server stops in {MINUTES} minutes or on Ctrl+C."
        );
        Ok(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Apple Music browser check failed. {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(legacy_account)]
const USAGE: &str = "Usage: cortland-desktop [--demo | --check-web-access DIST_DIRECTORY [PORT] | --token-session | --connect | --connect-fixture | --check-account | MUSIC_URL]";
#[cfg(not(legacy_account))]
const USAGE: &str = "Usage: cortland-desktop [--demo | --check-web-access DIST_DIRECTORY [PORT] | --token-session | MUSIC_URL]";

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let second = args.next();
    #[cfg(target_os = "windows")]
    if first
        .as_deref()
        .is_some_and(|arg| arg == "--register-shortcut")
        && second.is_none()
    {
        return windows_shortcut::register();
    }
    #[cfg(target_os = "windows")]
    if first
        .as_deref()
        .is_some_and(|arg| arg == "--register-links")
        && second.is_none()
    {
        return match env::current_exe()
            .and_then(|path| cortland_platform::windows_shell::register_music_links(&path))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Could not register Cortland links: {error}");
                ExitCode::FAILURE
            }
        };
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if first
        .as_deref()
        .is_some_and(|flag| flag == "--check-web-access")
    {
        let (Some(directory), port, None) = (second, args.next(), args.next()) else {
            eprintln!("Expected --check-web-access DIST_DIRECTORY [PORT]");
            return ExitCode::FAILURE;
        };
        return check_web_access(directory.as_ref(), port.as_deref());
    }
    let (send, inbox) = async_channel::bounded(8);
    let initial = first
        .as_ref()
        .and_then(|arg| arg.to_str())
        .and_then(cortland_core::MusicLink::parse);
    let startup = match (first.as_deref(), second) {
        (Some(flag), None) if flag == "--token-session" => token_startup(),
        (Some(_), None) if initial.is_some() => {
            let _ = send.try_send(initial.unwrap());
            configure_services()
        }
        (None, None) => configure_services(),
        #[cfg(legacy_account)]
        (Some(flag), None) if flag == "--check-account" => {
            return match account_check::run() {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => {
                    eprintln!("Account checks failed. Check the saved profile and connection.");
                    ExitCode::FAILURE
                }
            };
        }
        (Some(flag), None) if flag == "--demo" => Services::demo().map(Startup::Player),
        #[cfg(legacy_account)]
        (Some(flag), None) if flag == "--connect" => profiles::configure_connect_only(),
        #[cfg(legacy_account)]
        (Some(flag), None) if flag == "--switch-account" => profiles::configure_switch(),
        #[cfg(legacy_account)]
        (Some(flag), None) if flag == "--connect-fixture" => Ok(Startup::Connect(ConnectLaunch {
            saved: None,
            setup: None,
            notice: None,
            reauth: false,
            fixture: true,
        })),
        (Some(flag), None) if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            println!(
                "  --check-web-access DIST_DIRECTORY [PORT]    Check browser authorization without changing accounts\n  --token-session    Use only the supplied Music API tokens for library and upload playback\n  --demo             Open the offline demo"
            );
            #[cfg(legacy_account)]
            println!(
                "  --check-account    Run read-only checks against the saved account\n  --connect          Open the Apple Music sign-in window\n  --connect-fixture  Test the full sign-in & 2FA flow locally without an Apple Account"
            );
            #[cfg(target_os = "windows")]
            println!(
                "  --register-shortcut  Register the Start menu and media-controls icon\n  --register-links     Open cortland:// links with this installation"
            );
            return ExitCode::SUCCESS;
        }
        _ => Err(CoreError::Settings(USAGE.into())),
    };
    let startup = match startup {
        Ok(startup) => startup,
        Err(error) => {
            eprintln!("Cortland could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    // Read the saved session while the app starts.
    let session = match &startup {
        Startup::Player(services) => services.open_session(),
        #[cfg(legacy_account)]
        Startup::Connect(_) => None,
    };
    let application = application().with_assets(CortlandAssets);
    application.on_open_urls(move |urls| {
        for url in urls {
            if let Some(link) = cortland_core::MusicLink::parse(&url) {
                let _ = send.try_send(link);
            }
        }
    });
    application.run(move |cx| {
        cx.set_global(LinkInbox(inbox));
        #[cfg(target_os = "windows")]
        cx.set_app_identity(cortland_platform::windows_shell::APP_ID, "Cortland");
        init(cx);
        cortland_ui::app::install_app_menu(cx);
        register_fonts(cx);
        gpui_kit::component::Theme::global_mut(cx).font_family = "Cortland Sans UI".into();

        match startup {
            Startup::Player(services) => open_player_with(services, session, cx),
            #[cfg(legacy_account)]
            Startup::Connect(setup) => connect::open(setup, cx),
        }
        .expect("failed to open Cortland window");
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

#[cfg(legacy_account)]
fn open_player(services: Services, cx: &mut App) -> gpui_kit::Result<()> {
    let session = services.open_session();
    open_player_with(services, session, cx)
}

fn open_player_with(
    services: Services,
    session: Option<session::Opening>,
    cx: &mut App,
) -> gpui_kit::Result<()> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(1360.), px(860.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Cortland".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(TRAFFIC_LIGHT_INSET, TRAFFIC_LIGHT_INSET)),
        }),
        window_background: WindowBackgroundAppearance::Blurred,
        window_min_size: Some(size(px(960.), px(620.))),
        app_owns_titlebar_drag: !cfg!(target_os = "macos"),
        ..cortland_ui::player_window_options(app_window_defaults())
    };
    open_window(options, cx, |_window, cx| {
        let restore = services.restores_session();
        let app = cx.new(|cx| create_app(services, cx));
        app.update(cx, |app, cx| {
            if let Some(session) = session {
                session::attach(app, session, restore, cx);
            }
            let inbox = cx.global::<LinkInbox>().0.clone();
            cx.spawn_in(_window, async move |view, cx| {
                while let Ok(link) = inbox.recv().await {
                    if view
                        .update_in(cx, |app, window, cx| {
                            cx.activate(true);
                            window.activate_window();
                            app.open_music_link(link, window, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                let mut share_sheet = cortland_platform::share::ShareSheet::default();
                app.set_share_handler(move |link, title, position, window| {
                    share_sheet.show(
                        link,
                        title,
                        (f32::from(position.x).into(), f32::from(position.y).into()),
                        window,
                    );
                });
            }
        });
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        media_session::attach(&app, _window, cx);
        cx.new(|_| PlayerWindowContent(app))
    })?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn app_window_defaults() -> WindowOptions {
    WindowOptions {
        app_id: Some(cortland_platform::media_session::DESKTOP_ENTRY.into()),
        icon: Some(Arc::new(
            image::load_from_memory(include_bytes!("../linux/cortland.png"))
                .expect("embedded Cortland icon should be a valid PNG")
                .into_rgba8(),
        )),
        ..WindowOptions::default()
    }
}

#[cfg(not(target_os = "linux"))]
fn app_window_defaults() -> WindowOptions {
    WindowOptions::default()
}

struct PlayerWindowContent(Entity<CortlandApp>);

impl Render for PlayerWindowContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // A fixed viewport lets GPUI repaint independently animated cached children.
        self.0
            .clone()
            .cached(StyleRefinement::default().size_full())
    }
}

enum Startup {
    Player(Services),
    #[cfg(legacy_account)]
    Connect(ConnectLaunch),
}

impl Services {
    fn restores_session(&self) -> bool {
        self.settings.general.startup_behavior == cortland_core::StartupBehavior::RestoreLastSession
    }

    fn open_session(&self) -> Option<session::Opening> {
        let path = self.session_path.clone()?;
        Some(session::Opening::start(path, self.restores_session()))
    }

    pub(crate) fn demo() -> CoreResult<Self> {
        let (settings, settings_path) = standalone_settings()?;
        let session_path = settings_path.with_file_name("demo-session.json").into();
        Ok(Self {
            grant: None,
            source: PlayerSource::Demo,
            settings,
            settings_path,
            session_path: Some(session_path),
        })
    }
}

fn standalone_settings() -> CoreResult<(AppSettings, PathBuf)> {
    let path = preferences::app_settings_path()?;
    Ok((preferences::load_app_settings(&path, None)?, path))
}

// This entry point never consults the saved connection, Store session,
// legacy profile settings, native runtime or local media manifest.
fn token_startup() -> CoreResult<Startup> {
    let session = MusicSession::from_environment()?;
    let mut services = token_player(
        session.tokens(),
        session.storefront().to_owned(),
        standalone_settings()?,
    )?;
    services.grant = Some(session);
    Ok(Startup::Player(services))
}

fn token_player(
    tokens: Arc<dyn TokenProvider>,
    storefront: String,
    settings: (AppSettings, PathBuf),
) -> CoreResult<Services> {
    // A grant permits requests but cannot establish continuity with an earlier
    // account. Keep playback, searches and artwork in memory for this launch.
    stream_player(
        StreamConfig::uploads(tokens),
        Some(storefront),
        None,
        settings,
        #[cfg(legacy_account)]
        None,
    )
}

fn stream_player(
    config: StreamConfig,
    storefront: Option<String>,
    session_path: Option<Arc<Path>>,
    (settings, settings_path): (AppSettings, PathBuf),
    #[cfg(legacy_account)] subscriber: Option<Box<AppleSetup>>,
) -> CoreResult<Services> {
    let tokens = config.tokens();
    #[cfg(not(legacy_account))]
    let (cache, music) = (None, None);
    #[cfg(legacy_account)]
    let (cache, music) = if let Some(path) = &session_path {
        let identity = profiles::catalog_identity(tokens.as_ref())?;
        (
            profiles::artwork_directory(path, &identity),
            dirs::audio_dir(),
        )
    } else {
        (None, None)
    };
    let catalog = session_catalog(
        tokens,
        storefront,
        cache,
        music,
        Some(config.cloud_library()),
    );
    let mut engine = NativePlaybackEngine::stream_with_settings(config, settings.playback)?;
    engine.set_output_settings(&settings.output)?;
    Ok(Services {
        grant: None,
        source: PlayerSource::Streaming {
            catalog,
            engine: Box::new(engine),
            #[cfg(legacy_account)]
            subscriber,
        },
        settings,
        settings_path,
        session_path,
    })
}

enum PlayerSource {
    Demo,
    #[cfg(legacy_account)]
    Catalog {
        catalog: Arc<AppleCatalog>,
        engine: Option<Box<dyn PlaybackEngine>>,
    },
    Streaming {
        catalog: Arc<AppleCatalog>,
        engine: Box<dyn PlaybackEngine>,
        #[cfg(legacy_account)]
        subscriber: Option<Box<AppleSetup>>,
    },
}

pub(crate) struct Services {
    grant: Option<MusicSession>,
    source: PlayerSource,
    settings: AppSettings,
    settings_path: PathBuf,
    session_path: Option<Arc<Path>>,
}

fn create_app(services: Services, cx: &mut Context<CortlandApp>) -> CortlandApp {
    let path = services.settings_path;
    let save = move |settings| preferences::save_app_settings(&path, &settings);
    match services.source {
        PlayerSource::Demo => {
            let demo = CortlandApp::with_demo_settings(services.settings, save, cx);
            #[cfg(legacy_account)]
            let mut demo = demo;
            #[cfg(legacy_account)]
            demo.set_account_handler(true, None, |_| profiles::launch_sign_in("--connect"));
            demo
        }
        #[cfg(legacy_account)]
        PlayerSource::Catalog { catalog, engine } => {
            CortlandApp::with_catalog(catalog, engine, services.settings, save, cx)
        }
        PlayerSource::Streaming {
            catalog,
            engine,
            #[cfg(legacy_account)]
            subscriber,
        } => {
            // A player may open after sign-in, or enable native Atmos later.
            // Let GPUI run AVFoundation callbacks without nesting its event loop.
            #[cfg(target_os = "macos")]
            if engine.track_playback() == cortland_core::TrackPlayback::Standard {
                cx.spawn(async move |_, cx| {
                    if !spatial::prepare(cx).await {
                        eprintln!("System JOC decoder unavailable. Using binaural Atmos output.");
                    }
                })
                .detach();
            }
            // Uploads use the same playback settings and output worker as licensed streams.
            let mut app =
                CortlandApp::with_apple_music(catalog.clone(), engine, services.settings, save, cx);
            if let Some(session) = services.grant {
                // Closing the window also drops the captured grant.
                app.set_session_disconnect(move || drop(session));
            }
            #[cfg(legacy_account)]
            if let Some(setup) = subscriber {
                connection::attach_account(*setup, &mut app, cx);
                #[cfg(target_os = "macos")]
                app.set_music_video_host(music_video::NativeMusicVideos::new(catalog, cx));
            }
            app
        }
    }
}

fn session_catalog(
    tokens: Arc<dyn TokenProvider>,
    storefront: Option<String>,
    cache: Option<PathBuf>,
    music: Option<PathBuf>,
    cloud: Option<Arc<cortland_audio::streaming::CloudLibrary>>,
) -> Arc<AppleCatalog> {
    Arc::new(
        AppleCatalog::new(tokens, storefront)
            .with_lyrics_locale(cortland_platform::preferred_locale())
            .with_artwork_cache(cache)
            .with_upload_source(cortland_audio::upload_reader(music, cloud)),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_player_does_not_derive_account_storage_from_credentials() {
        use super::{CoreResult, TokenProvider, token_player};
        use std::sync::Arc;

        struct NoReads;
        impl TokenProvider for NoReads {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                panic!("unexpected developer token read during player setup")
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                panic!("unexpected subscriber token read during player setup")
            }
        }

        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings.json");
        let player = token_player(
            Arc::new(NoReads),
            "us".into(),
            (Default::default(), settings.clone()),
        )
        .unwrap();
        assert!(player.session_path.is_none());
        let mut engine = match player.source {
            super::PlayerSource::Streaming {
                engine,
                #[cfg(legacy_account)]
                    subscriber: None,
                ..
            } => engine,
            _ => panic!("expected upload playback without a managed account"),
        };
        assert_eq!(
            engine.track_playback(),
            cortland_core::TrackPlayback::UploadsOnly
        );
        engine
            .set_playback_settings(player.settings.playback)
            .unwrap();
        engine.set_output_settings(&player.settings.output).unwrap();
        assert_eq!(player.settings_path, settings);
        drop(engine);
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }
}
