use super::*;
use futures_util::{SinkExt, StreamExt};
use rustls::{pki_types::ServerName, ClientConfig, ServerConfig};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener as Listener, TcpStream},
    sync::Semaphore,
    time::{interval, timeout},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_tungstenite::{
    accept_async_with_config, client_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
    WebSocketStream,
};

const HANDSHAKE: Duration = Duration::from_secs(5);
const HEARTBEAT: Duration = Duration::from_secs(2);
pub(super) const PIN_MISMATCH: &str = "Host certificate fingerprint does not match.";
const KEY_HOST_MISMATCH: &str = "The connection key does not match this host.";
pub(super) const HOST_WAITING_FOR_LISTENER: &str =
    "Waiting for the saved LAN address and port to become available.";

/// Transport errors also feed the local UI and can contain an endpoint or a peer's
/// input. Only these fixed categories may enter the diagnostic log.
#[cfg(debug_assertions)]
fn failure_label(error: &str) -> &'static str {
    match error {
        "LAN heartbeat timed out." => "heartbeat_timeout",
        "Peer disconnected." => "peer_closed",
        "LAN send timed out." => "send_timeout",
        "Host handshake timed out." => "host_handshake_timeout",
        "Connection cancelled." => "cancelled",
        "LAN input queue is full." => "queue_full",
        "Peer exceeded LAN message rate." => "rate_limit",
        "Host identity, group or protocol did not match." => "host_identity_or_protocol",
        "Invalid LAN protocol frame."
        | "Expected a LAN protocol message."
        | "Unexpected authenticated LAN message." => "invalid_frame",
        e if e == Denial::Invalid.message() => "untrusted_or_revoked",
        e if e == Denial::Busy.message() => "device_already_connected",
        e if e == Denial::Full.message() => "group_full",
        e if e == Denial::Code.message() => "invalid_connection_key",
        e if e == Denial::Version.message() => "protocol_version",
        e if e == Denial::Storage.message() || e.starts_with("Cannot save LAN membership:") => {
            "membership_storage"
        }
        e if e.starts_with("TCP connection timed out.") => "tcp_timeout",
        e if e.starts_with("Connect to ") => "tcp_connect",
        e if e.starts_with("TLS handshake timed out.") => "tls_timeout",
        PIN_MISMATCH | KEY_HOST_MISMATCH => "certificate_mismatch",
        e if e.starts_with("TLS:") && e.contains(PIN_MISMATCH) => "certificate_mismatch",
        e if e.starts_with("TLS:") => "tls_handshake",
        "WebSocket handshake timed out." => "websocket_timeout",
        e if e.starts_with("WebSocket:") => "websocket_handshake",
        e if e.starts_with("LAN listener:") => "listener",
        e if e.starts_with("LAN runtime:") => "runtime",
        _ => "transport_error",
    }
}

#[cfg(debug_assertions)]
fn role_label(role: &str) -> &'static str {
    match role {
        "host" => "host",
        "client" => "client",
        _ => "unknown",
    }
}

#[cfg(debug_assertions)]
pub(super) fn log_resume_blocked(
    role: &str,
    interactive: bool,
    credential_unavailable: bool,
    error: &str,
) {
    let role = role_label(role);
    let mode = if interactive {
        "interactive"
    } else {
        "automatic"
    };
    let reason = match error {
        _ if credential_unavailable => "credential_unavailable",
        "The selected LAN address does not belong to this Mac." => "local_interface_missing",
        e if e.starts_with("Cannot listen on ") => "bind_failed",
        _ => "local_setup",
    };
    crate::log_warn!("lan transport: resume_blocked role={role} mode={mode} reason={reason}");
}

#[cfg(debug_assertions)]
pub(super) fn log_session_end(role: &str, session: &Session, reason: &'static str) {
    let role = role_label(role);
    crate::log_info!("lan transport: session_lost role={role} reason={reason}");
    if let Some(rtt) = session.rtt.estimate(Instant::now()) {
        crate::log_debug!(
            "lan transport: session_rtt role={role} rtt_ms={}",
            rtt.as_millis()
        );
    }
}

#[cfg(debug_assertions)]
#[derive(Default)]
struct RetryLog {
    last: Option<Instant>,
    skipped: u64,
}

#[cfg(debug_assertions)]
impl RetryLog {
    fn record(&mut self, now: Instant) -> Option<u64> {
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(60))
        {
            self.skipped = self.skipped.saturating_add(1);
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.skipped))
    }
}

