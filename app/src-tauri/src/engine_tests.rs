//! Unit tests for the break scheduler (included from engine.rs).

use super::*;

/// Settings with a 60 s work interval, 20 s breaks and a 10 s heads-up.
/// Everything that reads the local clock (office hours, planned breaks)
/// or adds noise (wellness reminders) is switched off.
fn test_settings() -> Settings {
    let mut s = Settings::default();
    s.work_mins = 1;
    s.break_secs = 20;
    s.prebreak_enabled = true;
    s.prebreak_secs = 10;
    s.wait_while_typing = false;
    s.skip_difficulty = "balanced".into();
    s.allow_end_early = true;
    s.long_enabled = false;
    s.idle_reset_mins = 2;
    s.office_hours.enabled = false;
    s.planned.clear();
    s.wellness.posture.enabled = false;
    s.wellness.blink.enabled = false;
    s.wellness.custom.clear();
    s
}

fn core(s: Settings) -> Core {
    Core::new(s, Stats::default())
}

/// Tick `n` times with the given idle time and no smart pause.
fn tick_n(c: &mut Core, n: u32, idle: u64) -> Vec<Effect> {
    let mut all = Vec::new();
    for _ in 0..n {
        all.extend(c.tick(idle, None));
    }
    all
}

fn count(fx: &[Effect], f: impl Fn(&Effect) -> bool) -> usize {
    fx.iter().filter(|e| f(e)).count()
}
fn starts(fx: &[Effect]) -> usize {
    count(fx, |e| matches!(e, Effect::StartBreak))
}
fn ends(fx: &[Effect]) -> usize {
    count(fx, |e| matches!(e, Effect::EndBreak { .. }))
}

#[cfg(target_os = "macos")]
#[test]
fn viewing_activity_does_not_look_like_typing_when_a_break_is_due() {
    let mut settings = test_settings();
    settings.wait_while_typing = true;
    let mut c = core(settings);
    tick_n(&mut c, 59, 3);
    let viewing = TickIdle { input: Some(900), effective: Some(0), natural: Some(0) };
    assert_eq!(starts(&c.tick_with_idle(viewing, None)), 1);
    assert_eq!(c.e.typing_wait, 0);
}

#[test]
fn a_wall_clock_jump_into_a_planned_break_window_does_not_start_it() {
    let mut core = planned_break_core();
    let ten = planned_wall_time(10, 0, 0);
    let jumped = planned_wall_time(12, 5, 0);
    assert_eq!(starts(&planned_tick(&mut core, 0, ten, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 1, jumped, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 2, jumped + 1, None)), 0);
}

#[test]
fn a_wall_clock_rollback_can_be_followed_by_one_genuine_planned_break() {
    let mut core = planned_break_core();
    let due = planned_wall_time(12, 0, 0);
    assert_eq!(starts(&planned_tick(&mut core, 0, due + 31 * 60, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 1, due + 5 * 60, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 2, due - 1, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 3, due, None)), 1);
    assert_eq!(core.e.brk.as_ref().unwrap().kind, "planned");
    assert_eq!(ends(&core.tick_group_at(Some(0), None, 63, 60, due + 60, Some(63))), 1);
    assert_eq!(starts(&planned_tick(&mut core, 64, due - 1, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 65, due, None)), 0);
}

#[test]
fn a_planned_break_already_due_can_catch_up_after_meeting_protection() {
    let mut core = planned_break_core();
    let due = planned_wall_time(12, 0, 0);
    assert_eq!(starts(&planned_tick(&mut core, 0, due - 1, None)), 0);
    assert_eq!(starts(&planned_tick(&mut core, 1, due, Some("meeting"))), 0);
    assert_eq!(starts(&planned_tick(&mut core, 2, due + 5 * 60, Some("meeting"))), 0);
    assert_eq!(starts(&planned_tick(&mut core, 3, due + 5 * 60 + 1, None)), 1);
    assert_eq!(core.e.brk.as_ref().unwrap().kind, "planned");
}

#[test]
fn a_planned_break_window_reached_while_asleep_is_not_a_clock_jump() {
    let mut core = planned_break_core();
    let before = planned_wall_time(11, 55, 0);
    let after = planned_wall_time(12, 5, 0);
    assert_eq!(starts(&planned_tick(&mut core, 0, before, None)), 0);
    let effects = core.tick_group_at(Some(0), None, 1, 1, after, Some(after - before));
    assert_eq!(starts(&effects), 1);
    assert_eq!(core.e.brk.as_ref().unwrap().kind, "planned");
}

#[test]
fn a_skipped_planned_break_window_survives_host_restart_and_offline_import() {
    let mut host = planned_break_core();
    let jumped = planned_wall_time(12, 5, 0);
    let _ = planned_tick(&mut host, 0, planned_wall_time(10, 0, 0), None);
    let _ = planned_tick(&mut host, 1, jumped, None);
    let mut restarted = planned_break_core();
    restarted.e = serde_json::from_value(serde_json::to_value(&host.e).unwrap()).unwrap();
    assert_eq!(starts(&planned_tick(&mut restarted, 0, jumped + 1, None)), 0);

    let due = planned_wall_time(12, 0, 0);
    let mut restarted_before_window = planned_break_core();
    restarted_before_window.e = serde_json::from_value(serde_json::to_value(&host.e).unwrap()).unwrap();
    assert_eq!(starts(&planned_tick(&mut restarted_before_window, 0, due - 1, None)), 0);
    assert_eq!(starts(&planned_tick(&mut restarted_before_window, 1, due, None)), 1);

    let cadence: OfflineCadence = serde_json::from_value(serde_json::to_value(host.offline_cadence()).unwrap()).unwrap();
    let mut offline = core(host.settings.clone());
    offline.resume_offline(Some(&cadence), &host.snapshot(), jumped * 1000, Duration::ZERO);
    assert!(offline.due_planned(jumped + 1).is_none());
    assert_eq!(starts(&planned_tick(&mut planned_break_core(), 0, jumped + 1, None)), 1);
}

#[test]
fn a_planned_break_can_start_after_an_offline_recross_of_a_skipped_window() {
    let mut host = planned_break_core();
    let due = planned_wall_time(12, 0, 0);
    let jumped = due + 5 * 60;
    let _ = planned_tick(&mut host, 0, planned_wall_time(10, 0, 0), None);
    let _ = planned_tick(&mut host, 1, jumped, None);
    let mut offline = core(host.settings.clone());
    offline.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), jumped * 1_000, Duration::ZERO);
    assert_eq!(offline.e.planned_clock_skips.len(), 1);
    let active = || TickIdle::from_input(Some(0));
    assert_eq!(starts(&offline.tick_inner(active(), None, jumped + 1, None, 1, None)), 0);
    assert_eq!(starts(&offline.tick_inner(active(), None, due - 1, None, 1, None)), 0);
    assert!(offline.e.planned_clock_skips.is_empty());
    assert_eq!(starts(&offline.tick_inner(active(), None, due, None, 1, None)), 1);
    assert_eq!(offline.e.brk.as_ref().unwrap().kind, "planned");
}

fn planned_tick(core: &mut Core, tick: i64, wall: i64, protection: Option<&str>) -> Vec<Effect> {
    core.tick_group_at(Some(0), protection.map(str::to_owned), tick, 1, wall, Some(tick))
}

fn planned_break_core() -> Core {
    let mut settings = test_settings();
    settings.work_mins = 120;
    settings.smart.cooldown_secs = 0;
    settings.planned = vec![crate::settings::PlannedBreak {
        enabled: true,
        time: "12:00".into(),
        duration_mins: 1,
        days: vec![true; 7],
        ..Default::default()
    }];
    let mut core = core(settings);
    core.group_zone = Some("UTC".into());
    core
}

fn planned_wall_time(hour: i64, minute: i64, second: i64) -> i64 {
    let midnight = chrono::DateTime::parse_from_rfc3339("2026-12-04T00:00:00Z").unwrap();
    midnight.timestamp() + hour * 3600 + minute * 60 + second
}
fn shows(fx: &[Effect]) -> usize {
    count(fx, |e| matches!(e, Effect::ShowPrebreak))
}
fn hides(fx: &[Effect]) -> usize {
    count(fx, |e| matches!(e, Effect::HidePrebreak))
}
fn taken(c: &mut Core) -> u32 {
    c.stats.today().breaks_taken
}

/// Work until a break starts, returning its kind.
fn work_until_break(c: &mut Core) -> String {
    for _ in 0..10_000 {
        if starts(&c.tick(0, None)) > 0 {
            return c.e.brk.as_ref().unwrap().kind.clone();
        }
    }
    panic!("no break started");
}

#[test]
fn offline_takeover_preserves_both_schedules_and_local_statistics() {
    let mut settings = test_settings();
    settings.long_enabled = true;
    settings.long_every = 3;
    let mut host = core(settings.clone());
    host.e.work_secs = 28;
    host.e.group_work_mins = Some(1);
    host.e.short_count = 2;
    host.e.snooze_secs = 30;
    host.e.prebreak_shown = true;
    host.e.focus = Some(FocusSession { cycle: 2, work_elapsed: 80, work_mins: Some(2), ..FocusSession::default() });
    host.e.reminder_elapsed.insert("drink".into(), 37);
    host.e.planned_fired.insert(format!("lunch@{}", host.date_key(now_epoch())));
    let cadence = serde_json::from_value::<OfflineCadence>(serde_json::to_value(host.offline_cadence()).unwrap()).unwrap();
    let mut client = core(settings);
    client.stats.today().breaks_taken = 5;
    client.resume_offline(Some(&cadence), &host.snapshot(), 0, Duration::from_secs(7));

    assert_eq!(client.e.work_secs, 28);
    assert_eq!(client.interval_secs(), 90);
    assert_eq!(client.e.short_count, 2);
    assert!(client.e.prebreak_shown);
    assert_eq!(client.snapshot().focus, host.snapshot().focus);
    assert_eq!(client.e.planned_fired, host.e.planned_fired);
    assert_eq!(client.e.reminder_elapsed, host.e.reminder_elapsed);
    assert_eq!(taken(&mut client), 5);
    assert_eq!(client.stats.today().screen_secs, 0);
    let effects = client.tick(0, None);
    assert_eq!(starts(&effects), 0);
    assert_eq!(client.e.work_secs, 29);
    assert_eq!(client.stats.today().screen_secs, 1);
}

