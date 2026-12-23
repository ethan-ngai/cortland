//! Process boundary for an independently installed Native Core helper.

use cortland_core::{CoreError, CoreResult};
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(not(target_os = "macos"))]
use pipe::Transport;
#[cfg(target_os = "macos")]
use platform::Transport;

const HELPER_TIMEOUT: Duration = Duration::from_secs(40);
const CANCEL_INTERVAL: Duration = Duration::from_millis(50);
const HELPER_CONNECTION: &str = "Native Apple Music helper connection";
const MAX_SAMPLE_SIZE: usize = 4 << 20;
const MAX_MESSAGE_SIZE: u64 = 8 << 20;
const DECRYPT_HEADER_LEN: usize = 4;

enum HelperRequest {
    OpenKey { id: String, uri: String },
    DecryptBatch { buf: Vec<u8>, lengths: Vec<usize> },
}

enum HelperResponse {
    Opened,
    Decrypted(Vec<u8>),
}

#[derive(Clone)]
pub struct Runtime {
    helper: PathBuf,
    runtime: PathBuf,
    profile: PathBuf,
}

impl Runtime {
    pub fn new(helper: PathBuf, runtime: PathBuf, profile: PathBuf) -> CoreResult<Self> {
        if !helper.is_file() || !runtime.is_dir() {
            return Err(CoreError::Unavailable("Apple Music binary runtime"));
        }
        let absolute = |path| {
            std::path::absolute(path)
                .map_err(|_| playback_error("Invalid Apple Music runtime path"))
        };
        Ok(Self {
            helper: absolute(helper)?,
            runtime: absolute(runtime)?,
            profile: absolute(profile)?,
        })
    }

    pub fn profile(&self) -> &Path {
        &self.profile
    }

    #[cfg(feature = "legacy-account")]
    pub(crate) fn auth_command_for(&self, profile: &Path) -> Command {
        let mut command = Command::new(&self.helper);
        #[cfg(target_os = "macos")]
        command
            .arg(&self.runtime)
            .args(["wrapper-main", "--authenticate"])
            .arg(profile);
        #[cfg(not(target_os = "macos"))]
        command
            .arg("--runtime")
            .arg(&self.runtime)
            .arg("--session")
            .arg(profile)
            .args(["--mode", "auth"]);
        command
    }

    fn launch(
        &self,
        on_auth_required: impl FnOnce(CoreError) + Send + 'static,
    ) -> CoreResult<PendingSession> {
        let mut command = Command::new(&self.helper);
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let (child, mut transport) = Transport::launch(command, self)?;
        let (send, operations) = mpsc::sync_channel::<HelperRequest>(1);
        let (reply_tx, reply_rx) = mpsc::sync_channel::<CoreResult<HelperResponse>>(1);
        let session = Session {
            runtime: self.clone(),
            child,
            operations: Some(send),
            replies: reply_rx,
            scratch: Some(Vec::with_capacity(64 * 1024)),
            canceled: Arc::default(),
        };

        // The caller can cancel while the helper blocks on a pipe.
        let (ready, readiness) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("cortland-native-helper".into())
            .spawn(move || {
                let start = transport.wait_ready();
                if let Err(error @ CoreError::AuthRequired(_)) = &start {
                    on_auth_required(error.clone());
                }
                let started = start.is_ok();
                if ready.send(start).is_ok() && started {
                    for request in operations {
                        let response = match request {
                            HelperRequest::OpenKey { id, uri } => transport
                                .open_key(&id, &uri)
                                .map(|()| HelperResponse::Opened),
                            HelperRequest::DecryptBatch { mut buf, lengths } => {
                                let mut cursor = 0;
                                let mut result = Ok(());
                                for len in lengths {
                                    let end = cursor + DECRYPT_HEADER_LEN + len;
                                    if let Err(error) =
                                        transport.decrypt_framed(&mut buf[cursor..end])
                                    {
                                        result = Err(error);
                                        break;
                                    }
                                    cursor = end;
                                }
                                result.map(|()| HelperResponse::Decrypted(buf))
                            }
                        };
                        if reply_tx.send(response).is_err() {
                            break;
                        }
                    }
                }
            })
            .map_err(|error| {
                playback_error(format!("Could not start native helper worker: {error}"))
            })?;
        Ok(PendingSession { session, readiness })
    }
}

