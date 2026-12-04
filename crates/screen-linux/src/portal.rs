//! A dedicated session-bus connection owns each ScreenCast request and session.
use futures_util::StreamExt;
use holochain_moq_video::VideoSourceError;
use std::{collections::HashMap, future::Future, os::fd::OwnedFd, time::Duration};
use tokio::sync::oneshot;
use zbus::{
    zvariant::{OwnedFd as BusFd, OwnedObjectPath, OwnedValue, Value},
    Connection, Proxy,
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const ROOT: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
const SETUP_LIMIT: Duration = Duration::from_secs(120);
const CLOSE_LIMIT: Duration = Duration::from_secs(1);
type Options<'a> = HashMap<&'a str, Value<'a>>;
type Results = HashMap<String, OwnedValue>;
type CaptureResult<T> = Result<T, VideoSourceError>;

fn portal_error(step: &str, error: zbus::Error) -> VideoSourceError {
    let message = format!("Wayland ScreenCast {step}: {error}");
    match &error {
        zbus::Error::MethodError(name, ..)
            if matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.AccessDenied"
                    | "org.freedesktop.portal.Error.NotAllowed"
            ) =>
        {
            VideoSourceError::PermissionDenied(message)
        }
        _ => VideoSourceError::DeviceUnavailable(message),
    }
}

fn response(step: &str, code: u32, results: Results) -> CaptureResult<Results> {
    match code {
        0 => Ok(results),
        1 => Err(VideoSourceError::PermissionDenied(format!(
            "Wayland ScreenCast {step}: screen selection cancelled"
        ))),
        2 => Err(VideoSourceError::DeviceUnavailable(format!(
            "Wayland ScreenCast {step}: the portal rejected the request or failed"
        ))),
        _ => Err(VideoSourceError::DeviceUnavailable(format!(
            "Wayland ScreenCast {step}: unexpected portal response {code}"
        ))),
    }
}

fn disconnected() -> VideoSourceError {
    VideoSourceError::DeviceDisconnected("the Wayland screen-sharing session ended".into())
}

pub(crate) struct Remote {
    pub fd: OwnedFd,
    pub node: u32,
}

pub(crate) struct Portal {
    ready: oneshot::Receiver<CaptureResult<Remote>>,
    ended: oneshot::Receiver<VideoSourceError>,
    // Dropping the sender cancels setup or closes an established session.
    _stop: oneshot::Sender<()>,
}

impl Portal {
    pub fn start() -> Self {
        Self::connect(Connection::session())
    }

    fn connect(
        connection: impl Future<Output = zbus::Result<Connection>> + Send + 'static,
    ) -> Self {
        let (ready_tx, ready) = oneshot::channel();
        let (ended_tx, ended) = oneshot::channel();
        let (stop, stop_rx) = oneshot::channel();
        tokio::spawn(run(connection, ready_tx, ended_tx, stop_rx));
        Self {
            ready,
            ended,
            _stop: stop,
        }
    }

    pub async fn remote(&mut self) -> CaptureResult<Remote> {
        (&mut self.ready).await.map_err(|_| disconnected())?
    }

    pub async fn ended(&mut self) -> VideoSourceError {
        (&mut self.ended).await.unwrap_or_else(|_| disconnected())
    }
}

async fn run(
    connection: impl Future<Output = zbus::Result<Connection>>,
    ready: oneshot::Sender<CaptureResult<Remote>>,
    ended: oneshot::Sender<VideoSourceError>,
    mut stop: oneshot::Receiver<()>,
) {
    let connect = async {
        connection
            .await
            .map_err(|e| portal_error("connecting to the session bus", e))
    };
    let conn = tokio::select! {
        biased;
        _ = &mut stop => return,
        result = tokio::time::timeout(CLOSE_LIMIT, connect) => match result {
            Ok(Ok(conn)) => conn,
            Ok(Err(err)) => { let _ = ready.send(Err(err)); return; }
            Err(_) => {
                let _ = ready.send(Err(VideoSourceError::DeviceUnavailable(
                    "timed out connecting to the Wayland session bus".into(),
                )));
                return;
            }
        },
    };

    let mut session = None;
    let mut pending = None;
    // Endpoints are populated before issuing calls so cancellation can close in-flight objects.
    capture(&conn, &mut session, &mut pending, ready, ended, &mut stop).await;

    if let Some(path) = pending {
        close(&conn, path, REQUEST).await;
    }
    if let Some(path) = session {
        close(&conn, path, SESSION).await;
    }
    // The portal also cleans up all objects owned by a disappearing bus client.
    let _ = conn.close().await;
}

