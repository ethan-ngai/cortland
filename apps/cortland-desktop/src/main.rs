mod account_check;
mod connect;
mod connection;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod media_session;
#[cfg(target_os = "macos")]
mod music_video;
mod playhead;
mod preferences;
mod session;
#[cfg(target_os = "windows")]
mod windows_shortcut;

use cortland_apple::{AppleCatalog, MusicSession, StaticTokenProvider};
use cortland_audio::native::{MediaLibrary, NativePlaybackEngine, parse_preference};
use cortland_audio::streaming::{ProfileStatus, SignIn, StreamConfig, check_profile};
use cortland_core::{AppSettings, CoreError, CoreResult, PlaybackEngine, TokenProvider};
use cortland_ui::app::AccountAction;
use cortland_ui::sign_in;
use cortland_ui::{CortlandApp, CortlandAssets, register_fonts, theme::TRAFFIC_LIGHT_INSET};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

struct LinkInbox(async_channel::Receiver<cortland_core::MusicLink>);
impl Global for LinkInbox {}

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
    let (send, inbox) = async_channel::bounded(8);
    let initial = first
        .as_ref()
        .and_then(|arg| arg.to_str())
        .and_then(cortland_core::MusicLink::parse);
    let startup = match (first.as_deref(), second) {
        (None, None) if cfg!(feature = "isolated-session") => token_startup(),
        (Some(flag), None) if flag == "--token-session" => token_startup(),
        _ if cfg!(feature = "isolated-session") => Err(CoreError::Settings(
            "This build accepts only --token-session".into(),
        )),
        (Some(_), None) if initial.is_some() => {
            let _ = send.try_send(initial.unwrap());
            configure_services()
        }
        (None, None) => configure_services(),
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
        (Some(flag), None) if flag == "--connect" => configure_connect_only(),
        (Some(flag), None) if flag == "--switch-account" => configure_switch(),
        (Some(flag), None) if flag == "--connect-fixture" => Ok(Startup::Connect(ConnectLaunch {
            saved: None,
            setup: None,
            notice: None,
            reauth: false,
            fixture: true,
        })),
        (Some(flag), None) if flag == "--help" || flag == "-h" => {
            println!(
                "Usage: cortland-desktop [--demo | --token-session | --connect | --connect-fixture | --check-account | MUSIC_URL]\n\n  --token-session    Use only the supplied Music API tokens for library and upload playback\n  --check-account    Run read-only checks against the saved account\n  --demo             Open the offline demo\n  --connect          Open the Apple Music sign-in window\n  --connect-fixture  Test the full sign-in & 2FA flow locally without an Apple Account"
            );
            #[cfg(target_os = "windows")]
            println!("  --register-shortcut  Register the Start menu and media-controls icon\n  --register-links     Open cortland:// links with this installation");
            return ExitCode::SUCCESS;
        }
        _ => Err(CoreError::Settings(
            "Usage: cortland-desktop [--demo | --token-session | --connect | --connect-fixture | --check-account | MUSIC_URL]".into(),
        )),
    };
    let startup = match startup {
        Ok(startup) => startup,
        Err(error) => {
            eprintln!("Cortland could not start: {error}");
            return ExitCode::FAILURE;
        }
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
            Startup::Player(services) => open_player(services, cx),
            Startup::Connect(setup) => connect::open(setup, cx),
        }
        .expect("failed to open Cortland window");
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

