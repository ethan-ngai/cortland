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
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use super::WorkerWake;
use platform::Transport;

const HELPER_TIMEOUT: Duration = Duration::from_secs(40);
const CANCEL_INTERVAL: Duration = Duration::from_millis(50);
const HELPER_CONNECTION: &str = "Native Apple Music helper connection";
const MAX_SAMPLE_SIZE: usize = 4 << 20;
const MAX_MESSAGE_SIZE: u64 = 8 << 20;

type Operation = Box<dyn FnOnce(&mut Transport) + Send>;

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

    pub fn auth_command_for(&self, profile: &Path) -> Command {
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

    fn launch(&self, wake: WorkerWake) -> CoreResult<PendingSession> {
        let mut command = Command::new(&self.helper);
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let (child, mut transport) = Transport::launch(command, self)?;
        let (send, operations) = mpsc::channel::<Operation>();
        let session = Session {
            runtime: self.clone(),
            child,
            operations: Some(send),
            canceled: Arc::default(),
        };

        // The caller can cancel while the helper blocks on a pipe.
        let (ready, readiness) = mpsc::channel();
        thread::Builder::new()
            .name("cortland-native-helper".into())
            .spawn(move || {
                let start = transport.wait_ready();
                if let Err(error @ CoreError::AuthRequired(_)) = &start {
                    wake.startup_auth_required(error.clone());
                }
                let started = start.is_ok();
                if ready.send(start).is_ok() && started {
                    for operation in operations {
                        operation(&mut transport);
                    }
                }
            })
            .map_err(|error| {
                playback_error(format!("Could not start native helper worker: {error}"))
            })?;
        Ok(PendingSession { session, readiness })
    }
}

pub(super) struct PlaybackRuntime {
    config: Runtime,
    pending: Option<PendingSession>,
}

impl PlaybackRuntime {
    pub(super) fn new(config: Runtime) -> Self {
        Self {
            config,
            pending: None,
        }
    }

    pub(super) fn prewarm(&mut self, wake: WorkerWake) {
        self.pending = self.config.launch(wake).ok();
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
        self.config.launch(WorkerWake::default())?.wait(canceled)
    }
}

struct PendingSession {
    session: Session,
    readiness: Receiver<CoreResult<()>>,
}

impl PendingSession {
    fn wait(mut self, canceled: Arc<AtomicBool>) -> CoreResult<Session> {
        wait(
            self.readiness,
            &canceled,
            "Native helper startup",
            Duration::ZERO,
        )?;
        self.session.canceled = canceled;
        Ok(self.session)
    }
}

pub struct Session {
    runtime: Runtime,
    child: Child,
    operations: Option<Sender<Operation>>,
    canceled: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct StreamLicense {
    session: Option<Session>,
    key: String,
    content_id: String,
}

impl StreamLicense {
    pub(super) fn rebind(&mut self, canceled: Arc<AtomicBool>) {
        if let Some(session) = &mut self.session {
            if session.operations.is_some() && matches!(session.child.try_wait(), Ok(None)) {
                session.canceled = canceled;
            } else {
                *self = Self::default();
            }
        }
    }