async fn close(conn: &Connection, path: OwnedObjectPath, interface: &str) {
    let _ = tokio::time::timeout(
        CLOSE_LIMIT,
        conn.call_method(Some(SERVICE), path, Some(interface), "Close", &()),
    )
    .await;
}

async fn capture(
    conn: &Connection,
    session: &mut Option<OwnedObjectPath>,
    pending: &mut Option<OwnedObjectPath>,
    ready: oneshot::Sender<CaptureResult<Remote>>,
    ended: oneshot::Sender<VideoSourceError>,
    stop: &mut oneshot::Receiver<()>,
) {
    let session_token = "moq_share";
    let path = object_path(conn, "session", session_token);
    let setup = async {
        let screencast = Proxy::new(conn, SERVICE, ROOT, SCREENCAST).await?;
        // This property call also activates the portal if needed.
        let supported = screencast
            .get_property::<u32>("AvailableSourceTypes")
            .await?;
        let proxy = Proxy::new(conn, SERVICE, path.clone(), SESSION).await?;
        let owner = proxy.receive_owner_changed().await?;
        let closed = proxy.receive_signal("Closed").await?;
        Ok::<_, zbus::Error>((screencast, supported, owner, closed))
    };
    let (screencast, mut source_types, mut owner, mut closed) = tokio::select! {
        biased;
        _ = &mut *stop => return,
        result = tokio::time::timeout(CLOSE_LIMIT * 5, setup) => match result {
            Ok(Ok(proxies)) => proxies,
            Ok(Err(e)) => { let _ = ready.send(Err(portal_error("opening the portal", e))); return; }
            Err(_) => {
                let _ = ready.send(Err(VideoSourceError::DeviceUnavailable(
                    "timed out opening the Wayland ScreenCast portal".into(),
                )));
                return;
            }
        }
    };
    source_types &= 1 | 2; // Monitor | Window.
    if source_types == 0 {
        let _ = ready.send(Err(VideoSourceError::DeviceUnavailable(
            "the Wayland ScreenCast portal offers neither monitor nor window capture".into(),
        )));
        return;
    }
    *session = Some(path.clone());
    let mut revoked = std::pin::pin!(async {
        // Any change after activation means the original portal instance is gone.
        tokio::select! { _ = closed.next() => {}, _ = owner.next() => {} }
    });
    let mut authorization = std::pin::pin!(tokio::time::timeout(
        SETUP_LIMIT,
        authorize(
            conn,
            &screencast,
            &path,
            session_token,
            source_types,
            pending
        )
    ));
    let result = tokio::select! {
        biased;
        _ = &mut *stop => return,
        _ = &mut revoked => {
            // A portal can close the session while reporting picker cancellation.
            // Let the pending response supply a denial, and discard any grant.
            tokio::select! {
                biased;
                _ = &mut *stop => return,
                result = tokio::time::timeout(CLOSE_LIMIT, &mut authorization) => match result {
                    Ok(Ok(Err(error @ VideoSourceError::PermissionDenied(_)))) => Err(error),
                    _ => Err(disconnected()),
                }
            }
        }
        result = &mut authorization => result.unwrap_or_else(|_| Err(
            VideoSourceError::PermissionDenied(
                "timed out waiting for Wayland screen-sharing permission".into(),
            )
        )),
    };
    let authorised = result.is_ok();
    if ready.send(result).is_ok() && authorised {
        tokio::select! {
            biased;
            _ = &mut *stop => {},
            _ = &mut revoked => { let _ = ended.send(disconnected()); }
        }
    }
}

