//! A single authenticated peer over a pinned TLS 1.3 WebSocket. The desktop UI is
//! the caller of local membership operations; network frames never invoke IPC.
mod connection_key;
mod identity;
mod wire;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::Write,
    net::{IpAddr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;
const LIFETIME: Duration = Duration::from_secs(300);
pub(super) const MAX_MESSAGE: usize = 256 * 1024;
pub(super) const PROTOCOL_VERSION: u16 = 4;
const LOCAL_CREDENTIAL_VERSION: u8 = 1;
pub(super) const REPAIR_REQUIRED: &str = "This group needs a new connection key after upgrading.";
const QUEUE: usize = 64;

pub(super) fn validate_config_frame(payload: Value) -> Result<()> {
    wire::data_frame("CONFIG_UPDATE", payload).map(|_| ())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub device_id: String,
    pub name: String,
}

#[derive(Clone, Serialize)]
pub struct LanStatus {
    pub role: String,
    pub online: bool,
    pub connection: &'static str,
    pub device_id: String,
    pub device_name: String,
    pub group_id: String,
    pub ip: String,
    pub port: u16,
    pub connection_key: Option<String>,
    pub connection_key_expires_utc: Option<i64>,
    pub needs_repair: bool,
    pub peer: Option<Peer>,
    pub last_sync: Option<i64>,
    pub error: Option<String>,
}

/// Live user actions on the current break's presentation. These never enter the
/// authority log, a full-state snapshot, or a reconnect queue.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BreakScreenAction {
    LockScreen,
    CloseOverlay,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BreakScreenControl {
    pub group_id: String,
    pub host_epoch: u64,
    pub break_id: u64,
    pub revision: u64,
    pub action: BreakScreenAction,
}

pub enum LanEvent {
    Connected,
    Disconnected,
    Message {
        // Locally observed origin and arrival time survive a delayed queue drain.
        session: Uuid,
        at: Instant,
        kind: String,
        payload: Value,
    },
    BreakScreen {
        session: Uuid,
        at: Instant,
        control: BreakScreenControl,
    },
}

#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    role: String,
    device_id: String,
    name: String,
    group: String,
    ip: String,
    port: u16,
    pin: String,
    account: String,
    #[serde(default)]
    credential_version: u8,
    peer: Option<Peer>,
    // On the host, only the SHA-256 digest of the client's random 256-bit credential.
    token_hash: Option<String>,
    #[serde(default)]
    last_sync: Option<i64>,
}

impl Profile {
    fn empty(device_id: String) -> Self {
        Self {
            role: "standalone".into(),
            device_id,
            name: String::new(),
            group: String::new(),
            ip: String::new(),
            port: 0,
            pin: String::new(),
            account: String::new(),
            credential_version: 0,
            peer: None,
            token_hash: None,
            last_sync: None,
        }
    }
    fn local(&self) -> Peer {
        Peer {
            device_id: self.device_id.clone(),
            name: self.name.clone(),
        }
    }
}

struct Invitation {
    code: String,
    expires: Instant,
    wall_expiry: i64,
    failures: u8,
}

impl Invitation {
    fn new() -> Result<Self> {
        Ok(Self {
            code: identity::hex(&identity::random::<32>()?),
            expires: Instant::now() + LIFETIME,
            wall_expiry: now() + LIFETIME.as_secs() as i64,
            failures: 0,
        })
    }
    fn valid(&self) -> bool {
        self.failures < 5 && Instant::now() < self.expires
    }
    fn redeem(&mut self, candidate: &str) -> bool {
        if !self.valid() {
            return false;
        }
        if self.code != candidate {
            self.failures += 1;
            return false;
        }
        self.failures = 5;
        true
    }
}

struct Session {
    id: Uuid,
    rtt: wire::HeartbeatRtt,
    remote_screen_session: Option<Uuid>,
    sent_screen_control: u64,
    received_screen_control: u64,
    sender: mpsc::Sender<String>,
    close: oneshot::Sender<wire::Close>,
}

struct Inner {
    dir: PathBuf,
    profile: Profile,
    error: Option<String>,
    read_failed: bool,
    invitation: Option<Invitation>,
    session: Option<Session>,
    generation: u64,
    stop: Option<oneshot::Sender<()>>,
    events: VecDeque<LanEvent>,
    last_sync: Option<i64>,
}

