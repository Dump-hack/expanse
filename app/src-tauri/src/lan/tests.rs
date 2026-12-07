use super::*;
use serde_json::json;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yonder-lan-test-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn lan(&self, name: &str) -> Lan {
        Lan::new(self.0.join(name))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[track_caller]
fn until(mut check: impl FnMut() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(
            started.elapsed() < Duration::from_secs(7),
            "timed out waiting for LAN state"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn host_and_port(f: &Fixture) -> (Lan, u16) {
    let port = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let host = f.lan("host");
    host.host("Study Mac".into(), "127.0.0.1".into(), port)
        .unwrap();
    (host, port)
}

#[test]
#[ignore = "requires a shared test directory and a second device on the LAN"]
fn pair_across_operating_systems_and_resume() {
    let handoff = PathBuf::from(std::env::var_os("EXPANSE_LAN_TEST_DIR").unwrap());
    let invitation = handoff.join("invitation.json");
    let fixture = Fixture::new();

    if let Ok(ip) = std::env::var("EXPANSE_LAN_TEST_HOST_IP") {
        let port = TcpListener::bind((ip.as_str(), 0)).unwrap().local_addr().unwrap().port();
        let host = fixture.lan("host");
        host.host("LAN test host".into(), ip.clone(), port).unwrap();
        let key = host.status().connection_key.unwrap();
        let pending = handoff.join("invitation.tmp");
        fs::write(&pending, serde_json::to_vec(&(ip, key)).unwrap()).unwrap();
        fs::rename(pending, &invitation).unwrap();
        for phase in ["paired", "resumed"] {
            until_across_devices(|| {
                host.drain().iter().any(|event| matches!(event, LanEvent::Message { kind, payload, .. }
                    if kind == "ACTION_REQUEST" && payload["phase"] == phase))
            });
            host.send("STATE_SNAPSHOT", json!({"phase": phase})).unwrap();
        }
        until_across_devices(|| handoff.join("finished").is_file());
    } else {
        until_across_devices(|| invitation.is_file());
        let (ip, key): (String, String) = serde_json::from_slice(&fs::read(&invitation).unwrap()).unwrap();
        let client = fixture.lan("client");
        client.pair(ip, key).unwrap();
        confirm_exchange(&client, "paired");
        let group = client.status().group_id;
        client.0.lock().unwrap().stop_worker();
        let resumed = fixture.lan("client");
        resumed.resume().unwrap();
        confirm_exchange(&resumed, "resumed");
        assert_eq!(resumed.status().group_id, group);
        fs::write(handoff.join("finished"), []).unwrap();
    }
}

fn until_across_devices(mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(40);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for the other LAN test device");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn confirm_exchange(client: &Lan, phase: &str) {
    until_across_devices(|| client.status().online);
    client.send("ACTION_REQUEST", json!({"phase": phase})).unwrap();
    until_across_devices(|| {
        client.drain().iter().any(|event| matches!(event, LanEvent::Message { kind, payload, .. }
            if kind == "STATE_SNAPSHOT" && payload["phase"] == phase))
    });
}

#[test]
fn short_lived_single_use_invitation_and_lockout() {
    let mut invite = Invitation::new().unwrap();
    let valid = invite.code.clone();
    let wrong = different_hex(&valid);
    for _ in 0..5 {
        assert!(!invite.redeem(&wrong));
    }
    assert!(!invite.redeem(&valid));

    let mut fresh = Invitation::new().unwrap();
    let code = fresh.code.clone();
    assert!(fresh.redeem(&code));
    assert!(!fresh.redeem(&code));

    let mut expired = Invitation::new().unwrap();
    expired.expires = Instant::now();
    assert!(!expired.redeem(&expired.code.clone()));
}

#[test]
fn explicit_lan_interfaces_only_and_bounded_frames() {
    for ip in ["0.0.0.0", "8.8.8.8", "::", "ff02::1", "255.255.255.255"] {
        assert!(address(ip, 8888).is_err(), "{ip}");
    }
    assert!(address("192.168.1.50", 0).is_err());
    assert!(address("192.168.1.50", 8888).is_ok());
    assert!(address("fd42::1", 8888).is_ok());
    assert!(!wire::allowed("client", "STATE_SNAPSHOT"));
    assert!(!wire::allowed("host", "ACTION_REQUEST"));
    assert!(!wire::allowed("client", "shell"));
    assert!(wire::data_frame("STATS_SYNC", json!("x".repeat(MAX_MESSAGE))).is_err());
    assert!(identity::normalize_pin("1234").is_err());
    let dir = Fixture::new();
    let standalone = dir.lan("single");
    standalone.resume().unwrap();
    assert_eq!(standalone.status().role, "standalone");
    assert!(!dir.0.join("single").exists());
}

fn different_hex(input: &str) -> String {
    let first = if input.starts_with('a') { "b" } else { "a" };
    format!("{first}{}", &input[1..])
}

#[test]
fn pinned_wss_auto_admits_and_revocation_survives_and_rejects_saved_credentials() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let key = host.status().connection_key.unwrap();
    let fields = connection_key::decode(&key).unwrap();
    let wrong_pin = f.lan("wrong-pin");
    let altered = connection_key::encode(port, &different_hex(&fields.pin), &fields.invite).unwrap();
    wrong_pin.pair("127.0.0.1".into(), altered).unwrap();
    until(|| wrong_pin.status().error.is_some());
    assert_eq!(wrong_pin.status().error.as_deref(), Some("The connection key does not match this host."));
    assert!(host.status().peer.is_none());
    // No HELLO carrying the invitation ever reached this host over a mismatched pin.
    assert!(host.status().connection_key.as_deref() == Some(key.as_str()));
    assert_eq!(host.0.lock().unwrap().invitation.as_ref().unwrap().failures, 0);

    let wrong_key = f.lan("wrong-key");
    let altered = connection_key::encode(port, &fields.pin, &different_hex(&fields.invite)).unwrap();
    wrong_key.pair("127.0.0.1".into(), altered).unwrap();
    until(|| wrong_key.status().error.is_some());
    assert!(host.status().peer.is_none());
    assert_eq!(host.0.lock().unwrap().invitation.as_ref().unwrap().failures, 1);
    assert!(wrong_key.send("ACTION_REQUEST", json!({})).is_err());

    let client = f.lan("client");
    assert!(host.send("STATE_SNAPSHOT", json!({})).is_err());
    client.pair("127.0.0.1".into(), key).unwrap();
    until(|| client.status().online && host.status().online);
    assert!(host.status().connection_key.is_none());
    assert_eq!(client.status().group_id, host.status().group_id);
    let peer_id = client.status().device_id;
    assert_eq!(host.status().peer.unwrap().device_id, peer_id);
    let session_id = client.session_id().unwrap();
    let sent = Instant::now();
    host.send("STATE_SNAPSHOT", json!({"revision":3})).unwrap();
    until(|| {
        client.drain().iter().any(|e| {
            matches!(e, LanEvent::Message { session, at, kind, payload }
                if *session == session_id && *at >= sent && *at <= Instant::now()
                && kind == "STATE_SNAPSHOT" && payload["revision"] == 3)
        })
    });

    client.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| host.status().online && client.status().online);
    assert_eq!(client.status().group_id, host.status().group_id);

    // A process restart reloads the exact certificate, group, trusted peer and token.
    let host_dir = f.0.join("host");
    host.0.lock().unwrap().stop_worker();
    until(|| !client.status().online);
    let resumed = Lan::new(host_dir.clone());
    resumed.resume().unwrap();
    client.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| client.status().online && resumed.status().online);
    assert_eq!(resumed.0.lock().unwrap().profile.pin, client.0.lock().unwrap().profile.pin);
    assert!(resumed.new_connection_key().is_err());

    // Disconnect before revocation so this client must present its saved credential
    // after the host's trust entry is already gone.
    client.0.lock().unwrap().stop_worker();
    until(|| !resumed.status().online);
    resumed.revoke().unwrap();
    assert!(client.send("ACTION_REQUEST", json!({})).is_err());
    let disk = Lan::new(host_dir);
    assert!(disk.status().peer.is_none());
    client.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| {
        client.status().role == "standalone"
            && client.status().error.is_some_and(|e| e.contains("revoked"))
    });
    assert!(!resumed.status().online);
    assert!(resumed
        .drain()
        .iter()
        .all(|e| !matches!(e, LanEvent::Message { .. })));
    client.leave().unwrap();
    resumed.leave().unwrap();
}

