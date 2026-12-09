//! Linux abstract AF_UNIX only: no TCP, filesystem endpoint, token or lock file.
use super::*;
use std::{os::linux::net::SocketAddrExt, sync::Arc, time::Duration};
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
const CONNECTIONS: usize = 8;

fn user() -> Result<u32, Failure> {
    // SAFETY: these identity queries take no pointers and cannot fail.
    let (uid, euid, gid, egid) = unsafe {
        (
            libc::getuid(),
            libc::geteuid(),
            libc::getgid(),
            libc::getegid(),
        )
    };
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
    Ok(uid)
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
fn authenticate(stream: &UnixStream, uid: u32) -> Result<(), Failure> {
    // Linux Tokio uses SO_PEERCRED; no protocol-supplied identity is trusted.
    let cred = stream
        .peer_cred()
        .map_err(|_| Failure::new("access_denied", "Could not verify local peer credentials"))?;
    check_identity(uid, cred.uid(), cred.pid())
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

pub(super) async fn client(action: Command) -> Result<Vec<Row>, Failure> {
    let uid = user()?;
    let addr = address(uid)?;
    timeout(CLIENT_BUDGET, async {
        let mut stream = timeout(HANDSHAKE, UnixStream::connect_addr(&addr))
            .await.map_err(|_| Failure::timeout())?
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => Failure::new(
                    "not_running",
                    "No running BrassMC instance for this user. Open the GUI first; no manager was started",
                ),
                _ => Failure::io(e),
            })?;
        authenticate(&stream, uid)?;
        let hello: Hello = timeout(HANDSHAKE, read_frame(&mut stream, MAX_REQUEST))
            .await.map_err(|_| Failure::timeout())??;
        hello.validate()?;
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
            Outcome::Success { servers } => Ok(servers),
            Outcome::Error { error } => Err(error),
        }
    }).await.map_err(|_| Failure::timeout())?
}

pub(super) fn serve(
    core: Arc<crate::app_core::CoreState>,
    sink: crate::services::events::SharedSink,
) -> Result<(), Failure> {
    let uid = user()?;
    let listener = UnixListener::bind_addr(&address(uid)?).map_err(|_| Failure::new(
        "unavailable",
        "Cannot acquire local CLI endpoint (another instance or namespace collision); existing servers are untouched",
    ))?;
    let instance = uuid::Uuid::new_v4();
    let permits = Arc::new(Semaphore::new(CONNECTIONS));
    let mut shutdown = core.shutdown_signal.subscribe();
    tokio::spawn(async move {
        loop {
            if *shutdown.borrow() {
                break;
            }
            let incoming = tokio::select! {
                biased;
                _ = shutdown.changed() => break,
                incoming = listener.accept() => incoming,
            };
            let Ok((stream, _)) = incoming else { break };
            // Authenticate BEFORE hello, parsing, allocating a task or touching core.
            if authenticate(&stream, uid).is_err() {
                continue;
            }
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                continue;
            };
            let core = core.clone();
            let sink = sink.clone();
            tokio::spawn(async move {
                // Drop on all errors. No retry, no forwarding to another instance.
                let _ = connection(stream, instance, core, sink, permit).await;
            });
        }
        // Abstract name vanishes on close: never unlink someone else's endpoint.
    });
    Ok(())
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
    instance: uuid::Uuid,
    core: Arc<crate::app_core::CoreState>,
    sink: crate::services::events::SharedSink,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), Failure> {
    authenticate(&stream, user()?)?;
    let deadline = Instant::now() + HANDSHAKE;
    let hello = Hello {
        protocol: PROTOCOL,
        version: VERSION.into(),
        instance,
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
    let result = match request.validate(instance) {
        Err(error) => Err(error),
        Ok(()) => {
            // An admitted operation is owned by a task, NOT the socket/client.
            // No timeout/select may drop server control during a restart or reap.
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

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
        let uid = user().unwrap();
        authenticate(&a, uid).unwrap();
        authenticate(&b, uid).unwrap();
        assert!(authenticate(&a, uid.wrapping_add(1)).is_err());
    }

    #[tokio::test]
    async fn synthetic_abstract_name_has_atomic_single_owner_and_no_stale_path() {
        let name = format!("brassmc-test-{}", uuid::Uuid::new_v4());
        let addr: SocketAddr = std::os::unix::net::SocketAddr::from_abstract_name(name)
            .unwrap()
            .into();
        let first = UnixListener::bind_addr(&addr).unwrap();
        assert_eq!(
            UnixListener::bind_addr(&addr).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        drop(first);
        // No unlink, lock file, directory permissions, runtime-path fallback or
        // stale pathname cleanup. This is a test-only random abstract name.
        drop(UnixListener::bind_addr(&addr).unwrap());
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
                instance,
                core.clone(),
                Arc::new(crate::services::events::StderrSink::new()),
                permit,
            ));
            let hello: Hello = read_frame(&mut client, MAX_REQUEST).await.unwrap();
            hello.validate().unwrap();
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