#[test]
fn offline_work_duration_edits_wait_for_the_following_cycle() {
    let mut host = core(test_settings());
    host.tick_group(Some(0), None, 100, 1);
    let mut offline = core(host.settings.clone());
    offline.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::ZERO);
    offline.skip_next();
    tick_n(&mut offline, 7, 0);

    offline.settings.work_mins = 2;
    assert_eq!(offline.snapshot().next_break_in, 53);
    let checkpoint = serde_json::to_vec(&offline.offline_cadence()).unwrap();
    let cadence = serde_json::from_slice(&checkpoint).unwrap();
    let mut reopened = core(offline.settings.clone());
    reopened.restore_offline_checkpoint(&cadence, &offline.snapshot(), 0, Duration::ZERO, false);
    assert_eq!(reopened.snapshot().next_break_in, 53);
    reopened.tick(0, None);
    assert_eq!(reopened.snapshot().next_break_in, 52);

    reopened.skip_next();
    reopened.tick(0, None);
    assert_eq!(reopened.snapshot().next_break_in, 119);
    reopened.settings.work_mins = 3;
    let mut shared = reopened.rejoin_as_host("UTC".into(), 200, Stats::default());
    shared.tick_group(Some(0), None, 201, 1);
    assert_eq!(shared.snapshot().next_break_in, 118);
    shared.skip_next();
    shared.tick_group(Some(0), None, 202, 1);
    assert_eq!(shared.snapshot().next_break_in, 179);
}

#[test]
fn offline_cycle_seeded_from_local_progress_keeps_its_duration() {
    let mut previous = core(test_settings());
    tick_n(&mut previous, 7, 0);
    previous.settings.work_mins = 2;
    assert_eq!(previous.snapshot().next_break_in, 113);

    let mut offline = core(previous.settings.clone());
    offline.resume_offline(Some(&previous.offline_cadence()), &previous.snapshot(), 0, Duration::ZERO);
    offline.settings.work_mins = 3;
    assert_eq!(offline.snapshot().next_break_in, 113);
    offline.skip_next();
    offline.tick(0, None);
    assert_eq!(offline.snapshot().next_break_in, 179);
}

#[test]
fn offline_inherited_break_uses_original_deadline_without_a_local_completion() {
    let settings = test_settings();
    let mut host = core(settings.clone());
    host.start_scheduled_break(&mut Vec::new());
    host.e.brk.as_mut().unwrap().elapsed_secs = 11;
    let mut client = core(settings);
    client.stats.today().breaks_taken = 5;
    client.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::from_millis(6500));

    assert!(client.offline_break_is_inherited());
    assert_eq!(client.e.brk.as_ref().unwrap().remaining(), 3);
    assert_eq!(starts(&client.tick(0, None)), 0);
    client.inherited_break_deadline = Some(Instant::now() - Duration::from_secs(1));
    let effects = client.tick(0, None);
    assert!(matches!(effects.as_slice(), [Effect::EndBreak { delay_ms: 0 }]));
    assert_eq!(taken(&mut client), 5);
    assert_eq!(client.stats.today().breaks_skipped, 0);
    assert_eq!(client.stats.today().rest_secs, 0);
    assert_eq!(client.e.short_count, 1);
    assert_eq!(client.snapshot().phase, "working");
    assert_eq!(client.snapshot().next_break_in, 60);
}

#[test]
fn offline_takeover_uses_remaining_pause_instead_of_the_hosts_wall_clock() {
    let settings = test_settings();
    let mut host = core(settings.clone());
    host.group_now = Some(100);
    host.e.pause = Some(Some(143));
    let mut client = core(settings.clone());
    client.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::from_secs(7));
    assert!((35..=36).contains(&(client.e.pause.flatten().unwrap() - now_epoch())));

    let mut old_host_view = host.snapshot();
    old_host_view.paused_until = Some(1_740_000_043);
    let mut old_host_client = core(settings);
    old_host_client.resume_offline(None, &old_host_view, 1_740_000_000_000, Duration::from_secs(7));
    assert!((35..=36).contains(&(old_host_client.e.pause.flatten().unwrap() - now_epoch())));
}

#[test]
fn host_rejoin_keeps_offline_progress_with_only_shared_stats() {
    let mut offline = core(test_settings());
    offline.e.work_secs = 34;
    offline.e.short_count = 2;
    offline.e.snooze_secs = 60;
    offline.e.pause = Some(Some(now_epoch() + 25));
    offline.e.focus = Some(FocusSession { cycle: 1, work_elapsed: 18, ..FocusSession::default() });
    offline.stats.today().screen_secs = 10;
    let mut shared = Stats::default();
    shared.today().screen_secs = 80;
    let mut group = offline.rejoin_as_host("UTC".into(), 100, shared);

    assert_eq!(group.e.work_secs, 34);
    assert_eq!(group.e.short_count, 2);
    assert_eq!(group.e.snooze_secs, 60);
    assert_eq!(group.snapshot().focus, offline.snapshot().focus);
    assert!((124..=125).contains(&group.e.pause.flatten().unwrap()));
    assert_eq!(group.stats.today().screen_secs, 80);
    assert_eq!(offline.stats.today().screen_secs, 10);
}

#[test]
fn offline_takeover_preserves_the_wait_already_spent_under_local_protection() {
    let mut settings = test_settings();
    settings.prebreak_enabled = false;
    settings.smart.max_hold_mins = 1;
    let mut host = core(settings.clone());
    host.e.work_secs = 60;
    host.e.held_secs = 59;
    let mut client = core(settings);
    client.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::from_secs(7));
    let effects = client.tick(0, Some("in a call".into()));
    assert_eq!(starts(&effects), 1);
}

#[test]
fn offline_checkpoint_keeps_the_shared_calendar_and_does_not_replay_a_local_break() {
    let settings = test_settings();
    let mut host = core(settings.clone());
    host.group_zone = Some("America/New_York".into());
    let key = format!("lunch@{}", host.date_key(now_epoch()));
    host.e.planned_fired.insert(key.clone());
    let mut client = core(settings.clone());
    client.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::from_secs(7));
    client.e.work_secs = 20;
    let _ = client.take_break_now(Some(5));
    let checkpoint = client.offline_cadence();
    assert_eq!(checkpoint.time_zone.as_deref(), Some("America/New_York"));
    assert!(checkpoint.planned_fired.contains(&key));

    let mut reopened = core(settings);
    reopened.restore_offline_checkpoint(&checkpoint, &client.snapshot(), 0, Duration::ZERO, false);
    assert!(reopened.e.brk.is_none());
    assert_eq!(reopened.e.work_secs, 0);
    assert_eq!(taken(&mut reopened), 0);
    assert!(reopened.offline_cadence().planned_fired.contains(&key));
}

#[test]
fn break_starts_after_work_mins() {
    let mut c = core(test_settings());
    assert_eq!(starts(&tick_n(&mut c, 59, 0)), 0);
    assert!(c.e.brk.is_none());
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(starts(&fx), 1);
    let b = c.e.brk.as_ref().unwrap();
    assert_eq!(b.kind, "short");
    assert_eq!(b.total_secs, 20);
    assert_eq!(c.snapshot().phase, "break");
}

#[test]
fn prebreak_fires_lead_secs_before_break() {
    let mut c = core(test_settings());
    assert_eq!(shows(&tick_n(&mut c, 49, 0)), 0);
    // work_secs 50 = 60 - prebreak_secs
    assert_eq!(shows(&tick_n(&mut c, 1, 0)), 1);
    // only once
    let fx = tick_n(&mut c, 9, 0);
    assert_eq!(shows(&fx), 0);
    assert_eq!(starts(&fx), 0);
    // starting the break hides the heads-up
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(starts(&fx), 1);
    assert_eq!(hides(&fx), 1);
}

#[test]
fn heads_up_extensions_keep_work_and_reminders_and_warn_again_at_the_deadline() {
    for (minutes, left) in [(1, 115), (5, 355), (15, 955)] {
        for focus in [false, true] {
            let mut settings = wellness_settings();
            settings.prebreak_secs = 60;
            let mut c = core(settings);
            if focus {
                c.start_focus_for(Some(50));
            }
            assert_eq!(shows(&tick_n(&mut c, 2945, 0)), 1);
            let before = c.snapshot();
            let health = c.e.reminder_elapsed.clone();
            assert_eq!(before.next_break_in, 55);
            assert_eq!(hides(&crate::timer_action_on(&mut c, "extend_break_countdown", Some(minutes))), 1);
            let after = c.snapshot();
            assert_eq!(after.next_break_in, left);
            assert_eq!(after.next_break_kind, before.next_break_kind);
            assert_eq!(after.work_secs, before.work_secs);
            assert_eq!(c.e.reminder_elapsed, health);
            let fx = tick_n(&mut c, left as u32 - 61, 0);
            assert_eq!((shows(&fx), starts(&fx)), (0, 0));
            assert_eq!(shows(&c.tick(0, None)), 1);
            assert_eq!(c.snapshot().next_break_in, 60);
            assert_eq!(starts(&tick_n(&mut c, 59, 0)), 0);
            assert_eq!(starts(&c.tick(0, None)), 1);
            assert_eq!(c.e.brk.as_ref().unwrap().kind, if focus { "focus" } else { "short" });
        }
    }
}

#[test]
fn heads_up_inside_a_long_warning_stays_until_an_extension_crosses_its_lead() {
    let mut settings = wellness_settings();
    settings.prebreak_secs = 120;
    let mut c = core(settings);
    assert_eq!(shows(&tick_n(&mut c, 2940, 0)), 1);
    assert_eq!(hides(&c.extend_break_countdown(1)), 0);
    assert_eq!(c.snapshot().next_break_in, 120);
    assert_eq!(shows(&c.tick(0, None)), 0);
    assert_eq!(hides(&c.extend_break_countdown(5)), 1);
    assert_eq!(c.snapshot().next_break_in, 419);
    assert_eq!(shows(&tick_n(&mut c, 299, 0)), 1);
}

#[test]
fn prebreak_can_be_disabled() {
    let mut s = test_settings();
    s.prebreak_enabled = false;
    let mut c = core(s);
    assert_eq!(shows(&tick_n(&mut c, 60, 0)), 0);
}

#[test]
fn break_runs_down_and_ends() {
    let mut c = core(test_settings());
    tick_n(&mut c, 60, 0);
    assert!(c.e.brk.is_some());
    let fx = tick_n(&mut c, 19, 0);
    assert_eq!(ends(&fx), 0);
    assert_eq!(c.e.brk.as_ref().unwrap().remaining(), 1);
    assert_eq!(taken(&mut c), 0);
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(ends(&fx), 1);
    assert!(c.e.brk.is_none());
    assert_eq!(taken(&mut c), 1);
    assert_eq!(c.stats.today().breaks_skipped, 0);
    // countdown restarts
    assert_eq!(c.e.work_secs, 0);
    assert_eq!(c.e.short_count, 1);
    assert_eq!(c.snapshot().phase, "working");
}

#[test]
fn breaks_keep_running_while_idle() {
    let mut c = core(test_settings());
    tick_n(&mut c, 60, 0);
    let fx = tick_n(&mut c, 20, 500);
    assert_eq!(ends(&fx), 1);
    assert_eq!(taken(&mut c), 1);
}