#[test]
fn consumed_key_cannot_be_replayed_after_voluntary_leave() {
    let f = Fixture::new();
    let (host, _) = host_and_port(&f);
    let client = f.lan("client");
    let key = host.status().connection_key.unwrap();
    client.pair("127.0.0.1".into(), key.clone()).unwrap();
    until(|| client.status().online);
    // In-flight traffic must not pre-empt the leave request. The host must
    // persist removal before the connected client reports a successful exit.
    host.send("STATE_SNAPSHOT", json!({"revision":1})).unwrap();
    client.leave().unwrap();
    assert!(host.status().peer.is_none());
    assert!(f.lan("host").status().peer.is_none());
    let replay = f.lan("replay");
    replay.pair("127.0.0.1".into(), key).unwrap();
    until(|| replay.status().error.is_some());
    assert!(!replay.status().online);
    assert!(host.status().peer.is_none());

    host.new_connection_key().unwrap();
    client.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| client.status().online);
    let account = client.0.lock().unwrap().profile.account.clone();
    host.send("STATE_SNAPSHOT", json!({"revision":2})).unwrap();
    host.revoke().unwrap();
    until(|| client.status().role == "standalone" && client.status().error.is_some());
    assert!(client.status().group_id.is_empty());
    assert!(client
        .drain()
        .iter()
        .all(|e| !matches!(e, LanEvent::Message { .. })));
    until(|| !f.0.join("client").join("lan").join("credentials").join(&account).exists());
    let restored = f.lan("client");
    assert_eq!(restored.status().role, "standalone");
    assert!(restored.status().peer.is_none());
    host.leave().unwrap();
}

