use super::*;
use serde_json::json;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("expanse-lan-test-{}", Uuid::new_v4()));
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
#[ignore = "requires a shared test directory and additional LAN devices"]
fn pair_across_operating_systems_and_resume() {
    let handoff = PathBuf::from(std::env::var_os("EXPANSE_LAN_TEST_DIR").unwrap());
    let client_count = cross_device_number("EXPANSE_LAN_TEST_CLIENT_COUNT");
    let fixture = Fixture::new();

    if let Ok(ip) = std::env::var("EXPANSE_LAN_TEST_HOST_IP") {
        let port = TcpListener::bind((ip.as_str(), 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let host = fixture.lan("host");
        host.host("LAN test host".into(), ip.clone(), port).unwrap();
        let mut paired = vec![None; client_count];
        for (index, original) in paired.iter_mut().enumerate() {
            if index != 0 {
                host.new_connection_key().unwrap();
            }
            let key = host.status().connection_key.unwrap();
            let invitation = cross_device_file(&handoff, "invitation", ".json", index + 1);
            let pending = invitation.with_extension("tmp");
            fs::write(&pending, serde_json::to_vec(&(&ip, key)).unwrap()).unwrap();
            fs::rename(pending, &invitation).unwrap();
            until_across_devices(|| {
                for event in host.drain() {
                    if let LanEvent::Message {
                        kind,
                        payload,
                        session,
                        ..
                    } = event
                    {
                        if kind == "ACTION_REQUEST"
                            && payload["phase"] == "paired"
                            && payload["slot"] == index + 1
                        {
                            *original = Some(session);
                        }
                    }
                }
                original.is_some()
            });
        }
        assert_eq!(
            host.status()
                .members
                .iter()
                .filter(|member| member.online)
                .count(),
            client_count
        );
        host.send("STATE_SNAPSHOT", json!({"phase": "paired"}))
            .unwrap();
        let mut resumed = vec![None; client_count];
        until_across_devices(|| {
            for event in host.drain() {
                if let LanEvent::Message {
                    kind,
                    payload,
                    session,
                    ..
                } = event
                {
                    if kind == "ACTION_REQUEST" && payload["phase"] == "resumed" {
                        let index = payload["slot"].as_u64().unwrap() as usize - 1;
                        resumed[index] = Some(session);
                    }
                }
            }
            resumed.iter().all(Option::is_some)
        });
        assert_ne!(resumed[0], paired[0]);
        assert_eq!(&resumed[1..], &paired[1..]);
        host.send("STATE_SNAPSHOT", json!({"phase": "resumed"}))
            .unwrap();
        until_across_devices(|| {
            (1..=client_count)
                .all(|index| cross_device_file(&handoff, "finished", "", index).is_file())
        });
        host.leave().unwrap();
    } else {
        let index = cross_device_number("EXPANSE_LAN_TEST_CLIENT_INDEX");
        assert!(index <= client_count);
        let invitation = cross_device_file(&handoff, "invitation", ".json", index);
        until_across_devices(|| invitation.is_file());
        let (ip, key): (String, String) =
            serde_json::from_slice(&fs::read(&invitation).unwrap()).unwrap();
        let client = fixture.lan("client");
        client
            .pair_named(ip, key, Some(format!("LAN test client {index}")))
            .unwrap();
        confirm_exchange(&client, "paired", index);
        let group = client.status().group_id;
        let resumed = if index == 1 {
            client.0.lock().unwrap().stop_worker();
            let restarted = fixture.lan("client");
            restarted.resume().unwrap();
            restarted
        } else {
            client
        };
        confirm_exchange(&resumed, "resumed", index);
        assert_eq!(resumed.status().group_id, group);
        resumed.leave().unwrap();
        fs::write(cross_device_file(&handoff, "finished", "", index), []).unwrap();
    }
}

fn cross_device_number(variable: &str) -> usize {
    let value = std::env::var(variable).map_or(1, |value| value.parse::<usize>().unwrap());
    assert!((1..MAX_DEVICES).contains(&value));
    value
}

fn cross_device_file(dir: &Path, name: &str, extension: &str, index: usize) -> PathBuf {
    if index == 1 {
        dir.join(format!("{name}{extension}"))
    } else {
        dir.join(format!("{name}-{index}{extension}"))
    }
}

fn until_across_devices(mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !check() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the other LAN test device"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn confirm_exchange(client: &Lan, phase: &str, slot: usize) {
    until_across_devices(|| client.status().online);
    client
        .send("ACTION_REQUEST", json!({"phase": phase, "slot": slot}))
        .unwrap();
    until_across_devices(|| {
        client.drain().iter().any(|event| {
            matches!(event, LanEvent::Message { kind, payload, .. }
            if kind == "STATE_SNAPSHOT" && payload["phase"] == phase)
        })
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

#[test]
fn recommended_address_uses_the_lan_when_a_virtual_adapter_comes_first() {
    let vm: IpAddr = "10.211.55.2".parse().unwrap();
    let wifi: IpAddr = "192.168.50.92".parse().unwrap();
    let interfaces = [(vm, "vnic0"), (wifi, "en0")];
    assert_eq!(prefer_interface(interfaces, Some(wifi), true), Some(wifi));
    assert_eq!(prefer_interface(interfaces, Some(vm), true), Some(wifi));
    assert_eq!(prefer_interface(interfaces, None, true), Some(wifi));
    assert_eq!(prefer_interface(interfaces, Some(vm), false), Some(vm));
    assert_eq!(prefer_interface([(vm, "vnic0")], None, true), Some(vm));
    assert_eq!(prefer_interface([], None, true), None);
}

fn different_hex(input: &str) -> String {
    let first = if input.starts_with('0') { '1' } else { '0' };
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
    assert!(host.status().members.is_empty());
    // No HELLO carrying the invitation ever reached this host over a mismatched pin.
    assert!(host.status().connection_key.as_deref() == Some(key.as_str()));
    assert_eq!(host.0.lock().unwrap().invitation.as_ref().unwrap().failures, 0);

    let wrong_key = f.lan("wrong-key");
    let altered = connection_key::encode(port, &fields.pin, &different_hex(&fields.invite)).unwrap();
    wrong_key.pair("127.0.0.1".into(), altered).unwrap();
    until(|| wrong_key.status().error.is_some());
    assert!(host.status().members.is_empty());
    assert_eq!(host.0.lock().unwrap().invitation.as_ref().unwrap().failures, 1);
    assert!(wrong_key.send("ACTION_REQUEST", json!({})).is_err());

    let client = f.lan("client");
    assert!(host.send("STATE_SNAPSHOT", json!({})).is_err());
    client.pair("127.0.0.1".into(), key).unwrap();
    until(|| client.status().online && host.status().online);
    assert!(host.status().connection_key.is_none());
    assert_eq!(client.status().group_id, host.status().group_id);
    let peer_id = client.status().device_id;
    assert_eq!(host.status().members[0].peer.device_id, peer_id);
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
    resumed.new_connection_key().unwrap();

    // Disconnect before revocation so this client must present its saved credential
    // after the host's trust entry is already gone.
    client.0.lock().unwrap().stop_worker();
    until(|| !resumed.status().online);
    resumed.revoke(&peer_id).unwrap();
    assert!(client.send("ACTION_REQUEST", json!({})).is_err());
    let disk = Lan::new(host_dir);
    assert!(disk.status().members.is_empty());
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
    assert!(host.status().members.is_empty());
    assert!(f.lan("host").status().members.is_empty());
    let replay = f.lan("replay");
    replay.pair("127.0.0.1".into(), key).unwrap();
    until(|| replay.status().error.is_some());
    assert!(!replay.status().online);
    assert!(host.status().members.is_empty());

    host.new_connection_key().unwrap();
    client.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| client.status().online);
    let account = client.0.lock().unwrap().profile.account.clone();
    host.send("STATE_SNAPSHOT", json!({"revision":2})).unwrap();
    host.revoke(&client.status().device_id).unwrap();
    until(|| client.status().role == "standalone" && client.status().error.is_some());
    assert!(client.status().group_id.is_empty());
    assert!(client
        .drain()
        .iter()
        .all(|e| !matches!(e, LanEvent::Message { .. })));
    until(|| !f.0.join("client").join("lan").join("credentials").join(&account).exists());
    let restored = f.lan("client");
    assert_eq!(restored.status().role, "standalone");
    assert!(restored.status().members.is_empty());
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
    assert_eq!(host.status().members[0].peer.device_id, winner.status().device_id);
    let token = {
        let s = winner.0.lock().unwrap();
        identity::load_secret(&s.dir, &s.profile.account, false).unwrap()
    };
    let disk: Value = serde_json::from_slice(&fs::read(f.0.join("host/lan/profile.json")).unwrap()).unwrap();
    assert_eq!(disk["members"][winner.status().device_id]["token_hash"], identity::fingerprint(&token));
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
    assert!(host.status().members.is_empty());
    assert!(f.lan("host").status().members.is_empty());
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
    assert!(host.status().members.is_empty());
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
    assert!(!client.status().members.is_empty());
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
    assert!(f.lan("client").status().members.is_empty());
    assert!(!dir.join("credentials").join(account).exists());
}

#[test]
fn video_activity_challenge_and_reply_use_the_authenticated_connection() {
    let fixture = Fixture::new();
    let (host, _) = host_and_port(&fixture);
    let client = fixture.lan("client");
    client.pair("127.0.0.1".into(), host.status().connection_key.unwrap()).unwrap();
    until(|| host.status().online && client.status().online);

    let host_session = host.session_id().unwrap();
    let client_session = client.session_id().unwrap();
    let id = Uuid::new_v4();
    let request = json!({"id": id, "enabled": true});
    let reply = json!({"request": id, "valid_ms": 2000});
    assert!(client.send("VIDEO_ACTIVITY_REQUEST", request.clone()).is_err());
    assert!(host.send("VIDEO_ACTIVITY_REPLY", reply.clone()).is_err());
    host.send_for_session(host_session, "VIDEO_ACTIVITY_REQUEST", request.clone()).unwrap();
    until(|| client.drain().into_iter().any(|event| match event {
        LanEvent::Message { session, kind, payload, .. } =>
            session == client_session && kind == "VIDEO_ACTIVITY_REQUEST" && payload == request,
        _ => false,
    }));
    client.send_for_session(client_session, "VIDEO_ACTIVITY_REPLY", reply.clone()).unwrap();
    until(|| host.drain().into_iter().any(|event| match event {
        LanEvent::Message { session, kind, payload, .. } =>
            session == host_session && kind == "VIDEO_ACTIVITY_REPLY" && payload == reply,
        _ => false,
    }));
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
                .sessions
                .values()
                .next()
                .is_some_and(|s| s.remote_screen_session.is_some())
        })
    });
    host.send_break_screen(host_id, cmd.clone()).unwrap();
    let send_raw = |frame: String| {
        host.0
            .lock()
            .unwrap()
            .sessions
            .values()
            .next()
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

fn member_session(host: &Lan, device: &Lan) -> Option<Uuid> {
    let device_id = device.status().device_id;
    host.status()
        .members
        .into_iter()
        .find(|member| member.peer.device_id == device_id)
        .and_then(|member| member.session)
}

fn join_named(host: &Lan, device: &Lan, name: &str) {
    if host.status().connection_key.is_none() {
        host.new_connection_key().unwrap();
    }
    device
        .pair_named(
            "127.0.0.1".into(),
            host.status().connection_key.unwrap(),
            Some(name.into()),
        )
        .unwrap();
    until(|| device.status().online && member_session(host, device).is_some());
}

#[test]
fn multiple_clients_share_broadcasts_with_independent_sessions_and_memberships() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let a = f.lan("a");
    let b = f.lan("b");
    let c = f.lan("c");
    for (client, name) in [(&a, "Laptop A"), (&b, "Windows B"), (&c, "Laptop C")] {
        join_named(&host, client, name);
        assert_eq!(client.status().group_id, host.status().group_id);
        let id = member_session(&host, client).unwrap();
        assert_eq!(host.session_peer(id), Some(client.status().device_id));
        assert_eq!(client.status().device_name, name);
    }
    let initial = [&a, &b, &c].map(|client| member_session(&host, client).unwrap());
    assert_eq!(host.status().members.len(), 3);
    let roster = serde_json::to_string(&host.status().members).unwrap();
    let decoded: Vec<MemberStatus> = serde_json::from_str(&roster).unwrap();
    assert!(decoded
        .iter()
        .all(|member| member.online && member.session.is_none()));
    assert!(initial.iter().all(|id| !roster.contains(&id.to_string())));

    host.send_for_session(initial[1], "ACTION_RESULT", json!({"only": "b"}))
        .unwrap();
    host.send("STATE_SNAPSHOT", json!({"shared": true}))
        .unwrap();
    for (index, client) in [&a, &b, &c].into_iter().enumerate() {
        let mut results = 0;
        until(|| {
            let mut got_snapshot = false;
            for event in client.drain() {
                if let LanEvent::Message { kind, payload, .. } = event {
                    match kind.as_str() {
                        "ACTION_RESULT" => {
                            assert_eq!(payload["only"], "b");
                            results += 1;
                        }
                        "STATE_SNAPSHOT" => {
                            assert_eq!(payload["shared"], true);
                            assert_eq!(payload["break_screen_session"], initial[index].to_string());
                            got_snapshot = true;
                        }
                        _ => {}
                    }
                }
            }
            got_snapshot
        });
        assert_eq!(results, if index == 1 { 1 } else { 0 });
        client
            .send("ACTION_REQUEST", json!({"client": index}))
            .unwrap();
    }
    let mut requests = [false; 3];
    until(|| {
        for event in host.drain() {
            if let LanEvent::Message {
                kind,
                payload,
                session,
                ..
            } = event
            {
                assert_eq!(kind, "ACTION_REQUEST");
                let index = payload["client"].as_u64().unwrap() as usize;
                assert_eq!(session, initial[index]);
                requests[index] = true;
            }
        }
        requests.iter().all(|received| *received)
    });

    b.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| b.status().online && member_session(&host, &b).is_some_and(|id| id != initial[1]));
    assert_eq!(member_session(&host, &a), Some(initial[0]));
    assert_eq!(member_session(&host, &c), Some(initial[2]));
    assert!(host
        .send_for_session(initial[1], "ACTION_RESULT", json!({}))
        .is_err());

    host.revoke(&b.status().device_id).unwrap();
    until(|| b.status().role == "standalone");
    assert_eq!(member_session(&host, &a), Some(initial[0]));
    assert_eq!(member_session(&host, &c), Some(initial[2]));
    assert_eq!(f.lan("host").status().members.len(), 2);
    c.leave().unwrap();
    assert_eq!(f.lan("host").status().members.len(), 1);
    assert_eq!(member_session(&host, &a), Some(initial[0]));

    host.leave().unwrap();
    until(|| a.status().role == "standalone");
}

