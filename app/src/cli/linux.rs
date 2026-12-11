//! Linux abstract AF_UNIX only: no TCP, filesystem endpoint, token or lock file.
use super::*;
use std::{
    os::{linux::net::SocketAddrExt, unix::net::UnixListener as StdListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{unix::SocketAddr, UnixListener, UnixStream},
    sync::Semaphore,
    time::{timeout, timeout_at, Instant},
};

const HANDSHAKE: Duration = Duration::from_secs(3);
// 3s connect + 3s server handshake + 60s result + 3s response = 69s
// nominal worst case. Leave 21s margin; a stalled executor is not a hard RT clock.
const CLIENT_BUDGET: Duration = Duration::from_secs(90);
const RESPONSE_BUDGET: Duration = Duration::from_secs(60);
const SHOW_CLIENT_BUDGET: Duration = Duration::from_secs(15);
const CONNECTIONS: usize = 8;

/// The non-cloneable production capability is acquired BEFORE any settings,
/// runtime threads or CoreState. A private duplicate serves IPC, but this
/// original listener remains owned until graceful shutdown/runtime cleanup.
pub(crate) struct Authority {
    listener: StdListener,
    identity: Identity,
    instance: uuid::Uuid,
}
impl Authority {
    fn bind(identity: Identity, addr: &std::os::unix::net::SocketAddr) -> std::io::Result<Self> {
        let listener = StdListener::bind_addr(addr)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            identity,
            instance: uuid::Uuid::new_v4(),
        })
    }

    pub(crate) fn start(
        &self,
        core: Arc<crate::app_core::CoreState>,
        sink: crate::services::events::SharedSink,
        show: ShowHandler,
    ) -> Result<Service, String> {
        self.start_registered(core, sink, show, UnixListener::from_std)
            .map_err(diagnostic)
    }

    fn start_registered(
        &self,
        core: Arc<crate::app_core::CoreState>,
        sink: crate::services::events::SharedSink,
        show: ShowHandler,
        register: impl FnOnce(StdListener) -> std::io::Result<UnixListener>,
    ) -> Result<Service, Failure> {
        self.identity.validate_current()?;
        // Both descriptors refer to the SAME kernel bind, never a second bind.
        let listener = register(self.listener.try_clone().map_err(Failure::io)?).map_err(|_| {
            Failure::new("unavailable", "Could not register the owned IPC listener")
        })?;
        let ready = Arc::new(AtomicBool::new(false));
        let permits = Arc::new(Semaphore::new(CONNECTIONS));
        // A separate socket-task limit remains held even if an operation outlives
        // its result timeout or finishes while its error reply is still pending.
        let connection_slots = Arc::new(Semaphore::new(CONNECTIONS));
        let identity = self.identity;
        let instance = self.instance;
        let readiness = ready.clone();
        let quitting = core.quitting.clone();
        let (stop, mut stopping) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut connections: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            loop {
                // Keep accepting/rejecting during quit. Only Service cleanup,
                // AFTER shutdown_all, retires this task. The original bind
                // additionally survives until the production runtime is gone.
                let incoming = tokio::select! {
                    biased;
                    _ = &mut stopping => break,
                    incoming = listener.accept() => incoming,
                };
                let Ok((stream, _)) = incoming else {
                    eprintln!("BrassMC IPC accept failed; authority ownership retained until exit");
                    break;
                };
                if let Err(error) = identity.validate_current() {
                    eprintln!(
                        "{}; IPC admission disabled; authority ownership retained until exit",
                        diagnostic(error)
                    );
                    break;
                }
                if authenticate(&stream, identity).is_err() {
                    continue;
                }
                let Ok(connection_slot) = connection_slots.clone().try_acquire_owned() else {
                    continue;
                };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    continue;
                };
                let core = core.clone();
                let sink = sink.clone();
                let ready = ready.clone();
                let show = show.clone();
                connections.retain(|task| !task.is_finished());
                connections.push(tokio::spawn(async move {
                    let _connection_slot = connection_slot;
                    if let Err(error) = connection(
                        stream,
                        (instance, identity),
                        core,
                        sink,
                        permit,
                        ready,
                        show,
                    )
                    .await
                    {
                        eprintln!("{}", diagnostic(error));
                    }
                }));
            }
            // Never abort a connection containing an admitted lifecycle job.
            // Production closes after shutdown_all; handshake/reply waits have
            // their own bounds. No unbounded history of finished task handles.
            for connection in connections {
                let _ = connection.await;
            }
        });
        Ok(Service {
            task: Some(task),
            stop: Some(stop),
            ready: readiness,
            quitting,
        })
    }
}