#[test]
fn concurrent_redemption_admits_one_device_and_stores_only_its_token_hash() {
    let f = Fixture::new();
    let (host, _) = host_and_port(&f);
    let key = host.status().connection_key.unwrap();
    let a = f.lan("a");
    let b = f.lan("b");
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            ready.wait();
            a.pair("127.0.0.1".into(), key.clone()).unwrap();
        });
        ready.wait();
        b.pair("127.0.0.1".into(), key.clone()).unwrap();
    });
    until(|| {
        let a = a.status();
        let b = b.status();
        (a.online && b.error.is_some()) || (b.online && a.error.is_some())
    });
    let (winner, loser) = if a.status().online { (&a, &b) } else { (&b, &a) };
    assert!(!loser.status().online);
    assert!(loser.send("ACTION_REQUEST", json!({})).is_err());
    assert!(host.status().connection_key.is_none());
    assert_eq!(host.status().peer.unwrap().device_id, winner.status().device_id);
    let token = {
        let s = winner.0.lock().unwrap();
        identity::load_secret(&s.dir, &s.profile.account, false).unwrap()
    };
    let disk: Value = serde_json::from_slice(&fs::read(f.0.join("host/lan/profile.json")).unwrap()).unwrap();
    assert_eq!(disk["token_hash"], identity::fingerprint(&token));
    let serialized = disk.to_string();
    assert!(!serialized.contains(std::str::from_utf8(&token).unwrap()));
    assert!(!serialized.contains(&connection_key::decode(&key).unwrap().invite));
    winner.leave().unwrap();
    host.leave().unwrap();
}

#[test]
fn failed_host_membership_write_never_authenticates_and_can_issue_a_new_key() {
    let f = Fixture::new();
    let (host, _) = host_and_port(&f);
    let staged_path = f.0.join("host/lan/profile.tmp");
    fs::create_dir(&staged_path).unwrap();
    let first = f.lan("first");
    first.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| first.status().error.is_some());
    assert!(first.status().error.unwrap().contains("persist device authorization"));
    assert!(!host.status().online);
    assert!(host.status().peer.is_none());
    assert!(f.lan("host").status().peer.is_none());
    assert!(host.send("STATE_SNAPSHOT", json!({})).is_err());

    fs::remove_dir(staged_path).unwrap();
    host.new_connection_key().unwrap();
    first.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| first.status().online && host.status().online);
    first.leave().unwrap();
    host.leave().unwrap();
}

#[test]
fn failed_legacy_repair_keeps_group_and_does_not_consume_another_groups_key() {
    let f = Fixture::new();
    let (host, _) = host_and_port(&f);
    let client = f.lan("legacy-client");
    let group = Uuid::new_v4().to_string();
    {
        let mut s = client.0.lock().unwrap();
        let mut profile = s.profile.clone();
        profile.role = "client".into();
        profile.group = group.clone();
        profile.name = "Previously linked Mac".into();
        profile.credential_version = 0;
        profile.account = Uuid::new_v4().to_string();
        s.replace(profile).unwrap();
    }
    let device = client.status().device_id;
    let key = host.status().connection_key.unwrap();
    client.pair("127.0.0.1".into(), key.clone()).unwrap();
    until(|| client.status().error.is_some() && client.status().needs_repair);
    assert!(host.status().peer.is_none());
    assert!(host.status().connection_key.as_deref() == Some(key.as_str()));
    let disk = f.lan("legacy-client").status();
    assert_eq!(disk.group_id, group);
    assert_eq!(disk.device_id, device);
    assert_eq!(disk.device_name, "Previously linked Mac");
    assert!(disk.needs_repair);
    assert!(!disk.online);
    host.leave().unwrap();
}