#[test]
fn collaboration_capacity_counts_offline_devices_and_revoke_frees_a_slot() {
    let f = Fixture::new();
    let (host, _) = host_and_port(&f);
    let clients: Vec<_> = (1..MAX_DEVICES)
        .map(|i| {
            let name = format!("Client {i}");
            let client = f.lan(&name);
            join_named(&host, &client, &name);
            client
        })
        .collect();
    assert_eq!(host.status().members.len() + 1, MAX_DEVICES);
    host.send("STATE_SNAPSHOT", json!({"devices": MAX_DEVICES})).unwrap();
    for client in &clients {
        until(|| {
            client.drain().into_iter().any(|event| {
                matches!(event, LanEvent::Message { kind, payload, .. }
                    if kind == "STATE_SNAPSHOT" && payload["devices"] == MAX_DEVICES)
            })
        });
    }
    assert_eq!(
        host.new_connection_key(),
        Err("The collaboration group is full.".into())
    );

    let leaving = &clients[0];
    leaving.0.lock().unwrap().stop_worker();
    until(|| member_session(&host, leaving).is_none());
    assert_eq!(
        host.new_connection_key(),
        Err("The collaboration group is full.".into())
    );
    host.revoke(&leaving.status().device_id).unwrap();

    let replacement = f.lan("replacement");
    join_named(&host, &replacement, "Replacement");
    assert_eq!(host.status().members.len() + 1, MAX_DEVICES);
    assert!(host.status().members.iter().all(|member| member.online));

    host.leave().unwrap();
    until(|| {
        [&replacement]
            .into_iter()
            .chain(&clients[1..])
            .all(|client| client.status().role == "standalone")
    });
    leaving.leave().unwrap();
}