pub(crate) struct Service {
    task: Option<tokio::task::JoinHandle<()>>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    ready: Arc<AtomicBool>,
    quitting: Arc<AtomicBool>,
}
impl Service {
    /// Must be queued by the production UI owner AFTER window.show succeeds.
    /// Ownership of a listening socket alone must never imply UI readiness.
    pub(crate) fn ready_callback(&self) -> impl FnOnce() + Send + 'static {
        let ready = self.ready.clone();
        let quitting = self.quitting.clone();
        move || {
            if !quitting.load(Ordering::Acquire) {
                ready.store(true, Ordering::Release);
            }
        }
    }
    pub(crate) async fn close(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        // Unexpected bootstrap unwind also asks accept to stop. Dropping a
        // JoinHandle only detaches: owned jobs are not asynchronously aborted.
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn diagnostic(error: Failure) -> String {
    format!(
        "BrassMC [{}]: {}",
        terminal(&error.code),
        terminal(&error.message)
    )
}

/// Selection is deliberately one-shot: a forwarding/startup error cannot fall
/// through to primary. Also used with injected failures by synthetic tests.
fn select_authority(
    acquired: std::io::Result<Authority>,
    forward: impl FnOnce() -> Result<(), String>,
    primary: impl FnOnce(Authority) -> Result<(), String>,
) -> Result<(), String> {
    match acquired {
        Ok(authority) => primary(authority),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => forward().map_err(|error| {
            format!(
                "{error}; endpoint already owned: no second manager or settings load was attempted"
            )
        }),
        Err(error) => Err(format!(
            "Cannot acquire the Linux authority endpoint ({}); no manager was started",
            terminal(&error.to_string())
        )),
    }
}

pub(super) fn with_authority(
    primary: impl FnOnce(Authority) -> Result<(), String>,
) -> Result<(), String> {
    let identity = user().map_err(diagnostic)?;
    let addr: std::os::unix::net::SocketAddr = address(identity.uid).map_err(diagnostic)?.into();
    select_authority(
        Authority::bind(identity, &addr),
        || {
            client_with_identity(Command::Show {}, identity)
                .map(|_| ())
                .map_err(diagnostic)
        },
        primary,
    )
}

fn availability(quitting: bool, ready: bool) -> Availability {
    if quitting {
        Availability::ShuttingDown
    } else if ready {
        Availability::Ready
    } else {
        Availability::Starting
    }
}

/// Immutable bootstrap identity. Credential-changing code is unsupported: the
/// process must never call set*uid/set*gid. Rechecking uses only identity getters,
/// not procfs/IO, and also rejects a switch where real and effective IDs match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    uid: u32,
    gid: u32,
}
impl Identity {
    fn validate(self, current: (u32, u32, u32, u32)) -> Result<(), Failure> {
        if current != (self.uid, self.uid, self.gid, self.gid) {
            return Err(Failure::new(
                "access_denied",
                "Process UID/GID changed; local IPC requires its unchanged bootstrap identity",
            ));
        }
        Ok(())
    }

    fn validate_current(self) -> Result<(), Failure> {
        self.validate(current_identity())
    }
}

fn current_identity() -> (u32, u32, u32, u32) {
    // SAFETY: these identity queries take no pointers and cannot fail.
    unsafe {
        (
            libc::getuid(),
            libc::geteuid(),
            libc::getgid(),
            libc::getegid(),
        )
    }
}

fn user() -> Result<Identity, Failure> {
    let (uid, euid, gid, egid) = current_identity();
    if uid != euid || gid != egid {
        return Err(Failure::new(
            "access_denied",
            "Setuid/setgid CLI IPC is not supported",
        ));
    }
    // SO_PEERCRED maps unmapped namespace UIDs to the kernel overflow UID.
    // Never confuse that sentinel with an actual current-user identity.
    // Only kernel identity metadata is read here, never application settings.
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open("/proc/sys/kernel/overflowuid")
        .and_then(|f| f.take(32).read_to_string(&mut text))
        .map_err(|_| {
            Failure::new(
                "not_supported",
                "Cannot establish kernel UID mapping safety",
            )
        })?;
    let overflow = text.trim().parse::<u32>().map_err(|_| {
        Failure::new(
            "not_supported",
            "Cannot establish kernel UID mapping safety",
        )
    })?;
    if uid == overflow || uid == u32::MAX {
        return Err(Failure::new(
            "not_supported",
            "Overflow/unmapped UID cannot authenticate local IPC",
        ));
    }
    let identity = Identity { uid, gid };
    identity.validate_current()?;
    Ok(identity)
}
fn address(uid: u32) -> Result<SocketAddr, Failure> {
    // Intentionally independent of version: incompatible/racing instances cannot
    // silently acquire a second discovery name. Network namespace is kernel scope.
    std::os::unix::net::SocketAddr::from_abstract_name(format!("dev.mcsm.manager.cli.uid-{uid}"))
        .map(Into::into)
        .map_err(Failure::io)
}
fn check_identity(own: u32, uid: u32, pid: Option<i32>) -> Result<(), Failure> {
    if own != uid || pid.is_none_or(|pid| pid <= 0) {
        return Err(Failure::new(
            "access_denied",
            "Local peer does not belong to the current user",
        ));
    }
    Ok(())
}
fn authenticate(stream: &UnixStream, identity: Identity) -> Result<(), Failure> {
    identity.validate_current()?;
    // Linux Tokio uses SO_PEERCRED; no protocol-supplied identity is trusted.
    let cred = stream
        .peer_cred()
        .map_err(|_| Failure::new("access_denied", "Could not verify local peer credentials"))?;
    check_identity(identity.uid, cred.uid(), cred.pid())
}

