//! Public macOS observations only. The signals do not establish media playback,
//! window occlusion, or whether the current console session is unlocked.

use serde::Serialize;
use std::ffi::c_void;
use std::ptr;

#[derive(Debug, Serialize)]
pub struct Signals {
    pub input_idle_seconds: Option<f64>,
    pub session_on_console: Option<bool>,
    pub session_login_done: Option<bool>,
    pub displays: Option<Vec<Display>>,
    pub windows: Option<Vec<Window>>,
    pub default_audio_output: Option<AudioOutput>,
    pub audio_processes: Option<Vec<AudioProcess>>,
    pub power_assertions: Option<Vec<PowerAssertions>>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn from_raw(raw: RawRect) -> Self {
        Self {
            x: raw.origin.x,
            y: raw.origin.y,
            width: raw.size.width,
            height: raw.size.height,
        }
    }

    fn overlaps(self, other: Self) -> bool {
        self.x.max(other.x) < (self.x + self.width).min(other.x + other.width)
            && self.y.max(other.y) < (self.y + self.height).min(other.y + other.height)
    }
}

#[derive(Debug, Serialize)]
pub struct Display {
    pub id: u32,
    pub asleep: bool,
    pub bounds: Rect,
}

#[derive(Debug, Serialize)]
pub struct Window {
    pub pid: u32,
    pub id: u32,
    pub layer: Option<i64>,
    pub on_screen: Option<bool>,
    pub bounds: Option<Rect>,
    pub display_ids: Option<Vec<u32>>,
}

#[derive(Debug, Serialize)]
pub struct AudioOutput {
    pub device_id: u32,
    pub running_somewhere: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct AudioProcess {
    pub object_id: u32,
    pub pid: u32,
    pub running_output: Option<bool>,
    pub output_device_ids: Option<Vec<u32>>,
}

#[derive(Debug, Serialize)]
pub struct PowerAssertions {
    pub pid: u32,
    pub count: usize,
    pub prevent_idle_display_sleep: usize,
    pub prevent_idle_system_sleep: usize,
}

/// Record the current process's permission status without prompting or querying another app.
pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub fn sample(pids: &[u32]) -> Signals {
    let session = session_flags();
    let input_idle_seconds = session.and_then(|_| {
        let idle = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
        (idle >= 0.0 && idle < u64::MAX as f64).then_some(idle)
    });
    let (session_on_console, session_login_done) = session.unwrap_or_default();
    let displays = displays();
    let windows = windows(pids, displays.as_deref());

    Signals {
        input_idle_seconds,
        session_on_console,
        session_login_done,
        displays,
        windows,
        default_audio_output: default_audio_output(),
        audio_processes: audio_processes(pids),
        power_assertions: power_assertions(pids),
    }
}

type CfRef = *const c_void;
const SINT64: isize = 4; // kCFNumberSInt64Type
const UTF8: u32 = 0x0800_0100; // kCFStringEncodingUTF8

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
}

// Owns one reference obtained from a CoreFoundation Create/Copy API.
struct OwnedCf(CfRef);

impl OwnedCf {
    fn new(value: CfRef) -> Option<Self> {
        (!value.is_null()).then(|| Self(value))
    }

    fn static_string(bytes: &'static [u8]) -> Option<Self> {
        // A byte slice is passed with an explicit length. CF copies its data.
        Self::new(unsafe {
            CFStringCreateWithBytes(ptr::null(), bytes.as_ptr(), bytes.len() as isize, UTF8, 0)
        })
    }

    fn number(value: i64) -> Option<Self> {
        Self::new(unsafe { CFNumberCreate(ptr::null(), SINT64, (&value as *const i64).cast()) })
    }
}

impl Drop for OwnedCf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) };
    }
}

fn field(dictionary: CfRef, key: CfRef) -> Option<CfRef> {
    if dictionary.is_null()
        || key.is_null()
        || unsafe { CFGetTypeID(dictionary) != CFDictionaryGetTypeID() }
    {
        return None;
    }
    let value = unsafe { CFDictionaryGetValue(dictionary, key) };
    (!value.is_null()).then_some(value)
}

fn integer(value: CfRef) -> Option<i64> {
    if value.is_null() || unsafe { CFGetTypeID(value) != CFNumberGetTypeID() } {
        return None;
    }
    let mut result = 0_i64;
    let ok = unsafe { CFNumberGetValue(value, SINT64, (&mut result as *mut i64).cast()) };
    (ok != 0).then_some(result)
}

fn boolean(value: CfRef) -> Option<bool> {
    if value.is_null() {
        return None;
    }
    if unsafe { CFGetTypeID(value) == CFBooleanGetTypeID() } {
        Some(unsafe { CFBooleanGetValue(value) != 0 })
    } else {
        match integer(value) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        }
    }
}

fn array_count(array: CfRef) -> Option<isize> {
    if array.is_null() || unsafe { CFGetTypeID(array) != CFArrayGetTypeID() } {
        return None;
    }
    Some(unsafe { CFArrayGetCount(array) })
}

