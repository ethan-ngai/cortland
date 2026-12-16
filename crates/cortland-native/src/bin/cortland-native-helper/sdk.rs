//! The x64 C ABI declared in Native Core v0.2.0's drm_types.h and
//! native/x64/native_helper.cpp. All SDK pointers remain inside this child.
#![allow(unsafe_code)]
use super::{Failure, Result, console::emit, profile, wire};
use libloading::Library;
use serde_json::json;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
    sync::mpsc,
    thread,
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

type Text = *const c_char;
type Auth = extern "C" fn(Text, *mut c_char, c_int, *mut c_void);
type State = extern "C" fn(Text, *mut c_void);
type Probe = unsafe extern "C" fn(Text, Text, Text) -> c_int;
type Diagnostic = unsafe extern "C" fn(extern "C" fn(Text, c_int));
type DetailHandler = unsafe extern "C" fn(extern "C" fn(*const Detail));

#[repr(C)]
struct Config {
    base: Text,
    lib64: Text,
    username: Text,
    password: Text,
    device: Text,
    offline: c_int,
    auth: Auth,
    auth_context: *mut c_void,
    state: State,
    state_context: *mut c_void,
}

#[repr(C)]
struct Detail {
    version: u32,
    depth: u32,
    kind: u32,
    flags: u32,
    code: i32,
    reserved: i32,
    external: i64,
}
const _: () = assert!(size_of::<Detail>() == 32);

extern "C" fn challenge(kind: Text, buf: *mut c_char, size: c_int, _: *mut c_void) {
    if buf.is_null() || size <= 0 {
        return;
    }
    // SAFETY: the callback's output buffer is writable for size bytes for this call.
    let out = unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), size as usize) };
    out.fill(0);
    // SAFETY: the SDK supplies a NUL-terminated challenge type when nonnull.
    if !kind.is_null() && unsafe { CStr::from_ptr(kind) } == c"2fa" {
        wire::challenge(out);
    }
}

extern "C" fn state(raw: Text, _: *mut c_void) {
    if raw.is_null() {
        return;
    }
    // SAFETY: the SDK owns this NUL-terminated state for the callback duration.
    let Ok(name) = unsafe { CStr::from_ptr(raw) }.to_str() else {
        return;
    };
    match name {
        "STARTING" | "LOGIN" | "WAITING_2FA" | "RUNNING" | "INITIALIZING_FAIRPLAY" | "FAILED" => {
            emit(json!({"event":"state","state":name}));
        }
        "PHASE_WRAPPER_SYMBOLS"
        | "PHASE_DEVICE_CONFIG"
        | "PHASE_DEVICE_STRINGS"
        | "PHASE_FOOTHILL_CONFIG"
        | "PHASE_DEVICE_GUID"
        | "PHASE_DEVICE_GUID_CONFIG"
        | "PHASE_CALLBACKS"
        | "PHASE_REQUEST_CONTEXT"
        | "PHASE_CONTEXT_PATH"
        | "PHASE_CONTEXT_CREATE"
        | "PHASE_CONTEXT_CONFIG_CREATE"
        | "PHASE_CONTEXT_CALLBACKS"
        | "PHASE_CONTEXT_MANAGER"
        | "PHASE_CONTEXT_INIT"
        | "PHASE_CONTEXT_FAIRPLAY_PATH"
        | "PHASE_PRESENTATION_CREATE"
        | "PHASE_PRESENTATION_BIND"
        | "PHASE_CONTEXT_READY"
        | "PHASE_ACCOUNT_LOGIN"
        | "PHASE_PLAYBACK_LEASE"
        | "PHASE_ACCOUNT_TOKENS"
        | "PHASE_LOGIN_FLOW_CREATE"
        | "PHASE_LOGIN_FLOW_RUN"
        | "PHASE_LOGIN_FLOW_RESPONSE"
        | "PHASE_LOGIN_RESPONSE_TYPE"
        | "PHASE_LOGIN_RESPONSE_ERROR"
        | "PHASE_AUTH_FLOW_READY" => {
            emit(json!({"event":"nativePhase","stage":name}));
        }
        _ => {}
    }
}