pub struct PlaybackRuntime {
    config: Runtime,
    pending: Option<PendingSession>,
}

impl PlaybackRuntime {
    pub fn new(config: Runtime) -> Self {
        Self {
            config,
            pending: None,
        }
    }

    pub fn prewarm(&mut self, on_auth_required: impl FnOnce(CoreError) + Send + 'static) {
        self.pending = self.config.launch(on_auth_required).ok();
    }

    fn start(&mut self, canceled: Arc<AtomicBool>) -> CoreResult<Session> {
        check_canceled(&canceled)?;
        if let Some(mut pending) = self.pending.take()
            && matches!(pending.session.child.try_wait(), Ok(None))
        {
            match pending.wait(canceled.clone()) {
                Ok(session) => return Ok(session),
                Err(error @ CoreError::AuthRequired(_)) => return Err(error),
                Err(_) => {}
            }
        }
        // Speculative startup can fail before playback asks for the helper.
        check_canceled(&canceled)?;
        self.config.launch(|_| {})?.wait(canceled)
    }
}

struct PendingSession {
    session: Session,
    readiness: Receiver<CoreResult<()>>,
}

impl PendingSession {
    fn wait(mut self, canceled: Arc<AtomicBool>) -> CoreResult<Session> {
        wait(
            &self.readiness,
            &canceled,
            "Native helper startup",
            Duration::ZERO,
        )?;
        self.session.canceled = canceled;
        Ok(self.session)
    }
}

struct Session {
    runtime: Runtime,
    child: Child,
    operations: Option<SyncSender<HelperRequest>>,
    replies: Receiver<CoreResult<HelperResponse>>,
    scratch: Option<Vec<u8>>,
    canceled: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct StreamLicense {
    session: Option<Session>,
    key: String,
    content_id: String,
}

impl StreamLicense {
    pub fn rebind(&mut self, canceled: Arc<AtomicBool>) {
        if let Some(session) = &mut self.session {
            if session.operations.is_some() && matches!(session.child.try_wait(), Ok(None)) {
                session.canceled = canceled;
            } else {
                *self = Self::default();
            }
        }
    }

    pub fn open_key(
        &mut self,
        runtime: &mut PlaybackRuntime,
        canceled: &Arc<AtomicBool>,
        id: &str,
        key: &str,
    ) -> CoreResult<()> {
        let content_id = if key.contains("P000000000") { "0" } else { id };
        if self.key != key || self.content_id != content_id {
            if self.session.is_none() {
                self.session = Some(runtime.start(canceled.clone())?);
            }
            self.session
                .as_mut()
                .expect("native runtime was started")
                .retry_disconnect(None, |session| session.open_key(content_id, key))?;
            content_id.clone_into(&mut self.content_id);
            key.clone_into(&mut self.key);
        }
        Ok(())
    }

    pub fn decrypt_batch(
        &mut self,
        bytes: &mut [u8],
        regions: &[std::ops::Range<usize>],
    ) -> CoreResult<()> {
        self.session
            .as_mut()
            .ok_or_else(|| playback_error("Missing licensed runtime"))?
            .retry_disconnect(Some((&self.content_id, &self.key)), |session| {
                session.decrypt_batch(bytes, regions)
            })
    }
}

impl Session {
    // Sample data is copied back only after a complete reply, so a disconnect
    // can replay the original ciphertext without repeating any decoded audio.
    fn retry_disconnect(
        &mut self,
        active_key: Option<(&str, &str)>,
        mut operation: impl FnMut(&mut Self) -> CoreResult<()>,
    ) -> CoreResult<()> {
        match operation(self) {
            Err(CoreError::Unavailable(HELPER_CONNECTION)) => {
                check_canceled(&self.canceled)?;
                *self = self.runtime.launch(|_| {})?.wait(self.canceled.clone())?;
                if let Some((id, key)) = active_key {
                    self.open_key(id, key)?;
                }
                operation(self)
            }
            result => result,
        }
    }