/// WebSocket Pong echoes the Ping payload. Times stay on our monotonic clock;
/// one outstanding serial and a fresh sample belong to exactly one session.
#[derive(Default)]
pub(super) struct HeartbeatRtt {
    serial: u64,
    sent_at: Option<Instant>,
    sample: Option<(Instant, Duration)>,
}

impl HeartbeatRtt {
    fn ping(&mut self, now: Instant) -> [u8; 8] {
        self.serial = self.serial.wrapping_add(1);
        self.sent_at = Some(now);
        self.serial.to_be_bytes()
    }

    fn pong(&mut self, payload: &[u8], now: Instant) {
        if payload != self.serial.to_be_bytes() {
            return;
        }
        let Some(sent) = self.sent_at.take() else {
            return;
        };
        let Some(rtt) = now
            .checked_duration_since(sent)
            .filter(|rtt| *rtt <= HEARTBEAT)
        else {
            return;
        };
        // Smooth scheduling jitter. After a gap, restart with the new sample.
        let estimate = self
            .estimate(now)
            .map_or(rtt, |prior| (prior * 3 + rtt) / 4);
        self.sample = Some((now, estimate));
    }

    pub(super) fn estimate(&self, now: Instant) -> Option<Duration> {
        let (at, rtt) = self.sample?;
        (now.checked_duration_since(at)? < HEARTBEAT * 3).then_some(rtt)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
enum Frame {
    Hello {
        version: u16,
        group: String,
        host_id: Option<String>,
        device: Peer,
        token: String,
        code: Option<String>,
    },
    Accept {
        version: u16,
        group: String,
        host: Peer,
    },
    Deny {
        reason: Denial,
    },
    Data {
        kind: String,
        payload: Value,
    },
    BreakScreen {
        target: String,
        serial: u64,
        control: BreakScreenControl,
    },
    Revoked,
    Leave,
    Left,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Denial {
    Invalid,
    Code,
    Busy,
    Full,
    Version,
    Storage,
}
impl Denial {
    fn message(self) -> &'static str {
        match self {
            Self::Invalid => "Device is unknown or its access was revoked.",
            Self::Code => "The connection key is invalid, expired or locked.",
            Self::Busy => "This device is already connected.",
            Self::Full => "The collaboration group is full.",
            Self::Version => "The LAN protocol versions do not match.",
            Self::Storage => "The host could not persist device authorization.",
        }
    }
}

pub(super) struct Close {
    pub(super) revoke: bool,
    pub(super) done: Option<std::sync::mpsc::Sender<()>>,
}

struct Channels {
    outbound: mpsc::Receiver<String>,
    close: oneshot::Receiver<Close>,
}

pub(super) fn allowed(role: &str, kind: &str) -> bool {
    match role {
        "host" => matches!(
            kind,
            "STATE_SNAPSHOT" | "STATE_EVENT" | "CONFIG_UPDATE" | "STATS_SYNC" | "ACTION_RESULT" | "ASSET_CHUNK" | "VIDEO_ACTIVITY_REQUEST"
        ),
        "client" => matches!(
            kind,
            "DEVICE_STATUS" | "ACTION_REQUEST" | "CONFIG_UPDATE" | "CONFIG_READY" | "RESYNC_REQUEST" | "ASSET_REQUEST" | "ASSET_UPLOAD" | "VIDEO_ACTIVITY_REPLY"
        ),
        _ => false,
    }
}

fn encode(f: &Frame) -> Result<String> {
    let text = serde_json::to_string(f).map_err(|e| e.to_string())?;
    if text.len() > MAX_MESSAGE {
        return Err("LAN message exceeds the size limit.".into());
    }
    Ok(text)
}

pub(super) fn screen_frame(
    target: Uuid,
    serial: u64,
    control: BreakScreenControl,
) -> Result<String> {
    encode(&Frame::BreakScreen {
        target: target.to_string(),
        serial,
        control,
    })
}

pub(super) fn data_frame(kind: &str, payload: Value) -> Result<String> {
    encode(&Frame::Data {
        kind: kind.into(),
        payload,
    })
}

fn options() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(8192)
        .write_buffer_size(8192)
        .max_write_buffer_size(MAX_MESSAGE * 2)
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
}

fn text_frame(msg: Message) -> Result<Frame> {
    match msg {
        Message::Text(text) => {
            serde_json::from_str(&text).map_err(|_| "Invalid LAN protocol frame.".into())
        }
        _ => Err("Expected a LAN protocol message.".into()),
    }
}

async fn receive<T: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<T>) -> Result<Frame> {
    let msg = ws
        .next()
        .await
        .ok_or("Peer disconnected.")?
        .map_err(|e| e.to_string())?;
    text_frame(msg)
}