struct Bounded(Vec<u8>);
impl std::io::Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_FRAME.saturating_sub(self.0.len()) {
            return Err(std::io::Error::other("IPC response too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, Failure> {
    let mut out = Bounded(Vec::new());
    serde_json::to_writer(&mut out, value)
        .map_err(|_| Failure::new("too_large", "Local response exceeds protocol size limit"))?;
    if out.0.is_empty() || out.0.len() > limit {
        return Err(Failure::new(
            "too_large",
            "Local frame exceeds protocol size limit",
        ));
    }
    Ok(out.0)
}

// Exactly one bounded u32-BE-length JSON object per direction. On any error the
// connection is discarded, never reused after a partially read/written frame.
async fn read_frame<S: AsyncRead + Unpin, T: serde::de::DeserializeOwned>(
    stream: &mut S,
    limit: usize,
) -> Result<T, Failure> {
    let length = stream.read_u32().await.map_err(Failure::io)? as usize;
    if length == 0 || length > limit {
        return Err(Failure::new("bad_frame", "Invalid local frame size"));
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await.map_err(Failure::io)?;
    serde_json::from_slice(&bytes)
        .map_err(|_| Failure::new("bad_frame", "Invalid local JSON frame"))
}
async fn write_frame<S: AsyncWrite + Unpin>(
    stream: &mut S,
    value: &impl Serialize,
    limit: usize,
) -> Result<(), Failure> {
    let bytes = encode(value, limit)?;
    stream
        .write_u32(bytes.len() as u32)
        .await
        .map_err(Failure::io)?;
    stream.write_all(&bytes).await.map_err(Failure::io)
}

pub(super) fn client(action: Command) -> Result<Vec<Row>, Failure> {
    let identity = user()?;
    client_with_identity(action, identity)
}

fn client_with_identity(action: Command, identity: Identity) -> Result<Vec<Row>, Failure> {
    identity.validate_current()?;
    let addr = address(identity.uid)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::new("unavailable", "Could not create local IPC runtime"))?;
    rt.block_on(client_at(action, identity, &addr))
}

async fn client_at(
    action: Command,
    identity: Identity,
    addr: &SocketAddr,
) -> Result<Vec<Row>, Failure> {
    let show = matches!(action, Command::Show {});
    let budget = if show {
        SHOW_CLIENT_BUDGET
    } else {
        CLIENT_BUDGET
    };
    timeout(budget, async {
        let mut stream = timeout(HANDSHAKE, UnixStream::connect_addr(addr))
            .await.map_err(|_| Failure::timeout())?
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => Failure::new(
                    "not_running",
                    "No running BrassMC instance for this user. Open the GUI first; no manager was started",
                ),
                _ => Failure::io(e),
            })?;
        authenticate(&stream, identity)?;
        let hello: Hello = timeout(HANDSHAKE, read_frame(&mut stream, MAX_REQUEST))
            .await.map_err(|_| Failure::new(
                "not_ready",
                "BrassMC endpoint did not answer its hello (starting, busy or unavailable); no command was sent",
            ))??;
        hello.validate()?;
        identity.validate_current()?;
        let request = Request {
            protocol: PROTOCOL,
            version: VERSION.into(),
            instance: hello.instance,
            request: uuid::Uuid::new_v4(),
            action,
        };
        write_frame(&mut stream, &request, MAX_REQUEST).await?;
        stream.shutdown().await.map_err(Failure::io)?;
        let reply: Response = read_frame(&mut stream, MAX_FRAME).await?;
        if reply.protocol != PROTOCOL || reply.version != VERSION
            || reply.instance != request.instance || reply.request != request.request
        {
            return Err(Failure::new("incompatible", "Local response identity mismatch; outcome unknown"));
        }
        match reply.outcome {
            Outcome::Shown {} if show => Ok(Vec::new()),
            Outcome::Success { servers } if !show => Ok(servers),
            Outcome::Error { error } => Err(error),
            _ => Err(Failure::new("bad_frame", "Response did not acknowledge the requested action")),
        }
    }).await.map_err(|_| Failure::timeout())?
}

/// Timeout/cancellation drops only the waiter, NEVER admitted work. Its guard
/// and permit remain owned by the task until the actual service call finishes.
async fn await_owned<T: Send + 'static>(
    work: impl std::future::Future<Output = T> + Send + 'static,
    budget: Duration,
) -> Result<T, Failure> {
    timeout(budget, tokio::spawn(work))
        .await
        .map_err(|_| Failure::timeout())?
        .map_err(|_| Failure::new("internal", "Local worker failed; outcome unknown"))
}

async fn connection(
    mut stream: UnixStream,
    (instance, identity): (uuid::Uuid, Identity),
    core: Arc<crate::app_core::CoreState>,
    sink: crate::services::events::SharedSink,
    permit: tokio::sync::OwnedSemaphorePermit,
    ready: Arc<AtomicBool>,
    show: ShowHandler,
) -> Result<(), Failure> {
    authenticate(&stream, identity)?;
    let deadline = Instant::now() + HANDSHAKE;
    let hello = Hello {
        protocol: PROTOCOL,
        version: VERSION.into(),
        instance,
        availability: availability(
            core.quitting.load(Ordering::Acquire),
            ready.load(Ordering::Acquire),
        ),
    };
    let request: Request = timeout_at(deadline, async {
        write_frame(&mut stream, &hello, MAX_REQUEST).await?;
        let request: Request = read_frame(&mut stream, MAX_REQUEST).await?;
        // Write-half-close is the submission boundary: reject appended frames,
        // garbage, partial requests or clients that hold a slow stream open.
        let mut extra = [0; 1];
        if stream.read(&mut extra).await.map_err(Failure::io)? != 0 {
            return Err(Failure::new(
                "bad_frame",
                "Only one request per connection is allowed",
            ));
        }
        Ok::<_, Failure>(request)
    })
    .await
    .map_err(|_| Failure::timeout())??;
    let mut _response_permit = None;
    let is_show = matches!(request.action, Command::Show {});
    let result = match identity
        .validate_current()
        .and_then(|()| request.validate(instance))
    {
        Err(error) => Err(error),
        Ok(()) if core.quitting.load(Ordering::Acquire) => {
            Err(Failure::new("shutting_down", "BrassMC is shutting down"))
        }
        Ok(()) if !ready.load(Ordering::Acquire) => {
            Err(Failure::new("not_ready", "BrassMC UI is not ready"))
        }
        Ok(()) if is_show => request_show(&show).await.map(|()| Vec::new()),
        Ok(()) => {
            // An admitted operation is owned by a task, NOT the socket/client.
            // No timeout/select may drop server control during Start/Stop/reap.
            // Quit waits for the existing Jobs guard; process admission still
            // checks quitting. Cancel before admission is safe; after it is not
            // a rollback. The finite connection permit also bounds admitted work.
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            match core.jobs.register(cancel) {
                Err(error) => Err(Failure::new("shutting_down", error)),
                Ok(job) => {
                    let action = request.action.clone();
                    match await_owned(
                        async move {
                            let _job = job;
                            let result = server::execute(&core, sink, &action).await;
                            (result, permit)
                        },
                        RESPONSE_BUDGET,
                    )
                    .await
                    {
                        Ok((result, permit)) => {
                            _response_permit = Some(permit);
                            result
                        }
                        Err(error) => Err(error),
                    }
                }
            }
        }
    };
    let outcome = match result {
        Ok(_) if is_show => Outcome::Shown {},
        Ok(servers) => Outcome::Success { servers },
        Err(error) => Outcome::Error { error },
    };
    let mut reply = Response {
        protocol: PROTOCOL,
        version: VERSION.into(),
        instance,
        request: request.request,
        outcome,
    };
    // Serialize through a bounded writer before touching the wire: too-large
    // inventory returns a complete error, never a truncated success frame.
    if encode(&reply, MAX_FRAME).is_err() {
        reply.outcome = Outcome::Error {
            error: Failure::new(
                "too_large",
                "Inventory exceeds the CLI response limit; request one server by ID",
            ),
        };
    }
    timeout(HANDSHAKE, write_frame(&mut stream, &reply, MAX_FRAME))
        .await
        .map_err(|_| Failure::timeout())?
}