extern "C" fn diagnostic(raw: Text, code: c_int) {
    if raw.is_null() {
        return;
    }
    // SAFETY: the runtime provides a valid NUL-terminated diagnostic name.
    let Ok(kind) = unsafe { CStr::from_ptr(raw) }.to_str() else {
        return;
    };
    if matches!(
        kind,
        "guard_abort"
            | "guard_cpp_exception"
            | "login_response_type"
            | "login_error_code"
            | "login_empty_response"
            | "credentials_requested"
            | "two_factor_requested"
            | "credentials_cancelled"
            | "required_symbol_hash"
    ) {
        emit(json!({"event":"nativeDiagnostic","kind":kind,"code":code}));
    }
}
extern "C" fn detail(raw: *const Detail) {
    // SAFETY: the optional diagnostics ABI supplies one aligned Detail during this call.
    let Some(d) = (unsafe { raw.as_ref() }) else {
        return;
    };
    if d.version != 1 || d.depth > 2 || d.kind > 2 || d.flags & !63 != 0 {
        return;
    }
    let condition = match d.kind {
        1 => "store_services",
        2 => "media_platform",
        _ => "unknown",
    };
    let mut event = json!({"event":"nativeErrorDetail","abiVersion":1,"depth":d.depth,"condition":condition,
        "categoryVerified":d.flags&4!=0,"nestedConditionPresent":d.flags&8!=0,"truncated":d.flags&16!=0,"getterMissing":d.flags&32!=0});
    if d.flags & 1 != 0 {
        event["errorCode"] = d.code.into();
    }
    if d.flags & 2 != 0 {
        event["externalErrorCode"] = d.external.to_string().into();
    }
    emit(event);
}

const LOAD: Failure = Failure::new("runtime_load", "native_client_unavailable");

pub struct Sdk {
    init: unsafe extern "C" fn(*const Config) -> c_int,
    backend: Probe,
    prepare: Option<Probe>,
    preflight: Option<Probe>,
    session: unsafe extern "C" fn(Text, Text, Text, Text, Text, Auth, *mut c_void) -> c_int,
    account: unsafe extern "C" fn() -> *mut c_char,
    error: unsafe extern "C" fn() -> Text,
    open: unsafe extern "C" fn(Text, Text, *mut u32) -> *mut c_void,
    process: unsafe extern "C" fn(*mut c_void, u32, *mut u8, u32) -> c_int,
    shutdown: unsafe extern "C" fn(),
    pub details: bool,
    diagnostics: bool,
    key: *mut c_void,
    epoch: u32,
}

fn path(value: &Path) -> Result<CString> {
    CString::new(value.to_str().ok_or(LOAD)?).map_err(|_| LOAD)
}

