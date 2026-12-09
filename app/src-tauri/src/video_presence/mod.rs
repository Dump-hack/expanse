mod ax;
mod session;
mod timeline;
mod visibility;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::engine::{Core, Effect};

use self::ax::Sample;
use self::timeline::{Position, Timeline};

const CADENCE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    running: bool,
    lan_restricted: bool,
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
        at: Instant,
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
            Some(Sample::Visible(progress)) if now.duration_since(at) < CADENCE => {
                self.timeline.observe(
                    at,
                    now,
                    Position {
                        source: progress.source,
                        current: progress.position,
                        duration: progress.duration,
                    },
                );
            }
            Some(Sample::Missing | Sample::Invisible | Sample::Untrusted) => {
                self.timeline.invalidate(now);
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

    pub(crate) fn restrict_for_lan(&self) {
        let mut state = self.0.state.lock().unwrap();
        if state.running {
            state.running = false;
            state.invalidate(Instant::now());
            self.0.wake.notify_one();
        }
        if !state.lan_restricted {
            state.timeline.interrupt_idle();
        }
        state.lan_restricted = true;
    }

    pub(crate) fn status(&self, enabled: bool) -> &'static str {
        if !enabled {
            return "disabled";
        }
        let state = self.0.state.lock().unwrap();
        let (restricted, failed) = (state.lan_restricted, state.worker_failed);
        drop(state);
        if restricted {
            return "lan_restricted";
        }
        if failed {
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
        let enabled = core.settings.video_playback_presence && !state.worker_failed;
        state.lan_restricted = false;
        if state.running != enabled {
            state.running = enabled;
            state.invalidate(now);
            self.0.wake.notify_one();
        }
        let has_exit = state.timeline.relevant_after_exit();
        let suspended = (enabled || has_exit)
            && (state.gate.known_inactive() || state.session == Some(session::State::Inactive))
            || (enabled && has_exit && state.session == Some(session::State::Unknown));
        if !enabled && !suspended && !state.timeline.relevant_after_exit() {
            return core.tick(input.unwrap_or(0), reason);
        }
        // Notifications and sampled invalidations share this lock with the
        // engine submission. No cross-process calls or effects run under it.
        let idle = state.timeline.idle(now, input, suspended);
        core.tick_with_idle(idle, reason)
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
        let observation = match &sample {
            None => "session gated",
            Some(Sample::Untrusted) => "accessibility unavailable",
            Some(Sample::Missing) => "supported player unavailable",
            Some(Sample::Unknown) => "player or window unconfirmed",
            Some(Sample::Invisible) => "video not visible",
            Some(Sample::Visible(_)) => "visible progress",
        };
        let mut state = shared.state.lock().unwrap();
        let now = Instant::now();
        state.accept(generation, session, sample, at, now);
        #[cfg(debug_assertions)]
        let diagnostic = (session, observation, state.timeline.watching(now));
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
                "video presence: session={session:?}, {observation}, permit={}",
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
}