#[derive(Clone)]
pub struct Lan(Arc<Mutex<Inner>>);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn valid_local(ip: IpAddr) -> bool {
    #[cfg(test)]
    if ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        // IPv6 link-local addresses require a scope identifier; support ULAs by literal IP.
        IpAddr::V6(v6) => (v6.octets()[0] & 0xfe) == 0xfc,
    }
}

pub fn interfaces() -> Result<Vec<String>> {
    let mut ips: Vec<_> = if_addrs::get_if_addrs()
        .map_err(|e| format!("Network interfaces: {e}"))?
        .into_iter()
        .map(|i| i.ip())
        .filter(|ip| valid_local(*ip))
        .map(|ip| ip.to_string())
        .collect();
    ips.sort();
    ips.dedup();
    Ok(ips)
}

fn address(ip: &str, port: u16) -> Result<SocketAddr> {
    let ip = ip.parse().map_err(|_| "Enter a private LAN IP address.")?;
    if !valid_local(ip) || port == 0 {
        return Err("Choose a private LAN IP address and a port from 1 to 65535.".into());
    }
    Ok(SocketAddr::new(ip, port))
}

fn name(s: &str) -> Result<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 48 || s.chars().any(char::is_control) {
        return Err("Device name must contain 1–48 printable characters.".into());
    }
    Ok(s.into())
}

fn save(dir: &Path, profile: &Profile) -> Result<()> {
    let save = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let tmp = dir.join("profile.tmp");
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp)?;
        serde_json::to_writer(&mut f, profile)?;
        f.flush()?;
        f.sync_all()?;
        fs::rename(tmp, dir.join("profile.json"))?;
        #[cfg(unix)]
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    };
    save().map_err(|e| format!("Cannot save LAN membership: {e}"))
}

impl Inner {
    fn needs_repair(&self) -> bool {
        self.profile.role != "standalone"
            && (self.profile.credential_version == 0
                || matches!(
                    self.error.as_deref(),
                    Some(identity::MISSING_CREDENTIAL | wire::PIN_MISMATCH)
                ))
    }

    fn standalone(&self) -> Result<()> {
        if self.read_failed {
            return Err("LAN membership could not be read. Resolve the storage error before changing roles.".into());
        }
        if self.profile.role != "standalone" {
            return Err("Leave the current group before starting a different role.".into());
        }
        Ok(())
    }

    fn replace(&mut self, p: Profile) -> Result<()> {
        save(&self.dir, &p)?;
        self.profile = p;
        Ok(())
    }

    fn stop_worker(&mut self) {
        self.generation += 1;
        self.stop.take();
        self.invitation.take();
        self.events.clear();
        #[cfg(debug_assertions)]
        if let Some(session) = &self.session {
            wire::log_session_end(&self.profile.role, session, "worker_replaced");
        }
        if self.session.take().is_some() {
            self.events.push_back(LanEvent::Disconnected);
        }
        self.error = None;
    }
}

impl Lan {
    /// Creating a standalone manager opens no socket and reads no credentials.
    pub fn new(data: PathBuf) -> Self {
        let dir = data.join("lan");
        let load = fs::read(dir.join("profile.json"))
            .and_then(|b| Ok(serde_json::from_slice::<Profile>(&b)?));
        let (profile, error) = match load {
            Ok(p) => (p, None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (Profile::empty(Uuid::new_v4().to_string()), None)
            }
            Err(e) => (
                Profile::empty(Uuid::new_v4().to_string()),
                Some(format!("Cannot read LAN membership: {e}")),
            ),
        };
        let last_sync = profile.last_sync;
        Self(Arc::new(Mutex::new(Inner {
            dir,
            profile,
            read_failed: error.is_some(),
            error,
            invitation: None,
            session: None,
            generation: 0,
            stop: None,
            events: VecDeque::new(),
            last_sync,
        })))
    }