fn open_player(services: Services, cx: &mut App) -> gpui_kit::Result<()> {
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
        let session_path = services.session_path.clone();
        let restore = services.settings.general.startup_behavior
            == cortland_core::StartupBehavior::RestoreLastSession;
        let app = cx.new(|cx| create_app(services, cx));
        app.update(cx, |app, cx| {
            if let Some(path) = session_path {
                session::attach(app, path, restore, cx);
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
    Connect(ConnectLaunch),
}

#[derive(Clone)]
pub(crate) struct ConnectLaunch {
    saved: Option<Box<AppleSetup>>,
    pub(crate) setup: Option<AppleSetup>,
    pub(crate) notice: Option<String>,
    pub(crate) reauth: bool,
    pub(crate) fixture: bool,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct AppleSetup {
    pub(crate) helper: PathBuf,
    pub(crate) runtime: PathBuf,
    pub(crate) profile: PathBuf,
    pub(crate) storefront: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) account_email: Option<String>,
}

impl AppleSetup {
    fn fresh_account(&self) -> Self {
        Self {
            helper: self.helper.clone(),
            runtime: self.runtime.clone(),
            profile: self
                .profile
                .with_file_name(format!("apple-profile-{}", uuid::Uuid::new_v4())),
            storefront: None,
            account_email: None,
        }
    }

    fn leave_account(&self, action: AccountAction) -> CoreResult<()> {
        self.leave_saved_account(action, &preferences::connection_path()?)
    }

    fn leave_saved_account(&self, action: AccountAction, path: &Path) -> CoreResult<()> {
        let edit = connection::Edit::begin(path, Some(self))?;
        match action {
            AccountAction::Disconnect => edit.commit(&self.fresh_account()),
            AccountAction::Reconnect => launch_sign_in("--connect"),
            AccountAction::Switch => {
                // The saved-connection watcher retires this player only after a successful switch.
                launch_sign_in("--switch-account")
            }
        }
    }

    fn storefront(&self) -> CoreResult<Option<String>> {
        normalized_storefront(storefront_override().or_else(|| self.storefront.clone()))
    }

    pub(crate) fn sign_in(&self) -> CoreResult<SignIn> {
        self.storefront()?;
        SignIn::new(
            self.helper.clone(),
            self.runtime.clone(),
            self.profile.clone(),
        )
        .map(|login| login.with_previous_account(self.account_email.clone()))
    }

    pub(crate) fn runtime_available(&self) -> bool {
        self.helper.is_file() && self.runtime.is_dir()
    }

    fn open_existing(&self, saved: Option<&Self>) -> CoreResult<Services> {
        let path = preferences::connection_path()?;
        if saved == Some(self) {
            // Reading an existing connection must never restore a disconnected account.
            let services = self.services()?;
            connection::verify(&path, saved)?;
            return Ok(services);
        }
        // A valid profile supplied via the runtime environment becomes the saved connection.
        let edit = connection::Edit::begin(&path, saved)?;
        let services = self.services()?;
        edit.commit(self)?;
        Ok(services)
    }

    fn services(&self) -> CoreResult<Services> {
        let storefront = self.storefront()?;
        let config = StreamConfig::for_desktop(
            self.helper.clone(),
            self.runtime.clone(),
            self.profile.clone(),
            storefront.clone(),
        )?;
        streaming_services(
            config,
            storefront,
            &self.profile,
            Some(Box::new(self.clone())),
        )
    }
}

// This entry point never consults the saved connection, Store session,
// legacy profile settings, native runtime or local media manifest.
fn token_startup() -> CoreResult<Startup> {
    let session = MusicSession::from_environment()?;
    let settings_path = preferences::app_settings_path()?;
    let settings = preferences::load_app_settings(&settings_path, None)?;
    token_player(
        session.tokens(),
        session.storefront().to_owned(),
        (settings, settings_path),
    )
    .map(Startup::Player)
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
        None,
    )
}

fn streaming_services(
    config: StreamConfig,
    storefront: Option<String>,
    profile: &Path,
    subscriber: Option<Box<AppleSetup>>,
) -> CoreResult<Services> {
    config.cloud_library().attach_profile_sync(profile)?;
    let filename = if subscriber.is_some() {
        "cortland-session.json"
    } else {
        "cortland-uploads-session.json"
    };
    let session_path: Arc<Path> = profile.join(filename).into();
    let legacy_playback_path = subscriber
        .as_ref()
        .map(|s| s.profile.join("cortland-playback.json"));
    stream_player(
        config,
        storefront,
        Some(session_path),
        load_settings(legacy_playback_path)?,
        subscriber,
    )
}

fn stream_player(
    config: StreamConfig,
    storefront: Option<String>,
    session_path: Option<Arc<Path>>,
    (settings, settings_path): (AppSettings, PathBuf),
    subscriber: Option<Box<AppleSetup>>,
) -> CoreResult<Services> {
    let tokens = config.tokens();
    let (cache, music) = if let Some(path) = &session_path {
        let identity = catalog_identity(tokens.as_ref())?;
        (artwork_directory(path, &identity), dirs::audio_dir())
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
        source: PlayerSource::Streaming {
            catalog,
            engine: Box::new(engine),
            subscriber,
        },
        settings,
        settings_path,
        session_path,
    })
}

fn launch_sign_in(flag: &str) -> CoreResult<()> {
    std::process::Command::new(env::current_exe().map_err(setup_error)?)
        .arg(flag)
        .spawn()
        .map_err(setup_error)?;
    Ok(())
}

fn with_bundled_runtime(saved: Option<AppleSetup>) -> Option<AppleSetup> {
    #[cfg(target_os = "macos")]
    if let Ok(exe) = env::current_exe()
        && let Some(contents) = exe.parent().and_then(Path::parent)
        && contents.ends_with("Contents")
        && let Ok(connection) = preferences::connection_path()
    {
        return resolve_bundle(saved, contents, &connection);
    }
    saved
}

#[cfg(any(target_os = "macos", test))]
fn resolve_bundle(
    saved: Option<AppleSetup>,
    contents: &Path,
    connection: &Path,
) -> Option<AppleSetup> {
    let helper = contents.join("Helpers/native-helper");
    let runtime = contents.join("Resources/AppleMusic");
    if !helper.is_file() || !runtime.join("wrapper-main").is_file() {
        return saved;
    }
    let profile = || connection.with_file_name(format!("apple-profile-{}", uuid::Uuid::new_v4()));
    let Some(mut setup) = saved else {
        return Some(AppleSetup {
            helper,
            runtime,
            profile: profile(),
            storefront: None,
            account_email: None,
        });
    };
    // Keep working custom installations. Rebase packaged paths when the app moves.
    if !setup.runtime_available() || setup.helper.ends_with("Contents/Helpers/native-helper") {
        setup.helper = helper;
        setup.runtime = runtime;
        if matches!(setup.profile.try_exists(), Ok(false)) {
            setup.profile = profile();
        }
    }
    Some(setup)
}

fn configure_switch() -> CoreResult<Startup> {
    let saved = preferences::load::<AppleSetup>(&preferences::connection_path()?)?;
    let expected = saved.clone().map(Box::new);
    Ok(Startup::Connect(ConnectLaunch {
        saved: expected,
        setup: with_bundled_runtime(saved.map(|setup| setup.fresh_account())),
        notice: Some(sign_in::SWITCH.text().into()),
        reauth: false,
        fixture: false,
    }))
}

enum PlayerSource {
    Demo,
    Catalog {
        catalog: Arc<AppleCatalog>,
        engine: Option<Box<dyn PlaybackEngine>>,
    },
    Streaming {
        catalog: Arc<AppleCatalog>,
        engine: Box<dyn PlaybackEngine>,
        subscriber: Option<Box<AppleSetup>>,
    },
}

pub(crate) struct Services {
    source: PlayerSource,
    settings: AppSettings,
    settings_path: PathBuf,
    session_path: Option<Arc<Path>>,
}

impl Services {
    pub(crate) fn demo() -> CoreResult<Self> {
        let (settings, settings_path) = load_settings(None)?;
        let session_path = settings_path.with_file_name("demo-session.json").into();
        Ok(Self {
            source: PlayerSource::Demo,
            settings,
            settings_path,
            session_path: Some(session_path),
        })
    }
}

fn load_settings(legacy_playback_path: Option<PathBuf>) -> CoreResult<(AppSettings, PathBuf)> {
    let app_path = preferences::app_settings_path()?;
    let legacy_playback_path = legacy_playback_path.or_else(|| {
        let profile = env::var_os("CORTLAND_APPLE_PROFILE_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                let connection = preferences::connection_path().ok()?;
                preferences::load::<AppleSetup>(&connection)
                    .ok()
                    .flatten()
                    .map(|setup| setup.profile)
            })?;
        Some(profile.join("cortland-playback.json"))
    });
    let settings = preferences::load_app_settings(&app_path, legacy_playback_path.as_deref())?;
    Ok((settings, app_path))
}