    pub(super) fn open_key(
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

    pub(super) fn decrypt(&mut self, data: &mut [u8]) -> CoreResult<()> {
        self.session
            .as_mut()
            .ok_or_else(|| playback_error("Missing licensed runtime"))?
            .retry_disconnect(Some((&self.content_id, &self.key)), |session| {
                session.decrypt(data)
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
                *self = self
                    .runtime
                    .launch(WorkerWake::default())?
                    .wait(self.canceled.clone())?;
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
        let id = id.to_owned();
        let uri = uri.to_owned();
        self.exchange(Duration::ZERO, move |transport| {
            transport.open_key(&id, &uri)
        })
    }

    pub fn decrypt(&mut self, data: &mut [u8]) -> CoreResult<()> {
        // The helper processes complete AES blocks, preserving the unencrypted tail.
        let length = data.len() & !15;
        if length == 0 {
            return Ok(());
        }
        if length > MAX_SAMPLE_SIZE {
            return Err(playback_error(
                "Apple Music playback sample exceeds helper limit",
            ));
        }
        let mut sample = data[..length].to_vec();
        // Drain a sample already in flight so a seek can keep its licensed session.
        sample = self.exchange(CANCEL_INTERVAL, move |transport| {
            transport.decrypt(&mut sample)?;
            Ok(sample)
        })?;
        data[..length].copy_from_slice(&sample);
        Ok(())
    }

    fn exchange<T: Send + 'static>(
        &mut self,
        cancel_grace: Duration,
        operation: impl FnOnce(&mut Transport) -> CoreResult<T> + Send + 'static,
    ) -> CoreResult<T> {
        check_canceled(&self.canceled)?;
        let result = self.request(cancel_grace, operation);
        if result.is_err() {
            self.stop();
        }
        result
    }

    fn request<T: Send + 'static>(
        &self,
        cancel_grace: Duration,
        operation: impl FnOnce(&mut Transport) -> CoreResult<T> + Send + 'static,
    ) -> CoreResult<T> {
        let (reply, receive) = mpsc::channel();
        self.operations
            .as_ref()
            .ok_or_else(|| playback_error("Native helper session is closed"))?
            .send(Box::new(move |transport| {
                let _ = reply.send(operation(transport));
            }))
            .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
        wait(
            receive,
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
    receiver: Receiver<CoreResult<T>>,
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

        runtime.prewarm(WorkerWake::default());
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
                key.len() + 3 + size_of::<u32>()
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
        license.decrypt(&mut sample).unwrap();
        assert_eq!(sample, [42; 19]);
        assert!(license.decrypt(&mut sample).is_err());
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

    #[test]
    fn a_seek_can_drain_an_in_flight_sample_reply() {
        let (send, receive) = mpsc::channel();
        send.send(Ok(7)).unwrap();
        let canceled = AtomicBool::new(true);
        assert_eq!(
            wait(receive, &canceled, "sample", CANCEL_INTERVAL).unwrap(),
            7
        );

        let (send, receive) = mpsc::channel();
        send.send(Ok(7)).unwrap();
        assert!(wait(receive, &canceled, "key", Duration::ZERO).is_err());
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reply {
    event: String,
    authenticated: bool,
    reason: String,
    #[cfg(not(target_os = "macos"))]
    id: u64,
    #[cfg(not(target_os = "macos"))]
    ok: bool,
    #[cfg(not(target_os = "macos"))]
    code: i64,
    #[cfg(not(target_os = "macos"))]
    data: String,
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
        line.clear();
        let count = reader
            .take(limit)
            .read_until(b'\n', &mut line)
            .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
        if count == 0 {
            return Err(CoreError::Unavailable(HELPER_CONNECTION));
        }
        if line.len() as u64 == limit && line.last() != Some(&b'\n') {
            return Err(playback_error("Native helper response exceeds size limit"));
        }
        if let Ok(reply) = serde_json::from_slice(&line) {
            return Ok(reply);
        }
    }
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

    impl Transport {
        #[allow(unsafe_code)]
        pub(super) fn launch(mut command: Command, config: &Runtime) -> CoreResult<(Child, Self)> {
            let (parent, child_socket) = UnixStream::pair().map_err(|error| {
                playback_error(format!("Could not create helper socket: {error}"))
            })?;
            let socket_fd = child_socket.as_raw_fd();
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

        pub(super) fn decrypt(&mut self, data: &mut [u8]) -> CoreResult<()> {
            if !self.active {
                return Err(playback_error("Native helper has no active playback key"));
            }
            self.write(&(data.len() as u32).to_le_bytes())?;
            self.write(data)?;
            self.socket
                .read_exact(data)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))
        }

        fn write(&mut self, data: &[u8]) -> CoreResult<()> {
            self.socket
                .write_all(data)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};
    use std::{
        io::Write,
        process::{ChildStdin, ChildStdout},
    };

    pub(super) struct Transport {
        input: ChildStdin,
        output: BufReader<ChildStdout>,
        request_id: u64,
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
                },
            ))
        }

        pub(super) fn wait_ready(&mut self) -> CoreResult<()> {
            wait_ready(&mut self.output)
        }

        pub(super) fn open_key(&mut self, id: &str, uri: &str) -> CoreResult<()> {
            self.call("openKey", json!({ "trackID": id, "uri": uri }))?;
            Ok(())
        }

        pub(super) fn decrypt(&mut self, data: &mut [u8]) -> CoreResult<()> {
            let reply = self.call("decrypt", json!({ "data": STANDARD.encode(&*data) }))?;
            let length = STANDARD
                .decode_slice(&reply.data, data)
                .map_err(|_| playback_error("Invalid native helper sample response"))?;
            if length != data.len() {
                return Err(playback_error(
                    "Invalid native helper sample response length",
                ));
            }
            Ok(())
        }

        fn call(&mut self, method: &str, mut fields: Value) -> CoreResult<Reply> {
            self.request_id += 1;
            fields["id"] = self.request_id.into();
            fields["method"] = method.into();
            serde_json::to_writer(&mut self.input, &fields)
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
            self.input
                .write_all(b"\n")
                .map_err(|_| CoreError::Unavailable(HELPER_CONNECTION))?;
            loop {
                let reply = read_reply(&mut self.output)?;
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
                return Ok(reply);
            }
        }
    }
}