#[test]
fn missing_local_credential_preserves_trust_and_a_delayed_retry_cannot_restore_a_left_group() {
    let f = Fixture::new();
    let client = f.lan("client");
    let (dir, account) = {
        let mut s = client.0.lock().unwrap();
        let mut p = s.profile.clone();
        p.role = "client".into();
        p.credential_version = LOCAL_CREDENTIAL_VERSION;
        p.ip = "127.0.0.1".into();
        p.port = 17685;
        p.account = Uuid::new_v4().to_string();
        p.group = Uuid::new_v4().to_string();
        p.peer = Some(Peer {
            device_id: Uuid::new_v4().to_string(),
            name: "Host".into(),
        });
        let account = p.account.clone();
        s.replace(p).unwrap();
        (s.dir.clone(), account)
    };
    identity::store_secret(&dir, &account, b"saved credential").unwrap();
    let profile_path = dir.join("profile.json");
    let before = fs::read(&profile_path).unwrap();
    let denied = client.connect_saved(None, |_, _, interactive| {
        assert!(!interactive);
        assert!(
            client.0.try_lock().is_ok(),
            "network lock held during automatic credential read"
        );
        Err(identity::MISSING_CREDENTIAL.into())
    });
    assert!(denied.is_err());
    assert_eq!(client.status().error, denied.err());
    assert!(client.status().needs_repair);
    assert!(client.status().peer.is_some());
    assert_eq!(before, fs::read(&profile_path).unwrap());
    let retry = client.connect_saved(
        Some("127.0.0.1:17686".parse().unwrap()),
        |_, _, interactive| {
            assert!(interactive);
            assert!(
                client.0.try_lock().is_ok(),
                "network lock held during interactive credential read"
            );
            // Interleave the user's Leave command with the outstanding local credential read.
            client.leave()?;
            Ok(b"saved credential".to_vec())
        },
    );
    assert!(retry.is_err());
    assert_eq!(client.status().role, "standalone");
    assert!(f.lan("client").status().peer.is_none());
    assert!(!dir.join("credentials").join(account).exists());
}

#[test]
fn live_screen_controls_are_authenticated_bidirectional_and_never_replayed_after_reconnect() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let client = f.lan("client");
    let cmd = BreakScreenControl {
        group_id: host.status().group_id,
        host_epoch: 1,
        break_id: 15,
        revision: 42,
        action: BreakScreenAction::LockScreen,
    };
    assert!(host.send_break_screen(Uuid::new_v4(), cmd.clone()).is_err());
    client.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| host.status().online && client.status().online);
    let host_id = host.session_id().unwrap();
    let client_id = client.session_id().unwrap();
    assert!(host.send_break_screen(host_id, cmd.clone()).is_err()); // no capability advertisement
    host.send("STATE_SNAPSHOT", json!({})).unwrap();
    client.send("DEVICE_STATUS", json!({})).unwrap();
    until(|| {
        [&host, &client].iter().all(|lan| {
            lan.0
                .lock()
                .unwrap()
                .session
                .as_ref()
                .is_some_and(|s| s.remote_screen_session.is_some())
        })
    });
    host.send_break_screen(host_id, cmd.clone()).unwrap();
    let send_raw = |frame: String| {
        host.0
            .lock()
            .unwrap()
            .session
            .as_ref()
            .unwrap()
            .sender
            .try_send(frame)
            .unwrap()
    };
    send_raw(wire::screen_frame(client_id, 1, cmd.clone()).unwrap()); // duplicate
    host.send("STATE_SNAPSHOT", json!({"marker":1})).unwrap();
    let mut locks = 0;
    until(|| {
        let mut marker = false;
        for event in client.drain() {
            match event {
                LanEvent::BreakScreen {
                    session, control, ..
                } => {
                    assert_eq!(session, client_id);
                    assert_eq!(control.action, BreakScreenAction::LockScreen);
                    locks += 1;
                }
                LanEvent::Message { payload, .. } => marker |= payload["marker"] == 1,
                _ => {}
            }
        }
        marker
    });
    assert_eq!(locks, 1);
    let mut close = cmd.clone();
    close.action = BreakScreenAction::CloseOverlay;
    client.send_break_screen(client_id, close).unwrap();
    until(|| {
        host.drain().iter().any(|e| matches!(e, LanEvent::BreakScreen { session, control, .. } if *session == host_id && control.action == BreakScreenAction::CloseOverlay))
    });
    client.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| {
        client.session_id().is_some_and(|id| id != client_id)
            && host.session_id().is_some_and(|id| id != host_id)
    });
    assert!(host.send_break_screen(host_id, cmd.clone()).is_err());
    send_raw(wire::screen_frame(client_id, 2, cmd).unwrap()); // old receiver challenge
    host.send("STATE_SNAPSHOT", json!({"marker":2})).unwrap();
    until(|| {
        let mut marker = false;
        for event in client.drain() {
            match event {
                LanEvent::BreakScreen { .. } => panic!("an old lock was replayed"),
                LanEvent::Message { payload, .. } => marker |= payload["marker"] == 2,
                _ => {}
            }
        }
        marker
    });
    client.leave().unwrap();
    host.leave().unwrap();
}