fn create_app(services: Services, cx: &mut Context<CortlandApp>) -> CortlandApp {
    let path = services.settings_path;
    let save = move |settings| preferences::save_app_settings(&path, &settings);
    match services.source {
        PlayerSource::Demo => {
            let mut demo = CortlandApp::with_demo_settings(services.settings, save, cx);
            demo.set_account_handler(true, None, |_| launch_sign_in("--connect"));
            demo
        }
        PlayerSource::Catalog { catalog, engine } => {
            CortlandApp::with_catalog(catalog, engine, services.settings, save, cx)
        }
        PlayerSource::Streaming {
            catalog,
            engine,
            subscriber,
        } => {
            // Uploads use the same playback settings and output worker as licensed streams.
            let mut app =
                CortlandApp::with_apple_music(catalog.clone(), engine, services.settings, save, cx);
            if let Some(setup) = subscriber {
                connection::attach_account(*setup, &mut app, cx);
                #[cfg(target_os = "macos")]
                app.set_music_video_host(music_video::NativeMusicVideos::new(catalog, cx));
            }
            app
        }
    }
}

fn normalized_storefront(value: Option<String>) -> CoreResult<Option<String>> {
    let Some(value) = value else { return Ok(None) };
    let code = value.trim();
    if code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Err(CoreError::Settings(
            "Use a two-letter Apple Music storefront code, such as us or gb.".into(),
        ));
    }
    Ok(Some(code.to_ascii_lowercase()))
}