async fn send<T: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<T>,
    msg: Message,
) -> Result<()> {
    timeout(HANDSHAKE, ws.send(msg))
        .await
        .map_err(|_| "LAN send timed out.")?
        .map_err(|e| e.to_string())
}

async fn send_frame<T: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<T>,
    f: Frame,
) -> Result<()> {
    send(ws, Message::text(encode(&f)?)).await
}

fn worker<F>(lan: Lan, s: &mut Inner, future: F)
where
    F: std::future::Future<Output = Result<()>> + Send + 'static,
{
    let (stop, stopped) = oneshot::channel::<()>();
    let generation = s.generation;
    #[cfg(debug_assertions)]
    let role = role_label(&s.profile.role);
    s.stop = Some(stop);
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|e| format!("LAN runtime: {e}"))
            .and_then(|rt| {
                rt.block_on(async {
                    tokio::select! { _ = stopped => Ok(()), r = future => r }
                })
            });
        let mut s = lan.0.lock().unwrap();
        if s.generation == generation {
            s.stop.take();
            if let Err(e) = result {
                #[cfg(debug_assertions)]
                crate::log_warn!(
                    "lan transport: worker_stopped role={role} reason={}",
                    failure_label(&e)
                );
                let sessions: Vec<_> = s.sessions.keys().copied().collect();
                for id in sessions {
                    remove_session(&mut s, id, Some(&e));
                }
                s.error = Some(e);
            }
        }
    });
}

pub(super) fn spawn_host(lan: Lan, s: &mut Inner, listener: TcpListener, tls: Arc<ServerConfig>) {
    let generation = s.generation;
    let host = lan.clone();
    worker(lan, s, serve_host(host, generation, listener, tls));
}

pub(super) fn spawn_host_when_available(
    lan: Lan,
    s: &mut Inner,
    addr: SocketAddr,
    tls: Arc<ServerConfig>,
) {
    let generation = s.generation;
    let host = lan.clone();
    worker(lan, s, async move {
        let mut delay = 1;
        #[cfg(debug_assertions)]
        let mut retry_log = RetryLog::default();
        let listener = loop {
            let bound = super::bind(addr);
            {
                let mut s = host.0.lock().unwrap();
                if s.generation != generation {
                    return Ok(());
                }
                if let Ok(listener) = bound {
                    s.error = None;
                    break listener;
                }
                s.error = Some(HOST_WAITING_FOR_LISTENER.into());
            }
            #[cfg(debug_assertions)]
            if let Some(skipped) = retry_log.record(Instant::now()) {
                crate::log_warn!("lan transport: host_listen_retry role=host backoff_secs={delay} skipped={skipped}");
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(8);
        };
        serve_host(host, generation, listener, tls).await
    });
}

async fn serve_host(
    host: Lan,
    generation: u64,
    listener: TcpListener,
    tls: Arc<ServerConfig>,
) -> Result<()> {
    let server = Listener::from_std(listener).map_err(|e| e.to_string())?;
    let acceptor = TlsAcceptor::from(tls);
    let slots = Arc::new(Semaphore::new(MAX_DEVICES + 8));
    loop {
        let (socket, remote) = server
            .accept()
            .await
            .map_err(|e| format!("LAN listener: {e}"))?;
        if !valid_local(remote.ip()) {
            continue;
        }
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let acceptor = acceptor.clone();
        let host = host.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = socket.set_nodelay(true);
            let handshake = async {
                let tls = acceptor.accept(socket).await.map_err(|e| e.to_string())?;
                let mut ws = accept_async_with_config(tls, Some(options()))
                    .await
                    .map_err(|e| e.to_string())?;
                let hello = receive(&mut ws).await?;
                Ok::<_, String>((ws, hello))
            };
            if let Ok(Ok((mut ws, hello))) = timeout(HANDSHAKE, handshake).await {
                let _ = host_session(&host, generation, &mut ws, hello).await;
            }
        });
    }
}