    pub fn open_key(&mut self, id: &str, uri: &str) -> CoreResult<()> {
        if id.is_empty()
            || id.len() > 20
            || !id.bytes().all(|byte| byte.is_ascii_digit())
            || uri.len() > u8::MAX.into()
            || !uri.starts_with("skd://itunes.apple.com/")
        {
            return Err(playback_error("Invalid Apple Music playback key reference"));
        }
        let response = self.exchange(
            Duration::ZERO,
            HelperRequest::OpenKey {
                id: id.to_owned(),
                uri: uri.to_owned(),
            },
        )?;
        match response {
            HelperResponse::Opened => Ok(()),
            HelperResponse::Decrypted(_) => {
                Err(playback_error("Unexpected native helper response"))
            }
        }
    }

    pub fn decrypt_batch(
        &mut self,
        bytes: &mut [u8],
        regions: &[std::ops::Range<usize>],
    ) -> CoreResult<()> {
        if regions.is_empty() {
            return Ok(());
        }
        let mut total_framed = 0usize;
        let mut lengths = Vec::with_capacity(regions.len());
        for region in regions {
            let slice = bytes
                .get(region.clone())
                .ok_or_else(|| playback_error("Invalid protected sample bounds"))?;
            let length = slice.len() & !15;
            if length > MAX_SAMPLE_SIZE {
                return Err(playback_error(
                    "Apple Music playback sample exceeds helper limit",
                ));
            }
            if length > 0 {
                lengths.push(length);
                total_framed += DECRYPT_HEADER_LEN + length;
            }
        }
        if lengths.is_empty() {
            return Ok(());
        }
        let mut buf = self.scratch.take().unwrap_or_default();
        buf.clear();
        buf.reserve(total_framed);
        for region in regions {
            let length = (region.end - region.start) & !15;
            if length == 0 {
                continue;
            }
            buf.extend_from_slice(&(length as u32).to_le_bytes());
            buf.extend_from_slice(&bytes[region.start..region.start + length]);
        }
        let response = self.exchange(
            CANCEL_INTERVAL,
            HelperRequest::DecryptBatch { buf, lengths },
        )?;
        match response {
            HelperResponse::Decrypted(buf) => {
                let mut cursor = 0;
                for region in regions {
                    let length = (region.end - region.start) & !15;
                    if length == 0 {
                        continue;
                    }
                    let payload_start = cursor + DECRYPT_HEADER_LEN;
                    let payload_end = payload_start + length;
                    bytes[region.start..region.start + length]
                        .copy_from_slice(&buf[payload_start..payload_end]);
                    cursor = payload_end;
                }
                if buf.capacity() <= 1024 * 1024 {
                    self.scratch = Some(buf);
                }
                Ok(())
            }
            HelperResponse::Opened => Err(playback_error("Unexpected native helper response")),
        }
    }

    fn exchange(
        &mut self,
        cancel_grace: Duration,
        request: HelperRequest,
    ) -> CoreResult<HelperResponse> {
        check_canceled(&self.canceled)?;
        let result = self.request(cancel_grace, request);
        if result.is_err() {
            self.stop();
        }
        result
    }

    fn request(
        &self,
        cancel_grace: Duration,
        request: HelperRequest,
    ) -> CoreResult<HelperResponse> {
        self.operations
            .as_ref()
            .ok_or_else(|| playback_error("Native helper session is closed"))?
            .send(request)
            .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
        wait(
            &self.replies,
            &self.canceled,
            "Native helper operation",
            cancel_grace,
        )
    }

