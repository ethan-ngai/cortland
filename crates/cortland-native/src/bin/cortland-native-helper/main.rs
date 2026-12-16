//! Rust host for the Native Core v0.2.0 x64 client ABI. Adapted from
//! native/x64/native_helper.cpp (MIT, see ../../setup/LICENSE).
mod console;
mod profile;
mod sdk;
mod wire;
use console::emit;
use serde_json::json;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug)]
struct Failure {
    stage: &'static str,
    reason: &'static str,
    code: i32,
}
type Result<T> = std::result::Result<T, Failure>;
impl Failure {
    const fn new(stage: &'static str, reason: &'static str) -> Self {
        Self {
            stage,
            reason,
            code: -1,
        }
    }
    fn check(code: i32, stage: &'static str, reason: &'static str) -> Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(Self {
                stage,
                reason,
                code,
            })
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    SelfCheck,
    Probe,
    Initialize,
    AuthPreflight,
    Auth,
    Resume,
    CachedDiagnose,
    Serve,
}
struct Options {
    mode: Mode,
    runtime: PathBuf,
    client: PathBuf,
    session: Option<PathBuf>,
}
impl Options {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let invalid = Failure::new("arguments", "unknown_argument");
        let mut runtime = None;
        let mut session = None;
        let mut client = None;
        let mut mode = None;
        while let Some(key) = args.next() {
            let value = args.next().filter(|v| !v.is_empty()).ok_or(invalid)?;
            let absolute = || std::path::absolute(Path::new(&value)).map_err(|_| invalid);
            match key.to_str() {
                Some("--runtime") if runtime.is_none() => runtime = Some(absolute()?),
                Some("--session") if session.is_none() => session = Some(absolute()?),
                Some("--client") if client.is_none() => client = Some(absolute()?),
                Some("--mode") if mode.is_none() => {
                    mode = Some(match value.to_str() {
                        Some("selfcheck") => Mode::SelfCheck,
                        Some("probe") => Mode::Probe,
                        Some("initialize") => Mode::Initialize,
                        Some("auth-preflight") => Mode::AuthPreflight,
                        Some("auth") => Mode::Auth,
                        Some("resume") => Mode::Resume,
                        Some("cached-diagnose") => Mode::CachedDiagnose,
                        Some("serve") => Mode::Serve,
                        _ => return Err(Failure::new("arguments", "unknown_mode")),
                    })
                }
                _ => return Err(invalid),
            }
        }
        let runtime = runtime.ok_or(invalid)?;
        let client = client.unwrap_or_else(|| {
            runtime.join(if cfg!(windows) {
                "libdrm_client.dll"
            } else {
                "libdrm_client.so"
            })
        });
        Ok(Self {
            mode: mode.unwrap_or(Mode::SelfCheck),
            runtime,
            client,
            session,
        })
    }
}

fn run(options: Options) -> Result<()> {
    let Options {
        mode,
        runtime,
        client,
        session,
    } = options;
    let mut sdk = sdk::Sdk::load(&client)?;
    let core = runtime.join(if cfg!(windows) {
        "libhybris-core.dll"
    } else {
        "libhybris-core.so"
    });
    let lib64 = runtime.join("rootfs/system/lib64");
    emit(
        json!({"event":"abiLoaded","clientSymbolsResolved":true,"errorDetailsAvailable":sdk.details,
        "corePresent":core.is_file(),"linkerPresent":runtime.join("hybris-linker/q.so").is_file(),
        "androidLibrariesPresent":lib64.join("libandroidappmusic.so").is_file()}),
    );
    if mode == Mode::SelfCheck {
        return Ok(());
    }
    if mode == Mode::CachedDiagnose && !sdk.details {
        return Err(Failure::new(
            "preflight",
            "updated_error_diagnostics_required",
        ));
    }
    sdk.start(&runtime, &lib64, &core)?;
    emit(json!({"event":"runtimeLoaded","androidRuntimeLoaded":true}));
    if mode == Mode::Probe {
        return Ok(());
    }
    let root = session.ok_or(Failure::new("session", "profile_required"))?;
    let probe = matches!(mode, Mode::Initialize | Mode::AuthPreflight);
    if probe
        && root.exists()
        && !root
            .read_dir()
            .is_ok_and(|mut entries| entries.next().is_none())
    {
        return Err(Failure::new(
            "preflight",
            "empty_disposable_directory_required",
        ));
    }
    if matches!(mode, Mode::Resume | Mode::Serve) && !root.join("MUSIC_TOKEN").is_file() {
        return Err(Failure::new("authorization", "login_required"));
    }
    if mode == Mode::CachedDiagnose {
        if !root.join("device-id").is_file() {
            return Err(Failure::new("session", "existing_private_context_required"));
        }
        emit(
            json!({"event":"cachedSessionAttempt","credentialsSubmitted":false,"interactiveChallengesAllowed":false}),
        );
    }
    let credentials = if mode == Mode::Auth {
        Some(wire::credentials(io::stdin().lock())?)
    } else {
        None
    };
    let id = profile::initialize(&root, probe || mode == Mode::Auth)?;
    // The SDK can reference its config from detached workers until this child exits.
    let ctx = Box::leak(Box::new(sdk.configure(&root, &lib64, &id)?));
    if probe {
        sdk.probe(ctx, mode == Mode::AuthPreflight)?;
        let event = if mode == Mode::Initialize {
            "sessionContextReady"
        } else {
            "accountFreeAuthFlowCancelled"
        };
        emit(
            json!({"event":event,"authFlowConstructed":true,"credentialsUsed":false,"nativeSignInVerified":false,"playbackLeaseRequested":false}),
        );
        return Ok(());
    }
    emit(json!({"event":"initializing","stage":"native_session"}));
    sdk.authenticate(ctx, credentials, &root)?;
    emit(
        json!({"event":"authResult","nativeSignInVerified":true,"accountAccepted":true,"credentialsLogged":false,"stage":"account_tokens"}),
    );
    if mode == Mode::Serve {
        emit(json!({"event":"decryptPipeReady","authenticated":true}));
        let result = wire::serve(&mut sdk);
        sdk.reset();
        return result;
    }
    emit(json!({"event":"cleanupStarting","stage":"native_callbacks_reset"}));
    let reset = sdk.reset();
    emit(
        json!({"event":"cleanupCompleted","callbacksReset":reset,"cleanupBounded":true,"staticDestructorsSkipped":true}),
    );
    emit(
        json!({"event":"helperCompleted","nativeOperationCompleted":true,"sessionPersisted":true,"operationStatus":0}),
    );
    Ok(())
}

fn main() {
    if console::init().is_err() {
        console::exit(2);
    }
    let status = match Options::parse(std::env::args_os().skip(1)).and_then(run) {
        Ok(()) => 0,
        Err(f) => {
            emit(
                json!({"event":"failure","stage":f.stage,"reason":f.reason,"code":f.code,"credentialsLogged":false}),
            );
            if f.stage == "arguments"
                || matches!(
                    f.reason,
                    "profile_required" | "empty_disposable_directory_required"
                )
            {
                2
            } else {
                1
            }
        }
    };
    console::exit(status);
}