#[test]
fn idle_between_away_and_reset_pauses_counting() {
    let mut c = core(test_settings());
    tick_n(&mut c, 30, 0);
    assert_eq!(c.e.work_secs, 30);
    tick_n(&mut c, 20, 60);
    assert_eq!(c.e.work_secs, 30);
    assert!(c.e.away);
    assert_eq!(c.snapshot().phase, "away");
    assert_eq!(c.stats.today().natural_breaks, 0);
    // coming back resumes where we left off
    tick_n(&mut c, 1, 0);
    assert_eq!(c.e.work_secs, 31);
    assert!(!c.e.away);
}

#[test]
fn idle_past_reset_threshold_counts_a_natural_break() {
    let mut c = core(test_settings());
    tick_n(&mut c, 30, 0);
    let fx = tick_n(&mut c, 1, 120); // idle_reset_mins = 2
    assert_eq!(c.e.work_secs, 0);
    assert_eq!(c.stats.today().natural_breaks, 1);
    assert!(count(&fx, |e| matches!(e, Effect::SaveStats)) >= 1);
    // staying away doesn't count it again
    tick_n(&mut c, 10, 200);
    assert_eq!(c.stats.today().natural_breaks, 1);
    // a new stretch of work can earn another one
    tick_n(&mut c, 5, 0);
    tick_n(&mut c, 1, 150);
    assert_eq!(c.stats.today().natural_breaks, 2);
}

#[test]
fn no_natural_break_if_nothing_was_worked() {
    let mut c = core(test_settings());
    tick_n(&mut c, 5, 300);
    assert_eq!(c.stats.today().natural_breaks, 0);
}

#[test]
fn idle_reset_clears_snooze() {
    let mut c = core(test_settings());
    tick_n(&mut c, 10, 0);
    c.snooze(5);
    assert!(c.e.snooze_secs > 0);
    tick_n(&mut c, 1, 600);
    assert_eq!(c.e.snooze_secs, 0);
    assert_eq!(c.interval_secs(), 60);
}

fn start_break_with_difficulty(d: &str) -> Core {
    let mut s = test_settings();
    s.skip_difficulty = d.into();
    let mut c = core(s);
    tick_n(&mut c, 60, 0);
    assert!(c.e.brk.is_some());
    c
}

#[test]
fn casual_can_skip_immediately() {
    let mut c = start_break_with_difficulty("casual");
    let sn = c.snapshot();
    assert!(sn.can_skip);
    assert_eq!(sn.skip_in, 0);
    let fx = c.skip_or_end_break();
    assert_eq!(ends(&fx), 1);
    assert!(c.e.brk.is_none());
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(taken(&mut c), 0);
}

#[test]
fn balanced_can_skip_only_after_delay() {
    let mut c = start_break_with_difficulty("balanced");
    let sn = c.snapshot();
    assert!(!sn.can_skip);
    assert_eq!(sn.skip_in, BALANCED_SKIP_DELAY);
    assert!(c.skip_or_end_break().is_empty());
    assert!(c.e.brk.is_some());

    tick_n(&mut c, BALANCED_SKIP_DELAY as u32 - 1, 0);
    assert!(!c.snapshot().can_skip);
    assert!(c.skip_or_end_break().is_empty());

    tick_n(&mut c, 1, 0);
    let sn = c.snapshot();
    assert!(sn.can_skip);
    assert_eq!(sn.skip_in, 0);
    assert_eq!(ends(&c.skip_or_end_break()), 1);
    assert_eq!(c.stats.today().breaks_skipped, 1);
}

#[test]
fn firm_needs_the_hold_on_the_break_screen() {
    let mut c = start_break_with_difficulty("firm");
    let sn = c.snapshot();
    assert!(sn.can_skip);
    assert_eq!(sn.skip_in, 0);
    // Esc / tray / shortcut (a plain skip) do nothing while the break screen is up...
    assert!(c.skip_or_end_break().is_empty());
    assert!(c.skip_next().is_empty());
    assert!(c.e.brk.is_some());
    // ...only the held Skip button ends it, and it counts as skipped.
    assert_eq!(ends(&c.skip_held()), 1);
    assert!(c.e.brk.is_none());
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(taken(&mut c), 0);
}

#[test]
fn firm_tray_skip_works_without_a_clickable_break_screen() {
    for style in ["gentle", "notify"] {
        let mut s = test_settings();
        s.skip_difficulty = "firm".into();
        s.break_style = style.into();
        let mut c = core(s);
        tick_n(&mut c, 60, 0);
        assert!(c.e.brk.is_some());
        assert_eq!(ends(&c.skip_or_end_break()), 1, "{style}");
    }
}

#[test]
fn firm_still_allows_skip_next_and_snooze_before_a_break() {
    let mut s = test_settings();
    s.skip_difficulty = "firm".into();
    let mut c = core(s);
    tick_n(&mut c, 10, 0);
    assert!(!c.skip_next().is_empty());
    assert_eq!(c.e.work_secs, 0);
}

#[test]
fn hold_cannot_bypass_hardcore() {
    let mut c = start_break_with_difficulty("hardcore");
    assert!(c.skip_held().is_empty());
    assert!(c.e.brk.is_some());
}

#[test]
fn hardcore_cannot_skip() {
    let mut c = start_break_with_difficulty("hardcore");
    assert!(!c.snapshot().can_skip);
    tick_n(&mut c, 10, 0);
    assert!(!c.snapshot().can_skip);
    assert!(c.skip_or_end_break().is_empty());
    assert!(c.e.brk.is_some());
}

#[test]
fn hardcore_refuses_skip_next_and_snooze() {
    let mut s = test_settings();
    s.skip_difficulty = "hardcore".into();
    let mut c = core(s);
    tick_n(&mut c, 10, 0);
    assert!(c.skip_next().is_empty());
    assert!(c.snooze(5).is_empty());
    assert_eq!(c.e.snooze_secs, 0);
    assert_eq!(c.e.work_secs, 10);
}

#[test]
fn end_early_unlocks_at_seventy_percent() {
    // 20 s break -> 14 s
    let mut c = start_break_with_difficulty("hardcore");
    tick_n(&mut c, 13, 0);
    assert!(!c.snapshot().can_end);
    tick_n(&mut c, 1, 0);
    let sn = c.snapshot();
    assert!(sn.can_end);
    assert!(!sn.can_skip);
    let fx = c.skip_or_end_break();
    assert_eq!(ends(&fx), 1);
    // ending a mostly-done break counts as taken
    assert_eq!(taken(&mut c), 1);
    assert_eq!(c.stats.today().breaks_skipped, 0);
}

#[test]
fn end_early_respects_setting() {
    let mut s = test_settings();
    s.allow_end_early = false;
    s.skip_difficulty = "hardcore".into();
    let mut c = core(s);
    tick_n(&mut c, 60, 0);
    tick_n(&mut c, 18, 0);
    assert!(!c.snapshot().can_end);
    assert!(c.skip_or_end_break().is_empty());
}

#[test]
fn custom_break_can_always_end_but_counts_as_skipped_when_early() {
    let mut c = core(test_settings());
    let fx = c.take_break_now(Some(2));
    assert_eq!(starts(&fx), 1);
    let b = c.e.brk.as_ref().unwrap();
    assert_eq!(b.kind, "custom");
    assert_eq!(b.total_secs, 120);
    assert!(c.snapshot().can_end);
    assert_eq!(ends(&c.skip_or_end_break()), 1);
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(taken(&mut c), 0);
}

#[test]
fn long_break_after_long_every_short_breaks() {
    let mut s = test_settings();
    s.long_enabled = true;
    s.long_every = 2;
    s.long_mins = 1;
    s.break_secs = 5;
    let mut c = core(s);
    for _ in 0..2 {
        assert!(!c.snapshot().next_is_long);
        assert_eq!(work_until_break(&mut c), "short");
        tick_n(&mut c, 5, 0);
        assert!(c.e.brk.is_none());
    }
    assert!(c.snapshot().next_is_long);
    assert_eq!(work_until_break(&mut c), "long");
    assert_eq!(c.e.brk.as_ref().unwrap().total_secs, 60);
    tick_n(&mut c, 60, 0);
    assert!(c.e.brk.is_none());
    assert_eq!(c.e.short_count, 0);
    assert_eq!(taken(&mut c), 3);
    // and the cycle starts over
    assert_eq!(work_until_break(&mut c), "short");
}

#[test]
fn skipping_an_upcoming_long_break_restarts_the_short_break_cycle() {
    let mut s = test_settings();
    s.long_enabled = true;
    s.long_every = 2;
    let mut c = core(s);
    c.skip_next();
    c.skip_next();
    assert!(c.snapshot().next_is_long);
    tick_n(&mut c, 55, 0);
    let fx = c.skip_next();
    assert_eq!(hides(&fx), 1);
    assert_eq!(starts(&fx), 0);
    assert_eq!(notices(&fx), 0);
    assert_eq!(c.stats.today().breaks_skipped, 3);
    assert!(!c.snapshot().next_is_long);
    assert_eq!(c.snapshot().next_break_in, 60);
    for kind in ["short", "short", "long"] {
        assert_eq!(work_until_break(&mut c), kind);
        let duration = c.e.brk.as_ref().unwrap().total_secs;
        assert_eq!(ends(&tick_n(&mut c, duration as u32, 0)), 1);
    }
}

#[test]
fn no_long_breaks_when_disabled() {
    let mut s = test_settings();
    s.long_every = 1;
    s.break_secs = 5;
    let mut c = core(s);
    for _ in 0..4 {
        assert_eq!(work_until_break(&mut c), "short");
        tick_n(&mut c, 5, 0);
    }
}

#[test]
fn snooze_pushes_next_break_five_minutes_from_now() {
    let mut c = core(test_settings());
    tick_n(&mut c, 30, 0);
    c.snooze(5);
    assert_eq!(c.snapshot().next_break_in, 300);
    assert_eq!(starts(&tick_n(&mut c, 299, 0)), 0);
    assert!(c.e.brk.is_none());
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
}

#[test]
fn early_cli_snooze_keeps_the_scheduled_warning() {
    let mut settings = test_settings();
    settings.work_mins = 3;
    settings.prebreak_secs = 60;
    let mut c = core(settings);
    tick_n(&mut c, 60, 0);
    c.snooze(1);
    assert_eq!(c.snapshot().next_break_in, 120);
    assert_eq!(shows(&tick_n(&mut c, 60, 0)), 1);
}

#[test]
fn snooze_hides_heads_up_and_resets_after_the_break() {
    let mut c = core(test_settings());
    let fx = tick_n(&mut c, 55, 0);
    assert_eq!(shows(&fx), 1);
    let fx = c.snooze(5);
    assert_eq!(hides(&fx), 1);
    assert!(!c.e.prebreak_shown);
    // a fresh heads-up is shown before the snoozed break
    let fx = tick_n(&mut c, 300 - 5, 0);
    assert_eq!(shows(&fx), 1);
    assert_eq!(starts(&fx), 0);
    tick_n(&mut c, 5, 0);
    assert!(c.e.brk.is_some());
    tick_n(&mut c, 20, 0);
    assert_eq!(c.e.snooze_secs, 0);
    assert_eq!(c.snapshot().next_break_in, 60);
}