fn authorize(
    s: &mut Inner,
    generation: u64,
    version: u16,
    group: &str,
    host_id: Option<&str>,
    peer: &Peer,
    token: &str,
    code: Option<&str>,
) -> std::result::Result<(), Denial> {
    let p = &s.profile;
    if version != PROTOCOL_VERSION {
        return Err(Denial::Version);
    }
    if s.generation != generation
        || p.role != "host"
        || Uuid::parse_str(&peer.device_id).is_err()
        || name(&peer.name).as_deref() != Ok(&peer.name)
        || peer.device_id == p.device_id
        || token.len() != 64
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || (!group.is_empty() && group != p.group)
        || host_id.is_some_and(|id| id != p.device_id)
    {
        return Err(Denial::Invalid);
    }
    let hash = identity::fingerprint(token.as_bytes());
    if let Some(trusted) = p.members.get(&peer.device_id) {
        if trusted.token_hash != hash {
            return Err(Denial::Invalid);
        }
        return if s.sessions.values().any(|session| session.device_id == peer.device_id) {
            Err(Denial::Busy)
        } else {
            Ok(())
        };
    }
    let code = code.ok_or(Denial::Invalid)?;
    if s.sessions.values().any(|session| session.device_id == peer.device_id) {
        return Err(Denial::Busy);
    }
    if p.members.len() >= MAX_DEVICES - 1 {
        return Err(Denial::Full);
    }
    let invitation = s.invitation.as_mut().ok_or(Denial::Code)?;
    if !invitation.redeem(code) {
        if invitation.failures == 5 {
            s.error = Some("Connection key locked. Generate a new key on the host.".into());
        }
        return Err(Denial::Code);
    }
    let mut joined = p.clone();
    joined.members.insert(peer.device_id.clone(), TrustedMember {
        peer: peer.clone(),
        token_hash: hash,
        last_sync: None,
    });
    // The caller still holds the membership lock. Consume the invite before showing
    // any result and persist the peer before reserving the authenticated session.
    s.invitation = None;
    s.replace(joined).map_err(|_| {
        s.error = Some(Denial::Storage.message().into());
        Denial::Storage
    })?;
    #[cfg(debug_assertions)]
    crate::log_info!("lan transport: connection_key_redeemed role=host");
    Ok(())
}

async fn host_session<T: AsyncRead + AsyncWrite + Unpin>(
    lan: &Lan,
    generation: u64,
    ws: &mut WebSocketStream<T>,
    hello: Frame,
) -> Result<()> {
    let Frame::Hello {
        version,
        group,
        host_id,
        device,
        token,
        code,
    } = hello
    else {
        return Err("Unexpected first frame.".into());
    };
    let authorized = {
        let mut s = lan.0.lock().unwrap();
        authorize(
            &mut s,
            generation,
            version,
            &group,
            host_id.as_deref(),
            &device,
            &token,
            code.as_deref(),
        )
        .map(|()| {
            let welcome = Frame::Accept {
                version: PROTOCOL_VERSION,
                group: s.profile.group.clone(),
                host: s.profile.local(),
            };
            (welcome, open_session(&mut s, device.device_id))
        })
    };
    let (welcome, active) = match authorized {
        Ok(session) => session,
        Err(reason) => return send_frame(ws, Frame::Deny { reason }).await,
    };
    let result = match send_frame(ws, welcome).await {
        Ok(_) => exchange(lan, generation, active.0, active.1, "host", ws).await,
        Err(e) => Err(e),
    };
    close_session(lan, generation, active.0, result.as_ref().err());
    result
}

