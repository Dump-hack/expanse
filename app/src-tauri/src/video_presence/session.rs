use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use objc2::rc::Retained;
use objc2::{class, msg_send};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{ns_string, NSNotificationCenter, NSNotificationName, NSOperationQueue};

#[derive(Clone, Copy)]
pub(super) enum Event {
    Unlocked,
    Locked,
    Departed,
    Returned,
    Sleeping,
    Waking,
    DisplaySleeping,
    DisplayWaking,
    SpaceChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Interactive,
    Inactive,
    Unknown,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Gate {
    lock_notification: Option<bool>,
    session_away: bool,
    system_sleeping: bool,
}

impl Gate {
    pub(super) fn note(&mut self, event: Event) {
        match event {
            Event::Locked => self.lock_notification = Some(true),
            Event::Unlocked => self.lock_notification = Some(false),
            Event::Departed => {
                self.session_away = true;
                self.lock_notification = None;
            }
            Event::Returned => self.session_away = false,
            Event::Sleeping => {
                self.system_sleeping = true;
                self.lock_notification = None;
            }
            Event::Waking => self.system_sleeping = false,
            Event::DisplaySleeping | Event::DisplayWaking | Event::SpaceChanged => {}
        }
    }

    pub(super) fn known_inactive(self) -> bool {
        self.system_sleeping || self.session_away || self.lock_notification == Some(true)
    }

    pub(super) fn query(self) -> State {
        if self.known_inactive() {
            return State::Inactive;
        }
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
        }
        let raw = unsafe { CGSessionCopyCurrentDictionary() };
        if raw.is_null() {
            return State::Unknown;
        }
        let dictionary = unsafe { CFDictionary::<CFString, CFType>::wrap_under_create_rule(raw) };
        let flag = |name: &str| {
            dictionary.find(CFString::new(name)).and_then(|value| {
                value.downcast::<CFBoolean>().map(bool::from).or_else(|| {
                    value
                        .downcast::<CFNumber>()
                        .and_then(|n| n.to_i64())
                        .map(|n| n != 0)
                })
            })
        };
        let on_console = flag("kCGSSessionOnConsoleKey");
        let logged_in = flag("kCGSessionLoginDoneKey");
        // This field and the distributed notification names are runtime hints
        // on macOS. Missing data is not affirmative evidence of an unlock.
        let lock_field = flag("CGSSessionScreenIsLocked");
        self.evaluate(on_console, logged_in, lock_field)
    }

    fn evaluate(
        self,
        on_console: Option<bool>,
        logged_in: Option<bool>,
        lock_field: Option<bool>,
    ) -> State {
        if self.known_inactive()
            || on_console == Some(false)
            || logged_in == Some(false)
            || lock_field == Some(true)
        {
            State::Inactive
        } else if on_console == Some(true)
            && logged_in == Some(true)
            && (lock_field == Some(false) || self.lock_notification == Some(false))
        {
            State::Interactive
        } else {
            State::Unknown
        }
    }
}

pub(super) fn watch(note: impl Fn(Event) + Clone + Send + 'static) {
    fn add(
        center: &NSNotificationCenter,
        name: &NSNotificationName,
        event: Event,
        note: impl Fn(Event) + Send + 'static,
    ) {
        let callback = block2::RcBlock::new(move |_| note(event));
        unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &callback,
            );
        }
    }

    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // Registered once during application setup. Each center retains its blocks.
    let names = unsafe {
        [
            (
                NSWorkspaceSessionDidResignActiveNotification,
                Event::Departed,
            ),
            (
                NSWorkspaceSessionDidBecomeActiveNotification,
                Event::Returned,
            ),
            (NSWorkspaceWillSleepNotification, Event::Sleeping),
            (NSWorkspaceDidWakeNotification, Event::Waking),
            (
                NSWorkspaceScreensDidSleepNotification,
                Event::DisplaySleeping,
            ),
            (NSWorkspaceScreensDidWakeNotification, Event::DisplayWaking),
            (
                NSWorkspaceActiveSpaceDidChangeNotification,
                Event::SpaceChanged,
            ),
        ]
    };
    for (name, event) in names {
        add(&center, name, event, note.clone());
    }
    // NSDistributedNotificationCenter derives from NSNotificationCenter.
    let distributed: Retained<NSNotificationCenter> =
        unsafe { msg_send![class!(NSDistributedNotificationCenter), defaultCenter] };
    add(
        &distributed,
        ns_string!("com.apple.screenIsLocked"),
        Event::Locked,
        note.clone(),
    );
    add(
        &distributed,
        ns_string!("com.apple.screenIsUnlocked"),
        Event::Unlocked,
        note,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_lock_state_requires_unlock_and_a_confirmed_console() {
        let mut gate = Gate::default();
        assert_eq!(gate.evaluate(Some(true), Some(true), None), State::Unknown);
        gate.note(Event::Unlocked);
        assert_eq!(gate.evaluate(None, Some(true), None), State::Unknown);
        assert_eq!(
            gate.evaluate(Some(true), Some(true), None),
            State::Interactive
        );
        assert_eq!(
            gate.evaluate(Some(true), Some(true), Some(true)),
            State::Inactive
        );
        gate.note(Event::Locked);
        assert_eq!(
            gate.evaluate(Some(true), Some(true), Some(false)),
            State::Inactive
        );
    }

    #[test]
    fn waking_or_returning_cannot_reuse_an_earlier_unlock_hint() {
        let mut gate = Gate::default();
        for (inactive, resume) in [
            (Event::Sleeping, Event::Waking),
            (Event::Departed, Event::Returned),
        ] {
            gate.note(Event::Unlocked);
            gate.note(inactive);
            assert_eq!(gate.evaluate(Some(true), Some(true), None), State::Inactive);
            gate.note(resume);
            assert_eq!(gate.evaluate(Some(true), Some(true), None), State::Unknown);
        }
    }
}