#[test]
fn skip_next_resets_countdown() {
    let mut c = core(test_settings());
    tick_n(&mut c, 55, 0);
    let fx = c.skip_next();
    assert_eq!(hides(&fx), 1);
    assert_eq!(c.e.work_secs, 0);
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(starts(&tick_n(&mut c, 59, 0)), 0);
}

#[test]
fn wait_while_typing_delays_the_break() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    let mut c = core(s);
    // typing continuously: held for up to MAX_TYPING_WAIT extra ticks
    assert_eq!(starts(&tick_n(&mut c, 60 + MAX_TYPING_WAIT - 1, 0)), 0);
    assert!(c.e.brk.is_none());
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
}

#[test]
fn rescheduled_break_gets_its_own_typing_wait() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    for action in ["snooze", "skip", "reset", "away", "focus"] {
        let mut c = core(s.clone());
        tick_n(&mut c, 60 + MAX_TYPING_WAIT - 1, 0);
        assert!(c.snapshot().holding);
        match action {
            "snooze" => { c.snooze(1); }
            "skip" => { c.skip_next(); }
            "reset" => { c.reset_timer(); }
            "away" => { c.tick(120, None); }
            "focus" => c.start_focus_for(Some(1)),
            _ => unreachable!(),
        }
        let fx = tick_n(&mut c, 60 + MAX_TYPING_WAIT - 1, 0);
        assert_eq!(starts(&fx), 0, "{action}");
        assert!(c.snapshot().holding, "{action}");
        assert_eq!(starts(&c.tick(0, None)), 1, "{action}");
    }
}

#[test]
fn typing_wait_follows_the_selected_break_when_focus_changes() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    s.work_mins = 2;
    let mut c = core(s);
    c.start_focus_for(Some(1));
    tick_n(&mut c, 60 + MAX_TYPING_WAIT - 1, 0);
    assert!(c.snapshot().holding);
    c.stop_focus();
    assert_eq!(starts(&tick_n(&mut c, 60, 0)), 0);
    assert!(c.snapshot().holding);
    // Starting a distant focus session leaves this same eye break due.
    c.start_focus_for(Some(25));
    assert_eq!(starts(&c.tick(0, None)), 1);
    assert_eq!(c.e.brk.unwrap().kind, "short");
}

#[test]
fn pausing_an_already_due_break_preserves_its_typing_wait() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    let mut c = core(s);
    tick_n(&mut c, 60 + MAX_TYPING_WAIT - 1, 0);
    c.pause(None);
    assert_eq!(starts(&tick_n(&mut c, 90, 0)), 0);
    c.resume();
    assert_eq!(starts(&c.tick(0, None)), 1);
}

#[test]
fn wait_while_typing_starts_once_typing_stops() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    let mut c = core(s);
    assert_eq!(starts(&tick_n(&mut c, 63, 0)), 0);
    // two seconds without input is enough
    assert_eq!(starts(&tick_n(&mut c, 1, 2)), 1);
}

#[test]
fn without_wait_while_typing_break_starts_on_time() {
    let mut c = core(test_settings());
    assert_eq!(starts(&tick_n(&mut c, 60, 0)), 1);
}

#[test]
fn smart_pause_holds_the_break() {
    let mut c = core(test_settings());
    let mut fx = Vec::new();
    for _ in 0..90 {
        fx.extend(c.tick(0, Some("In a meeting".into())));
    }
    assert_eq!(starts(&fx), 0);
    assert!(c.e.brk.is_none());
    let sn = c.snapshot();
    assert_eq!(sn.phase, "smart");
    assert_eq!(sn.reason.as_deref(), Some("In a meeting"));
    // the heads-up isn't shown while held
    assert_eq!(shows(&fx), 0);
}

#[test]
fn smart_pause_hides_an_already_visible_heads_up() {
    let mut c = core(test_settings());
    assert_eq!(shows(&tick_n(&mut c, 50, 0)), 1);
    let fx = c.tick(0, Some("Fullscreen app".into()));
    assert_eq!(hides(&fx), 1);
}

#[test]
fn smart_pause_waits_for_cooldown_after_reason_clears() {
    let mut s = test_settings();
    s.smart.cooldown_secs = 60;
    let mut c = core(s);
    tick_n(&mut c, 59, 0);
    // the break is due, but a meeting is on
    assert_eq!(starts(&c.tick(0, Some("In a meeting".into()))), 0);
    let now = now_epoch();
    assert!(c.e.smart_hold_until >= now + 59 && c.e.smart_hold_until <= now + 61);

    // reason gone, cooldown still running: keep holding
    let fx = tick_n(&mut c, 5, 0);
    assert_eq!(starts(&fx), 0);
    assert_eq!(c.snapshot().phase, "smart");

    // cooldown elapsed: the break goes ahead on the next tick
    c.e.smart_hold_until = now_epoch() - 1;
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(starts(&fx), 1);
    assert!(c.e.smart_reason.is_none());
}

#[test]
fn held_break_label_says_what_holds_it_and_when_it_starts() {
    let mut s = test_settings();
    s.language = "en".into();
    s.smart.cooldown_secs = 60;
    s.smart.max_hold_mins = 60;
    let mut c = core(s);
    // not due yet: the plain hold label
    c.tick(0, Some("you're in a call (Discord)".into()));
    assert_eq!(c.snapshot().label, "Holding breaks — you're in a call (Discord)");
    tick_n(&mut c, 58, 0);
    // due and held
    c.tick(0, Some("you're in a call (Discord)".into()));
    let l = c.snapshot().label;
    assert!(l.starts_with("Break due — waiting while you're in a call (Discord)."), "{l}");
    assert!(l.contains("It starts 1 minute after that."), "{l}");
    assert!(l.contains("At the latest in 60 minutes."), "{l}");
    // the call ended: only the cool-down is left
    c.tick(0, None);
    let l = c.snapshot().label;
    assert!(l.starts_with("Break in ") && l.ends_with("the hold is over"), "{l}");
}

#[test]
fn held_break_label_without_cooldown_or_limit() {
    let mut s = test_settings();
    s.language = "en".into();
    s.smart.cooldown_secs = 0;
    s.smart.max_hold_mins = 0;
    let mut c = core(s);
    tick_n(&mut c, 59, 0);
    c.tick(0, Some("Steam is open".into()));
    assert_eq!(c.snapshot().label, "Break due — waiting while Steam is open. It starts right after.");
}

#[test]
fn smart_pause_with_zero_cooldown_releases_immediately() {
    let mut s = test_settings();
    s.smart.cooldown_secs = 0;
    let mut c = core(s);
    tick_n(&mut c, 59, 0);
    assert_eq!(starts(&c.tick(0, Some("x".into()))), 0);
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
}

fn hold_settings(max_hold_mins: u32) -> Settings {
    let mut s = test_settings();
    s.smart.cooldown_secs = 0;
    s.smart.max_hold_mins = max_hold_mins;
    s
}

fn tick_smart(c: &mut Core, n: usize) -> Vec<Effect> {
    let mut all = Vec::new();
    for _ in 0..n {
        all.extend(c.tick(0, Some("call".into())));
    }
    all
}

#[test]
fn smart_hold_below_limit_stays_held() {
    let mut c = core(hold_settings(1));
    tick_n(&mut c, 59, 0);
    // due at tick 60; held 59 of 60 seconds
    let fx = tick_smart(&mut c, 59);
    assert_eq!(starts(&fx), 0);
    assert_eq!(c.snapshot().phase, "smart");
    assert!(!c.snapshot().overdue);
    assert_eq!(c.snapshot().held_secs, 59);
}

#[test]
fn smart_hold_at_limit_shows_heads_up_then_starts_break() {
    let mut c = core(hold_settings(1));
    tick_n(&mut c, 59, 0);
    let fx = tick_smart(&mut c, 59);
    assert_eq!(starts(&fx), 0);
    // ceiling reached: heads-up appears, break not yet started
    let fx = tick_smart(&mut c, 1);
    assert_eq!(shows(&fx), 1);
    assert_eq!(starts(&fx), 0);
    assert!(c.snapshot().overdue);
    // the normal lead countdown runs, with the reason still active
    let fx = tick_smart(&mut c, 9);
    assert_eq!(starts(&fx), 0);
    let fx = tick_smart(&mut c, 1);
    assert_eq!(starts(&fx), 1);
    // everything resets once the break starts
    assert!(!c.snapshot().overdue);
    assert_eq!(c.snapshot().held_secs, 0);
}

#[test]
fn smart_hold_limit_zero_never_releases() {
    let mut c = core(hold_settings(0));
    tick_n(&mut c, 59, 0);
    assert_eq!(starts(&tick_smart(&mut c, 8000)), 0);
    assert!(!c.snapshot().overdue);
}

#[test]
fn smart_hold_counter_resets_after_reason_clears() {
    let mut c = core(hold_settings(1));
    tick_n(&mut c, 59, 0);
    tick_smart(&mut c, 30);
    assert_eq!(c.snapshot().held_secs, 30);
    // reason clears (zero cooldown) and the break goes ahead
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(starts(&fx), 1);
    assert_eq!(c.snapshot().held_secs, 0);
}

#[test]
fn smart_hold_counter_resets_when_reason_clears_without_a_break() {
    let mut s = hold_settings(1);
    s.wait_while_typing = true;
    let mut c = core(s);
    tick_n(&mut c, 59, 0);
    tick_smart(&mut c, 30);
    assert_eq!(c.snapshot().held_secs, 30);
    c.tick(0, None); // reason gone; the break starts or waits, but the hold is over
    assert_eq!(c.snapshot().held_secs, 0);
}

#[test]
fn smart_hold_counter_resets_on_snooze() {
    let mut c = core(hold_settings(1));
    tick_n(&mut c, 59, 0);
    tick_smart(&mut c, 30);
    c.snooze(5);
    assert_eq!(c.snapshot().held_secs, 0);
}

#[test]
fn reset_timer_clears_the_smart_hold_for_the_previous_deadline() {
    let mut c = core(hold_settings(1));
    tick_n(&mut c, 59, 0);
    tick_smart(&mut c, 60);
    assert!(c.snapshot().overdue);
    c.reset_timer();
    assert!(!c.snapshot().overdue);
    assert_eq!(c.snapshot().held_secs, 0);
    assert_eq!(starts(&tick_smart(&mut c, 60)), 0);
    assert_eq!(c.snapshot().held_secs, 1);
}

#[test]
fn manual_pause_stops_counting_until_resumed() {
    let mut c = core(test_settings());
    tick_n(&mut c, 30, 0);
    c.pause(None);
    assert_eq!(c.snapshot().phase, "paused");
    tick_n(&mut c, 100, 0);
    assert_eq!(c.e.work_secs, 30);
    c.resume();
    assert_eq!(starts(&tick_n(&mut c, 30, 0)), 1);
}

