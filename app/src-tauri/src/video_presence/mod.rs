mod ax;
mod session;
mod timeline;
mod visibility;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::engine::{Core, Effect, TickIdle, AWAY_SECS};

use self::ax::Sample;
use self::timeline::{Position, Timeline};

const CADENCE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    running: bool,
    worker_failed: bool,
    generation: u64,
    gate: session::Gate,
    session: Option<session::State>,
    timeline: Timeline,
}

impl State {
    fn invalidate(&mut self, now: Instant) {
        self.generation = self.generation.wrapping_add(1);
        self.session = None;
        self.timeline.invalidate(now);
    }

    fn accept(
        &mut self,
        generation: u64,
        session: session::State,
        sample: Option<Sample>,
        _started_at: Instant,
        now: Instant,
    ) {
        if !self.running || self.generation != generation {
            return;
        }
        self.session = Some(session);
        if session != session::State::Interactive {
            self.timeline.invalidate(now);
            return;
        }
        match sample {
            Some(Sample::Visible(progress)) => {
                self.timeline.observe(
                    progress.observed_at,
                    now,
                    Position {
                        source: progress.source,
                        current: progress.position,
                        duration: progress.duration,
                    },
                );
            }
            Some(Sample::Missing | Sample::Preparing | Sample::Invisible | Sample::Untrusted) => {
                self.timeline.invalidate(now);
            }
            Some(Sample::Unknown(reason)) => {
                let _ = reason;
                self.timeline.expire(now);
            }
            _ => self.timeline.expire(now),
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

pub(crate) struct Controller(Arc<Shared>);

impl Controller {
    pub(crate) fn new() -> Self {
        #[cfg(debug_assertions)]
        ax::log_trust_identity();
        let shared = Arc::new(Shared::default());
        let reader = shared.clone();
        if std::thread::Builder::new()
            .name("expanse-video-presence".into())
            .spawn(move || observe(reader))
            .is_err()
        {
            shared.state.lock().unwrap().worker_failed = true;
        }
        let events = shared.clone();
        session::watch(move |event| {
            let mut state = events.state.lock().unwrap();
            state.gate.note(event);
            state.invalidate(Instant::now());
            events.wake.notify_one();
        });
        Self(shared)
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut state = self.0.state.lock().unwrap();
        self.update_running(&mut state, enabled, Instant::now());
    }

    fn update_running(&self, state: &mut State, enabled: bool, now: Instant) {
        let running = enabled && !state.worker_failed;
        if state.running != running {
            state.running = running;
            state.invalidate(now);
            self.0.wake.notify_one();
        }
    }

    pub(crate) fn status(&self, enabled: bool) -> &'static str {
        if !enabled {
            return "disabled";
        }
        if self.0.state.lock().unwrap().worker_failed {
            return "unavailable";
        }
        if !ax::trusted() {
            return "accessibility_required";
        }
        let state = self.0.state.lock().unwrap();
        match state.session {
            Some(session::State::Unknown | session::State::Inactive) => "session_unconfirmed",
            Some(session::State::Interactive) if state.timeline.watching(Instant::now()) => {
                "watching"
            }
            _ => "waiting",
        }
    }

    pub(crate) fn tick(
        &self,
        core: &mut Core,
        input: Option<u64>,
        reason: Option<String>,
    ) -> Vec<Effect> {
        let mut state = self.0.state.lock().unwrap();
        let now = Instant::now();
        self.update_running(&mut state, core.settings.video_playback_presence, now);
        // Notifications and sampled invalidations share this lock with the
        // engine submission. No cross-process calls or effects run under it.
        match state.playback_idle(now, input) {
            Some(idle) => core.tick_with_idle(idle, reason),
            None => core.tick(input.unwrap_or(0), reason),
        }
    }

    pub(crate) fn lan_activity(&self, enabled: bool, input: Option<u64>) -> Option<Instant> {
        let mut state = self.0.state.lock().unwrap();
        let now = Instant::now();
        self.update_running(&mut state, enabled, now);
        state.lan_activity(now, input)
    }
}

impl State {
    fn playback_idle(&mut self, now: Instant, input: Option<u64>) -> Option<TickIdle> {
        let has_exit = self.timeline.relevant_after_exit();
        if !self.running && !has_exit {
            return None;
        }
        let suspended = self.gate.known_inactive()
            || self.session == Some(session::State::Inactive)
            || (self.running && has_exit && self.session == Some(session::State::Unknown));
        Some(self.timeline.idle(now, input, suspended))
    }

    fn lan_activity(&mut self, now: Instant, input: Option<u64>) -> Option<Instant> {
        let idle = self.playback_idle(now, input)?;
        if !idle.effective.is_some_and(|age| age < AWAY_SECS) {
            return None;
        }
        // Keep a fresh permit ready as the peer's real input becomes idle.
        // The aggregator still prefers any recent real input over playback.
        self.timeline.active_until().filter(|until| *until > now)
    }
}

fn observe(shared: Arc<Shared>) {
    let mut reader = ax::Reader::new();
    #[cfg(debug_assertions)]
    let mut last_diagnostic = None;
    loop {
        let (generation, gate) = {
            let state = shared
                .wake
                .wait_while(shared.state.lock().unwrap(), |state| !state.running)
                .unwrap();
            (state.generation, state.gate)
        };
        let at = Instant::now();
        let session = gate.query();
        let sample = (session == session::State::Interactive).then(|| reader.sample());
        let session = if sample.is_some() {
            gate.query()
        } else {
            session
        };
        #[cfg(debug_assertions)]
        let (observation, reason) = match &sample {
            None => ("session gated", None),
            Some(Sample::Untrusted) => ("accessibility unavailable", None),
            Some(Sample::Missing) => ("supported player unavailable", None),
            Some(Sample::Preparing) => ("preparing player accessibility", None),
            Some(Sample::Unknown(reason)) => ("player or window unconfirmed", Some(*reason)),
            Some(Sample::Invisible) => ("video not visible", None),
            Some(Sample::Visible(_)) => ("visible progress", None),
        };
        let mut state = shared.state.lock().unwrap();
        let now = Instant::now();
        state.accept(generation, session, sample, at, now);
        #[cfg(debug_assertions)]
        let diagnostic = (session, observation, state.timeline.watching(now), reason);
        let delay = CADENCE.saturating_sub(now.duration_since(at));
        drop(
            shared
                .wake
                .wait_timeout_while(state, delay, |state| {
                    state.running && state.generation == generation
                })
                .unwrap(),
        );
        #[cfg(debug_assertions)]
        if last_diagnostic != Some(diagnostic) {
            last_diagnostic = Some(diagnostic);
            crate::log_debug!(
                "video presence: session={session:?}, {observation}, permit={}, reason={reason:?}",
                diagnostic.2
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_that_crosses_invalidation_cannot_restore_the_previous_permit() {
        let start = Instant::now();
        let mut state = State {
            running: true,
            ..State::default()
        };
        let at = |position| start + Duration::from_secs(position);
        let sample = |position| {
            Some(Sample::Visible(ax::Progress {
                observed_at: at(position),
                source: 1,
                position,
                duration: 300,
            }))
        };
        for position in 0..=2 {
            state.accept(
                0,
                session::State::Interactive,
                sample(position),
                at(position),
                at(position),
            );
        }
        assert!(state.timeline.watching(at(2)));
        assert_eq!(
            state.timeline.idle(at(2), Some(1000), false).effective,
            Some(0)
        );
        state.invalidate(at(4));
        state.accept(0, session::State::Interactive, sample(3), at(3), at(4));
        assert_eq!(state.session, None);
        assert!(!state.timeline.watching(at(4)));
        for position in 5..=7 {
            state.accept(
                1,
                session::State::Interactive,
                sample(position),
                at(position),
                at(position),
            );
            assert_eq!(state.timeline.watching(at(position)), position == 7);
        }
    }

    #[test]
    fn accessibility_preparation_revokes_the_previous_playing_permit() {
        let start = Instant::now();
        let mut state = State {
            running: true,
            ..State::default()
        };
        for position in 0..=2 {
            let at = start + Duration::from_secs(position);
            state.accept(
                0,
                session::State::Interactive,
                Some(Sample::Visible(ax::Progress {
                    observed_at: at,
                    source: 1,
                    position,
                    duration: 300,
                })),
                at,
                at,
            );
        }
        let after_restart = start + Duration::from_secs(3);
        assert!(state.timeline.watching(after_restart));
        state.accept(
            0,
            session::State::Interactive,
            Some(Sample::Preparing),
            after_restart,
            after_restart,
        );
        assert!(!state.timeline.watching(after_restart));
    }

    #[test]
    fn lan_keeps_playback_evidence_across_the_input_threshold_and_exit_grace() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut state = State {
            running: true,
            ..State::default()
        };
        for position in 0..=2 {
            state.accept(
                0,
                session::State::Interactive,
                Some(Sample::Visible(ax::Progress {
                    observed_at: at(position),
                    source: 1,
                    position,
                    duration: 900,
                })),
                at(position),
                at(position),
            );
        }
        assert_eq!(state.lan_activity(at(2), Some(1)), Some(at(7)));
        assert_eq!(state.lan_activity(at(2), Some(600)), Some(at(7)));
        assert_eq!(state.lan_activity(at(66), Some(664)), Some(at(67)));
        assert_eq!(state.lan_activity(at(67), Some(665)), None);
    }
    #[test]
    fn slow_polling_accepts_fresh_reads_but_does_not_refresh_old_positions() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut state = State {
            running: true,
            ..State::default()
        };
        for second in 0..=2 {
            let observed_at = at(second + 3);
            state.accept(
                0,
                session::State::Interactive,
                Some(Sample::Visible(ax::Progress {
                    observed_at,
                    source: 1,
                    position: second,
                    duration: 300,
                })),
                at(second),
                observed_at,
            );
        }
        assert!(state.timeline.watching(at(5)));
        state.accept(
            0,
            session::State::Interactive,
            Some(Sample::Visible(ax::Progress {
                observed_at: at(5),
                source: 1,
                position: 3,
                duration: 300,
            })),
            at(5),
            at(11),
        );
        assert!(!state.timeline.watching(at(11)));
    }
}