fn session_flags() -> Option<(Option<bool>, Option<bool>)> {
    let session = OwnedCf::new(unsafe { CGSessionCopyCurrentDictionary() })?;

    // The literal names mirror the public CFSTR macros in CGSession.h.
    let flag = |key| {
        let key = OwnedCf::static_string(key)?;
        boolean(field(session.0, key.0)?)
    };
    Some((
        flag(b"kCGSSessionOnConsoleKey"),
        flag(b"kCGSessionLoginDoneKey"),
    ))
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawRect {
    origin: RawPoint,
    size: RawSize,
}

fn displays() -> Option<Vec<Display>> {
    let mut count = 0_u32;
    if unsafe { CGGetActiveDisplayList(0, ptr::null_mut(), &mut count) } != 0 {
        return None;
    }
    if count == 0 {
        return Some(Vec::new());
    }

    let mut ids = vec![0_u32; count as usize];
    let mut returned_count = 0_u32;
    if unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut returned_count) } != 0
        || returned_count > count
    {
        return None;
    }
    ids.truncate(returned_count as usize);
    ids.sort_unstable();
    Some(
        ids.into_iter()
            .map(|id| Display {
                id,
                asleep: unsafe { CGDisplayIsAsleep(id) != 0 },
                bounds: Rect::from_raw(unsafe { CGDisplayBounds(id) }),
            })
            .collect(),
    )
}

fn windows(pids: &[u32], displays: Option<&[Display]>) -> Option<Vec<Window>> {
    if pids.is_empty() {
        return Some(Vec::new());
    }

    // OptionAll is zero. Also ask for off-screen windows to observe Hide and
    // window changes, while excluding desktop background elements.
    const EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
    let list = OwnedCf::new(unsafe { CGWindowListCopyWindowInfo(EXCLUDE_DESKTOP_ELEMENTS, 0) })?;
    let mut result = Vec::new();
    for index in 0..array_count(list.0)? {
        let item = unsafe { CFArrayGetValueAtIndex(list.0, index) };
        let number = |key| field(item, key).and_then(integer);
        let Some(pid) = number(unsafe { kCGWindowOwnerPID })
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| pids.contains(pid))
        else {
            continue;
        };
        let Some(id) = number(unsafe { kCGWindowNumber }).and_then(|id| u32::try_from(id).ok())
        else {
            continue;
        };

        let bounds = field(item, unsafe { kCGWindowBounds }).and_then(|value| {
            if unsafe { CFGetTypeID(value) != CFDictionaryGetTypeID() } {
                return None;
            }
            let mut raw = RawRect::default();
            unsafe { CGRectMakeWithDictionaryRepresentation(value, &mut raw) }
                .then(|| Rect::from_raw(raw))
        });
        let display_ids = bounds.zip(displays).map(|(bounds, displays)| {
            displays
                .iter()
                .filter(|display| bounds.overlaps(display.bounds))
                .map(|display| display.id)
                .collect()
        });

        // Do not request a dictionary description or read unrelated entries.
        result.push(Window {
            pid,
            id,
            layer: number(unsafe { kCGWindowLayer }),
            // CGWindow.h specifies that omitting this key means off-screen.
            on_screen: match field(item, unsafe { kCGWindowIsOnscreen }) {
                Some(value) => boolean(value),
                None => Some(false),
            },
            bounds,
            display_ids,
        });
    }
    result.sort_unstable_by_key(|window| (window.pid, window.id));
    Some(result)
}

#[repr(C)]
struct AudioAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

const SYSTEM_AUDIO_OBJECT: u32 = 1;
const GLOBAL: u32 = u32::from_be_bytes(*b"glob");
const OUTPUT: u32 = u32::from_be_bytes(*b"outp");

fn audio_address(selector: [u8; 4], scope: u32) -> AudioAddress {
    AudioAddress {
        selector: u32::from_be_bytes(selector),
        scope,
        element: 0, // kAudioObjectPropertyElementMain
    }
}

fn audio_word(object: u32, selector: [u8; 4]) -> Option<u32> {
    let address = audio_address(selector, GLOBAL);
    let mut size = size_of::<u32>() as u32;
    let mut result = 0_u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            &mut size,
            (&mut result as *mut u32).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<u32>()).then_some(result)
}

fn audio_objects(object: u32, selector: [u8; 4], scope: u32) -> Option<Vec<u32>> {
    let address = audio_address(selector, scope);
    if unsafe { AudioObjectHasProperty(object, &address) } == 0 {
        return None;
    }

    // CoreAudio can change the list between the size query and the read.
    // Retry with a fresh buffer once if the original read fails.
    let width = size_of::<u32>() as u32;
    for _ in 0..2 {
        let mut bytes = 0_u32;
        let size_status =
            unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut bytes) };
        if size_status != 0 || !bytes.is_multiple_of(width) {
            return None;
        }
        if bytes == 0 {
            return Some(Vec::new());
        }
        let mut ids = vec![0_u32; (bytes / width) as usize];
        let mut used = bytes;
        let data_status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut used,
                ids.as_mut_ptr().cast(),
            )
        };
        if data_status == 0 && used <= bytes && used.is_multiple_of(width) {
            ids.truncate((used / width) as usize);
            ids.sort_unstable();
            return Some(ids);
        }
    }
    None
}