impl Sdk {
    pub fn load(client: &Path) -> Result<Self> {
        if !client.is_absolute() || !client.is_file() {
            return Err(LOAD);
        }
        // SAFETY: the host supplies the trusted, installed Native Core SDK.
        // DLL search is constrained to its directory and default safe paths.
        // The SDK has detached workers, so the module must live until _exit.
        let lib = unsafe {
            #[cfg(windows)]
            let library = libloading::os::windows::Library::load_with_flags(client, 0x100 | 0x1000)
                .map(Library::from);
            #[cfg(unix)]
            let library = libloading::os::unix::Library::open(
                Some(client),
                libloading::os::unix::RTLD_NOW | libloading::os::unix::RTLD_LOCAL,
            )
            .map(Library::from);
            Box::leak(Box::new(library.map_err(|_| LOAD)?))
        };
        // SAFETY: signatures and field order match the pinned x64 C ABI.
        // Lookup fails closed if any mandatory entry point is missing.
        unsafe {
            let diagnostics = lib.get::<Diagnostic>(b"mygo_set_diagnostic_callback").ok();
            let details = lib
                .get::<DetailHandler>(b"mygo_set_error_detail_callback")
                .ok();
            if let Some(set) = &diagnostics {
                set(diagnostic);
            }
            if let Some(set) = &details {
                set(detail);
            }
            Ok(Self {
                init: *lib.get(b"drm_init").map_err(|_| LOAD)?,
                backend: *lib.get(b"hybris_backend_init").map_err(|_| LOAD)?,
                prepare: lib.get::<Probe>(b"hybris_session_probe").ok().map(|s| *s),
                preflight: lib.get::<Probe>(b"hybris_auth_flow_probe").ok().map(|s| *s),
                session: *lib.get(b"hybris_fairplay_init").map_err(|_| LOAD)?,
                account: *lib.get(b"drm_lib_get_account").map_err(|_| LOAD)?,
                error: *lib.get(b"hybris_last_error").map_err(|_| LOAD)?,
                open: *lib.get(b"hybris_open_kd_ctx_from_uri").map_err(|_| LOAD)?,
                process: *lib.get(b"hybris_backend_decrypt").map_err(|_| LOAD)?,
                shutdown: *lib.get(b"drm_lib_shutdown").map_err(|_| LOAD)?,
                diagnostics: diagnostics.is_some(),
                details: details.is_some(),
                key: ptr::null_mut(),
                epoch: 0,
            })
        }
    }

    pub fn start(&self, root: &Path, lib64: &Path, core: &Path) -> Result<()> {
        let linker = path(&root.join("hybris-linker"))?;
        let libs = path(lib64)?;
        let core = path(core)?;
        // SAFETY: these NUL-terminated paths outlive the synchronous initialization.
        let code = unsafe { (self.backend)(linker.as_ptr(), libs.as_ptr(), core.as_ptr()) };
        Failure::check(code, "android_load", "android_runtime_unavailable")
    }

    pub fn configure(&self, root: &Path, lib64: &Path, id: &str) -> Result<Context> {
        let base = path(root)?;
        let libs = path(lib64)?;
        let device = CString::new(format!(
            "Music/4.9/Android/10/MyGo Desktop/7663313/en-US/en-US/{id}"
        ))
        .map_err(|_| LOAD)?;
        let config = Box::new(Config {
            base: base.as_ptr(),
            lib64: libs.as_ptr(),
            username: ptr::null(),
            password: ptr::null(),
            device: device.as_ptr(),
            offline: 0,
            auth: challenge,
            auth_context: ptr::null_mut(),
            state,
            state_context: ptr::null_mut(),
        });
        let context = Context {
            base,
            libs,
            device,
            _config: config,
        };
        // SAFETY: the pinned config and all referenced strings remain alive with Context.
        let code = unsafe { (self.init)(&*context._config) };
        Failure::check(code, "client_config", "native_configuration_failed")?;
        Ok(context)
    }

    pub fn probe(&self, ctx: &Context, auth: bool) -> Result<()> {
        let f = if auth { self.preflight } else { self.prepare }
            .filter(|_| self.diagnostics)
            .ok_or(Failure::new("preflight", "updated_native_client_required"))?;
        // SAFETY: all C strings belong to the live session context.
        let code = unsafe { f(ctx.base.as_ptr(), ctx.device.as_ptr(), ctx.libs.as_ptr()) };
        Failure::check(
            code,
            "native_preflight",
            if auth {
                "account_free_auth_flow_failed"
            } else {
                "request_context_initialization_failed"
            },
        )
    }