fn storefront_override() -> Option<String> {
    env::var("CORTLAND_APPLE_STOREFRONT")
        .ok()
        .filter(|value| !value.is_empty())
}

fn configure_connect_only() -> CoreResult<Startup> {
    let saved = preferences::load::<AppleSetup>(&preferences::connection_path()?)?;
    let expected = saved.clone().map(Box::new);
    let setup = match (
        env::var_os("CORTLAND_APPLE_RUNTIME_HELPER"),
        env::var_os("CORTLAND_APPLE_RUNTIME_DIR"),
        env::var_os("CORTLAND_APPLE_PROFILE_DIR"),
    ) {
        (Some(helper), Some(runtime), Some(profile)) => {
            let cwd = env::current_dir().map_err(setup_error)?;
            let profile = cwd.join(profile);
            Some(AppleSetup {
                helper: cwd.join(helper),
                runtime: cwd.join(runtime),
                account_email: saved
                    .filter(|setup| setup.profile == profile)
                    .and_then(|s| s.account_email),
                profile,
                storefront: storefront_override(),
            })
        }
        _ => with_bundled_runtime(saved),
    };
    let reauth = setup
        .as_ref()
        .is_some_and(|s| check_profile(&s.profile) != ProfileStatus::Missing);
    Ok(Startup::Connect(ConnectLaunch {
        saved: expected,
        setup,
        notice: None,
        reauth,
        fixture: false,
    }))
}