fn default_audio_output() -> Option<AudioOutput> {
    let device_id = audio_word(SYSTEM_AUDIO_OBJECT, *b"dOut").filter(|id| *id != 0)?;
    Some(AudioOutput {
        device_id,
        running_somewhere: audio_word(device_id, *b"gone").map(|raw| raw != 0),
    })
}

fn audio_processes(pids: &[u32]) -> Option<Vec<AudioProcess>> {
    // Query the optional process selector before reading it. It is absent on
    // Catalina and other pre-14.2 systems, where device activity still works.
    let objects = audio_objects(SYSTEM_AUDIO_OBJECT, *b"prs#", GLOBAL)?;
    let mut processes = Vec::new();
    for object_id in objects {
        // The SDK property is a signed pid_t with the same width as the word.
        let Some(pid) = audio_word(object_id, *b"ppid").filter(|pid| pids.contains(pid)) else {
            continue;
        };
        processes.push(AudioProcess {
            object_id,
            pid,
            running_output: audio_word(object_id, *b"piro").map(|raw| raw != 0),
            output_device_ids: audio_objects(object_id, *b"pdv#", OUTPUT),
        });
    }
    processes.sort_unstable_by_key(|process| (process.pid, process.object_id));
    Some(processes)
}

fn power_assertions(pids: &[u32]) -> Option<Vec<PowerAssertions>> {
    if pids.is_empty() {
        return Some(Vec::new());
    }

    let mut dictionary = ptr::null();
    let status = unsafe { IOPMCopyAssertionsByProcess(&mut dictionary) };
    let dictionary = OwnedCf::new(dictionary)?;
    if status != 0 || unsafe { CFGetTypeID(dictionary.0) != CFDictionaryGetTypeID() } {
        return None;
    }

    let type_key = OwnedCf::static_string(b"AssertType")?;
    let display_type = OwnedCf::static_string(b"PreventUserIdleDisplaySleep")?;
    let system_type = OwnedCf::static_string(b"PreventUserIdleSystemSleep")?;
    let mut result = Vec::new();
    for &pid in pids {
        let key = OwnedCf::number(i64::from(pid))?;
        let mut row = PowerAssertions {
            pid,
            count: 0,
            prevent_idle_display_sleep: 0,
            prevent_idle_system_sleep: 0,
        };

        // The output is grouped by the process that *owns* each assertion.
        // In particular this does not attribute an audio daemon's assertion
        // to the player, nor are private keys or arbitrary names consulted.
        if let Some(items) = field(dictionary.0, key.0) {
            let count = array_count(items)?;
            row.count = count as usize;
            for index in 0..count {
                let item = unsafe { CFArrayGetValueAtIndex(items, index) };
                if let Some(kind) = field(item, type_key.0) {
                    if unsafe { CFEqual(kind, display_type.0) } != 0 {
                        row.prevent_idle_display_sleep += 1;
                    }
                    if unsafe { CFEqual(kind, system_type.0) } != 0 {
                        row.prevent_idle_system_sleep += 1;
                    }
                }
            }
        }
        result.push(row);
    }
    Some(result)
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFGetTypeID(value: CfRef) -> usize;
    fn CFRelease(value: CfRef);
    fn CFEqual(first: CfRef, second: CfRef) -> u8;
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(value: CfRef) -> isize;
    fn CFArrayGetValueAtIndex(value: CfRef, index: isize) -> CfRef;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDictionaryGetValue(dictionary: CfRef, key: CfRef) -> CfRef;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: CfRef) -> u8;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(value: CfRef, kind: isize, out: *mut c_void) -> u8;
    fn CFNumberCreate(allocator: CfRef, kind: isize, value: *const c_void) -> CfRef;
    fn CFStringCreateWithBytes(
        allocator: CfRef,
        bytes: *const u8,
        count: isize,
        encoding: u32,
        external: u8,
    ) -> CfRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> CfRef;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayIsAsleep(display: u32) -> i32;
    fn CGDisplayBounds(display: u32) -> RawRect;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CfRef;
    fn CGRectMakeWithDictionaryRepresentation(dictionary: CfRef, out: *mut RawRect) -> bool;
    static kCGWindowOwnerPID: CfRef;
    static kCGWindowNumber: CfRef;
    static kCGWindowLayer: CfRef;
    static kCGWindowIsOnscreen: CfRef;
    static kCGWindowBounds: CfRef;
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectHasProperty(object: u32, address: *const AudioAddress) -> u8;
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const AudioAddress,
        qualifier_size: u32,
        qualifier_data: *const c_void,
        data_size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const AudioAddress,
        qualifier_size: u32,
        qualifier_data: *const c_void,
        data_size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMCopyAssertionsByProcess(out: *mut CfRef) -> i32;
}
