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
fn short_lived_single_use_code_and_lockout() {
    let mut invite = Invitation::new().unwrap();
    let valid = invite.code.clone();
    let wrong = if valid == "111111" {
        "222222"
    } else {
        "111111"
    };
    for _ in 0..5 {
        assert!(!invite.redeem(wrong));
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
fn pinned_wss_requires_approval_and_revocation_survives_and_rejects_saved_credentials() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let pin = host.status().fingerprint;
    let code = host.status().pair_code.unwrap();
    let wrong_pin = f.lan("wrong-pin");
    let altered = format!(
        "{}{}",
        if pin.starts_with('a') { "b" } else { "a" },
        &pin[1..]
    );
    wrong_pin
        .pair(
            "Wrong pin".into(),
            "127.0.0.1".into(),
            port,
            altered,
            code.clone(),
        )
        .unwrap();
    until(|| wrong_pin.status().error.is_some());
    assert!(wrong_pin.status().error.unwrap().contains("fingerprint"));
    assert!(host.status().pending.is_none());
    assert_eq!(host.status().pair_code.as_deref(), Some(code.as_str()));
    wrong_pin.leave().unwrap();

    let wrong_code = f.lan("wrong-code");
    wrong_code
        .pair(
            "Wrong code".into(),
            "127.0.0.1".into(),
            port,
            pin.clone(),
            if code == "000000" { "111111" } else { "000000" }.into(),
        )
        .unwrap();
    until(|| wrong_code.status().error.is_some());
    assert!(host.status().pending.is_none());
    wrong_code.leave().unwrap();

    let client = f.lan("client");
    client
        .pair("Work Mac".into(), "127.0.0.1".into(), port, pin, code)
        .unwrap();
    until(|| host.status().pending.is_some());
    until(|| client.status().connection == "pending");
    assert!(host.status().pair_code.is_none());
    assert!(host.send("STATE_SNAPSHOT", json!({})).is_err());
    assert!(client
        .send("ACTION_REQUEST", json!({"action":"pause"}))
        .is_err());
    let peer_id = host.status().pending.unwrap().device_id;
    assert!(host.approve(Uuid::new_v4().to_string(), true).is_err());
    host.approve(peer_id.clone(), true).unwrap();
    until(|| client.status().online && host.status().online);
    assert_eq!(client.status().group_id, host.status().group_id);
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
    assert_eq!(resumed.status().fingerprint, client.status().fingerprint);
    assert!(resumed.new_code().is_err());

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
fn rejection_and_voluntary_leave_release_the_host_slot() {
    let f = Fixture::new();
    let (host, port) = host_and_port(&f);
    let client = f.lan("client");
    let join = || {
        let status = host.status();
        client
            .pair(
                "Client".into(),
                "127.0.0.1".into(),
                port,
                status.fingerprint,
                status.pair_code.unwrap(),
            )
            .unwrap();
        until(|| host.status().pending.is_some());
    };
    join();
    host.approve(client.status().device_id, false).unwrap();
    until(|| client.status().error.is_some());
    assert!(host.status().peer.is_none());
    client.leave().unwrap();
    host.new_code().unwrap();
    join();
    host.approve(client.status().device_id, true).unwrap();
    until(|| client.status().online);
    // In-flight traffic must not pre-empt the leave request. The host must
    // persist removal before the connected client reports a successful exit.
    host.send("STATE_SNAPSHOT", json!({"revision":1})).unwrap();
    client.leave().unwrap();
    assert!(host.status().peer.is_none());
    assert!(f.lan("host").status().peer.is_none());
    assert!(host.new_code().is_ok());
    join();
    host.approve(client.status().device_id, true).unwrap();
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
    until(|| !f.0.join("client").join("lan").join(&account).exists());
    let restored = f.lan("client");
    assert_eq!(restored.status().role, "standalone");
    assert!(restored.status().peer.is_none());
    host.leave().unwrap();
}

#[test]
fn automatic_keychain_denial_preserves_trust_and_a_delayed_retry_cannot_restore_a_left_group() {
    let f = Fixture::new();
    let client = f.lan("client");
    let (dir, account) = {
        let mut s = client.0.lock().unwrap();
        let mut p = s.profile.clone();
        p.role = "client".into();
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
        Err("Keychain requires explicit authorization.".into())
    });
    assert!(denied.is_err());
    assert_eq!(client.status().error, denied.err());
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
            // Interleave the user's Leave command with the outstanding Keychain operation.
            client.leave()?;
            Ok(b"saved credential".to_vec())
        },
    );
    assert!(retry.is_err());
    assert_eq!(client.status().role, "standalone");
    assert!(f.lan("client").status().peer.is_none());
    assert!(!dir.join(account).exists());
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
    let st = host.status();
    client
        .pair(
            "Client".into(),
            "127.0.0.1".into(),
            port,
            st.fingerprint,
            st.pair_code.unwrap(),
        )
        .unwrap();
    until(|| host.status().pending.is_some());
    assert!(host.send_break_screen(Uuid::new_v4(), cmd.clone()).is_err());
    host.approve(client.status().device_id, true).unwrap();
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