pub(super) fn spawn_client(
    lan: Lan,
    s: &mut Inner,
    addr: SocketAddr,
    token: String,
    code: Option<String>,
) {
    let generation = s.generation;
    let client = lan.clone();
    let profile = s.profile.clone();
    worker(lan, s, async move {
        let tls = identity::client_config(&profile.pin)?;
        let mut delay = 1;
        let mut code = code;
        #[cfg(debug_assertions)]
        let mut retry_log = RetryLog::default();
        loop {
            match client_session(&client, generation, addr, &tls, &token, &mut code).await {
                Ok(()) => delay = 1,
                Err((fatal, message)) => {
                    if fatal {
                        // A migration draft can retain its original group UUID before
                        // the new host credentials have been accepted.
                        let not_yet_trusted = client.0.lock().unwrap().profile.peer.is_none();
                        if message == Denial::Invalid.message() || not_yet_trusted {
                            forget_rejected_client(&client, generation, &message)?;
                        }
                        return Err(message);
                    }
                    let mut s = client.0.lock().unwrap();
                    if generation != s.generation {
                        return Ok(());
                    }
                    #[cfg(debug_assertions)]
                    if let Some(skipped) = retry_log.record(Instant::now()) {
                        crate::log_warn!(
                            "lan transport: retry_scheduled role=client reason={} backoff_secs={delay} skipped={skipped}",
                            failure_label(&message)
                        );
                    }
                    s.error = Some(message);
                }
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(8);
        }
    });
}

fn forget_rejected_client(lan: &Lan, generation: u64, reason: &str) -> Result<()> {
    let (dir, account) = {
        let mut s = lan.0.lock().unwrap();
        if s.generation != generation || s.profile.role != "client" {
            return Ok(());
        }
        let account = s.profile.account.clone();
        let p = if s.profile.peer.is_none() && !s.profile.group.is_empty() {
            let mut preserved = s.profile.clone();
            preserved.credential_version = 0;
            preserved.account.clear();
            preserved
        } else {
            Profile::empty(s.profile.device_id.clone())
        };
        // Do not let unused application frames from this identity cross a role change.
        s.events.clear();
        s.events.push_back(LanEvent::Disconnected { session: None });
        s.sessions.clear();
        s.last_sync = p.last_sync;
        s.replace(p)?;
        s.error = Some(reason.into());
        (s.dir.clone(), account)
    };
    identity::delete_secret(&dir, &account)
}

async fn client_session(
    lan: &Lan,
    generation: u64,
    addr: SocketAddr,
    tls: &Arc<ClientConfig>,
    token: &str,
    code: &mut Option<String>,
) -> std::result::Result<(), (bool, String)> {
    let profile = lan.0.lock().unwrap().profile.clone();
    let connect = async {
        let tcp = timeout(HANDSHAKE, TcpStream::connect(addr)).await
            .map_err(|_| "TCP connection timed out. Check the host address, port, Local Network permission and firewall.")?
            .map_err(|e| format!("Connect to {addr}: {e}"))?;
        let _ = tcp.set_nodelay(true);
        let stream = timeout(
            HANDSHAKE,
            TlsConnector::from(tls.clone()).connect(ServerName::IpAddress(addr.ip().into()), tcp),
        )
        .await
        .map_err(|_| "TLS handshake timed out. Confirm that this port belongs to Expanse.")?
        .map_err(|e| format!("TLS: {e}"))?;
        let (mut ws, _) = timeout(
            HANDSHAKE,
            client_async_with_config(format!("wss://{addr}/lan/v1"), stream, Some(options())),
        )
        .await
        .map_err(|_| "WebSocket handshake timed out.")?
        .map_err(|e| format!("WebSocket: {e}"))?;
        send_frame(
            &mut ws,
            Frame::Hello {
                version: PROTOCOL_VERSION,
                group: profile.group.clone(),
                host_id: profile.peer.as_ref().map(|p| p.device_id.clone()),
                device: profile.local(),
                token: token.into(),
                code: code.clone(),
            },
        )
        .await?;
        Ok::<_, String>(ws)
    };
    let mut ws = connect.await.map_err(|error| {
        if error.starts_with("TLS:") && error.contains(PIN_MISMATCH) {
            let message = if code.is_some() { KEY_HOST_MISMATCH } else { PIN_MISMATCH };
            (true, message.into())
        } else {
            (false, error)
        }
    })?;
    let welcome = timeout(HANDSHAKE, receive(&mut ws))
        .await
        .map_err(|_| (false, "Host handshake timed out.".into()))?
        .map_err(|e| (false, e))?;
    let (group, host) = match welcome {
        Frame::Accept {
            version: PROTOCOL_VERSION,
            group,
            host,
        } if Uuid::parse_str(&group).is_ok()
            && Uuid::parse_str(&host.device_id).is_ok()
            && name(&host.name).as_deref() == Ok(&host.name)
            && host.device_id != profile.device_id
            && (profile.group.is_empty() || profile.group == group)
            && profile
                .peer
                .as_ref()
                .is_none_or(|p| p.device_id == host.device_id) =>
        {
            (group, host)
        }
        Frame::Deny { reason } => {
            return Err((!matches!(reason, Denial::Busy), reason.message().into()))
        }
        _ => {
            return Err((
                true,
                "Host identity, group or protocol did not match.".into(),
            ))
        }
    };
    let (id, rx) = {
        let mut s = lan.0.lock().unwrap();
        if generation != s.generation {
            return Err((true, "Connection cancelled.".into()));
        }
        let host_id = host.device_id.clone();
        if s.profile.peer.is_none() {
            let mut p = profile;
            p.group = group;
            p.peer = Some(host);
            s.replace(p).map_err(|e| (true, e))?;
        }
        *code = None;
        open_session(&mut s, host_id)
    };
    let result = exchange(lan, generation, id, rx, "client", &mut ws).await;
    close_session(lan, generation, id, result.as_ref().err());
    result.map_err(|e| (e == Denial::Invalid.message(), e))
}

fn open_session(s: &mut Inner, device_id: String) -> (Uuid, Channels) {
    let id = Uuid::new_v4();
    let (sender, receiver) = mpsc::channel(QUEUE);
    let (close, closing) = oneshot::channel();
    s.sessions.insert(id, Session {
        device_id,
        last_sync: Some(now()),
        rtt: HeartbeatRtt::default(),
        sender,
        close,
        remote_screen_session: None,
        sent_screen_control: 0,
        received_screen_control: 0,
    });
    s.error = None;
    s.last_sync = Some(now());
    s.events.push_back(LanEvent::Connected { session: id });
    #[cfg(debug_assertions)]
    crate::log_info!(
        "lan transport: session_established role={}",
        role_label(&s.profile.role)
    );
    (
        id,
        Channels {
            outbound: receiver,
            close: closing,
        },
    )
}

fn close_session(lan: &Lan, generation: u64, id: Uuid, err: Option<&String>) {
    let mut s = lan.0.lock().unwrap();
    if generation == s.generation {
        remove_session(&mut s, id, err.map(String::as_str));
    }
}

pub(super) fn remove_session(s: &mut Inner, id: Uuid, error: Option<&str>) {
    let Some(session) = s.sessions.remove(&id) else { return };
    #[cfg(debug_assertions)]
    {
        let reason = match error {
            Some(message) => failure_label(message),
            None if s.profile.role == "host" && !s.profile.members.contains_key(&session.device_id) => "peer_left",
            None => "session_closed",
        };
        log_session_end(&s.profile.role, &session, reason);
    }
    // A host can release a departed client's input budget immediately. A client
    // keeps queued receipts with their original session so a delayed drain can
    // distinguish them from the replacement connection.
    if s.profile.role == "host" {
        s.events.retain(|event| event.message_session() != Some(id));
    }
    s.events.push_back(LanEvent::Disconnected { session: Some(id) });
    if s.sessions.is_empty() {
        s.error = error.map(str::to_owned);
    }
    let mut profile = s.profile.clone();
    profile.last_sync = s.last_sync;
    if let Some(member) = profile.members.get_mut(&session.device_id) {
        member.last_sync = session.last_sync;
    }
    if let Err(error) = s.replace(profile) {
        s.error = Some(error);
    }
}


/// Ignore already-in-flight data once local membership has ended. The host
/// acknowledges only after its trust record is durably removed.
async fn wait_for_leave_ack<T: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<T>,
) -> Result<()> {
    while let Some(message) = ws.next().await {
        let message = message.map_err(|e| e.to_string())?;
        match message {
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Text(_) => match text_frame(message)? {
                Frame::Left => return Ok(()),
                Frame::Data { .. } | Frame::BreakScreen { .. } => continue,
                _ => return Err("Unexpected response to device removal.".into()),
            },
            _ => break,
        }
    }
    Err("The host disconnected before confirming device removal.".into())
}