    pub fn status(&self) -> LanStatus {
        let s = self.0.lock().unwrap();
        let p = &s.profile;
        let invite = s.invitation.as_ref().filter(|i| i.valid());
        LanStatus {
            role: p.role.clone(),
            online: s.session.is_some(),
            connection: match p.role.as_str() {
                "standalone" => "standalone",
                _ if s.session.is_some() => "connected",
                "host" if s.error.as_deref() == Some(wire::HOST_WAITING_FOR_LISTENER) => "offline",
                _ if s.stop.is_none() => "offline",
                "host" => "listening",
                "client" if p.peer.is_none() => "connecting",
                _ => "reconnecting",
            },
            device_id: p.device_id.clone(),
            device_name: p.name.clone(),
            group_id: p.group.clone(),
            ip: p.ip.clone(),
            port: p.port,
            connection_key: invite.and_then(|i| connection_key::encode(p.port, &p.pin, &i.code).ok()),
            connection_key_expires_utc: invite.map(|i| i.wall_expiry),
            needs_repair: s.needs_repair(),
            peer: p.peer.clone(),
            last_sync: s.last_sync,
            error: s.error.clone(),
        }
    }

    pub fn host(&self, device_name: String, ip: String, port: u16) -> Result<()> {
        let device_name = name(&device_name)?;
        let addr = address(&ip, port)?;
        let listener = bind(addr)?;
        let invite = Invitation::new()?;
        let (pin, bytes) = identity::new_host_identity()?;
        let config = identity::server_config(&bytes, &pin)?;
        let (generation, dir, mut p) = self.standalone_profile()?;
        p.name = device_name;
        p.role = "host".into();
        p.group = Uuid::new_v4().to_string();
        p.ip = addr.ip().to_string();
        p.port = port;
        p.pin = pin;
        self.set_identity(generation, &dir, p, &bytes, |s| {
            s.invitation = Some(invite);
            wire::spawn_host(self.clone(), s, listener, config);
        })
    }

    fn standalone_profile(&self) -> Result<(u64, PathBuf, Profile)> {
        let s = self.0.lock().unwrap();
        s.standalone()?;
        let mut p = Profile::empty(s.profile.device_id.clone());
        p.account = Uuid::new_v4().to_string();
        p.credential_version = LOCAL_CREDENTIAL_VERSION;
        Ok((s.generation, s.dir.clone(), p))
    }

