//! LAN collaboration over pinned TLS 1.3 WebSockets. The desktop UI is
//! the caller of local membership operations; network frames never invoke IPC.
mod connection_key;
mod identity;
mod wire;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    net::{IpAddr, SocketAddr, TcpListener, UdpSocket},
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
pub const MAX_DEVICES: usize = 21;
pub const DEFAULT_PORT: u16 = 17685;

pub(super) fn validate_config_frame(payload: Value) -> Result<()> {
    wire::data_frame("CONFIG_UPDATE", payload).map(|_| ())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    pub device_id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberStatus {
    #[serde(flatten)]
    pub peer: Peer,
    pub online: bool,
    pub last_sync: Option<i64>,
    #[serde(skip)]
    pub session: Option<Uuid>,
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
    pub members: Vec<MemberStatus>,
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
    Connected { session: Uuid },
    Disconnected { session: Option<Uuid> },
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

impl LanEvent {
    fn message_session(&self) -> Option<Uuid> {
        match self {
            Self::Message { session, .. } | Self::BreakScreen { session, .. } => Some(*session),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct TrustedMember {
    peer: Peer,
    token_hash: String,
    #[serde(default)]
    last_sync: Option<i64>,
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
    // Legacy host profiles stored a single peer and credential digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token_hash: Option<String>,
    #[serde(default)]
    members: BTreeMap<String, TrustedMember>,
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
            members: BTreeMap::new(),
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
    device_id: String,
    last_sync: Option<i64>,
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
    sessions: BTreeMap<Uuid, Session>,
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

pub fn interfaces() -> Result<Vec<if_addrs::Interface>> {
    let mut interfaces = if_addrs::get_if_addrs()
        .map_err(|e| format!("Network interfaces: {e}"))?;
    interfaces.retain(|interface| valid_local(interface.ip()));
    interfaces.sort_by_key(if_addrs::Interface::ip);
    Ok(interfaces)
}

pub fn recommended_interface(interfaces: &[if_addrs::Interface]) -> Option<IpAddr> {
    // UDP connect selects a local source address without sending a datagram.
    let route_source = UdpSocket::bind(("0.0.0.0", 0)).and_then(|socket| {
        socket.connect(("192.0.2.1", 9))?;
        socket.local_addr().map(|address| address.ip())
    }).ok();
    prefer_interface(
        interfaces.iter().map(|interface| (interface.ip(), interface.name.as_str())),
        route_source,
        cfg!(target_os = "macos"),
    )
}

fn prefer_interface<'a>(
    interfaces: impl IntoIterator<Item = (IpAddr, &'a str)>,
    route_source: Option<IpAddr>,
    prefer_local_ethernet: bool,
) -> Option<IpAddr> {
    interfaces.into_iter().min_by_key(|&(ip, name)| {
        let private_ipv4 = matches!(ip, IpAddr::V4(ip) if ip.is_private());
        let routable_on_lan = private_ipv4 || ip.is_ipv6();
        // macOS en* interfaces represent Ethernet/Wi-Fi. A default route via
        // a VPN or an unavailable route should not select a Parallels bridge.
        let ethernet = prefer_local_ethernet && routable_on_lan
            && name.strip_prefix("en").is_some_and(|index| {
                !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
            });
        (!ethernet, route_source != Some(ip), !private_ipv4)
    }).map(|(ip, _)| ip)
}

pub fn default_device_name() -> String {
    if cfg!(windows) { "Windows PC" } else { "Mac" }.into()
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
        for (id, _session) in std::mem::take(&mut self.sessions) {
            #[cfg(debug_assertions)]
            wire::log_session_end(&self.profile.role, &_session, "worker_replaced");
            self.events.push_back(LanEvent::Disconnected { session: Some(id) });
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
        let (mut profile, error) = match load {
            Ok(p) => (p, None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                (Profile::empty(Uuid::new_v4().to_string()), None)
            }
            Err(e) => (
                Profile::empty(Uuid::new_v4().to_string()),
                Some(format!("Cannot read LAN membership: {e}")),
            ),
        };
        if profile.role == "host" {
            if let (Some(peer), Some(token_hash)) = (profile.peer.take(), profile.token_hash.take()) {
                profile.members.entry(peer.device_id.clone()).or_insert(TrustedMember {
                    peer, token_hash, last_sync: profile.last_sync,
                });
            }
        }
        let last_sync = profile.last_sync;
        Self(Arc::new(Mutex::new(Inner {
            dir,
            profile,
            read_failed: error.is_some(),
            error,
            invitation: None,
            sessions: BTreeMap::new(),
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
        let member = |peer: &Peer, last_sync| {
            let active = s.sessions.iter().find(|(_, session)| session.device_id == peer.device_id);
            MemberStatus {
                peer: peer.clone(),
                online: active.is_some(),
                last_sync: active.and_then(|(_, session)| session.last_sync).or(last_sync),
                session: active.map(|(&id, _)| id),
            }
        };
        let members = if p.role == "host" {
            p.members.values().map(|m| member(&m.peer, m.last_sync)).collect()
        } else {
            p.peer.iter().map(|peer| member(peer, p.last_sync)).collect()
        };
        LanStatus {
            role: p.role.clone(),
            online: !s.sessions.is_empty(),
            connection: match p.role.as_str() {
                "standalone" => "standalone",
                _ if !s.sessions.is_empty() => "connected",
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
            members,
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

    #[cfg(test)]
    pub fn pair(&self, ip: String, connection_key: String) -> Result<()> {
        self.pair_named(ip, connection_key, None)
    }

    pub fn pair_named(&self, ip: String, connection_key: String, device_name: Option<String>) -> Result<()> {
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
        if let Some(device_name) = device_name {
            p.name = name(&device_name)?;
        }
        if p.name.is_empty() {
            p.name = default_device_name();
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
                return Err("The host must be listening to issue a connection key.".into());
            }
            if !s.needs_repair() {
                if s.profile.members.len() >= MAX_DEVICES - 1 {
                    return Err("The collaboration group is full.".into());
                }
                if endpoint.is_some()
                    || s.stop.is_none()
                    || s.error.as_deref() == Some(wire::HOST_WAITING_FOR_LISTENER)
                {
                    return Err("The host must be listening to issue a connection key.".into());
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
        p.members.clear();
        p.last_sync = None;
        p.account = Uuid::new_v4().to_string();
        p.credential_version = LOCAL_CREDENTIAL_VERSION;
        self.set_identity(generation, &dir, p, &bytes, |s| {
            s.invitation = Some(invite);
            wire::spawn_host(self.clone(), s, listener, config);
        })
    }

    pub fn revoke(&self, device_id: &str) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.profile.role != "host" {
            return Err("Only the host can revoke a member.".into());
        }
        let mut p = s.profile.clone();
        p.members.remove(device_id).ok_or("This device is no longer a member.")?;
        s.replace(p)?;
        let active = s.sessions.iter().find_map(|(&id, session)| (session.device_id == device_id).then_some(id));
        if let Some(id) = active {
            let session = s.sessions.remove(&id).unwrap();
            #[cfg(debug_assertions)]
            wire::log_session_end("host", &session, "local_revocation");
            let _ = session.close.send(wire::Close { revoke: true, done: None });
            s.events.retain(|event| event.message_session() != Some(id));
            s.events.push_back(LanEvent::Disconnected { session: Some(id) });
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
        let sessions = std::mem::take(&mut s.sessions);
        let expected_acks = sessions.len();
        s.stop_worker();
        for (id, session) in sessions {
            #[cfg(debug_assertions)]
            wire::log_session_end(
                if was_host { "host" } else { "client" },
                &session,
                "local_leave",
            );
            let _ = session.close.send(wire::Close {
                revoke: was_host,
                done: Some(done.clone()),
            });
            s.events.push_back(LanEvent::Disconnected { session: Some(id) });
        }
        s.last_sync = None;
        let dir = s.dir.clone();
        drop(s);
        drop(done);
        let confirmed = (0..expected_acks).all(|_| finished.recv_timeout(Duration::from_secs(6)).is_ok());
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
        let s = self.0.lock().unwrap();
        if s.sessions.len() == 1 {
            s.sessions.keys().next().copied()
        } else {
            None
        }
    }

    pub fn session_peer(&self, id: Uuid) -> Option<String> {
        self.0.lock().unwrap().sessions.get(&id).map(|s| s.device_id.clone())
    }

    pub fn estimated_rtt(&self) -> Option<Duration> {
        self.0
            .lock()
            .unwrap()
            .sessions
            .values()
            .next()?
            .rtt
            .estimate(Instant::now())
    }

    pub fn send_break_screen(&self, expected: Uuid, control: BreakScreenControl) -> Result<()> {
        let mut inner = self.0.lock().unwrap();
        if inner.profile.group != control.group_id {
            return Err("State updated".into());
        }
        let s = inner
            .sessions
            .get_mut(&expected)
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

    fn send_frame(&self, expected: Option<Uuid>, kind: &str, payload: Value) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if !wire::allowed(&s.profile.role, kind) {
            return Err("Invalid message direction or type.".into());
        }
        if expected.is_some_and(|id| !s.sessions.contains_key(&id)) {
            return Err("State updated".into());
        }
        if s.sessions.is_empty() {
            return Err("Peer is offline.".into());
        }
        let advertise_session = matches!(kind, "DEVICE_STATUS" | "STATE_SNAPSHOT") && payload.is_object();
        let frame = if advertise_session {
            None
        } else {
            Some(wire::data_frame(kind, payload.clone())?)
        };
        let mut failed = Vec::new();
        for (&id, session) in &s.sessions {
            if expected.is_some_and(|expected| id != expected) {
                continue;
            }
            let text = if let Some(frame) = &frame {
                frame.clone()
            } else {
                let mut body = payload.clone();
                body["break_screen_session"] = Value::String(id.to_string());
                wire::data_frame(kind, body)?
            };
            if session.sender.try_send(text).is_err() {
                failed.push(id);
            }
        }
        if failed.is_empty() {
            return Ok(());
        }
        for id in failed {
            wire::remove_session(&mut s, id, Some("LAN output queue is full or closed."));
        }
        Err("LAN output queue is full or closed.".into())
    }
}

fn bind(addr: SocketAddr) -> Result<TcpListener> {
    if !interfaces()?.iter().any(|interface| interface.ip() == addr.ip()) {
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
        let dir = std::env::temp_dir().join(format!("expanse-heartbeat-{}", Uuid::new_v4()));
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
        let dir = std::env::temp_dir().join(format!("expanse-legacy-{}", Uuid::new_v4()));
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
