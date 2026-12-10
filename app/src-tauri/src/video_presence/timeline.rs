use std::time::{Duration, Instant};

use crate::engine::TickIdle;

pub(super) const FRESH_FOR: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub(super) source: u64,
    pub(super) current: u64,
    pub(super) duration: u64,
}

#[derive(Default)]
enum IdleContinuity {
    #[default]
    Uninterrupted,
    Unknown,
    ConfirmedSince(Instant),
}

#[derive(Default)]
pub(super) struct Timeline {
    previous: Option<(Instant, Position)>,
    last_advance: Option<Instant>,
    advances: u8,
    expires: Option<Instant>,
    applied: bool,
    exit: Option<Instant>,
    continuity: IdleContinuity,
}

impl Timeline {
    pub(super) fn expire(&mut self, now: Instant) {
        if let Some(deadline) = self.expires.filter(|deadline| now >= *deadline) {
            self.invalidate(deadline);
        }
    }

    pub(super) fn invalidate(&mut self, at: Instant) {
        if self.applied {
            if let Some(deadline) = self.expires {
                let exit = at.min(deadline);
                self.exit = Some(exit);
                self.continuity = IdleContinuity::ConfirmedSince(exit);
            }
        }
        self.applied = false;
        self.expires = None;
        self.previous = None;
        self.last_advance = None;
        self.advances = 0;
    }

    pub(super) fn observe(&mut self, at: Instant, now: Instant, position: Position) {
        self.expire(now);
        if at > now
            || now.saturating_duration_since(at) >= FRESH_FOR
            || self.exit.is_some_and(|exit| at <= exit)
            || self
                .previous
                .is_some_and(|(previous_at, _)| at <= previous_at)
        {
            return;
        }
        if position.duration == 0 || position.current >= position.duration {
            self.invalidate(at);
            return;
        }
        if let Some((before, previous)) = self.previous {
            let elapsed = at.duration_since(before);
            let step = position.current.checked_sub(previous.current);
            let same_source =
                position.source == previous.source && position.duration == previous.duration;
            let plausible =
                step.is_some_and(|step| step as f64 <= 2.0 * elapsed.as_secs_f64() + 1.0);
            if !same_source || !plausible || elapsed >= FRESH_FOR {
                self.invalidate(at);
            } else if step.is_some_and(|step| step > 0) {
                if self
                    .last_advance
                    .is_some_and(|last| at.duration_since(last) >= FRESH_FOR)
                {
                    self.advances = 0;
                }
                self.last_advance = Some(at);
                self.advances = self.advances.saturating_add(1);
                if self.advances >= 2 {
                    self.expires = Some(at + FRESH_FOR);
                }
            }
        }
        self.previous = Some((at, position));
    }

    pub(super) fn watching(&self, now: Instant) -> bool {
        self.expires.is_some_and(|deadline| now < deadline)
    }

    pub(super) fn relevant_after_exit(&self) -> bool {
        self.exit.is_some()
    }

    pub(super) fn active_until(&self) -> Option<Instant> {
        self.expires.or_else(|| self.exit.map(|exit| {
            exit + Duration::from_secs(crate::engine::AWAY_SECS)
        }))
    }

    fn interrupt_idle(&mut self) {
        self.continuity = IdleContinuity::Unknown;
    }