    fn set_identity(
        &self,
        generation: u64,
        dir: &Path,
        p: Profile,
        secret: &[u8],
        start: impl FnOnce(&mut Inner),
    ) -> Result<()> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let account = p.account.clone();
        identity::store_secret(dir, &account, secret)?;
        let result = (|| {
            let mut s = self.0.lock().unwrap();
            if s.generation != generation {
                return Err("LAN membership changed.".into());
            }
            s.replace(p)?;
            s.stop_worker();
            s.last_sync = None;
            start(&mut s);
            Ok(())
        })();
        if result.is_err() {
            let _ = identity::delete_secret(dir, &account);
        }
        result
    }

    pub fn pair(&self, ip: String, connection_key: String) -> Result<()> {
        let key = connection_key::decode(&connection_key)?;
        let addr = address(ip.trim(), key.port)?;
        let (generation, dir, mut p) = {
            let s = self.0.lock().unwrap();
            let profile = if s.profile.role == "client" && s.needs_repair() {
                s.profile.clone()
            } else {
                s.standalone()?;
                Profile::empty(s.profile.device_id.clone())
            };
            (s.generation, s.dir.clone(), profile)
        };
        p.role = "client".into();
        if p.name.is_empty() {
            p.name = if cfg!(windows) { "Windows PC" } else { "Mac" }.into();
        }
        p.ip = addr.ip().to_string();
        p.port = key.port;
        p.pin = key.pin;
        p.peer = None;
        p.account = Uuid::new_v4().to_string();
        p.credential_version = LOCAL_CREDENTIAL_VERSION;
        let token = identity::hex(&identity::random::<32>()?);
        self.set_identity(generation, &dir, p, token.as_bytes(), |s| {
            wire::spawn_client(self.clone(), s, addr, token.clone(), Some(key.invite));
        })
    }

    pub fn new_connection_key(&self) -> Result<()> {
        self.issue_connection_key(None)
    }

    fn issue_connection_key(&self, endpoint: Option<SocketAddr>) -> Result<()> {
        let (generation, dir, mut p) = {
            let mut s = self.0.lock().unwrap();
            if s.profile.role != "host" {
                return Err("A listening host with an empty device slot can issue a connection key.".into());
            }
            if !s.needs_repair() {
                if endpoint.is_some()
                    || s.profile.peer.is_some()
                    || s.stop.is_none()
                    || s.error.as_deref() == Some(wire::HOST_WAITING_FOR_LISTENER)
                {
                    return Err("A listening host with an empty device slot can issue a connection key.".into());
                }
                s.invitation = Some(Invitation::new()?);
                s.error = None;
                return Ok(());
            }
            (s.generation, s.dir.clone(), s.profile.clone())
        };
        // The legacy credential is unavailable by design. Rotate the transport
        // identity without changing the group UUID or its persisted authority files.
        let addr = match endpoint {
            Some(addr) => addr,
            None => address(&p.ip, p.port)?,
        };
        let listener = bind(addr)?;
        let invite = Invitation::new()?;
        let (pin, bytes) = identity::new_host_identity()?;
        let config = identity::server_config(&bytes, &pin)?;
        p.pin = pin;
        p.ip = addr.ip().to_string();
        p.port = addr.port();
        p.peer = None;
        p.token_hash = None;
        p.last_sync = None;
        p.account = Uuid::new_v4().to_string();
        p.credential_version = LOCAL_CREDENTIAL_VERSION;
        self.set_identity(generation, &dir, p, &bytes, |s| {
            s.invitation = Some(invite);
            wire::spawn_host(self.clone(), s, listener, config);
        })
    }

    pub fn revoke(&self) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.profile.role != "host" {
            return Err("Only the host can revoke a member.".into());
        }
        let mut p = s.profile.clone();
        p.peer = None;
        p.token_hash = None;
        p.last_sync = None;
        s.replace(p)?;
        s.invitation.take();
        s.last_sync = None;
        s.events.clear();
        if let Some(session) = s.session.take() {
            #[cfg(debug_assertions)]
            wire::log_session_end("host", &session, "local_revocation");
            let _ = session.close.send(wire::Close {
                revoke: true,
                done: None,
            });
            s.events.push_back(LanEvent::Disconnected);
        }
        Ok(())
    }

    pub fn reconnect(&self, ip: String, port: u16) -> Result<()> {
        let addr = address(&ip, port)?;
        let repair_host = {
            let s = self.0.lock().unwrap();
            s.profile.role == "host" && s.needs_repair()
        };
        if repair_host {
            return self.issue_connection_key(Some(addr));
        }
        self.connect_saved(Some(addr), identity::load_secret)
    }

    pub fn resume(&self) -> Result<()> {
        self.connect_saved(None, identity::load_secret)
    }

    fn connect_saved(
        &self,
        endpoint: Option<SocketAddr>,
        read_secret: impl FnOnce(&Path, &str, bool) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let interactive = endpoint.is_some();
        let (profile, dir, generation, addr) = {
            let mut s = self.0.lock().unwrap();
            if s.profile.role == "standalone" {
                return if interactive {
                    Err("No LAN group to reconnect.".into())
                } else {
                    Ok(())
                };
            }
            if s.profile.credential_version == 0 {
                s.error = Some(REPAIR_REQUIRED.into());
                return Err(REPAIR_REQUIRED.into());
            }
            if s.profile.credential_version != LOCAL_CREDENTIAL_VERSION {
                return Err("This LAN credential format requires a newer version of Expanse.".into());
            }
            let addr = match endpoint {
                Some(a) => a,
                None => address(&s.profile.ip, s.profile.port)?,
            };
            if s.stop.is_some()
                && (!interactive
                    || (s.profile.role == "host"
                        && s.profile.ip == addr.ip().to_string()
                        && s.profile.port == addr.port()))
            {
                return Ok(());
            }
            (s.profile.clone(), s.dir.clone(), s.generation, addr)
        };

        enum Prepared {
            Host(Option<TcpListener>, Arc<rustls::ServerConfig>),
            Client(String),
        }
        // Read credentials outside the membership lock so an existing worker can continue.
        let secret = read_secret(&dir, &profile.account, interactive);
        #[cfg(debug_assertions)]
        let credential_unavailable = secret.is_err();
        let prepared = (|| -> Result<_> {
            let bytes = secret?;
            match profile.role.as_str() {
                "host" => {
                    let config = identity::server_config(&bytes, &profile.pin)?;
                    let listener = if interactive { Some(bind(addr)?) } else { None };
                    Ok(Prepared::Host(listener, config))
                }
                "client" => Ok(Prepared::Client(
                    String::from_utf8(bytes).map_err(|_| "Invalid saved LAN credential.")?,
                )),
                _ => Err("Unknown saved LAN role.".into()),
            }
        })();
        let mut s = self.0.lock().unwrap();
        if s.generation != generation
            || s.profile.account != profile.account
            || s.profile.role != profile.role
        {
            return if interactive {
                Err("LAN membership changed during reconnect.".into())
            } else {
                Ok(())
            };
        }
        let prepared = prepared.inspect_err(|e| {
            #[cfg(debug_assertions)]
            wire::log_resume_blocked(&profile.role, interactive, credential_unavailable, e);
            s.error = Some(e.clone());
        })?;
        // A peer may have connected or been revoked during credential lookup:
        // update only the endpoint on the current membership record.
        let ip = addr.ip().to_string();
        if s.profile.ip != ip || s.profile.port != addr.port() {
            let mut current = s.profile.clone();
            current.ip = ip;
            current.port = addr.port();
            s.replace(current)?;
        }
        s.stop_worker();
        match prepared {
            Prepared::Host(Some(listener), config) => {
                wire::spawn_host(self.clone(), &mut s, listener, config)
            }
            Prepared::Host(None, config) => {
                wire::spawn_host_when_available(self.clone(), &mut s, addr, config)
            }
            Prepared::Client(token) => wire::spawn_client(self.clone(), &mut s, addr, token, None),
        }
        Ok(())
    }

    pub fn leave(&self) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.read_failed {
            return Err("Cannot safely modify an unreadable membership record.".into());
        }
        if s.profile.role == "standalone" {
            return Ok(());
        }
        let was_host = s.profile.role == "host";
        let old_account = s.profile.account.clone();
        let p = Profile::empty(s.profile.device_id.clone());
        // Persist the local trust revocation before notifying the other side.
        s.replace(p)?;
        let worker_stop = s.stop.take();
        let (done, finished) = std::sync::mpsc::channel();
        let session = s.session.take();
        let connected = session.is_some();
        if let Some(session) = session {
            #[cfg(debug_assertions)]
            wire::log_session_end(
                if was_host { "host" } else { "client" },
                &session,
                "local_leave",
            );
            let _ = session.close.send(wire::Close {
                revoke: was_host,
                done: Some(done),
            });
        }
        s.stop_worker();
        if connected {
            s.events.push_back(LanEvent::Disconnected);
        }
        s.last_sync = None;
        let dir = s.dir.clone();
        drop(s);
        let confirmed = !connected || finished.recv_timeout(Duration::from_secs(6)).is_ok();
        drop(worker_stop);
        if !old_account.is_empty() {
            identity::delete_secret(&dir, &old_account)?;
        }
        if !confirmed && !was_host {
            return Err(
                "Left locally. The host did not confirm removal; revoke this device on the host."
                    .into(),
            );
        }
        Ok(())
    }

    pub fn drain(&self) -> Vec<LanEvent> {
        self.0.lock().unwrap().events.drain(..).collect()
    }

    pub fn session_id(&self) -> Option<Uuid> {
        self.0.lock().unwrap().session.as_ref().map(|s| s.id)
    }

    pub fn estimated_rtt(&self) -> Option<Duration> {
        self.0
            .lock()
            .unwrap()
            .session
            .as_ref()?
            .rtt
            .estimate(Instant::now())
    }

    pub fn send_break_screen(&self, expected: Uuid, control: BreakScreenControl) -> Result<()> {
        let mut inner = self.0.lock().unwrap();
        if inner.profile.group != control.group_id {
            return Err("State updated".into());
        }
        let s = inner
            .session
            .as_mut()
            .filter(|s| s.id == expected)
            .ok_or("Peer is offline.")?;
        let target = s
            .remote_screen_session
            .ok_or("The peer is not ready for shared break controls.")?;
        let serial = s
            .sent_screen_control
            .checked_add(1)
            .ok_or("Connection sequence exhausted.")?;
        let frame = wire::screen_frame(target, serial, control)?;
        s.sender
            .try_send(frame)
            .map_err(|_| "LAN output queue is full or closed.")?;
        s.sent_screen_control = serial;
        Ok(())
    }

    pub fn send(&self, kind: &str, payload: Value) -> Result<()> {
        self.send_frame(None, kind, payload)
    }

    pub fn send_for_session(&self, expected: Uuid, kind: &str, payload: Value) -> Result<()> {
        self.send_frame(Some(expected), kind, payload)
    }

    fn send_frame(&self, expected: Option<Uuid>, kind: &str, mut payload: Value) -> Result<()> {
        let s = self.0.lock().unwrap();
        if !wire::allowed(&s.profile.role, kind) {
            return Err("Invalid message direction or type.".into());
        }
        let session = s.session.as_ref().ok_or("Peer is offline.")?;
        if expected.is_some_and(|expected| expected != session.id) {
            return Err("State updated".into());
        }
        if matches!(kind, "DEVICE_STATUS" | "STATE_SNAPSHOT") {
            if let Some(body) = payload.as_object_mut() {
                // Older peers ignore this optional field and never receive the new frame.
                body.insert(
                    "break_screen_session".into(),
                    Value::String(session.id.to_string()),
                );
            }
        }
        let frame = wire::data_frame(kind, payload)?;
        session
            .sender
            .try_send(frame)
            .map_err(|_| "LAN output queue is full or closed.".into())
    }
}