async fn request_show(show: &ShowHandler) -> Result<(), Failure> {
    let (reply, received) = tokio::sync::oneshot::channel();
    show(reply).map_err(|reason| Failure::new("show_failed", reason))?;
    timeout(HANDSHAKE, received)
        .await
        .map_err(|_| Failure::new("show_failed", "The UI did not acknowledge Show in time"))?
        .map_err(|_| {
            Failure::new(
                "show_failed",
                "The UI owner disappeared before acknowledging Show",
            )
        })?
        .map_err(|reason| {
            Failure::new(
                if reason == "shutting_down" {
                    "shutting_down"
                } else {
                    "show_failed"
                },
                reason,
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    const TEST_RELEASE_BUDGET: Duration = Duration::from_secs(5);
    const TEST_RELEASE_POLL: Duration = Duration::from_millis(10);

    fn test_addr(label: &str) -> std::os::unix::net::SocketAddr {
        // Counter: no reuse within this test process, even for identical labels.
        // PID + fresh UUID: isolate concurrent binaries/processes/PID namespaces.
        // Maximum name: 13 + 10 + 1 + 20 + 1 + 32 + 1 + 24 = 102 bytes.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        assert!(label.len() <= 24 && label.is_ascii());
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        assert_ne!(serial, u64::MAX, "synthetic endpoint counter exhausted");
        std::os::unix::net::SocketAddr::from_abstract_name(format!(
            "brassmc-test-{}-{serial}-{}-{label}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ))
        .unwrap()
    }

    fn rebind_released(
        addr: &std::os::unix::net::SocketAddr,
        deadline: std::time::Instant,
    ) -> bool {
        assert!(
            addr.as_abstract_name()
                .is_some_and(|name| name.starts_with(b"brassmc-test-")),
            "cleanup must never bind the production endpoint"
        );
        match StdListener::bind_addr(addr) {
            Ok(rebound) => {
                drop(rebound);
                true
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::AddrInUse
                    && std::time::Instant::now() < deadline =>
            {
                false
            }
            Err(error) => panic!("synthetic endpoint {addr:?} was not released: {error}"),
        }
    }

    // Only AFTER all known owners/peers are dropped. Never use these helpers
    // for initial acquisition or for the immediate single-owner assertion.
    // Parallel fork/exec fixtures can briefly inherit a CLOEXEC listener FD;
    // closing this process's last owner alone need not release the kernel name.
    fn assert_released(addr: &std::os::unix::net::SocketAddr) {
        let deadline = std::time::Instant::now() + TEST_RELEASE_BUDGET;
        while !rebind_released(addr, deadline) {
            std::thread::sleep(TEST_RELEASE_POLL);
        }
    }

    async fn assert_released_async(addr: &std::os::unix::net::SocketAddr) {
        let deadline = std::time::Instant::now() + TEST_RELEASE_BUDGET;
        while !rebind_released(addr, deadline) {
            tokio::time::sleep(TEST_RELEASE_POLL).await;
        }
    }

    fn drain_test_backlog(listener: &StdListener) {
        // Authority binds nonblocking. Cleanup only; never accepts during the
        // actual unserved-readiness assertion. Bound the number of peer drops.
        for _ in 0..CONNECTIONS {
            match listener.accept() {
                Ok((peer, _)) => drop(peer),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(error) => panic!("cannot drain synthetic listener backlog: {error}"),
            }
        }
        panic!("unexpected synthetic listener backlog exceeded the cleanup bound");
    }

    async fn finish_test_peer(mut peer: tokio::task::JoinHandle<()>) {
        match timeout(TEST_RELEASE_BUDGET, &mut peer).await {
            Ok(result) => result.unwrap(),
            Err(_) => {
                // Only synthetic handshake peers, NEVER production lifecycle
                // jobs. Await cancellation so their sockets are actually closed.
                peer.abort();
                let _ = timeout(TEST_RELEASE_BUDGET, peer)
                    .await
                    .expect("canceled synthetic peer did not release its task");
                panic!("synthetic IPC peer did not finish within the cleanup budget");
            }
        }
    }
    fn core_fixture() -> (tempfile::TempDir, Arc<crate::app_core::CoreState>) {
        let root = tempfile::tempdir().unwrap();
        let core = Arc::new(crate::app_core::CoreState::new(
            crate::services::settings::Settings {
                servers_dir: root.path().to_string_lossy().into(),
                notify_desktop: false,
                ..Default::default()
            },
        ));
        (root, core)
    }
    fn sink() -> crate::services::events::SharedSink {
        Arc::new(crate::services::events::StderrSink::new())
    }
    fn no_show() -> ShowHandler {
        Arc::new(|_| Err("unexpected_show"))
    }
    fn synthetic_identity() -> Identity {
        Identity {
            uid: 1000,
            gid: 1000,
        }
    }

    #[test]
    fn contention_and_failed_forwarding_never_enter_the_primary_factory() {
        use std::cell::Cell;
        let addr = test_addr("contention");
        let primary = Authority::bind(synthetic_identity(), &addr).unwrap();
        let factories = Cell::new(0);
        let forwarded = Cell::new(0);
        for error in [
            None,
            Some("not_ready"),
            Some("incompatible"),
            Some("access_denied"),
            Some("show_failed"),
        ] {
            let result = select_authority(
                Authority::bind(synthetic_identity(), &addr),
                || {
                    forwarded.set(forwarded.get() + 1);
                    error.map_or(Ok(()), |error| Err(error.into()))
                },
                |_| {
                    factories.set(factories.get() + 1);
                    Ok(())
                },
            );
            assert_eq!(result.is_err(), error.is_some());
        }
        assert_eq!(factories.get(), 0);
        assert_eq!(forwarded.get(), 5);
        drop(primary);
        assert_released(&addr);
        // A distinct factory-selection case must not recycle a cleanup probe's
        // descriptor/name (which another parallel fork may briefly inherit).
        let addr = test_addr("new_primary");
        select_authority(
            Authority::bind(synthetic_identity(), &addr),
            || panic!("must not forward a successful bind"),
            |_| {
                factories.set(factories.get() + 1);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(factories.get(), 1);
        assert_released(&addr);
    }

    #[test]
    fn injected_primary_spawn_or_window_failure_drops_ownership_without_fallback() {
        for message in [
            "injected runtime thread spawn failure",
            "injected window creation failure",
        ] {
            let addr = test_addr("bootstrap_failure");
            let error = select_authority(
                Authority::bind(synthetic_identity(), &addr),
                || panic!("startup failure must not forward/rebind"),
                |_authority| {
                    assert_eq!(
                        StdListener::bind_addr(&addr).unwrap_err().kind(),
                        std::io::ErrorKind::AddrInUse
                    );
                    Err(message.into())
                },
            )
            .unwrap_err();
            assert_eq!(error, message);
            assert_released(&addr);
        }
        let error = select_authority(
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            || panic!("must not forward non-contention errors"),
            |_| panic!("must not create a manager after bind failure"),
        )
        .unwrap_err();
        assert!(error.contains("no manager"));
    }

    #[tokio::test]
    async fn registration_failure_keeps_the_original_bind_until_its_owner_unwinds() {
        let addr = test_addr("registration_failure");
        let authority = Authority::bind(user().unwrap(), &addr).unwrap();
        let (_root, core) = core_fixture();
        let failed = authority.start_registered(core, sink(), no_show(), |_| {
            Err(std::io::Error::other("injected registration failure"))
        });
        assert!(failed.is_err());
        assert_eq!(
            StdListener::bind_addr(&addr).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        drop(authority);
        assert_released_async(&addr).await;
    }

    #[tokio::test]
    async fn authority_stays_bound_through_not_ready_show_ack_and_graceful_shutdown() {
        use std::sync::atomic::AtomicUsize;
        let addr = test_addr("authority_shutdown");
        let uid = user().unwrap();
        let authority = Authority::bind(uid, &addr).unwrap();
        let (_root, core) = core_fixture();
        let shows = Arc::new(AtomicUsize::new(0));
        let observed = shows.clone();
        let show: ShowHandler = Arc::new(move |reply| {
            observed.fetch_add(1, Ordering::AcqRel);
            let _ = reply.send(Ok(()));
            Ok(())
        });
        let service = authority.start(core.clone(), sink(), show).unwrap();
        let address: SocketAddr = addr.clone().into();
        assert_eq!(
            client_at(Command::Show {}, uid, &address)
                .await
                .unwrap_err()
                .code,
            "not_ready"
        );
        assert_eq!(shows.load(Ordering::Acquire), 0);
        // Pure readiness callback, NOT a claim that this test runs a GUI.
        // The desktop headless chain separately exercises the real UI adapter.
        service.ready_callback()();
        assert!(client_at(Command::Show {}, uid, &address)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(shows.load(Ordering::Acquire), 1);
        assert!(client_at(Command::List {}, uid, &address)
            .await
            .unwrap()
            .is_empty());
        let ownership = core
            .jobs
            .register(Arc::new(AtomicBool::new(false)))
            .unwrap();
        core.begin_quit();
        assert_eq!(
            client_at(Command::Show {}, uid, &address)
                .await
                .unwrap_err()
                .code,
            "shutting_down"
        );
        assert_eq!(shows.load(Ordering::Acquire), 1);
        assert!(!core.jobs.is_empty());
        assert_eq!(
            StdListener::bind_addr(&addr).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        drop(ownership);
        crate::app_core::shutdown_all(core.clone(), sink()).await;
        assert_eq!(core.shutdown_phase.load(Ordering::Acquire), 3);
        service.close().await;
        assert_eq!(
            StdListener::bind_addr(&addr).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        drop(authority);
        assert_released_async(&addr).await;
    }

    #[tokio::test]
    async fn show_waits_for_ui_ack_and_dropped_waiter_closes_the_queued_reply() {
        for cancel in [false, true] {
            let (queued, received) = tokio::sync::oneshot::channel::<ShowReply>();
            let queued = std::sync::Mutex::new(Some(queued));
            let show: ShowHandler = Arc::new(move |reply| {
                queued.lock().unwrap().take().unwrap().send(reply).unwrap();
                Ok(())
            });
            let waiter = tokio::spawn(async move { request_show(&show).await });
            let reply = received.await.unwrap();
            assert!(
                !waiter.is_finished(),
                "enqueue alone is not acknowledgement"
            );
            if cancel {
                waiter.abort();
                assert!(waiter.await.unwrap_err().is_cancelled());
                assert!(reply.is_closed());
            } else {
                reply.send(Ok(())).unwrap();
                waiter.await.unwrap().unwrap();
            }
        }
    }

    #[tokio::test]
    async fn show_queue_failure_negative_ack_and_missing_ui_owner_are_errors() {
        let unavailable: ShowHandler = Arc::new(|_| Err("event_loop_unavailable"));
        assert_eq!(
            request_show(&unavailable).await.unwrap_err().code,
            "show_failed"
        );
        let quitting: ShowHandler = Arc::new(|reply| {
            let _ = reply.send(Err("shutting_down"));
            Ok(())
        });
        assert_eq!(
            request_show(&quitting).await.unwrap_err().code,
            "shutting_down"
        );
        let disappeared: ShowHandler = Arc::new(|reply| {
            drop(reply);
            Ok(())
        });
        assert_eq!(
            request_show(&disappeared).await.unwrap_err().code,
            "show_failed"
        );
    }

    #[tokio::test]
    async fn older_owner_is_rejected_before_any_show_request_bytes_are_sent() {
        let addr = test_addr("older_owner");
        let address: SocketAddr = addr.clone().into();
        let listener = UnixListener::bind_addr(&address).unwrap();
        let owner = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let old = serde_json::json!({
                "protocol": 2, "version": VERSION, "instance": uuid::Uuid::new_v4()
            });
            write_frame(&mut stream, &old, MAX_REQUEST).await.unwrap();
            let mut byte = [0];
            assert_eq!(stream.read(&mut byte).await.unwrap(), 0);
        });
        let result = client_at(Command::Show {}, user().unwrap(), &address).await;
        finish_test_peer(owner).await;
        assert_released_async(&addr).await;
        assert_eq!(result.unwrap_err().code, "incompatible");
    }

    #[tokio::test]
    async fn bound_but_unserved_startup_reports_not_ready_without_creating_a_core() {
        let addr = test_addr("bound_unserved");
        let uid = user().unwrap();
        let authority = Authority::bind(uid, &addr).unwrap();
        // No CoreState, UI, worker or accept task: this is the actual early
        // bootstrap gap, not a listening endpoint falsely treated as ready.
        let error = client_at(Command::Show {}, uid, &addr.clone().into())
            .await
            .unwrap_err();
        assert_eq!(error.code, "not_ready");
        assert_eq!(
            StdListener::bind_addr(&addr).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        // The readiness assertion above had no accept task. Only now dispose
        // of the timed-out client's queued connection before retiring the owner.
        drain_test_backlog(&authority.listener);
        drop(authority);
        assert_released_async(&addr).await;
    }

    #[tokio::test]
    async fn show_client_requires_explicit_shown_ack_not_empty_inventory_success() {
        let addr = test_addr("explicit_show_ack");
        let address: SocketAddr = addr.clone().into();
        let listener = UnixListener::bind_addr(&address).unwrap();
        let owner = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let instance = uuid::Uuid::new_v4();
            write_frame(
                &mut stream,
                &Hello {
                    protocol: PROTOCOL,
                    version: VERSION.into(),
                    instance,
                    availability: Availability::Ready,
                },
                MAX_REQUEST,
            )
            .await
            .unwrap();
            let request: Request = read_frame(&mut stream, MAX_REQUEST).await.unwrap();
            assert_eq!(request.action, Command::Show {});
            let mut byte = [0];
            assert_eq!(stream.read(&mut byte).await.unwrap(), 0);
            write_frame(
                &mut stream,
                &Response {
                    protocol: PROTOCOL,
                    version: VERSION.into(),
                    instance,
                    request: request.request,
                    outcome: Outcome::Success {
                        servers: Vec::new(),
                    },
                },
                MAX_FRAME,
            )
            .await
            .unwrap();
        });
        let result = client_at(Command::Show {}, user().unwrap(), &address).await;
        finish_test_peer(owner).await;
        assert_released_async(&addr).await;
        assert_eq!(result.unwrap_err().code, "bad_frame");
    }

    #[tokio::test]
    async fn raw_show_cannot_bypass_starting_or_quitting_admission() {
        for quitting in [false, true] {
            let (_root, core) = core_fixture();
            if quitting {
                core.begin_quit();
            }
            let (mut client, peer) = UnixStream::pair().unwrap();
            let instance = uuid::Uuid::new_v4();
            let permit = Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap();
            let task = tokio::spawn(connection(
                peer,
                (instance, user().unwrap()),
                core.clone(),
                sink(),
                permit,
                Arc::new(AtomicBool::new(false)),
                no_show(),
            ));
            let hello: Hello = read_frame(&mut client, MAX_REQUEST).await.unwrap();
            assert!(hello.validate().is_err());
            let request = Request {
                protocol: PROTOCOL,
                version: VERSION.into(),
                instance,
                request: uuid::Uuid::new_v4(),
                action: Command::Show {},
            };
            write_frame(&mut client, &request, MAX_REQUEST)
                .await
                .unwrap();
            client.shutdown().await.unwrap();
            let reply: Response = read_frame(&mut client, MAX_FRAME).await.unwrap();
            match reply.outcome {
                Outcome::Error { error } => assert_eq!(
                    error.code,
                    if quitting {
                        "shutting_down"
                    } else {
                        "not_ready"
                    }
                ),
                _ => panic!("Show must not dispatch while starting/quitting"),
            }
            task.await.unwrap().unwrap();
            assert!(core.jobs.is_empty());
        }
    }

    #[test]
    fn cached_identity_rejects_effective_and_matching_real_identity_changes() {
        // Predicate injection only: never change the test process credentials.
        let identity = synthetic_identity();
        assert!(identity.validate((1000, 1000, 1000, 1000)).is_ok());
        for current in [
            (1001, 1000, 1000, 1000),
            (1000, 1001, 1000, 1000),
            (1000, 1000, 1001, 1000),
            (1000, 1000, 1000, 1001),
            (1001, 1001, 1000, 1000),
            (1000, 1000, 1001, 1001),
            (0, 0, 0, 0),
        ] {
            assert_eq!(
                identity.validate(current).unwrap_err().code,
                "access_denied"
            );
        }
        // Source wiring only: the bootstrap metadata read must not migrate
        // back to any async request/accept path.
        let source = include_str!("linux.rs");
        let service = source
            .split("fn start_registered(")
            .nth(1)
            .unwrap()
            .split("pub(crate) struct Service")
            .next()
            .unwrap();
        assert!(service.contains("let identity = self.identity;"));
        assert!(!service.contains("user()"));
        let connection: String = source
            .split("async fn connection(")
            .nth(1)
            .unwrap()
            .split("async fn request_show(")
            .next()
            .unwrap()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(!connection.contains("user()"));
        assert!(!connection.contains("std::fs"));
        assert!(connection.contains("authenticate(&stream,identity)?"));
        assert!(connection.contains("identity.validate_current()"));
    }

    #[test]
    fn credentials_fail_closed_and_endpoint_has_no_filesystem_path() {
        assert!(check_identity(1000, 1000, Some(12)).is_ok());
        for (uid, pid) in [
            (1001, Some(12)),
            (0, Some(12)),
            (1000, None),
            (1000, Some(0)),
        ] {
            assert!(check_identity(1000, uid, pid).is_err());
        }
        let addr = address(1000).unwrap();
        assert!(addr.as_pathname().is_none());
        assert!(addr
            .as_abstract_name()
            .unwrap()
            .starts_with(b"dev.mcsm.manager.cli."));
    }

    #[tokio::test]
    async fn real_kernel_credentials_on_unnamed_socket_pair() {
        // No discovery socket, server, process, filesystem or identity changes.
        let (a, b) = UnixStream::pair().unwrap();
        let identity = user().unwrap();
        authenticate(&a, identity).unwrap();
        authenticate(&b, identity).unwrap();
        assert!(authenticate(
            &a,
            Identity {
                uid: identity.uid.wrapping_add(1),
                ..identity
            }
        )
        .is_err());
        // Peer verification still rejects a foreign UID, independently of the
        // current-identity guard above (which rejects the forged snapshot).
        assert_eq!(
            check_identity(identity.uid.wrapping_add(1), identity.uid, Some(1))
                .unwrap_err()
                .code,
            "access_denied"
        );
    }

    #[tokio::test]
    async fn synthetic_abstract_name_has_atomic_single_owner_and_no_stale_path() {
        let mut names = std::collections::HashSet::new();
        for _ in 0..64 {
            let candidate = test_addr("repeated_label");
            let name = candidate.as_abstract_name().unwrap();
            assert!(name.starts_with(b"brassmc-test-"));
            assert!(name.len() <= 102);
            assert!(names.insert(name.to_vec()), "test endpoint was reused");
        }
        let addr = test_addr("single_owner");
        let independent = test_addr("independent_owner");
        assert_ne!(addr.as_abstract_name(), independent.as_abstract_name());
        let address: SocketAddr = addr.clone().into();
        let first = UnixListener::bind_addr(&address).unwrap();
        let second = StdListener::bind_addr(&independent).unwrap();
        // No retry/backoff while an owner is alive: this real kernel check
        // must fail immediately. Distinct test names remain concurrently bound.
        assert_eq!(
            UnixListener::bind_addr(&address).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        drop(first);
        // No unlink, lock file, directory permissions, runtime-path fallback or
        // fresh-name fallback. Reacquire the EXACT name after bounded cleanup.
        assert_released_async(&addr).await;
        assert_eq!(
            StdListener::bind_addr(&independent).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse,
            "releasing one test endpoint must not disturb another owner"
        );
        // Model an inherited/duplicated FD without a real fork or subprocess.
        // Cleanup must not claim success while the duplicate still owns bind.
        let duplicate = second.try_clone().unwrap();
        drop(second);
        assert!(!rebind_released(
            &independent,
            std::time::Instant::now() + TEST_RELEASE_BUDGET
        ));
        assert!(
            std::panic::catch_unwind(|| {
                rebind_released(&independent, std::time::Instant::now());
            })
            .is_err(),
            "expired cleanup must fail, never silently accept a retained bind"
        );
        drop(duplicate);
        assert_released_async(&independent).await;
    }

    #[tokio::test]
    async fn production_handshake_rejects_stale_instance_and_extra_data_before_admission() {
        let root = tempfile::tempdir().unwrap();
        let core = Arc::new(crate::app_core::CoreState::new(
            crate::services::settings::Settings {
                servers_dir: root.path().to_string_lossy().into(),
                notify_desktop: false,
                ..Default::default()
            },
        ));
        for mode in 0..5 {
            if mode == 4 {
                core.begin_quit();
            }
            let (mut client, server) = UnixStream::pair().unwrap();
            let instance = uuid::Uuid::new_v4();
            let gate = Arc::new(Semaphore::new(1));
            let permit = gate.clone().try_acquire_owned().unwrap();
            let task = tokio::spawn(connection(
                server,
                (instance, user().unwrap()),
                core.clone(),
                Arc::new(crate::services::events::StderrSink::new()),
                permit,
                Arc::new(AtomicBool::new(true)),
                Arc::new(|_| Err("unexpected_show")),
            ));
            let hello: Hello = read_frame(&mut client, MAX_REQUEST).await.unwrap();
            if mode == 4 {
                assert_eq!(hello.validate().unwrap_err().code, "shutting_down");
            } else {
                hello.validate().unwrap();
            }
            let req = Request {
                protocol: if mode == 0 { PROTOCOL + 1 } else { PROTOCOL },
                version: VERSION.into(),
                instance: if mode == 1 {
                    uuid::Uuid::new_v4()
                } else {
                    hello.instance
                },
                request: uuid::Uuid::new_v4(),
                action: Command::Status {
                    id: Some("missing".into()),
                },
            };
            write_frame(&mut client, &req, MAX_REQUEST).await.unwrap();
            if mode == 2 {
                client.write_all(b"extra").await.unwrap();
            }
            client.shutdown().await.unwrap();
            if mode == 2 {
                assert_eq!(task.await.unwrap().unwrap_err().code, "bad_frame");
            } else {
                let reply: Response = read_frame(&mut client, MAX_FRAME).await.unwrap();
                assert_eq!(reply.request, req.request);
                assert_eq!(reply.instance, hello.instance);
                match reply.outcome {
                    Outcome::Error { error } => assert_eq!(
                        error.code,
                        match mode {
                            3 => "not_found",
                            4 => "shutting_down",
                            _ => "incompatible",
                        },
                    ),
                    _ => panic!("invalid request must not succeed"),
                }
                task.await.unwrap().unwrap();
            }
            assert!(core.jobs.is_empty());
            assert!(core.process.running.lock().await.is_empty());
            assert_eq!(gate.available_permits(), 1);
        }
    }

    #[tokio::test]
    async fn timeout_and_waiter_cancellation_retain_owned_admission_until_work_finishes() {
        use std::sync::atomic::{AtomicBool, Ordering};
        for abort_waiter in [false, true] {
            let gate = Arc::new(Semaphore::new(1));
            let permit = gate.clone().try_acquire_owned().unwrap();
            let (started, entered) = tokio::sync::oneshot::channel();
            let (release, wait) = tokio::sync::oneshot::channel();
            let (finished, done) = tokio::sync::oneshot::channel();
            let completed = Arc::new(AtomicBool::new(false));
            let observed = completed.clone();
            let waiter = tokio::spawn(await_owned(
                async move {
                    let _permit = permit;
                    started.send(()).unwrap();
                    wait.await.unwrap();
                    completed.store(true, Ordering::Release);
                    // Permit is dropped before announcing completion.
                    drop(_permit);
                    finished.send(()).unwrap();
                },
                if abort_waiter {
                    Duration::from_secs(10)
                } else {
                    Duration::from_millis(10)
                },
            ));
            entered.await.unwrap();
            if abort_waiter {
                waiter.abort();
                assert!(waiter.await.unwrap_err().is_cancelled());
            } else {
                assert_eq!(waiter.await.unwrap().unwrap_err().code, "timeout");
            }
            assert!(!observed.load(Ordering::Acquire));
            assert!(gate.clone().try_acquire_owned().is_err());
            release.send(()).unwrap();
            done.await.unwrap();
            assert!(observed.load(Ordering::Acquire));
            assert_eq!(gate.available_permits(), 1);
        }
    }

    #[tokio::test]
    async fn framing_rejects_zero_oversize_truncated_and_malformed() {
        for bytes in [
            0u32.to_be_bytes().to_vec(),
            ((MAX_REQUEST + 1) as u32).to_be_bytes().to_vec(),
            vec![0, 0, 0, 5, b'{'],
            vec![0, 0, 0, 1, b'!'],
        ] {
            let (mut tx, mut rx) = duplex(64);
            tx.write_all(&bytes).await.unwrap();
            drop(tx);
            assert!(read_frame::<_, Command>(&mut rx, MAX_REQUEST)
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn slow_partial_frame_times_out_and_is_not_reused() {
        let (mut tx, mut rx) = duplex(64);
        tx.write_all(&[0, 0, 0, 50, b'{']).await.unwrap();
        assert!(timeout(
            Duration::from_millis(10),
            read_frame::<_, Command>(&mut rx, MAX_REQUEST)
        )
        .await
        .is_err());
        drop(rx);
        assert!(tx.write_all(b"discarded").await.is_err());
    }

    #[tokio::test]
    async fn fragmented_frame_roundtrip_and_eof_are_unambiguous() {
        let (mut tx, mut rx) = duplex(1);
        let writer = tokio::spawn(async move {
            write_frame(
                &mut tx,
                &Command::Status {
                    id: Some("alpha".into()),
                },
                MAX_REQUEST,
            )
            .await
            .unwrap();
        });
        assert_eq!(
            read_frame::<_, Command>(&mut rx, MAX_REQUEST)
                .await
                .unwrap(),
            Command::Status {
                id: Some("alpha".into())
            }
        );
        writer.await.unwrap();
        assert!(read_frame::<_, Command>(&mut rx, MAX_REQUEST)
            .await
            .is_err());
    }

    #[test]
    fn output_allocation_is_bounded_and_parallel_admission_has_no_queue() {
        assert!(encode(&"x".repeat(MAX_FRAME + 1), MAX_FRAME).is_err());
        let gate = Arc::new(Semaphore::new(CONNECTIONS));
        let permits = (0..CONNECTIONS)
            .map(|_| gate.clone().try_acquire_owned().unwrap())
            .collect::<Vec<_>>();
        assert!(gate.clone().try_acquire_owned().is_err());
        drop(permits);
        assert_eq!(gate.available_permits(), CONNECTIONS);
    }

    #[test]
    fn client_budget_exceeds_combined_server_phases_and_connect_with_margin() {
        let nominal = HANDSHAKE.as_secs() * 3 + RESPONSE_BUDGET.as_secs();
        assert!(CLIENT_BUDGET.as_secs() >= nominal + 10);
    }
}