/// Dropping a socket with an unread heartbeat can reset the connection on
/// Windows before the peer reads the final membership notice. Let the peer
/// finish closing, without dispatching further messages or waiting indefinitely.
async fn finish_membership_notice<T: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<T>,
    notice: Frame,
) -> Result<()> {
    send_frame(ws, notice).await?;
    let _ = timeout(HANDSHAKE, async {
        ws.close(None).await?;
        while let Some(Ok(msg)) = ws.next().await {
            if msg.is_close() {
                break;
            }
        }
        Ok::<_, tokio_tungstenite::tungstenite::Error>(())
    }).await;
    Ok(())
}

fn input_full(state: &Inner, session: Uuid) -> bool {
    if state.profile.role == "client" {
        state.events.len() >= QUEUE
    } else {
        state.events.len() >= QUEUE * MAX_DEVICES
            || state.events.iter().filter(|event| event.message_session() == Some(session)).count() >= QUEUE
    }
}

async fn exchange<T: AsyncRead + AsyncWrite + Unpin>(
    lan: &Lan,
    generation: u64,
    id: Uuid,
    mut channels: Channels,
    role: &str,
    ws: &mut WebSocketStream<T>,
) -> Result<()> {
    let mut timer = interval(HEARTBEAT);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_frame = Instant::now();
    let mut window = Instant::now();
    let mut count = 0;
    loop {
        tokio::select! {
            biased;
            close = &mut channels.close => {
                if let Ok(Close {revoke, done}) = close {
                    if revoke {
                        finish_membership_notice(ws, Frame::Revoked).await?;
                    } else {
                        send_frame(ws, Frame::Leave).await?;
                        timeout(HANDSHAKE, wait_for_leave_ack(ws)).await.map_err(|_| "The host did not confirm device removal.")??;
                    }
                    if let Some(done) = done { let _ = done.send(()); }
                }
                return Ok(());
            }
            _ = timer.tick() => {
                if last_frame.elapsed() >= Duration::from_secs(7) { return Err("LAN heartbeat timed out.".into()); }
                let ping = {
                    let mut s = lan.0.lock().unwrap();
                    let Some(session) = s.sessions.get_mut(&id) else { continue };
                    session.rtt.ping(Instant::now())
                };
                send(ws, Message::Ping(ping.to_vec().into())).await?;
            }
            out = channels.outbound.recv() => {
                let Some(text) = out else { return Ok(()); };
                if lan.0.lock().unwrap().sessions.contains_key(&id) {
                    send(ws, Message::text(text)).await?;
                }
            }
            next = ws.next() => {
                let msg = next.ok_or("Peer disconnected.")?.map_err(|e| e.to_string())?;
                if window.elapsed() >= Duration::from_secs(1) { window = Instant::now(); count = 0; }
                count += 1;
                if count > 48 { return Err("Peer exceeded LAN message rate.".into()); }
                last_frame = Instant::now();
                if matches!(msg, Message::Close(_)) { return Err("Peer disconnected.".into()); }
                // Only a session that is still authorized may enqueue an application message.
                {
                    let mut s = lan.0.lock().unwrap();
                    if s.generation != generation || !s.sessions.contains_key(&id) {
                        // Membership was invalidated while this frame was in flight. The
                        // pending local close intent still has to run on the next poll.
                        continue;
                    }
                    let received_at = Some(now());
                    s.last_sync = received_at;
                    s.sessions.get_mut(&id).unwrap().last_sync = received_at;
                    // Tungstenite automatically echoes incoming Ping frames, including
                    // empty legacy heartbeats. A Pong never becomes an application event.
                    if let Message::Pong(payload) = &msg {
                        if let Some(session) = s.sessions.get_mut(&id) {
                            session.rtt.pong(payload, last_frame);
                        }
                        continue;
                    }
                    if matches!(msg, Message::Ping(_)) { continue; }
                    match text_frame(msg)? {
                        Frame::Data { kind, payload } if allowed(if role == "host" { "client" } else { "host" }, &kind) => {
                            if input_full(&s, id) { return Err("LAN input queue is full.".into()); }
                            if matches!(kind.as_str(), "DEVICE_STATUS" | "STATE_SNAPSHOT") {
                                let advertised = payload.get("break_screen_session").and_then(Value::as_str).and_then(|id| Uuid::parse_str(id).ok());
                                if let Some(session) = s.sessions.get_mut(&id) { session.remote_screen_session = advertised; }
                            }
                            s.events.push_back(LanEvent::Message { session: id, at: last_frame, kind, payload });
                            continue;
                        }
                        Frame::BreakScreen { target, serial, control } => {
                            if s.profile.group != control.group_id || Uuid::parse_str(&target).ok() != Some(id) { continue; }
                            let Some(session) = s.sessions.get_mut(&id) else { continue };
                            if serial <= session.received_screen_control { continue; }
                            session.received_screen_control = serial;
                            if input_full(&s, id) { return Err("LAN input queue is full.".into()); }
                            s.events.push_back(LanEvent::BreakScreen { session: id, at: Instant::now(), control });
                            continue;
                        }
                        Frame::Revoked if role == "client" => return Err(Denial::Invalid.message().into()),
                        Frame::Leave if role == "host" => {
                            let mut p = s.profile.clone();
                            let device_id = &s.sessions[&id].device_id;
                            p.members.remove(device_id);
                            s.replace(p)?;
                        }
                        _ => return Err("Unexpected authenticated LAN message.".into()),
                    }
                }
                return finish_membership_notice(ws, Frame::Left).await;
            }
        }
    }
}