    fn stop(&mut self) {
        if self.operations.take().is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn playback_error(message: impl Into<String>) -> CoreError {
    CoreError::Playback(message.into())
}

fn check_canceled(canceled: &AtomicBool) -> CoreResult<()> {
    if canceled.load(Ordering::Relaxed) {
        return Err(playback_error("Apple Music playback canceled"));
    }
    Ok(())
}

fn wait<T>(
    receiver: &Receiver<CoreResult<T>>,
    canceled: &AtomicBool,
    action: &str,
    cancel_grace: Duration,
) -> CoreResult<T> {
    let deadline = Instant::now() + HELPER_TIMEOUT;
    loop {
        if let Err(error) = check_canceled(canceled) {
            if cancel_grace.is_zero() {
                return Err(error);
            }
            return receiver.recv_timeout(cancel_grace).unwrap_or(Err(error));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(playback_error(format!("{action} timed out")));
        }
        match receiver.recv_timeout(remaining.min(CANCEL_INTERVAL)) {
            Ok(result) => {
                if cancel_grace.is_zero() {
                    check_canceled(canceled)?;
                }
                return result;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(CoreError::Unavailable(HELPER_CONNECTION));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_prewarm_is_replaced_by_a_fresh_helper() {
        let dir =
            std::env::temp_dir().join(format!("cortland-helper-retry-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let script = dir.join("helper.sh");
        std::fs::write(
            &script,
            r#"if [ -e "$3/attempted" ]; then
    printf '%s\n' '{"event":"decryptPipeReady","authenticated":true}'
else
    touch "$3/attempted"
    printf '%s\n' '{"event":"failure","reason":"fixture_failure"}'
fi
exec /bin/sleep 60
"#,
        )
        .unwrap();
        let mut runtime = PlaybackRuntime::new(Runtime {
            helper: "/bin/sh".into(),
            runtime: script,
            profile: dir.clone(),
        });

        runtime.prewarm(|_| {});
        assert!(runtime.pending.is_some());
        let result = runtime.start(Arc::default());
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.is_ok(), "failed prewarm should allow a cold start");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn interrupted_sample_reopens_key_and_retries_only_once() {
        let dir = std::env::temp_dir().join(format!("cortland-sample-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let script = dir.join("helper.sh");
        let key = "skd://itunes.apple.com/test";
        // Consume the key frame and sample length. Only the second helper
        // returns a full sample. Its next request and the retry both fail.
        std::fs::write(
            &script,
            format!(
                r#"
echo x >> "$3/starts"
printf '%s\n' '{{"event":"decryptPipeReady","authenticated":true}}'
dd bs=1 count={} <&3 >/dev/null
if [ "$(wc -l < "$3/starts")" -eq 2 ]; then
    dd bs=1 count=16 <&3 >&3
    dd bs=1 count=4 <&3 >/dev/null
fi
printf short >&3
"#,
                key.len() + 3 + DECRYPT_HEADER_LEN
            ),
        )
        .unwrap();
        let mut runtime = PlaybackRuntime::new(Runtime {
            helper: "/bin/sh".into(),
            runtime: script,
            profile: dir.clone(),
        });
        let mut license = StreamLicense::default();
        license
            .open_key(&mut runtime, &Arc::default(), "1", key)
            .unwrap();
        let mut sample = [42; 19];
        license
            .decrypt_batch(&mut sample, std::slice::from_ref(&(0..19)))
            .unwrap();
        assert_eq!(sample, [42; 19]);
        assert!(
            license
                .decrypt_batch(&mut sample, std::slice::from_ref(&(0..19)))
                .is_err()
        );
        assert_eq!(sample, [42; 19]);
        assert_eq!(
            std::fs::read_to_string(dir.join("starts"))
                .unwrap()
                .lines()
                .count(),
            3
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn json_helper_requests_are_single_lines_with_matching_replies() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("helper.sh");
        // Records requests. Replies include diagnostics and malformed lines.
        std::fs::write(
            &script,
            r#"printf '%s\n' '{"event":"decryptPipeReady","authenticated":true}'
read -r line; printf '%s\n' "$line" >> "$0.log"
printf '%s\n' 'noise' '{"event":"state","state":"RUNNING"}' '{"id":1,"ok":true}'
read -r line; printf '%s\n' "$line" >> "$0.log"
printf '%s\n' '{"data":"AAECAwQFBgcICQoLDA0ODw==","id":2,"ok":true}'
read -r line
printf '%s\n' '{"code":-7,"id":3,"ok":false,"reason":"native_operation_failed"}'
read -r line
printf '%s\n' '{"data":"AAEC","id":4,"ok":true}'
"#,
        )
        .unwrap();
        let config = Runtime {
            helper: "/bin/sh".into(),
            runtime: dir.path().into(),
            profile: dir.path().into(),
        };
        let mut command = Command::new(&config.helper);
        command.arg(&script).stdout(Stdio::piped());
        let (mut child, mut transport) = pipe::Transport::launch(command, &config).unwrap();
        transport.wait_ready().unwrap();
        transport
            .open_key("123", "skd://itunes.apple.com/test")
            .unwrap();

        let mut framed = [0xaa; DECRYPT_HEADER_LEN + 16];
        transport.decrypt_framed(&mut framed).unwrap();
        assert_eq!(framed[..DECRYPT_HEADER_LEN], [0xaa; DECRYPT_HEADER_LEN]);
        assert!(framed[DECRYPT_HEADER_LEN..].iter().copied().eq(0..16));
        assert!(matches!(
            transport.decrypt_framed(&mut framed),
            Err(CoreError::Playback(message)) if message == "Native helper decrypt failed (code -7)"
        ));
        assert!(transport.decrypt_framed(&mut framed).is_err());
        child.wait().unwrap();
        assert!(matches!(
            transport.decrypt_framed(&mut framed),
            Err(CoreError::Unavailable(HELPER_CONNECTION))
        ));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("helper.sh.log")).unwrap(),
            r#"{"id":1,"method":"openKey","trackID":"123","uri":"skd://itunes.apple.com/test"}
{"data":"qqqqqqqqqqqqqqqqqqqqqg==","id":2,"method":"decrypt"}
"#
        );
    }

    #[test]
    fn a_seek_can_drain_an_in_flight_sample_reply() {
        let (send, receive) = mpsc::channel();
        send.send(Ok(7)).unwrap();
        let canceled = AtomicBool::new(true);
        assert_eq!(
            wait(&receive, &canceled, "sample", CANCEL_INTERVAL).unwrap(),
            7
        );

        let (send, receive) = mpsc::channel();
        send.send(Ok(7)).unwrap();
        assert!(wait(&receive, &canceled, "key", Duration::ZERO).is_err());
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reply {
    event: String,
    authenticated: bool,
    reason: String,
}

fn read_reply(reader: &mut impl BufRead) -> CoreResult<Reply> {
    read_event(reader, MAX_MESSAGE_SIZE)
}

pub(super) fn read_event<T: serde::de::DeserializeOwned>(
    reader: &mut impl BufRead,
    limit: u64,
) -> CoreResult<T> {
    let mut line = Vec::new();
    loop {
        read_line(reader, limit, &mut line)?;
        if let Ok(reply) = serde_json::from_slice(&line) {
            return Ok(reply);
        }
    }
}

fn read_line(reader: &mut impl BufRead, limit: u64, line: &mut Vec<u8>) -> CoreResult<()> {
    line.clear();
    let count = reader
        .take(limit)
        .read_until(b'\n', line)
        .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
    if count == 0 {
        return Err(CoreError::Unavailable(HELPER_CONNECTION));
    }
    if line.len() as u64 == limit && line.last() != Some(&b'\n') {
        return Err(playback_error("Native helper response exceeds size limit"));
    }
    Ok(())
}

fn wait_ready(reader: &mut impl BufRead) -> CoreResult<()> {
    loop {
        let reply = read_reply(reader)?;
        match reply.event.as_str() {
            "decryptPipeReady" if reply.authenticated => return Ok(()),
            "authResult" | "failure"
                if matches!(
                    reply.reason.as_str(),
                    "no_cached_account" | "login_required"
                ) =>
            {
                return Err(CoreError::AuthRequired(
                    "An authenticated Apple Music runtime profile is required".into(),
                ));
            }
            "decryptPipeReady" | "failure" => {
                // Helper diagnostics can contain profile details.
                return Err(playback_error("Native Apple Music session is unavailable"));
            }
            _ => {}
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::{
        io::{self, Write},
        os::{fd::AsRawFd, unix::net::UnixStream, unix::process::CommandExt},
        process::ChildStdout,
    };

    pub(super) struct Transport {
        output: Option<BufReader<ChildStdout>>,
        socket: UnixStream,
        active: bool,
    }

    // The 8 KiB default splits a typical lossless sample into several blocking
    // writes, each waiting for the other process. Playback still works with
    // the default size, so a refusal is harmless.
    #[allow(unsafe_code)]
    fn reserve_samples(socket: &UnixStream) {
        let capacity: libc::c_int = 256 * 1024;
        for option in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
            // SAFETY: The option value is a live c_int and its exact size is passed.
            unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    option,
                    (&raw const capacity).cast(),
                    size_of_val(&capacity) as libc::socklen_t,
                );
            }
        }
    }

    impl Transport {
        #[allow(unsafe_code)]
        pub(super) fn launch(mut command: Command, config: &Runtime) -> CoreResult<(Child, Self)> {
            let (parent, child_socket) = UnixStream::pair().map_err(|error| {
                playback_error(format!("Could not create helper socket: {error}"))
            })?;
            let socket_fd = child_socket.as_raw_fd();
            for socket in [&parent, &child_socket] {
                reserve_samples(socket);
            }
            command
                .arg(&config.runtime)
                .args(["wrapper-main", "--decrypt-fd"])
                .arg(&config.profile)
                .arg("3")
                .stdin(Stdio::null());

            // SAFETY: The socket ends stay open through spawn. The post-fork callback
            // uses only async-signal-safe descriptor operations before exec.
            unsafe {
                command.pre_exec(move || {
                    if socket_fd == 3 {
                        if libc::fcntl(socket_fd, libc::F_SETFD, 0) == -1 {
                            return Err(io::Error::last_os_error());
                        }
                    } else if libc::dup2(socket_fd, 3) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = command.spawn().map_err(|error| {
                playback_error(format!(
                    "Could not start native Apple Music helper: {error}"
                ))
            })?;
            let output = child.stdout.take().expect("helper stdout is piped");
            Ok((
                child,
                Self {
                    output: Some(BufReader::new(output)),
                    socket: parent,
                    active: false,
                },
            ))
        }

        pub(super) fn wait_ready(&mut self) -> CoreResult<()> {
            let mut output = self
                .output
                .take()
                .expect("helper readiness is checked once");
            wait_ready(&mut output)?;
            thread::Builder::new()
                .name("cortland-native-helper-output".into())
                .spawn(move || io::copy(&mut output, &mut io::sink()))
                .map_err(|error| {
                    playback_error(format!("Could not drain native helper logs: {error}"))
                })?;
            Ok(())
        }

        pub(super) fn open_key(&mut self, id: &str, uri: &str) -> CoreResult<()> {
            let mut request = Vec::with_capacity(id.len() + uri.len() + 6);
            if self.active {
                // A zero-length sample ends the previous key scope.
                request.extend_from_slice(&0_u32.to_le_bytes());
            }
            request.push(id.len() as u8);
            request.extend_from_slice(id.as_bytes());
            request.push(uri.len() as u8);
            request.extend_from_slice(uri.as_bytes());
            self.write(&request)?;
            self.active = true;
            Ok(())
        }

        pub(super) fn decrypt_framed(&mut self, framed: &mut [u8]) -> CoreResult<()> {
            if !self.active {
                return Err(playback_error("Native helper has no active playback key"));
            }
            self.write(framed)?;
            self.socket
                .read_exact(&mut framed[DECRYPT_HEADER_LEN..])
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))
        }

        fn write(&mut self, data: &[u8]) -> CoreResult<()> {
            self.socket
                .write_all(data)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))
        }
    }
}

// JSON framing for the x64 helper. macOS builds it for tests only.
#[cfg(any(not(target_os = "macos"), test))]
mod pipe {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::Serialize;
    use std::{
        borrow::Cow,
        io::Write,
        process::{ChildStdin, ChildStdout},
    };

    /// Typical samples reuse one buffer. An unusually large one is released.
    const RETAINED_LINE: usize = 1024 * 1024;

    pub(super) struct Transport {
        input: ChildStdin,
        output: BufReader<ChildStdout>,
        request_id: u64,
        encoded: String,
        line: Vec<u8>,
    }

    #[derive(Serialize)]
    struct Request<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<&'a str>,
        id: u64,
        method: &'a str,
        #[serde(rename = "trackID", skip_serializing_if = "Option::is_none")]
        track: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uri: Option<&'a str>,
    }

    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Response<'a> {
        #[serde(borrow)]
        event: Cow<'a, str>,
        id: u64,
        ok: bool,
        code: i64,
        #[serde(borrow)]
        data: Cow<'a, str>,
    }

    impl Transport {
        pub(super) fn launch(mut command: Command, config: &Runtime) -> CoreResult<(Child, Self)> {
            let mut child = command
                .arg("--runtime")
                .arg(&config.runtime)
                .arg("--session")
                .arg(&config.profile)
                .args(["--mode", "serve"])
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|error| {
                    playback_error(format!(
                        "Could not start native Apple Music helper: {error}"
                    ))
                })?;
            let input = child.stdin.take().expect("helper stdin is piped");
            let output = child.stdout.take().expect("helper stdout is piped");
            Ok((
                child,
                Self {
                    input,
                    output: BufReader::new(output),
                    request_id: 0,
                    encoded: String::new(),
                    line: Vec::new(),
                },
            ))
        }

        pub(super) fn wait_ready(&mut self) -> CoreResult<()> {
            wait_ready(&mut self.output)
        }

        pub(super) fn open_key(&mut self, id: &str, uri: &str) -> CoreResult<()> {
            self.request_id += 1;
            self.send(&Request {
                data: None,
                id: self.request_id,
                method: "openKey",
                track: Some(id),
                uri: Some(uri),
            })?;
            self.receive("openKey", |_| Ok(()))
        }

        pub(super) fn decrypt_framed(&mut self, framed: &mut [u8]) -> CoreResult<()> {
            let sample = &mut framed[DECRYPT_HEADER_LEN..];
            self.request_id += 1;
            let mut encoded = std::mem::take(&mut self.encoded);
            encoded.clear();
            STANDARD.encode_string(&*sample, &mut encoded);
            let sent = self.send(&Request {
                data: Some(&encoded),
                id: self.request_id,
                method: "decrypt",
                track: None,
                uri: None,
            });
            if encoded.capacity() <= RETAINED_LINE {
                self.encoded = encoded;
            }
            sent?;
            self.receive("decrypt", |data| {
                let length = STANDARD
                    .decode_slice(data, sample)
                    .map_err(|_| playback_error("Invalid native helper sample response"))?;
                if length != sample.len() {
                    return Err(playback_error(
                        "Invalid native helper sample response length",
                    ));
                }
                Ok(())
            })
        }

        // The pipe is unbuffered. Write each request as one complete line.
        fn send(&mut self, request: &Request<'_>) -> CoreResult<()> {
            self.line.clear();
            serde_json::to_writer(&mut self.line, request)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
            self.line.push(b'\n');
            self.input
                .write_all(&self.line)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))
        }

        fn receive(
            &mut self,
            method: &str,
            accept: impl FnOnce(&str) -> CoreResult<()>,
        ) -> CoreResult<()> {
            loop {
                read_line(&mut self.output, MAX_MESSAGE_SIZE, &mut self.line)?;
                let Ok(reply) = serde_json::from_slice::<Response<'_>>(&self.line) else {
                    continue;
                };
                if reply.id == 0 {
                    if reply.event == "failure" {
                        return Err(playback_error("Native Apple Music session failed"));
                    }
                    continue;
                }
                if reply.id != self.request_id {
                    return Err(playback_error("Unexpected native helper response ID"));
                }
                if !reply.ok {
                    return Err(playback_error(format!(
                        "Native helper {method} failed (code {})",
                        reply.code
                    )));
                }
                accept(&reply.data)?;
                if self.line.capacity() > RETAINED_LINE {
                    self.line = Vec::new();
                }
                return Ok(());
            }
        }
    }
}