fn configure_services() -> CoreResult<Startup> {
    let manifest = env::var_os("CORTLAND_NATIVE_MEDIA_LIBRARY");
    let streaming = (
        env::var_os("CORTLAND_APPLE_RUNTIME_HELPER"),
        env::var_os("CORTLAND_APPLE_RUNTIME_DIR"),
        env::var_os("CORTLAND_APPLE_PROFILE_DIR"),
    );
    let saved = preferences::load::<AppleSetup>(&preferences::connection_path()?)?;
    let expected = saved.clone().map(Box::new);
    let setup = match streaming {
        (Some(helper), Some(runtime), Some(profile)) if manifest.is_none() => {
            let cwd = env::current_dir().map_err(setup_error)?;
            let profile = cwd.join(profile);
            Some(AppleSetup {
                helper: cwd.join(helper),
                runtime: cwd.join(runtime),
                account_email: saved
                    .filter(|setup| setup.profile == profile)
                    .and_then(|s| s.account_email),
                profile,
                storefront: storefront_override(),
            })
        }
        (None, None, Some(profile)) if manifest.is_none() => {
            let profile = env::current_dir().map_err(setup_error)?.join(profile);
            let config = StreamConfig::uploads_from_profile(&profile)?;
            return streaming_services(
                config,
                normalized_storefront(storefront_override())?,
                &profile,
                None,
            )
            .map(Startup::Player);
        }
        (None, None, None) if manifest.is_none() => {
            saved.and_then(|s| with_bundled_runtime(Some(s)))
        }
        (None, None, None) => None,
        _ => {
            return Err(CoreError::Settings(
                "Set the profile alone for uploads or all three runtime paths for full playback. Clear CORTLAND_NATIVE_MEDIA_LIBRARY."
                    .into(),
            ));
        }
    };
    if let Some(setup) = setup {
        if !setup.runtime_available() {
            return Ok(Startup::Connect(ConnectLaunch {
                saved: expected,
                setup: Some(setup),
                notice: Some(sign_in::FIX_PATHS.text().into()),
                reauth: false,
                fixture: false,
            }));
        }
        match check_profile(&setup.profile) {
            ProfileStatus::Valid => match setup.open_existing(expected.as_deref()) {
                Ok(services) => return Ok(Startup::Player(services)),
                Err(CoreError::AuthRequired(message)) => {
                    return Ok(Startup::Connect(ConnectLaunch {
                        saved: expected,
                        setup: Some(setup),
                        notice: Some(
                            sign_in::native_message(&message)
                                .unwrap_or(sign_in::REAUTH.text())
                                .into(),
                        ),
                        reauth: true,
                        fixture: false,
                    }));
                }
                Err(error) => return Err(error),
            },
            ProfileStatus::Expired => {
                return Ok(Startup::Connect(ConnectLaunch {
                    saved: expected,
                    setup: Some(setup),
                    notice: Some(sign_in::REAUTH.text().into()),
                    reauth: true,
                    fixture: false,
                }));
            }
            ProfileStatus::Invalid => {
                return Ok(Startup::Connect(ConnectLaunch {
                    saved: expected,
                    setup: Some(setup),
                    notice: Some(sign_in::REFRESH_PROFILE.text().into()),
                    reauth: true,
                    fixture: false,
                }));
            }
            ProfileStatus::Missing => {
                return Ok(Startup::Connect(ConnectLaunch {
                    saved: expected,
                    setup: Some(setup),
                    notice: None,
                    reauth: false,
                    fixture: false,
                }));
            }
        }
    }

    let tokens = env::var("CORTLAND_APPLE_DEVELOPER_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
        .map(|token| {
            Arc::new(StaticTokenProvider::new(
                token,
                env::var("CORTLAND_APPLE_MUSIC_USER_TOKEN")
                    .ok()
                    .filter(|token| !token.trim().is_empty()),
            )) as Arc<dyn TokenProvider>
        });
    if tokens.is_none() && manifest.is_none() {
        return Ok(Startup::Connect(ConnectLaunch {
            saved: expected,
            setup: with_bundled_runtime(None),
            notice: None,
            reauth: false,
            fixture: false,
        }));
    }
    let preference = match env::var("CORTLAND_NATIVE_QUALITY") {
        Ok(quality) => Some(parse_preference(&quality)?),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => {
            return Err(CoreError::Settings(
                "CORTLAND_NATIVE_QUALITY must be valid UTF-8".into(),
            ));
        }
    };
    let engine = if let Some(manifest) = manifest {
        if tokens.is_none() {
            return Err(CoreError::Playback(
                "CORTLAND_NATIVE_MEDIA_LIBRARY requires CORTLAND_APPLE_DEVELOPER_TOKEN for catalog track IDs".into(),
            ));
        }
        let mut engine = NativePlaybackEngine::new(MediaLibrary::from_manifest(manifest)?)?;
        engine.set_preference(preference.unwrap_or_default())?;
        Some(Box::new(engine) as Box<dyn PlaybackEngine>)
    } else if preference.is_some() {
        return Err(CoreError::Playback(
            "CORTLAND_NATIVE_QUALITY requires a configured playback source".into(),
        ));
    } else {
        None
    };

    let (settings, settings_path) = load_settings(None)?;
    let provider = tokens.expect("catalog token checked above");
    let identity = catalog_identity(provider.as_ref())?;
    let session_path: Arc<Path> =
        external_session_path(&settings_path, engine.is_some(), &identity).into();
    Ok(Startup::Player(Services {
        source: PlayerSource::Catalog {
            catalog: session_catalog(
                provider,
                normalized_storefront(storefront_override())?,
                artwork_directory(&session_path, &identity),
                dirs::audio_dir(),
                None,
            ),
            engine,
        },
        settings,
        settings_path,
        session_path: Some(session_path),
    }))
}

fn setup_error(error: std::io::Error) -> CoreError {
    CoreError::Settings(format!(
        "Could not access the Apple Music configuration: {error}"
    ))
}

fn catalog_identity(provider: &dyn TokenProvider) -> CoreResult<zeroize::Zeroizing<String>> {
    Ok(zeroize::Zeroizing::new(
        match provider.media_user_token()? {
            Some(token) => token,
            None => provider.developer_or_web_token()?,
        },
    ))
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

fn artwork_directory(session: &Path, identity: &str) -> Option<PathBuf> {
    dirs::cache_dir().map(|root| {
        root.join("Cortland")
            .join("artwork-v2")
            .join(artwork_partition(session, identity))
    })
}

// Keep token and profile names out of paths. The fixed-size digest also
// separates the two inputs without assuming the profile name is UTF-8.
fn artwork_partition(session: &Path, identity: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(Sha256::digest(identity.as_bytes()))
        .chain_update(session.as_os_str().as_encoded_bytes())
        .finalize();
    format!("{digest:x}")
}

fn external_session_path(settings: &Path, local: bool, identity: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let backend = if local { "local" } else { "catalog" };
    let hash = Sha256::digest(identity.as_bytes());
    settings.with_file_name(format!("{backend}-session-{hash:x}.json"))
}

#[cfg(test)]
mod tests {
    use super::{AccountAction, AppleSetup, Path, external_session_path, preferences};

    #[test]
    fn bundled_runtime_repairs_stale_paths_and_preserves_profiles() {
        let root = tempfile::tempdir().unwrap();
        let connection = root.path().join("apple-music.json");
        let contents = root.path().join("Cortland.app/Contents");
        let resolve = |saved| super::resolve_bundle(saved, &contents, &connection);
        assert!(resolve(None).is_none());
        let helper = contents.join("Helpers/native-helper");
        let runtime = contents.join("Resources/AppleMusic");
        std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
        std::fs::write(&helper, []).unwrap();
        std::fs::create_dir_all(&runtime).unwrap();
        assert!(resolve(None).is_none());
        std::fs::write(runtime.join("wrapper-main"), []).unwrap();
        let mut setup = resolve(None).unwrap();
        assert_eq!(setup.helper, helper);
        assert_eq!(setup.runtime, runtime);
        assert_eq!(setup.profile.parent(), connection.parent());
        setup.helper = root.path().join("custom-helper");
        setup.runtime = root.path().join("custom-runtime");
        setup.profile = root.path().join("gone/profile");
        let repaired = resolve(Some(setup.clone())).unwrap();
        assert_eq!(repaired.helper, helper);
        assert_eq!(repaired.profile.parent(), connection.parent());
        std::fs::create_dir_all(&setup.profile).unwrap();
        assert_eq!(resolve(Some(setup.clone())).unwrap().profile, setup.profile);
        std::fs::write(&setup.helper, []).unwrap();
        std::fs::create_dir(&setup.runtime).unwrap();
        assert!(resolve(Some(setup.clone())).unwrap() == setup);
    }

    #[test]
    fn storefront_preflight_rejects_paths_and_preserves_automatic_selection() {
        assert_eq!(super::normalized_storefront(None).unwrap(), None);
        assert_eq!(
            super::normalized_storefront(Some(" GB ".into()))
                .unwrap()
                .as_deref(),
            Some("gb")
        );
        for invalid in ["u", "1x", "us/song", "é", "  "] {
            assert!(super::normalized_storefront(Some(invalid.into())).is_err());
        }
    }

    #[test]
    fn switching_keeps_runtime_paths_and_isolates_subscriber_data() {
        let old = AppleSetup {
            helper: "helper".into(),
            runtime: "runtime".into(),
            profile: "profiles/alice".into(),
            account_email: Some("alice@example.test".into()),
            storefront: Some("us".into()),
        };
        let next = old.fresh_account();
        assert_eq!(next.helper, old.helper);
        assert_eq!(next.runtime, old.runtime);
        assert_eq!(next.profile.parent(), old.profile.parent());
        assert_ne!(next.profile, old.profile);
        assert_ne!(next.profile, old.fresh_account().profile);
        assert!(next.account_email.is_none() && next.storefront.is_none());
        let root = tempfile::tempdir().unwrap();
        let connection = root.path().join("account.json");
        preferences::save(&connection, &old).unwrap();
        assert!(
            next.leave_saved_account(AccountAction::Disconnect, &connection)
                .is_err()
        );
        assert!(
            preferences::load::<AppleSetup>(&connection)
                .unwrap()
                .as_ref()
                == Some(&old)
        );
        old.leave_saved_account(AccountAction::Disconnect, &connection)
            .unwrap();
        let disconnected = preferences::load::<AppleSetup>(&connection)
            .unwrap()
            .unwrap();
        assert!(disconnected.account_email.is_none());
        assert_ne!(disconnected.profile, old.profile);
    }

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
        let super::PlayerSource::Streaming {
            mut engine,
            subscriber: None,
            ..
        } = player.source
        else {
            panic!("expected upload playback without a managed account");
        };
        engine
            .set_playback_settings(player.settings.playback)
            .unwrap();
        engine.set_output_settings(&player.settings.output).unwrap();
        assert_eq!(player.settings_path, settings);
        drop(engine);
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn artwork_is_scoped_to_the_session_without_disclosing_profile_names() {
        let root = tempfile::tempdir().unwrap();
        let first = Path::new("alice/cortland-session.json");
        let other = Path::new("bob/cortland-session.json");
        let cache = |path: &Path, token| root.path().join(super::artwork_partition(path, token));
        let original = cache(first, "first-subscriber");
        std::fs::create_dir_all(&original).unwrap();
        std::fs::write(original.join("cover"), b"fixture").unwrap();
        assert!(cache(first, "first-subscriber").join("cover").exists());
        assert!(!cache(other, "first-subscriber").join("cover").exists());
        assert!(!cache(first, "second-subscriber").join("cover").exists());
        let name = original.file_name().unwrap().to_str().unwrap();
        assert_eq!(name.len(), 64);
        assert!(name.bytes().all(|b| b.is_ascii_hexdigit()));
        let settings = Path::new("settings.json");
        assert_ne!(
            cache(&external_session_path(settings, true, "a"), "a"),
            cache(&external_session_path(settings, false, "a"), "a")
        );
    }

    #[test]
    fn external_sessions_separate_accounts_and_backends_without_exposing_tokens() {
        let settings = Path::new("config/settings.json");
        let path = external_session_path(settings, false, "first-subscriber");
        assert_eq!(
            path,
            external_session_path(settings, false, "first-subscriber")
        );
        assert_ne!(
            path,
            external_session_path(settings, true, "first-subscriber")
        );
        assert_ne!(
            path,
            external_session_path(settings, false, "other-subscriber")
        );
        assert!(!path.to_string_lossy().contains("first-subscriber"));
        assert_ne!(path, settings.with_file_name("catalog-session.json"));
    }
}