#[test]
fn overdue_hold_does_not_wait_for_typing() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    s.smart.max_hold_mins = 1;
    s.prebreak_enabled = false;
    let mut c = core(s);
    tick_n(&mut c, 59, 0);
    // held by a game for the full minute, keys pressed all along (idle 0)
    let mut started = 0;
    for _ in 0..62 {
        started += starts(&c.tick(0, Some("a fullscreen app is running".into())));
    }
    assert!(c.e.hold_overdue || started > 0);
    for _ in 0..3 {
        started += starts(&c.tick(0, Some("a fullscreen app is running".into())));
    }
    assert_eq!(started, 1, "an overdue break starts at once, typing or not");
}

#[test]
fn start_now_begins_a_scheduled_break() {
    let mut c = core(test_settings());
    let fx = c.start_now();
    assert_eq!(starts(&fx), 1);
    assert_eq!(c.e.brk.as_ref().unwrap().kind, "short");
}

#[test]
fn manual_break_that_lasted_a_normal_break_resets_the_countdown() {
    let mut c = core(test_settings());
    tick_n(&mut c, 45, 0); // 45 of 60 s worked
    c.take_break_now(Some(5)); // a 5-minute manual break
    tick_n(&mut c, 25, 0); // longer than the normal 20 s break
    let fx = c.skip_or_end_break(); // end it early
    assert_eq!(ends(&fx), 1);
    assert_eq!(c.e.work_secs, 0, "a break you actually took restarts the countdown");
    assert_eq!(taken(&mut c), 1);
    // and the next heads-up is a full interval away, not seconds away
    assert_eq!(shows(&tick_n(&mut c, 30, 0)), 0);
}

#[test]
fn manual_break_ended_right_away_resumes_the_countdown() {
    let mut c = core(test_settings());
    tick_n(&mut c, 45, 0);
    c.take_break_now(Some(5));
    tick_n(&mut c, 3, 0); // ended almost immediately
    c.skip_or_end_break();
    assert_eq!(c.e.work_secs, 45, "a break abandoned after 3 s keeps the old countdown");
}