fn object_path(conn: &Connection, kind: &str, token: &str) -> OwnedObjectPath {
    let sender = conn
        .unique_name()
        .expect("a bus connection has a unique name");
    let sender = sender.as_str().trim_start_matches(':').replace('.', "_");
    OwnedObjectPath::try_from(format!("{ROOT}/{kind}/{sender}/{token}"))
        .expect("sender and tokens are valid path elements")
}

async fn authorize(
    conn: &Connection,
    proxy: &Proxy<'_>,
    session: &OwnedObjectPath,
    session_token: &str,
    source_types: u32,
    pending: &mut Option<OwnedObjectPath>,
) -> CaptureResult<Remote> {
    let create = Options::from([
        ("handle_token", Value::from("moq_create")),
        ("session_handle_token", Value::from(session_token)),
    ]);
    let results = request(conn, proxy, pending, "CreateSession", "moq_create", &create).await?;
    // The portal historically encodes session_handle as a string.
    let actual = results
        .get("session_handle")
        .and_then(|value| <&str>::try_from(value).ok());
    if actual != Some(session.as_str()) {
        return Err(VideoSourceError::DeviceUnavailable(
            "the Wayland portal returned an unexpected session handle".into(),
        ));
    }
    let select = Options::from([
        ("handle_token", Value::from("moq_select")),
        ("types", Value::from(source_types)),
        ("multiple", Value::from(false)),
    ]);
    request(
        conn,
        proxy,
        pending,
        "SelectSources",
        "moq_select",
        &(session, select),
    )
    .await?;
    let start = Options::from([("handle_token", Value::from("moq_start"))]);
    let mut results = request(
        conn,
        proxy,
        pending,
        "Start",
        "moq_start",
        &(session, "", start),
    )
    .await?;
    let streams: Option<Vec<(u32, Results)>> = results
        .remove("streams")
        .and_then(|streams| streams.try_into().ok());
    let node = match streams.as_deref() {
        Some([(node, _)]) if *node != u32::MAX => *node,
        _ => {
            return Err(VideoSourceError::DeviceUnavailable(
                "the Wayland portal did not return one selected PipeWire stream".into(),
            ))
        }
    };
    let fd: BusFd = proxy
        .call("OpenPipeWireRemote", &(session, Options::new()))
        .await
        .map_err(|e| portal_error("OpenPipeWireRemote", e))?;
    Ok(Remote {
        fd: fd.into(),
        node,
    })
}