fn bind(addr: SocketAddr) -> Result<TcpListener> {
    if !interfaces()?.contains(&addr.ip().to_string()) {
        return Err("The selected LAN address does not belong to this computer.".into());
    }
    let listener = TcpListener::bind(addr).map_err(|e| format!("Cannot listen on {addr}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(listener)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod heartbeat_tests {
    use super::*;

    #[track_caller]
    fn wait_for(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(7);
        while !condition() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for LAN heartbeat or reconnection"
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    #[test]
    fn client_measures_its_live_session_again_after_automatic_reconnect() {
        #[cfg(debug_assertions)]
        let log = crate::logger::TestLog::new();
        let dir = std::env::temp_dir().join(format!("yonder-heartbeat-{}", Uuid::new_v4()));
        let host = Lan::new(dir.join("host"));
        let client = Lan::new(dir.join("client"));
        let ip = "127.0.0.1";
        let port = TcpListener::bind((ip, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        host.host("host".into(), ip.into(), port).unwrap();
        client
            .pair(ip.into(), host.status().connection_key.unwrap())
            .unwrap();
        wait_for(|| client.estimated_rtt().is_some() && host.estimated_rtt().is_some());
        let first = client.session_id().unwrap();
        host.send("STATE_SNAPSHOT", serde_json::json!({"revision": 1}))
            .unwrap();
        wait_for(|| {
            client.0.lock().unwrap().events.iter().any(
                |event| matches!(event, LanEvent::Message { kind, .. } if kind == "STATE_SNAPSHOT"),
            )
        });
        let queued_by = Instant::now();

        // The host disappears and reopens its saved LAN endpoint; the client
        // receives no reconnect command or new credentials.
        host.0.lock().unwrap().stop_worker();
        wait_for(|| client.session_id().is_none());
        assert!(client.estimated_rtt().is_none());
        assert_eq!(client.status().role, "client");
        // A new App process can start before its saved endpoint is ready.
        let mut unavailable = None;
        wait_for(|| {
            unavailable = TcpListener::bind((ip, port)).ok();
            unavailable.is_some()
        });
        let host = Lan::new(dir.join("host"));
        host.resume().unwrap();
        wait_for(|| host.status().error.as_deref() == Some(wire::HOST_WAITING_FOR_LISTENER));
        assert_eq!(host.status().connection, "offline");
        drop(unavailable);
        wait_for(|| {
            client.session_id().is_some_and(|id| id != first) && client.estimated_rtt().is_some()
        });
        // A delayed drain cannot relabel a snapshot as fresh evidence from the replacement.
        assert!(client.drain().iter().any(|event| {
            matches!(event, LanEvent::Message { session, at, kind, .. }
                if *session == first && *at <= queued_by && kind == "STATE_SNAPSHOT")
        }));
        // A tray action sampled on that same connection cannot be retargeted either.
        assert_eq!(
            client.send_for_session(first, "ACTION_REQUEST", serde_json::json!({"marker": "old"})),
            Err("State updated".into())
        );
        let current = client.session_id().unwrap();
        client.send_for_session(current, "ACTION_REQUEST", serde_json::json!({"marker": "new"})).unwrap();
        wait_for(|| {
            host.0.lock().unwrap().events.iter().any(|event| {
                matches!(event, LanEvent::Message { kind, payload, .. }
                    if kind == "ACTION_REQUEST" && payload["marker"] == "new")
            })
        });
        #[cfg(debug_assertions)]
        {
            let text = log.read();
            let client_events: Vec<_> = text
                .lines()
                .filter(|line| line.contains(" role=client"))
                .collect();
            let established = "INFO  lan transport: session_established role=client";
            let lost = "INFO  lan transport: session_lost role=client";
            let first = client_events.iter().position(|line| line.contains(established)).unwrap();
            let mut afterwards = client_events[first + 1..].iter();
            assert!(afterwards.any(|line| line.contains(lost)));
            assert!(afterwards.any(|line| line.contains(established)));
            assert!(!text.contains(ip));
        }
        client.0.lock().unwrap().stop_worker();
        wait_for(|| host.session_id().is_none());
        let client = Lan::new(dir.join("client"));
        client.resume().unwrap();
        wait_for(|| host.status().online && client.status().online);
        client.leave().unwrap();
        host.leave().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_group_gets_a_new_key_without_reading_an_old_credential() {
        let dir = std::env::temp_dir().join(format!("yonder-legacy-{}", Uuid::new_v4()));
        let host_data = dir.join("host");
        let client_data = dir.join("client");
        let group = Uuid::new_v4().to_string();
        let host_id = Uuid::new_v4().to_string();
        let client_id = Uuid::new_v4().to_string();
        let ip = "127.0.0.1";
        let port = TcpListener::bind((ip, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        for (data, role, device, peer) in [
            (&host_data, "host", &host_id, &client_id),
            (&client_data, "client", &client_id, &host_id),
        ] {
            let mut profile = Profile::empty(device.clone());
            profile.role = role.into();
            profile.name = role.into();
            profile.group = group.clone();
            profile.ip = ip.into();
            profile.port = port;
            profile.account = Uuid::new_v4().to_string();
            profile.peer = Some(Peer { device_id: peer.clone(), name: "previous peer".into() });
            let mut legacy = serde_json::to_value(profile).unwrap();
            legacy.as_object_mut().unwrap().remove("credential_version");
            fs::create_dir_all(data.join("lan")).unwrap();
            fs::write(data.join("lan/profile.json"), serde_json::to_vec(&legacy).unwrap()).unwrap();
            let history = data.join("lan-groups").join(&group);
            fs::create_dir_all(&history).unwrap();
            fs::write(history.join("history-v1.json"), b"previous group history").unwrap();
            fs::write(history.join("settings-v2.json"), b"previous group settings").unwrap();
        }

        let host = Lan::new(host_data.clone());
        let client = Lan::new(client_data.clone());
        for device in [&host, &client] {
            let result = device.connect_saved(None, |_, _, _| panic!("legacy credential was read"));
            assert_eq!(result, Err(REPAIR_REQUIRED.into()));
            assert!(device.status().needs_repair);
        }
        host.new_connection_key().unwrap();
        let key = host.status().connection_key.unwrap();
        let pin = connection_key::decode(&key).unwrap().pin;
        let incorrect_key = connection_key::encode(port, &pin, &"ac".repeat(32)).unwrap();
        client.pair(ip.into(), incorrect_key).unwrap();
        wait_for(|| client.status().needs_repair);
        assert_eq!(client.status().group_id, group);
        assert_eq!(client.status().device_id, client_id);
        client.pair(ip.into(), key).unwrap();
        wait_for(|| host.status().online && client.status().online);
        assert_eq!(host.status().group_id, group);
        assert_eq!(client.status().group_id, group);
        assert_eq!(host.status().device_id, host_id);
        assert_eq!(client.status().device_id, client_id);
        assert!(!host.status().needs_repair && !client.status().needs_repair);
        for data in [&host_data, &client_data] {
            let history = data.join("lan-groups").join(&group);
            assert_eq!(fs::read(history.join("history-v1.json")).unwrap(), b"previous group history");
            assert_eq!(fs::read(history.join("settings-v2.json")).unwrap(), b"previous group settings");
        }
        client.leave().unwrap();
        host.leave().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