#[test]
fn snapshot_reports_holding_while_typing() {
    let mut s = test_settings();
    s.wait_while_typing = true;
    let mut c = core(s);
    tick_n(&mut c, 59, 5); // not typing
    assert!(!c.snapshot().holding);
    tick_n(&mut c, 3, 0); // due, but typing (idle 0)
    let snap = c.snapshot();
    assert!(snap.holding, "the UI should know the break is held for typing");
    assert!(snap.next_break_in <= 0);
    assert!(c.e.brk.is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn pause_until_tomorrow_uses_the_effective_schedule_zone() {
    let wall = chrono::DateTime::parse_from_rfc3339("2026-12-06T13:00:00Z").unwrap().timestamp();
    let mut c = core(test_settings());
    c.group_now = Some(50);
    c.group_zone = Some("America/New_York".into());
    c.pause_until_tomorrow_at(wall);
    assert_eq!(c.e.pause, Some(Some(50 + 16 * 3600)));

    // An offline engine uses the inherited schedule zone for the same wall time.
    c.group_zone = None;
    c.offline_schedule_zone = Some("Asia/Shanghai".into());
    c.pause_until_tomorrow_at(wall);
    assert_eq!(c.e.pause, Some(Some(50 + 3 * 3600)));
}

#[cfg(target_os = "macos")]
#[test]
fn pause_until_tomorrow_uses_manual_resume_for_missing_or_repeated_midnight() {
    for (zone, wall) in [
        ("America/Sao_Paulo", "2018-11-03T16:00:00Z"),
        ("America/Havana", "2020-10-31T16:00:00Z"),
    ] {
        let wall = chrono::DateTime::parse_from_rfc3339(wall).unwrap().timestamp();
        let mut c = core(test_settings());
        c.group_zone = Some(zone.into());
        c.group_now = Some(50);
        c.pause_until_tomorrow_at(wall);
        assert_eq!(c.snapshot().paused_until, Some(-1), "{zone}");
    }
}

// ---------------------------------------------------------- restore (state.json)

fn saved_at(c: &Core, age: i64) -> SavedState {
    let mut s = c.saved_state();
    s.saved_at = now_epoch() - age;
    s
}

#[test]
fn restore_recent_snapshot_keeps_countdown() {
    let mut a = core(test_settings());
    tick_n(&mut a, 30, 0);
    a.e.short_count = 2;
    a.e.snooze_secs = 15;
    let saved = saved_at(&a, 20);
    let mut b = core(test_settings());
    assert!(b.restore(&saved, now_epoch()));
    assert_eq!(b.e.work_secs, 30);
    assert_eq!(b.e.snooze_secs, 15);
    assert_eq!(b.e.short_count, 2);
}

#[test]
fn restore_uses_the_configured_idle_threshold_for_work_and_reminders() {
    let mut working = core(wellness_settings());
    tick_n(&mut working, 12 * 60, 0);
    let saved = working.saved_state();
    for mins in [15, 10, 5, 3, 2] {
        let limit = i64::from(mins) * 60;
        for gap in [10 * 60, limit - 1, limit, limit + 1] {
            let mut settings = working.settings.clone();
            settings.idle_reset_mins = mins;
            let mut restarted = core(settings);
            assert!(restarted.restore(&saved, saved.saved_at + gap), "{mins} min, {gap}s away");
            if gap < limit {
                assert_eq!(restarted.snapshot().next_break_in, 38 * 60);
                assert_eq!(restarted.e.reminder_elapsed, saved.reminder_elapsed);
                assert!(restarted.stats.days.is_empty());
            } else {
                assert_eq!(restarted.snapshot().next_break_in, 50 * 60);
                assert!(restarted.e.reminder_elapsed.is_empty());
                restarted.tick(gap as u64, None);
                assert_eq!(restarted.stats.today().natural_breaks, 1);
            }
        }
    }
}

#[test]
fn restore_rejects_a_future_snapshot() {
    let mut a = core(test_settings());
    tick_n(&mut a, 30, 0);
    let saved = a.saved_state();
    let mut b = core(test_settings());
    assert!(!b.restore(&saved, saved.saved_at - 1));
    assert_eq!(b.e.work_secs, 0);
    assert!(b.stats.days.is_empty());
}

#[test]
fn restore_long_break_respects_disabled_reminder_reset_and_counts_only_once() {
    let mut settings = wellness_settings();
    settings.wellness.reset_after_break = false;
    let mut working = core(settings.clone());
    tick_n(&mut working, 15 * 60 - 1, 0);
    let saved = working.saved_state();

    let mut rested = core(settings.clone());
    assert!(rested.restore(&saved, saved.saved_at + 60 * 60));
    assert_eq!(rested.snapshot().next_break_in, 50 * 60);
    assert_eq!(rested.stats.today().natural_breaks, 1);

    let saved = rested.saved_state();
    let mut reopened = Core::new(settings, rested.stats);
    assert!(reopened.restore(&saved, saved.saved_at + 60 * 60));
    assert_eq!(reopened.stats.today().natural_breaks, 1);
    assert_eq!(shown_ids(&reopened.tick(0, None)), ["blink"]);
}

#[test]
fn restore_gap_past_idle_threshold_is_a_natural_break() {
    let mut a = core(test_settings()); // idle_reset 2 min
    tick_n(&mut a, 30, 0);
    a.e.short_count = 1;
    let saved = saved_at(&a, 180);
    let mut b = core(test_settings());
    assert!(b.restore(&saved, now_epoch()));
    assert_eq!(b.e.work_secs, 0);
    assert_eq!(b.stats.today().natural_breaks, 1);
    assert_eq!(b.e.short_count, 1);
}

#[test]
fn restore_keeps_manual_and_timed_pauses_after_long_downtime() {
    let now = now_epoch();
    for remaining in [None, Some(60)] {
        let saved = SavedState {
            saved_at: now - 30 * 60,
            work_secs: 22,
            paused: true,
            pause_until: remaining.map(|seconds| now + seconds),
            ..SavedState::default()
        };
        let mut restored = core(test_settings());
        assert!(restored.restore(&saved, now));
        assert_eq!(restored.snapshot().phase, "paused");
        assert_eq!(restored.snapshot().next_break_in, 38);
        assert!(restored.stats.days.is_empty());
    }
}

#[test]
fn restore_only_counts_the_downtime_after_a_timed_pause_expires() {
    let deadline = now_epoch();
    let mut settings = test_settings();
    settings.idle_reset_mins = 15;
    let saved = SavedState {
        saved_at: deadline - 30 * 60,
        work_secs: 22,
        paused: true,
        pause_until: Some(deadline),
        ..SavedState::default()
    };
    let mut restored = core(settings.clone());
    assert!(restored.restore(&saved, deadline + 10 * 60));
    assert_eq!(restored.snapshot().phase, "working");
    assert_eq!(restored.snapshot().next_break_in, 38);
    assert!(restored.stats.days.is_empty());

    let mut rested = core(settings);
    assert!(rested.restore(&saved, deadline + 15 * 60));
    assert_eq!(rested.snapshot().next_break_in, 60);
    assert_eq!(rested.stats.today().natural_breaks, 1);
}

#[test]
fn restore_never_resumes_a_break() {
    let mut a = core(test_settings());
    work_until_break(&mut a);
    assert!(a.e.brk.is_some());
    let saved = saved_at(&a, 5);
    assert_eq!(saved.work_secs, 0);
    let mut b = core(test_settings());
    assert!(b.restore(&saved, now_epoch()));
    assert!(b.e.brk.is_none());
    assert_eq!(b.e.work_secs, 0);
}

#[test]
fn restore_drops_expired_pause_keeps_live_ones() {
    let mut a = core(test_settings());
    a.pause(Some(10));
    let mut saved = saved_at(&a, 5);
    saved.pause_until = Some(now_epoch() - 1);
    let mut b = core(test_settings());
    assert!(b.restore(&saved, now_epoch()));
    assert!(b.e.pause.is_none());

    let mut c = core(test_settings());
    assert!(c.restore(&saved_at(&a, 5), now_epoch()));
    assert!(matches!(c.e.pause, Some(Some(_))));

    a.pause(None);
    let mut d = core(test_settings());
    assert!(d.restore(&saved_at(&a, 5), now_epoch()));
    assert_eq!(d.e.pause, Some(None));
}

#[test]
fn corrupt_state_file_is_ignored() {
    let dir = std::env::temp_dir().join("expanse-test-state-corrupt");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("state.json");
    std::fs::write(&p, "{ not json").unwrap();
    assert!(SavedState::load(&p).is_none());
    assert!(SavedState::load(&dir.join("missing.json")).is_none());
    let mut a = core(test_settings());
    tick_n(&mut a, 5, 0);
    a.saved_state().save(&p);
    assert_eq!(SavedState::load(&p).unwrap().work_secs, 5);
    let _ = std::fs::remove_dir_all(&dir);
}

fn shown_reminders(fx: &[Effect]) -> usize {
    fx.iter().filter(|e| matches!(e, Effect::ShowReminders(_))).count()
}

#[test]
fn smart_pause_holds_wellness_reminders_until_it_ends() {
    let mut s = hold_settings(0);
    s.work_mins = 120;
    s.wellness.blink.enabled = true;
    s.wellness.blink.interval_mins = 1;
    let mut c = core(s);
    // Two blink intervals pass during a call: nothing is shown.
    assert_eq!(shown_reminders(&tick_smart(&mut c, 150)), 0);
    // The call ends: the held reminder shows once (not one per missed interval).
    assert_eq!(shown_reminders(&tick_n(&mut c, 1, 0)), 1);
    assert_eq!(shown_reminders(&tick_n(&mut c, 5, 0)), 0);
}
fn shown_ids(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::ShowReminders(l) => Some(l.iter().map(|r| r.id.clone()).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn wellness_settings() -> Settings {
    let mut s = test_settings();
    s.work_mins = 50;
    s.break_secs = 300;
    s.idle_reset_mins = 5;
    s.wellness.reset_after_break = true;
    s.wellness.blink.enabled = true;
    s.wellness.blink.interval_mins = 15;
    s.wellness.blink.sticky = true;
    s.wellness.posture.enabled = true;
    s.wellness.posture.interval_mins = 20;
    s.wellness.posture.sticky = true;
    s.wellness.custom.push(Reminder {
        id: "water".into(), interval_mins: 30, sticky: true, ..Reminder::default()
    });
    s
}

fn assert_fresh_reminder_schedule(c: &mut Core) {
    assert!(shown_ids(&tick_n(c, 3 * 60, 0)).is_empty());
    assert!(shown_ids(&tick_n(c, 12 * 60 - 1, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
    assert!(shown_ids(&tick_n(c, 5 * 60 - 1, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["posture"]);
    assert!(shown_ids(&tick_n(c, 10 * 60 - 1, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink", "water"]);
}

#[test]
fn skip_next_restarts_all_reminder_intervals() {
    for reset_after_break in [false, true] {
        let mut s = wellness_settings();
        s.wellness.reset_after_break = reset_after_break;
        let mut c = core(s);
        tick_n(&mut c, 12 * 60, 0);
        c.skip_next();
        assert_eq!(c.snapshot().next_break_in, 50 * 60);
        assert_fresh_reminder_schedule(&mut c);
    }
}

#[test]
fn skip_next_discards_reminders_held_for_the_previous_cycle() {
    let mut s = wellness_settings();
    s.smart.cooldown_secs = 0;
    s.wellness.reset_after_break = false;
    let mut c = core(s);
    assert!(shown_ids(&tick_smart(&mut c, 30 * 60)).is_empty());
    c.skip_next();
    assert!(shown_ids(&tick_n(&mut c, 899, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
    assert_eq!(c.stats.today().reminders_shown, 1);
    assert_eq!(c.stats.today().reminders_done, 0);
}

#[test]
fn natural_break_restarts_enabled_reminder_timers() {
    let mut c = core(wellness_settings());
    tick_n(&mut c, 12 * 60, 0);
    tick_n(&mut c, 1, 5 * 60);
    assert_eq!(c.stats.today().natural_breaks, 1);
    assert_fresh_reminder_schedule(&mut c);
}

#[test]
fn skip_next_clears_shared_reminder_progress_before_offline_handoff() {
    let mut c = core(wellness_settings());
    c.extend_break_countdown(15);
    for second in 1..=57 * 60 {
        c.tick_group(Some(0), None, second, 1);
    }
    assert_eq!(c.snapshot().next_break_in, 8 * 60);
    c.skip_next();
    let mut offline = core(c.settings.clone());
    offline.resume_offline(Some(&c.offline_cadence()), &c.snapshot(), 0, Duration::ZERO);
    assert_fresh_reminder_schedule(&mut offline);
}

#[test]
fn group_reminders_do_not_accumulate_across_natural_breaks() {
    let mut c = core(wellness_settings());
    // Before the fix, 19 + 19 + 19 minutes left all three due 3 minutes into the next stretch.
    let mut now = 0;
    for _ in 0..3 {
        for _ in 0..19 * 60 {
            now += 1;
            c.tick_group(Some(0), None, now, 1);
        }
        now += 300;
        c.tick_group(Some(300), None, now, 1);
    }
    assert_eq!(c.snapshot().work_secs, 0);
    for second in 1..15 * 60 {
        let ids = shown_ids(&c.tick_group(Some(0), None, now + second, 1));
        assert!(ids.is_empty(), "unexpected reminders at second {second}: {ids:?}");
    }
    assert_eq!(shown_ids(&c.tick_group(Some(0), None, now + 900, 1)), ["blink"]);
}

#[test]
fn reminder_reset_discards_pending_and_mid_break_reminders() {
    let mut s = wellness_settings();
    s.smart.cooldown_secs = 0;
    let mut c = core(s);
    // A held blink is pending, and posture would fall due during the break.
    assert_eq!(shown_reminders(&tick_smart(&mut c, 16 * 60)), 0);
    c.take_break_now(None);
    let effects = tick_n(&mut c, 300, 0);
    assert_eq!(ends(&effects), 1);
    assert!(shown_ids(&effects).is_empty());
    assert!(shown_ids(&tick_n(&mut c, 899, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
}

#[test]
fn reminder_restart_obeys_natural_and_in_progress_break_resets() {
    let mut c = core(wellness_settings());
    tick_n(&mut c, 899, 0);
    let before = c.saved_state();
    c.take_break_now(None);
    let during = c.saved_state();
    for (saved, gap) in [(&before, 300), (&during, 1)] {
        let mut restored = core(c.settings.clone());
        assert!(restored.restore(saved, saved.saved_at + gap));
        assert!(shown_ids(&restored.tick(0, None)).is_empty());
    }
    let mut recent = core(c.settings.clone());
    assert!(recent.restore(&before, before.saved_at + 1));
    assert_eq!(shown_ids(&recent.tick(0, None)), ["blink"]);

    let mut offline = core(c.settings.clone());
    offline.restore_offline_checkpoint(
        &c.offline_cadence(), &c.snapshot(), during.saved_at * 1000, Duration::from_secs(1), false,
    );
    assert_eq!(offline.snapshot().work_secs, 0);
    assert!(shown_ids(&offline.tick(0, None)).is_empty());
}

#[test]
fn reminder_reset_is_optional_and_short_idle_preserves_progress() {
    for (reset, idle) in [(false, 300), (true, 299)] {
        let mut c = core(wellness_settings());
        c.settings.wellness.reset_after_break = reset;
        tick_n(&mut c, 899, 0);
        c.tick(idle, None);
        assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
    }
}

#[test]
fn pause_and_cancelled_manual_break_keep_work_focus_and_reminders_aligned() {
    let mut c = core(wellness_settings());
    c.start_focus_for(Some(25));
    tick_n(&mut c, 898, 0);
    c.pause(None);
    assert!(shown_ids(&tick_n(&mut c, 301, 301)).is_empty());
    c.resume();
    c.take_break_now(Some(5));
    assert!(shown_ids(&tick_n(&mut c, 10, 0)).is_empty());
    assert_eq!(ends(&c.skip_or_end_break()), 1);
    let snapshot = c.snapshot();
    assert_eq!(snapshot.work_secs, 898);
    assert_eq!(snapshot.focus.unwrap().secs_left, 602);
    assert!(shown_ids(&c.tick(0, None)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
}

#[test]
fn held_reminders_use_current_settings_when_a_break_is_snoozed() {
    for combine in [false, true] {
        let mut s = wellness_settings();
        s.work_mins = 1;
        s.wait_while_typing = true;
        s.wellness.combine = combine;
        s.wellness.posture.interval_mins = 1;
        s.wellness.blink.interval_mins = 1;
        s.wellness.custom[0].interval_mins = 1;
        let mut c = core(s);
        assert!(shown_ids(&tick_n(&mut c, 60, 0)).is_empty());

        c.settings.wellness.blink.enabled = false;
        c.settings.wellness.custom.clear();
        c.settings.wellness.posture.title = "Updated".into();
        c.snooze(1);
        let fx = c.tick(0, None);
        assert_eq!(shown_ids(&fx), ["posture"]);
        assert!(fx.iter().any(|e| matches!(e, Effect::ShowReminders(items) if items[0].title == "Updated")));
        assert_eq!(c.stats.today().reminders_shown, 1);
    }
}

#[test]
fn held_reminders_disabled_during_smart_pause_do_not_show_or_count() {
    let mut s = hold_settings(0);
    s.work_mins = 50;
    s.wellness.blink.enabled = true;
    s.wellness.combine = true;
    s.wellness.blink.interval_mins = 1;
    let mut c = core(s);
    assert!(shown_ids(&tick_smart(&mut c, 60)).is_empty());
    c.settings.wellness.blink.enabled = false;
    let fx = c.tick(0, None);
    assert!(!fx.iter().any(|e| matches!(e, Effect::ShowReminders(_))));
    c.settings.wellness.blink.enabled = true;
    assert!(shown_ids(&tick_n(&mut c, 5, 0)).is_empty());
    assert_eq!(c.stats.today().reminders_shown, 0);
}

#[test]
fn break_due_on_a_reminder_tick_takes_priority() {
    for focus in [false, true] {
        for reset in [false, true] {
            let mut s = wellness_settings();
            s.work_mins = if focus { 50 } else { 15 };
            s.wellness.reset_after_break = reset;
            let mut c = core(s);
            if focus {
                c.start_focus_for(Some(15));
            }
            tick_n(&mut c, 899, 0);
            let due = c.tick(0, None);
            assert_eq!(starts(&due), 1);
            assert!(shown_ids(&due).is_empty());
            assert_eq!(c.stats.today().reminders_shown, 0);
            let duration = c.e.brk.as_ref().unwrap().total_secs as u32;
            assert!(shown_ids(&tick_n(&mut c, duration - 1, 0)).is_empty());
            let end = c.tick(0, None);
            assert_eq!(ends(&end), 1);
            if reset {
                assert!(shown_ids(&end).is_empty());
            } else {
                // 15 minutes of work + 5 minutes of rest completes the posture interval too.
                assert_eq!(shown_ids(&end), ["blink", "posture"]);
            }
            assert!(shown_ids(&c.tick(0, None)).is_empty());
        }
    }
}

#[test]
fn shared_reminders_count_the_last_work_second_but_not_rest_time() {
    let mut s = wellness_settings();
    s.work_mins = 15;
    s.wellness.reset_after_break = false;
    let mut c = core(s);
    for second in 1..=900 {
        let fx = c.tick_group(Some(0), None, second, 1);
        assert!(shown_ids(&fx).is_empty());
        assert_eq!(starts(&fx), usize::from(second == 900));
    }
    let end = c.tick_group(Some(0), None, 1200, 300);
    assert_eq!(ends(&end), 1);
    assert!(shown_ids(&end).is_empty());
    assert_eq!(shown_ids(&c.tick_group(Some(0), None, 1201, 1)), ["blink"]);
    for second in 1202..1500 {
        assert!(shown_ids(&c.tick_group(Some(0), None, second, 1)).is_empty());
    }
    assert_eq!(shown_ids(&c.tick_group(Some(0), None, 1500, 1)), ["posture"]);
}

#[test]
fn reminders_due_while_waiting_for_typing_follow_the_break_decision() {
    for snooze in [false, true] {
        let mut s = wellness_settings();
        s.work_mins = 15;
        s.wait_while_typing = true;
        let mut c = core(s);
        tick_n(&mut c, 899, 0);
        assert!(shown_ids(&tick_n(&mut c, 2, 0)).is_empty());
        assert!(c.snapshot().holding);
        if snooze {
            c.snooze(1);
            assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
            assert!(shown_ids(&c.tick(0, None)).is_empty());
        } else {
            assert_eq!(starts(&c.tick(2, None)), 1);
            assert!(shown_ids(&tick_n(&mut c, 301, 2)).is_empty());
        }
    }
}

#[test]
fn a_break_counts_its_last_second_for_continuous_reminders() {
    let mut s = test_settings();
    s.wellness.blink.enabled = true;
    s.wellness.blink.interval_mins = 1;
    s.wellness.reset_after_break = false;
    let mut c = core(s);
    tick_n(&mut c, 40, 0);
    c.take_break_now(None);
    assert!(shown_ids(&tick_n(&mut c, 19, 0)).is_empty());
    let end = c.tick(0, None);
    assert_eq!(ends(&end), 1);
    assert_eq!(shown_ids(&end), ["blink"]);
    assert!(shown_ids(&c.tick(0, None)).is_empty());
}

#[test]
fn reminders_deliver_every_due_item_in_order_even_without_sticky_rows() {
    for (shared, combine) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = wellness_settings();
        s.wellness.combine = combine;
        s.wellness.posture.sticky = false;
        s.wellness.blink.sticky = false;
        s.wellness.custom[0].sticky = false;
        s.wellness.posture.interval_mins = 1;
        s.wellness.blink.interval_mins = 1;
        s.wellness.custom[0].interval_mins = 1;
        let mut c = core(s);
        for second in 1..=61 {
            let fx = if shared { c.tick_group(Some(0), None, second, 1) } else { c.tick(0, None) };
            if second == 60 {
                assert_eq!(shown_reminders(&fx), 1);
                assert_eq!(shown_ids(&fx), ["posture", "blink", "water"]);
            } else {
                assert!(shown_ids(&fx).is_empty());
            }
        }
        assert_eq!(c.stats.today().reminders_shown, 3);
    }
}

#[test]
fn separate_reminders_keep_every_due_item_across_overlapping_intervals() {
    let mut s = wellness_settings();
    s.wellness.combine = false;
    s.wellness.posture.interval_mins = 3;
    s.wellness.blink.interval_mins = 1;
    s.wellness.custom[0].interval_mins = 5;
    s.wellness.posture.sticky = false;
    s.wellness.blink.sticky = false;
    s.wellness.custom[0].sticky = false;
    let mut c = core(s);
    for minute in 1..=15 {
        let mut due = Vec::new();
        if minute % 3 == 0 { due.push("posture"); }
        due.push("blink");
        if minute % 5 == 0 { due.push("water"); }
        assert_eq!(shown_ids(&tick_n(&mut c, 60, 0)), due, "minute {minute}");
    }
    assert_eq!(c.stats.today().reminders_shown, 23);
    assert_eq!(c.stats.today().reminders_done, 0);
}

#[test]
fn held_reminders_retain_due_order_when_not_combined() {
    let mut s = wellness_settings();
    s.wellness.combine = false;
    s.smart.cooldown_secs = 0;
    s.wellness.posture.interval_mins = 3;
    s.wellness.blink.interval_mins = 1;
    s.wellness.custom[0].interval_mins = 2;
    s.wellness.blink.sticky = false;
    s.wellness.custom[0].sticky = false;
    let mut c = core(s);
    assert!(shown_ids(&tick_smart(&mut c, 180)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink", "water", "posture"]);
}

#[test]
fn an_unfinished_reminder_does_not_replay_or_credit_extra_displays() {
    let mut s = wellness_settings();
    s.wellness.blink.interval_mins = 1;
    s.wellness.custom[0].interval_mins = 2;
    let mut c = core(s);
    assert_eq!(shown_ids(&tick_n(&mut c, 60, 0)), ["blink"]);
    c.visible_reminders.insert("blink".into());
    assert_eq!(shown_ids(&tick_n(&mut c, 60, 0)), ["water"]);
    assert_eq!(c.stats.today().reminders_shown, 2);
    c.visible_reminders.remove("blink");
    assert!(shown_ids(&tick_n(&mut c, 59, 0)).is_empty());
    assert_eq!(shown_ids(&c.tick(0, None)), ["blink"]);
}

#[test]
fn sticky_reminders_are_never_skipped() {
    let mut s = test_settings();
    s.wellness.combine = false;
    s.work_mins = 120;
    s.wellness.posture.enabled = true;
    s.wellness.posture.interval_mins = 1;
    s.wellness.blink.enabled = true;
    s.wellness.blink.interval_mins = 1;
    s.wellness.blink.sticky = true;
    let mut c = core(s);
    let mut ids = shown_ids(&tick_n(&mut c, 60, 0));
    ids.sort();
    assert_eq!(ids, ["blink", "posture"]);
}

// ---- what happens when a break is due behind a fullscreen app

fn fs_core(action: &str) -> Core {
    let mut s = hold_settings(60);
    s.smart.fullscreen_action = action.into();
    core(s)
}

fn tick_fs(c: &mut Core, n: usize) -> Vec<Effect> {
    let mut all = Vec::new();
    for _ in 0..n {
        c.e.smart_fullscreen = true;
        all.extend(c.tick(0, Some("a fullscreen app is running".into())));
    }
    all
}

fn notices(fx: &[Effect]) -> usize {
    count(fx, |e| matches!(e, Effect::NotifyDue { .. }))
}

#[test]
fn fullscreen_wait_holds_the_break() {
    let mut c = fs_core("wait");
    tick_n(&mut c, 59, 0);
    let fx = tick_fs(&mut c, 30);
    assert_eq!(starts(&fx), 0);
    assert_eq!(notices(&fx), 0);
    assert_eq!(c.snapshot().phase, "smart");
}

#[test]
fn fullscreen_unknown_action_behaves_like_wait() {
    let mut c = fs_core("nonsense");
    tick_n(&mut c, 59, 0);
    let fx = tick_fs(&mut c, 30);
    assert_eq!(starts(&fx), 0);
    assert_eq!(notices(&fx), 0);
}

#[test]
fn fullscreen_show_starts_the_break_anyway() {
    let mut c = fs_core("show");
    tick_n(&mut c, 59, 0);
    let fx = tick_fs(&mut c, 1);
    assert_eq!(starts(&fx), 1);
}

#[test]
fn fullscreen_notify_sends_one_notice_and_no_break() {
    let mut c = fs_core("notify");
    tick_n(&mut c, 59, 0);
    let fx = tick_fs(&mut c, 1);
    assert_eq!(notices(&fx), 1);
    assert_eq!(starts(&fx), 0);
    assert!(c.e.brk.is_none());
    // the countdown restarted: nothing more for a whole interval
    let fx = tick_fs(&mut c, 58);
    assert_eq!(notices(&fx), 0);
    assert_eq!(starts(&fx), 0);
    // counted as a skipped break, and the cycle moved on
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(c.stats.today().breaks_taken, 0);
    assert_eq!(c.e.short_count, 1);
    // the next one is due a minute later
    let fx = tick_fs(&mut c, 2);
    assert_eq!(notices(&fx), 1);
}

#[test]
fn fullscreen_skip_drops_the_break_silently() {
    let mut c = fs_core("skip");
    tick_n(&mut c, 59, 0);
    let fx = tick_fs(&mut c, 1);
    assert_eq!(notices(&fx), 0);
    assert_eq!(starts(&fx), 0);
    assert!(c.e.brk.is_none());
    assert_eq!(c.stats.today().breaks_skipped, 1);
    assert_eq!(c.e.work_secs, 0);
}

#[test]
fn fullscreen_choice_ignored_for_other_reasons() {
    for action in ["notify", "skip", "show"] {
        let mut c = fs_core(action);
        tick_n(&mut c, 59, 0);
        // a call (not flagged as fullscreen) still holds the break
        let fx = tick_smart(&mut c, 30);
        assert_eq!(starts(&fx), 0, "{action}");
        assert_eq!(notices(&fx), 0, "{action}");
        assert_eq!(c.snapshot().phase, "smart");
    }
}

#[test]
fn fullscreen_notify_waits_until_due() {
    let mut c = fs_core("notify");
    tick_n(&mut c, 30, 0);
    let fx = tick_fs(&mut c, 20);
    assert_eq!(notices(&fx), 0);
    assert_eq!(c.stats.today().breaks_skipped, 0);
}

#[test]
fn settings_without_fullscreen_action_default_to_wait() {
    let s: Settings = serde_json::from_str(r#"{"smart":{"fullscreen":true}}"#).unwrap();
    assert_eq!(s.smart.fullscreen_action, "wait");
}

// ------------------------------------------------------------- haptics

fn haptics(fx: &[Effect], cue: Haptic) -> usize {
    count(fx, |e| matches!(e, Effect::Haptic(h) if *h == cue))
}

#[test]
fn haptic_ticks_on_the_last_three_seconds_only() {
    assert!(!haptic_tick_due(0));
    assert!(haptic_tick_due(1));
    assert!(haptic_tick_due(2));
    assert!(haptic_tick_due(3));
    assert!(!haptic_tick_due(4));
    assert!(!haptic_tick_due(20));
}

#[test]
fn haptics_are_off_by_default() {
    assert!(!Settings::default().haptics);
    let mut c = core(test_settings());
    let fx = tick_n(&mut c, 80, 0);
    assert_eq!(ends(&fx), 1);
    assert_eq!(count(&fx, |e| matches!(e, Effect::Haptic(_))), 0);
}

#[test]
fn haptics_follow_the_break() {
    let mut s = test_settings();
    s.haptics = true;
    let mut c = core(s);
    let fx = tick_n(&mut c, 60, 0);
    assert_eq!(starts(&fx), 1);
    assert_eq!(haptics(&fx, Haptic::Start), 1);
    // 20 s break: nothing until 3 s are left
    let fx = tick_n(&mut c, 16, 0);
    assert_eq!(count(&fx, |e| matches!(e, Effect::Haptic(_))), 0);
    // remaining 3, 2, 1: one tick each
    for left in [3u64, 2, 1] {
        let fx = tick_n(&mut c, 1, 0);
        assert_eq!(c.e.brk.as_ref().unwrap().remaining(), left);
        assert_eq!(haptics(&fx, Haptic::Tick), 1);
    }
    // the end gets its own cue, not a fourth tick
    let fx = tick_n(&mut c, 1, 0);
    assert_eq!(ends(&fx), 1);
    assert_eq!(haptics(&fx, Haptic::End), 1);
    assert_eq!(haptics(&fx, Haptic::Tick), 0);
}

#[test]
fn skipping_a_break_still_pulses_the_end() {
    let mut s = test_settings();
    s.haptics = true;
    let mut c = core(s);
    tick_n(&mut c, 60, 0);
    tick_n(&mut c, 10, 0); // past the balanced skip delay
    let fx = c.skip_or_end_break();
    assert_eq!(ends(&fx), 1);
    assert_eq!(haptics(&fx, Haptic::End), 1);
}

#[test]
fn tray_extension_accumulates_preserves_work_and_resets_after_real_break() {
    let mut c = core(test_settings());
    c.e.work_secs = 3;
    for (minutes, remaining) in [(1, 117), (5, 417), (15, 1_317)] {
        c.extend_break_countdown(minutes);
        let snapshot = c.snapshot();
        assert_eq!(snapshot.next_break_in, remaining);
        assert_eq!(snapshot.countdown_total_secs, Some(remaining as u64));
        assert_eq!(snapshot.work_secs, 3);
        assert_eq!(snapshot.next_break_kind.as_deref(), Some("short"));
    }
    assert_eq!(starts(&tick_n(&mut c, 1_316, 0)), 0);
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
    assert_eq!(ends(&tick_n(&mut c, 20, 0)), 1);
    assert_eq!(c.snapshot().countdown_total_secs, Some(60));
}

#[test]
fn tray_extension_preserves_focus_choice_and_minimum_eye_delay() {
    let mut s = test_settings();
    s.focus.merge_window_mins = 1;
    let mut c = core(s);
    c.start_focus_for(Some(1));
    c.e.work_secs = 20;
    c.e.focus.as_mut().unwrap().work_elapsed = 10;
    assert_eq!(c.next_break(), (50, true));
    c.extend_break_countdown(5);
    assert_eq!(c.next_break(), (350, true));
    assert_eq!(c.interval_secs() - c.e.work_secs, 290);
    assert_eq!(c.e.focus.as_ref().unwrap().work_elapsed, 10);
    assert_eq!(c.snapshot().focus.unwrap().total_secs, Some(360));
    assert_eq!(starts(&tick_n(&mut c, 349, 0)), 0);
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
    assert_eq!(c.e.brk.unwrap().kind, "focus");
}

#[test]
fn tray_extension_preserves_eye_choice_just_outside_merge_window() {
    let mut s = test_settings();
    s.focus.merge_window_mins = 1;
    let mut c = core(s);
    c.start_focus_for(Some(2));
    c.e.work_secs = 20;
    assert_eq!(c.next_break(), (40, false));
    c.extend_break_countdown(1);
    assert_eq!(c.next_break(), (100, false));
    assert_eq!(c.snapshot().focus.unwrap().secs_left, 161);
    assert_eq!(starts(&tick_n(&mut c, 99, 0)), 0);
    assert_eq!(starts(&tick_n(&mut c, 1, 0)), 1);
    assert_eq!(c.e.brk.unwrap().kind, "short");
}

#[test]
fn tray_extension_rejects_invalid_or_unavailable_timers_and_preserves_snooze_semantics() {
    let mut c = core(test_settings());
    let original = c.next_break();
    c.extend_break_countdown(4);
    assert_eq!(c.next_break(), original);
    c.settings.skip_difficulty = "hardcore".into();
    c.extend_break_countdown(1);
    assert_eq!(c.next_break(), original);
    c.settings.skip_difficulty = "balanced".into();
    c.pause(Some(30));
    assert_eq!(c.snapshot().can_extend_break, Some(false));
    c.extend_break_countdown(1);
    assert_eq!(c.next_break(), original);
    c.resume();
    c.extend_break_countdown(15);
    c.snooze(5);
    assert_eq!(c.next_break(), (300, false));
}

#[test]
fn tray_extensions_survive_saved_and_offline_restore_without_promoting_offline_changes() {
    let mut host = core(test_settings());
    host.e.work_secs = 45;
    host.extend_break_countdown(5);
    let mut restarted = core(test_settings());
    let saved = serde_json::from_value(serde_json::to_value(host.saved_state()).unwrap()).unwrap();
    assert!(restarted.restore(&saved, now_epoch()));
    assert_eq!(restarted.next_break(), (315, false));
    assert_eq!(restarted.snapshot().countdown_total_secs, Some(315));

    let mut offline = core(test_settings());
    offline.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::ZERO);
    offline.extend_break_countdown(1);
    assert_eq!(offline.next_break(), (375, false));
    let mut offline_restart = core(test_settings());
    offline_restart.restore_offline_checkpoint(
        &offline.offline_cadence(), &offline.snapshot(), 0, Duration::ZERO, false,
    );
    assert_eq!(offline_restart.next_break(), (375, false));
    let rejoined = offline_restart.rejoin_as_host("UTC".into(), now_epoch(), Stats::default());
    assert_eq!(rejoined.next_break(), (315, false));
    assert_eq!(rejoined.snapshot().countdown_total_secs, Some(315));
}

#[test]
fn tray_local_breaks_store_the_start_time() {
    let mut c = core(test_settings());
    let before = now_epoch();
    assert_eq!(starts(&c.take_break_now(None)), 1);
    let recorded = c.e.break_started_at.expect("record the local break start");
    assert!((before..=now_epoch()).contains(&recorded));
}

#[test]
fn tray_local_and_offline_completions_use_the_break_start_day() {
    use chrono::TimeZone;

    let before_midnight = Local.with_ymd_and_hms(2001, 7, 15, 23, 59, 59).earliest().unwrap();
    let start_day = before_midnight.format("%Y-%m-%d").to_string();
    for offline in [false, true] {
        let mut c = core(test_settings());
        if offline {
            let mut host = core(test_settings());
            host.group_zone = Some("UTC".into());
            c.resume_offline(Some(&host.offline_cadence()), &host.snapshot(), 0, Duration::ZERO);
        }
        assert_eq!(starts(&c.take_break_now(None)), 1);
        c.e.break_started_at = Some(before_midnight.timestamp());
        assert_eq!(ends(&tick_n(&mut c, 20, 0)), 1);
        assert_eq!(c.stats.days.len(), 1);
        assert_eq!(c.stats.days.get(&start_day).map(|day| day.breaks_taken), Some(1));
    }
}

#[test]
fn tray_pause_retains_frozen_work_and_its_original_denominator_after_restart() {
    let mut c = core(test_settings());
    c.e.work_secs = 22;
    c.pause(Some(30));
    let pause_deadline = c.e.pause.flatten().unwrap();
    let saved = saved_at(&c, 600);
    let mut restarted = core(test_settings());
    assert!(restarted.restore(&saved, pause_deadline - 600));
    restarted.group_now = Some(pause_deadline - 600);
    let snapshot = restarted.snapshot();
    assert_eq!(snapshot.paused_remaining_secs, Some(600));
    assert_eq!(snapshot.pause_total_secs, Some(1_800));
    assert_eq!(snapshot.next_break_in, 38);
    restarted.resume();
    assert_eq!(restarted.snapshot().pause_total_secs, None);
    assert_eq!(restarted.snapshot().next_break_in, 38);
}

#[test]
fn tray_pause_restart_excludes_frozen_time_from_idle_reset() {
    let mut c = core(test_settings());
    c.e.work_secs = 22;
    c.extend_break_countdown(1);
    c.pause(Some(30));
    let deadline = c.e.pause.flatten().unwrap();
    let saved = c.saved_state();

    let mut restarted = core(test_settings());
    assert!(restarted.restore(&saved, deadline + 60));
    assert_eq!(restarted.snapshot().phase, "working");
    assert_eq!(restarted.snapshot().next_break_in, 98);
    assert!(restarted.stats.days.is_empty());

    let mut restarted = core(test_settings());
    assert!(restarted.restore(&saved, deadline + 120));
    assert_eq!(restarted.snapshot().next_break_in, 60);
    assert_eq!(restarted.stats.today().natural_breaks, 1);
}

#[cfg(target_os = "macos")]
#[test]
fn tray_pause_until_tomorrow_uses_the_effective_schedule_zone() {
    let wall = chrono::DateTime::parse_from_rfc3339("2026-12-06T13:00:00Z").unwrap().timestamp();
    let mut c = core(test_settings());
    c.group_zone = Some("America/New_York".into());
    c.group_now = Some(50);
    c.pause_until_tomorrow_at(wall);
    assert_eq!(c.snapshot().pause_total_secs, Some(16 * 3600));
    assert_eq!(c.e.pause, Some(Some(50 + 16 * 3600)));

    // An offline device keeps the schedule zone independently of the statistics day.
    c.group_zone = None;
    c.offline_schedule_zone = Some("Asia/Shanghai".into());
    c.pause_until_tomorrow_at(wall);
    assert_eq!(c.snapshot().pause_total_secs, Some(3 * 3600));
}

#[cfg(target_os = "macos")]
#[test]
fn tray_pause_until_tomorrow_uses_manual_resume_when_midnight_does_not_exist() {
    let wall = chrono::DateTime::parse_from_rfc3339("2018-11-03T16:00:00Z").unwrap().timestamp();
    let mut c = core(test_settings());
    c.group_zone = Some("America/Sao_Paulo".into());
    c.group_now = Some(50);
    c.pause_until_tomorrow_at(wall);
    let snapshot = c.snapshot();
    assert_eq!(snapshot.paused_until, Some(-1));
    assert_eq!(snapshot.pause_total_secs, None);
}

#[test]
fn tray_group_pause_rebases_remaining_time_on_each_restart_without_extending() {
    let mut c = core(test_settings());
    c.group_now = Some(100);
    c.pause(Some(30));
    c.group_now = Some(200);
    let remaining = c.restore_group_pause(1800, 150).unwrap();
    assert_eq!(c.snapshot().paused_remaining_secs, Some(1_650));
    c.group_now = Some(270);
    let remaining = c.restore_group_pause(remaining, 1600).unwrap();
    assert_eq!(c.snapshot().pause_total_secs, Some(1_800));
    assert_eq!(c.snapshot().paused_remaining_secs, Some(50));
    assert_eq!(c.restore_group_pause(remaining, 70), None);
    assert_eq!(c.snapshot().pause_total_secs, None);
}