async fn request<B>(
    conn: &Connection,
    proxy: &Proxy<'_>,
    pending: &mut Option<OwnedObjectPath>,
    step: &str,
    token: &str,
    body: &B,
) -> CaptureResult<Results>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let path = object_path(conn, "request", token);
    let req = Proxy::new(conn, SERVICE, path.clone(), REQUEST)
        .await
        .map_err(|e| portal_error(step, e))?;
    // A backend can emit Response before the method's reply reaches us.
    let mut signals = req
        .receive_signal("Response")
        .await
        .map_err(|e| portal_error(step, e))?;
    *pending = Some(path.clone());
    let actual: OwnedObjectPath = proxy
        .call(step, body)
        .await
        .map_err(|e| portal_error(step, e))?;
    if actual != path {
        *pending = Some(actual);
        return Err(VideoSourceError::DeviceUnavailable(format!(
            "Wayland ScreenCast {step}: unexpected portal request handle"
        )));
    }
    let msg = signals.next().await.ok_or_else(disconnected)?;
    *pending = None;
    let (code, results) = msg
        .body()
        .deserialize()
        .map_err(|e| portal_error(step, e))?;
    response(step, code, results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::unix::net::UnixStream, process::Stdio};
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
        sync::mpsc,
    };
    use zbus::{connection::Builder, message::Type, MessageStream};

    #[derive(Clone, Copy)]
    enum Start {
        Grant,
        Revoke,
        Cancel,
        CancelAndClose,
        Deny,
        Fail,
        Wait,
    }

    async fn bus() -> (tokio::process::Child, String) {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("portal tests require dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .await
            .unwrap();
        (daemon, address.trim().to_owned())
    }

    async fn serve(
        conn: Connection,
        outcome: Start,
        events: mpsc::UnboundedSender<String>,
        revoke: oneshot::Receiver<()>,
    ) {
        let mut revoke = Some(revoke);
        let mut messages = MessageStream::from(&conn);
        conn.request_name(SERVICE).await.unwrap();
        events.send("ready".into()).unwrap();
        let mut session = None::<OwnedObjectPath>;
        while let Some(message) = messages.next().await {
            let msg = message.unwrap();
            if msg.message_type() != Type::MethodCall {
                continue;
            }
            let header = msg.header();
            let sender = header.sender().unwrap();
            let method = header.member().unwrap().as_str();
            match method {
                "GetAll" => {
                    let properties = Options::from([("AvailableSourceTypes", Value::from(3_u32))]);
                    conn.reply(&header, &properties).await.unwrap();
                    continue;
                }
                "Get" => {
                    conn.reply(&header, &Value::from(3_u32)).await.unwrap();
                    continue;
                }
                "Close" => {
                    let interface = header.interface().unwrap();
                    if interface.as_str() == SESSION {
                        assert_eq!(
                            header.path().unwrap().as_str(),
                            session.as_ref().unwrap().as_str()
                        );
                    } else {
                        assert_eq!(interface.as_str(), REQUEST);
                        assert!(header.path().unwrap().as_str().ends_with("/moq_start"));
                    }
                    events.send(interface.to_string()).unwrap();
                    conn.reply(&header, &()).await.unwrap();
                    continue;
                }
                "OpenPipeWireRemote" => {
                    let (actual, _): (OwnedObjectPath, Results) = msg.body().deserialize().unwrap();
                    assert_eq!(Some(&actual), session.as_ref());
                    let (socket, mut peer) = UnixStream::pair().unwrap();
                    use std::io::Write;
                    peer.write_all(b"fd").unwrap();
                    conn.reply(&header, &BusFd::from(OwnedFd::from(socket)))
                        .await
                        .unwrap();
                    if matches!(outcome, Start::Revoke) {
                        revoke.take().unwrap().await.unwrap();
                        conn.emit_signal(
                            Some(sender.as_str()),
                            actual,
                            SESSION,
                            "Closed",
                            &(Results::new(),),
                        )
                        .await
                        .unwrap();
                    }
                    continue;
                }
                _ => {}
            }
            let mut results = Options::new();
            let mut code = 0_u32;
            let options: Results = match method {
                "CreateSession" => {
                    let options: Results = msg.body().deserialize().unwrap();
                    let token = <&str>::try_from(&options["session_handle_token"]).unwrap();
                    let sender = sender.as_str()[1..].replace('.', "_");
                    let path =
                        OwnedObjectPath::try_from(format!("{ROOT}/session/{sender}/{token}"))
                            .unwrap();
                    session = Some(path);
                    results.insert(
                        "session_handle",
                        Value::from(session.as_ref().unwrap().as_str()),
                    );
                    options
                }
                "SelectSources" => {
                    let (actual, options): (OwnedObjectPath, Results) =
                        msg.body().deserialize().unwrap();
                    assert_eq!(Some(&actual), session.as_ref());
                    assert_eq!(u32::try_from(&options["types"]).unwrap(), 3);
                    assert!(!bool::try_from(&options["multiple"]).unwrap());
                    assert!(!options.contains_key("restore_token"));
                    options
                }
                "Start" => {
                    let (actual, parent, options): (OwnedObjectPath, String, Results) =
                        msg.body().deserialize().unwrap();
                    assert_eq!(Some(&actual), session.as_ref());
                    assert!(parent.is_empty());
                    match outcome {
                        Start::Grant | Start::Revoke => {
                            results.insert("streams", Value::from(vec![(42_u32, Options::new())]));
                        }
                        Start::Cancel | Start::CancelAndClose => code = 1,
                        Start::Fail => code = 2,
                        Start::Deny => {
                            conn.reply_error(
                                &header,
                                "org.freedesktop.portal.Error.NotAllowed",
                                &"denied",
                            )
                            .await
                            .unwrap();
                            continue;
                        }
                        Start::Wait => {}
                    }
                    options
                }
                _ => panic!("unexpected portal call {method}"),
            };
            let token = <&str>::try_from(&options["handle_token"]).unwrap();
            let client = sender.as_str()[1..].replace('.', "_");
            let request =
                OwnedObjectPath::try_from(format!("{ROOT}/request/{client}/{token}")).unwrap();
            if method == "Start" && matches!(outcome, Start::CancelAndClose) {
                conn.emit_signal(
                    Some(sender.as_str()),
                    session.as_ref().unwrap(),
                    SESSION,
                    "Closed",
                    &(Results::new(),),
                )
                .await
                .unwrap();
            }
            if method == "Start" && matches!(outcome, Start::Wait) {
                conn.reply(&header, &request).await.unwrap();
                events.send("picker".into()).unwrap();
            } else {
                // Deliberately emit before replying to exercise an immediate backend response.
                conn.emit_signal(
                    Some(sender.as_str()),
                    &request,
                    REQUEST,
                    "Response",
                    &(code, results),
                )
                .await
                .unwrap();
                conn.reply(&header, &request).await.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn portal_requests_transfer_fd_and_close_on_all_terminal_paths() {
        for outcome in [
            Start::Grant,
            Start::Cancel,
            Start::CancelAndClose,
            Start::Deny,
            Start::Fail,
            Start::Wait,
            Start::Revoke,
            Start::Grant,
        ] {
            tokio::time::timeout(Duration::from_secs(10), async {
                let (_daemon, address) = bus().await;
                let (events, mut seen) = mpsc::unbounded_channel();
                let server = Builder::address(address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                let (revoke, revoked) = oneshot::channel();
                let service = tokio::spawn(serve(server, outcome, events, revoked));
                assert_eq!(seen.recv().await.as_deref(), Some("ready"));
                let mut portal =
                    Portal::connect(
                        async move { Builder::address(address.as_str())?.build().await },
                    );
                match outcome {
                    Start::Wait => {
                        assert_eq!(seen.recv().await.as_deref(), Some("picker"));
                        drop(portal);
                        assert_eq!(seen.recv().await.as_deref(), Some(REQUEST));
                    }
                    Start::Grant | Start::Revoke => {
                        let remote = portal.remote().await.unwrap();
                        assert_eq!(remote.node, 42);
                        let mut marker = [0; 2];
                        UnixStream::from(remote.fd).read_exact(&mut marker).unwrap();
                        assert_eq!(&marker, b"fd");
                        if matches!(outcome, Start::Revoke) {
                            revoke.send(()).unwrap();
                            assert!(matches!(
                                portal.ended().await,
                                VideoSourceError::DeviceDisconnected(_)
                            ));
                        }
                        drop(portal);
                    }
                    Start::Cancel | Start::CancelAndClose | Start::Deny => assert!(matches!(
                        portal.remote().await,
                        Err(VideoSourceError::PermissionDenied(_))
                    )),
                    Start::Fail => assert!(matches!(
                        portal.remote().await,
                        Err(VideoSourceError::DeviceUnavailable(_))
                    )),
                }
                // Some direct method errors still get a harmless best-effort Request.Close.
                if matches!(outcome, Start::Deny) {
                    assert_eq!(seen.recv().await.as_deref(), Some(REQUEST));
                }
                assert_eq!(seen.recv().await.as_deref(), Some(SESSION));
                service.abort();
            })
            .await
            .expect("mock portal did not finish");
        }
    }
}