#[test]
fn upgrading_a_single_peer_host_keeps_existing_trust_and_allows_another_client() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let first = f.lan("first");
    join_named(&host, &first, "Original client");
    let first_id = first.status().device_id;
    let group = host.status().group_id;
    host.0.lock().unwrap().stop_worker();
    until(|| !first.status().online);

    let host_profile = f.0.join("host/lan/profile.json");
    let mut legacy: Value = serde_json::from_slice(&fs::read(&host_profile).unwrap()).unwrap();
    let first_record = legacy.as_object_mut().unwrap().remove("members").unwrap();
    let peer = &first_record[&first_id];
    legacy["peer"] = peer["peer"].clone();
    legacy["token_hash"] = peer["token_hash"].clone();
    fs::write(&host_profile, serde_json::to_vec(&legacy).unwrap()).unwrap();

    let upgraded = f.lan("host");
    assert_eq!(upgraded.status().members[0].peer.device_id, first_id);
    upgraded.resume().unwrap();
    first.reconnect("127.0.0.1".into(), port).unwrap();
    until(|| first.status().online && member_session(&upgraded, &first).is_some());
    assert_eq!(first.status().group_id, group);
    assert!(!first.status().needs_repair);

    let second = f.lan("second");
    join_named(&upgraded, &second, "New client");
    let persisted: Value = serde_json::from_slice(&fs::read(&host_profile).unwrap()).unwrap();
    assert_eq!(
        persisted["members"][&first_id]["token_hash"],
        legacy["token_hash"]
    );
    assert!(persisted.get("token_hash").is_none());
    assert!(persisted["peer"].is_null());

    upgraded.leave().unwrap();
    until(|| {
        [&first, &second]
            .iter()
            .all(|device| device.status().role == "standalone")
    });
}