#[cfg(test)]
mod pairing_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn host_keeps_revocation_connection_open_until_the_peer_reads_it() {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let dir = tempfile::tempdir().unwrap();
        let lan = Lan::new(dir.path().into());
        let (id, channels) = open_session(&mut lan.0.lock().unwrap(), "member".into());
        let session = lan.0.lock().unwrap().sessions.remove(&id).unwrap();
        let (done, finished) = std::sync::mpsc::channel();
        assert!(session.close.send(Close { revoke: true, done: Some(done) }).is_ok());

        let (server, client) = tokio::io::duplex(1024);
        let mut host = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let mut peer = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let leave = exchange(&lan, 0, id, channels, "host", &mut host);
        let receive_notice = async {
            // A heartbeat may still be in flight when the host leaves.
            peer.send(Message::Ping(Vec::new().into())).await.unwrap();
            assert!(matches!(receive(&mut peer).await.unwrap(), Frame::Revoked));
            assert!(finished.try_recv().is_err(), "host already stopped the worker");
            drop(peer);
        };
        let (result, ()) = tokio::join!(leave, receive_notice);
        result.unwrap();
        assert_eq!(finished.try_recv(), Ok(()));
    }

    #[test]
    fn a_legacy_hello_never_consumes_an_invitation_or_reserves_a_peer() {
        let lan = Lan::new(std::env::temp_dir().join(Uuid::new_v4().to_string()));
        let mut host = lan.0.lock().unwrap();
        host.profile.role = "host".into();
        let invite = Invitation::new().unwrap();
        let code = invite.code.clone();
        host.invitation = Some(invite);
        let generation = host.generation;
        let peer = Peer { device_id: Uuid::new_v4().to_string(), name: "Client".into() };
        assert!(matches!(authorize(
            &mut host, generation, 2, "", None, &peer, &"a".repeat(64), Some(&code)
        ), Err(Denial::Version)));
        assert!(host.invitation.as_ref().unwrap().valid());
        assert_eq!(host.invitation.as_ref().unwrap().failures, 0);
        assert!(host.profile.members.is_empty());
        assert!(host.sessions.is_empty());
    }
}