    pub(super) fn idle(&mut self, now: Instant, input: Option<u64>, suspended: bool) -> TickIdle {
        self.expire(now);
        if suspended {
            self.invalidate(now);
            self.interrupt_idle();
            return TickIdle {
                input,
                effective: None,
                natural: None,
            };
        }
        if self.watching(now) {
            self.applied = true;
            self.exit = None;
            self.continuity = IdleContinuity::Uninterrupted;
            return TickIdle {
                input,
                effective: Some(0),
                natural: Some(0),
            };
        }
        let Some(input_seconds) = input else {
            self.interrupt_idle();
            return TickIdle::from_input(None);
        };
        let natural = match self.continuity {
            IdleContinuity::Uninterrupted => input_seconds,
            IdleContinuity::Unknown => {
                self.continuity = IdleContinuity::ConfirmedSince(now);
                0
            }
            IdleContinuity::ConfirmedSince(since) => {
                input_seconds.min(now.saturating_duration_since(since).as_secs())
            }
        };
        let effective = self.exit.map_or(input_seconds, |exit| {
            let since_exit = now.saturating_duration_since(exit).as_secs();
            if input_seconds < since_exit && natural == input_seconds {
                self.exit = None;
            }
            input_seconds.min(since_exit)
        });
        if self.exit.is_none() && natural == input_seconds {
            self.continuity = IdleContinuity::Uninterrupted;
        }
        TickIdle {
            input,
            effective: Some(effective),
            natural: Some(natural),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn position(current: u64) -> Position {
        Position {
            source: 1,
            current,
            duration: 1800,
        }
    }

    fn after(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn stationary_values_never_extend_playback_and_old_idle_is_not_backdated() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        for second in 0..=4 {
            let at = after(start, second);
            episode.observe(at, at, position(second / 2));
        }
        let watching = episode.idle(after(start, 4), Some(900), false);
        assert_eq!(watching.effective, Some(0));
        assert_eq!(watching.input, Some(900));
        let at = after(start, 8);
        episode.observe(at, at, position(2));
        assert!(episode.watching(at));
        let at = after(start, 69);
        assert!(!episode.watching(at));
        assert_eq!(episode.idle(at, Some(965), false).effective, Some(60));
    }

    #[test]
    fn a_seek_retires_old_permit_and_uses_two_new_advances() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        for second in 0..=2 {
            let at = after(start, second);
            episode.observe(at, at, position(second));
        }
        assert_eq!(
            episode.idle(after(start, 2), Some(901), false).effective,
            Some(0)
        );
        let at = after(start, 3);
        episode.observe(at, at, position(800));
        assert!(!episode.watching(at));
        for second in 4..=5 {
            let at = after(start, second);
            episode.observe(at, at, position(797 + second));
            assert_eq!(episode.watching(at), second == 5);
        }
    }

    #[test]
    fn reaching_the_duration_retires_playback_at_that_observation() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        for second in 0..=2 {
            let at = after(start, second);
            episode.observe(at, at, position(1797 + second));
        }
        assert_eq!(
            episode.idle(after(start, 2), Some(900), false).effective,
            Some(0)
        );
        let ended = after(start, 3);
        episode.observe(ended, ended, position(1800));
        let still_ended = after(start, 62);
        episode.observe(still_ended, still_ended, position(1800));
        assert_eq!(
            episode.idle(still_ended, Some(960), false).effective,
            Some(59)
        );
        assert_eq!(
            episode.idle(after(start, 63), Some(961), false).effective,
            Some(60)
        );
    }

    #[test]
    fn unknown_input_breaks_natural_rest_continuity_without_restarting_away_grace() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        for second in 0..=2 {
            let at = after(start, second);
            episode.observe(at, at, position(second));
        }
        episode.idle(after(start, 2), Some(900), false);
        episode.invalidate(after(start, 3));
        episode.idle(after(start, 100), None, false);
        let restored = episode.idle(after(start, 400), Some(1300), false);
        assert_eq!(restored.effective, Some(397));
        assert_eq!(restored.natural, Some(0));
        assert_eq!(
            episode.idle(after(start, 700), Some(1600), false).natural,
            Some(300)
        );
    }

    #[test]
    fn unknown_input_without_a_video_also_blocks_backdated_natural_rest() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        episode.idle(start, None, false);
        let restored = episode.idle(after(start, 310), Some(900), false);
        assert_eq!(restored.effective, Some(900));
        assert_eq!(restored.natural, Some(0));
        assert_eq!(
            episode.idle(after(start, 609), Some(1199), false).natural,
            Some(299)
        );
        assert_eq!(
            episode.idle(after(start, 610), Some(1200), false).natural,
            Some(300)
        );
    }

    #[test]
    fn twenty_minutes_of_advancing_playback_does_not_accumulate_effective_idle() {
        let start = Instant::now();
        let mut episode = Timeline::default();
        for second in 0..=1200 {
            let at = after(start, second);
            episode.observe(at, at, position(second));
            let idle = episode.idle(at, Some(second), false);
            assert_eq!(idle.input, Some(second));
            if second >= 2 {
                assert_eq!(idle.effective, Some(0));
                assert_eq!(idle.natural, Some(0));
            }
        }
        let idle = |episode: &mut Timeline, second| {
            episode.idle(after(start, second), Some(second), false)
        };
        assert_eq!(idle(&mut episode, 1264).effective, Some(59));
        assert_eq!(idle(&mut episode, 1265).effective, Some(60));
        assert_eq!(idle(&mut episode, 2104).natural, Some(899));
        assert_eq!(idle(&mut episode, 2105).natural, Some(900));
    }
}