    pub fn authenticate(
        &self,
        ctx: &Context,
        credentials: Option<wire::Credentials>,
        root: &Path,
    ) -> Result<()> {
        let secret = |s: &str| {
            let mut v = Zeroizing::new(Vec::with_capacity(s.len() + 1));
            v.extend_from_slice(s.as_bytes());
            v.push(0);
            v
        };
        let user = credentials.as_ref().map(|c| secret(&c.username));
        let password = credentials.as_ref().map(|c| secret(&c.password));
        wire::interactive(credentials.is_some());
        drop(credentials);
        // SAFETY: credentials are validated by wire and remain in private
        // NUL-terminated buffers until the synchronous SDK call returns.
        let code = unsafe {
            (self.session)(
                ctx.base.as_ptr(),
                ctx.device.as_ptr(),
                ctx.libs.as_ptr(),
                user.as_ref().map_or(ptr::null(), |s| s.as_ptr().cast()),
                password.as_ref().map_or(ptr::null(), |s| s.as_ptr().cast()),
                challenge,
                ptr::null_mut(),
            )
        };
        wire::interactive(false);
        drop((user, password));
        if code != 0 {
            // SAFETY: the SDK returns a borrowed error string or null.
            let raw = unsafe { (self.error)() };
            let reason = if raw.is_null() {
                "native_initialization_failed"
            } else {
                // SAFETY: the error remains valid until the next SDK call.
                let text = Zeroizing::new(
                    unsafe { CStr::from_ptr(raw) }
                        .to_string_lossy()
                        .to_ascii_lowercase(),
                );
                if text.contains("locked") || text.contains("disabled") {
                    "account_locked"
                } else if text.contains("verification") {
                    "verification_failed"
                } else if text.contains("network") || text.contains("connect") {
                    "network_error"
                } else {
                    "native_initialization_failed"
                }
            };
            return Err(Failure {
                stage: "native_session",
                reason,
                code,
            });
        }
        // SAFETY: after successful authorization the SDK returns a writable,
        // NUL-terminated account document or null. Never expose it to the pipe.
        let raw = unsafe { (self.account)() };
        if raw.is_null() {
            return Err(Failure::new("account_tokens", "native_tokens_unavailable"));
        }
        // SAFETY: use the returned buffer only until the next SDK call. The SDK
        // does not specify a cross-allocator free function, so wipe it in place.
        let bytes = unsafe {
            let n = CStr::from_ptr(raw).to_bytes().len();
            std::slice::from_raw_parts_mut(raw.cast::<u8>(), n)
        };
        let saved = profile::save_account(root, bytes);
        bytes.zeroize();
        saved
    }

    pub fn open(&mut self, id: &str, uri: &str) -> std::result::Result<(), i32> {
        self.key = ptr::null_mut();
        if id.is_empty()
            || id.len() > 20
            || !id.bytes().all(|b| b.is_ascii_digit())
            || !uri.starts_with("skd://itunes.apple.com/")
            || uri.len() >= 256
        {
            return Err(-1);
        }
        let id = CString::new(id).map_err(|_| -1)?;
        let uri = CString::new(uri).map_err(|_| -1)?;
        // SAFETY: the authorized SDK creates and owns this opaque session handle.
        self.key = unsafe { (self.open)(id.as_ptr(), uri.as_ptr(), &mut self.epoch) };
        if self.key.is_null() { Err(-1) } else { Ok(()) }
    }

    pub fn process(&mut self, bytes: &mut [u8]) -> std::result::Result<(), i32> {
        if self.key.is_null() {
            return Err(-1);
        }
        let len = u32::try_from(bytes.len()).map_err(|_| -1)?;
        // SAFETY: only the active SDK context and its matching epoch are used.
        // This exclusive slice remains writable for the complete call.
        let status = unsafe { (self.process)(self.key, self.epoch, bytes.as_mut_ptr(), len) };
        if status == 0 { Ok(()) } else { Err(status) }
    }

    pub fn reset(&self) -> bool {
        let reset = self.shutdown;
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new().spawn(move || {
            // SAFETY: no further SDK operations are issued and the module stays loaded.
            unsafe { reset() };
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(2)).is_ok()
    }
}

pub struct Context {
    base: CString,
    libs: CString,
    device: CString,
    _config: Box<Config>,
}