#[cfg(test)]
mod rtt_tests {
    use super::*;

    #[test]
    fn only_a_fresh_echo_of_the_outstanding_ping_updates_rtt() {
        let t = Instant::now();
        let mut rtt = HeartbeatRtt::default();
        let first = rtt.ping(t);
        let t2 = t + HEARTBEAT;
        let second = rtt.ping(t2);
        let received = t2 + Duration::from_millis(80);
        for stale in [first.as_slice(), &[], b"unrelated"] {
            rtt.pong(stale, received);
            assert_eq!(rtt.estimate(received), None);
        }
        rtt.pong(&second, received);
        rtt.pong(&second, received + Duration::from_millis(400));
        assert_eq!(
            rtt.estimate(received + HEARTBEAT),
            Some(Duration::from_millis(80))
        );
        let third = rtt.ping(received + HEARTBEAT);
        rtt.pong(&third, received + HEARTBEAT * 2 + Duration::from_millis(1));
        assert_eq!(rtt.estimate(received + HEARTBEAT * 3), None);
    }
}

#[cfg(all(test, debug_assertions))]
mod diagnostic_tests {
    use super::*;

    #[test]
    fn retry_logs_count_suppressed_attempts_and_only_emit_on_interval() {
        let mut limit = RetryLog::default();
        let start = Instant::now();
        assert_eq!(limit.record(start), Some(0));
        for offset in [1, 3, 7, 15, 23, 31, 39, 47, 55, 59] {
            assert_eq!(limit.record(start + Duration::from_secs(offset)), None);
        }
        assert_eq!(limit.record(start + Duration::from_secs(60)), Some(10));
        assert_eq!(limit.record(start + Duration::from_secs(61)), None);
        assert_eq!(limit.record(start + Duration::from_secs(180)), Some(1));
    }

    #[test]
    fn log_labels_cannot_include_peer_text_or_endpoints() {
        assert_eq!(role_label("PRIVATE_VALUE"), "unknown");
        assert_eq!(
            failure_label("Connect to PRIVATE_VALUE: PRIVATE_VALUE"),
            "tcp_connect"
        );
        assert_eq!(failure_label("TLS: PRIVATE_VALUE"), "tls_handshake");
        assert_eq!(
            failure_label("TLS: PRIVATE_VALUE Host certificate fingerprint does not match."),
            "certificate_mismatch"
        );
        assert_eq!(
            failure_label("PRIVATE_VALUE\nlan transport: forged"),
            "transport_error"
        );
        assert_eq!(
            failure_label("LAN heartbeat timed out."),
            "heartbeat_timeout"
        );
        assert_eq!(
            failure_label(Denial::Invalid.message()),
            "untrusted_or_revoked"
        );
    }
}
