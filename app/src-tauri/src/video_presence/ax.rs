//! Bounded, read-only Accessibility queries for the validated Bilibili build.

use super::visibility::{self, Hit, Rect, Visibility};
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFType, CFTypeID, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::{CGPoint, CGSize};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{c_char, c_void, CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};

const BUNDLE_ID: &str = "com.bilibili.bilibiliPC";
const BUNDLE_PATH: &str = "/Applications/哔哩哔哩.app";
const EXECUTABLE_PATH: &str = "/Applications/哔哩哔哩.app/Contents/MacOS/哔哩哔哩";
const PLAYER_LABEL: &str = "哔哩哔哩播放器";
const IPC_TIMEOUT_SECONDS: f32 = 0.04;
const SAMPLE_BUDGET: Duration = Duration::from_millis(700);
const MAX_DEPTH: usize = 19;
const MAX_NODES: usize = 260;
const MAX_CHILDREN: usize = 40;

const AX_SUCCESS: i32 = 0;
const AX_POINT: u32 = 1;
const AX_SIZE: u32 = 2;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, timeout_seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        name: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementGetAttributeValueCount(
        element: CFTypeRef,
        name: CFStringRef,
        count: *mut isize,
    ) -> i32;
    fn AXUIElementCopyAttributeValues(
        element: CFTypeRef,
        name: CFStringRef,
        start: isize,
        count: isize,
        values: *mut CFArrayRef,
    ) -> i32;
    fn AXUIElementCopyElementAtPosition(
        element: CFTypeRef,
        x: f32,
        y: f32,
        hit: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut i32) -> i32;
    fn AXValueGetTypeID() -> CFTypeID;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, value_ptr: *mut c_void) -> u8;
}

pub(super) fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub(super) enum Sample {
    Untrusted,
    Missing,
    Unknown,
    Invisible,
    Visible(Progress),
}

pub(super) struct Progress {
    pub(super) source: u64,
    pub(super) position: u64,
    pub(super) duration: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct Process {
    pid: i32,
    launched_at: f64,
}

struct RunningPlayer {
    process: Process,
    executable: PathBuf,
    hidden: bool,
}

fn running_player() -> Result<Option<RunningPlayer>, ()> {
    objc2::rc::autoreleasepool(|_| unsafe {
        // NSRunningApplication's query methods are thread-safe. Keep all borrowed
        // Objective-C values on this worker and within this autorelease pool.
        let bundle_id = objc2_foundation::NSString::from_str(BUNDLE_ID);
        let apps: *mut AnyObject = msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*bundle_id];
        if apps.is_null() {
            return Err(());
        }
        let count: usize = msg_send![apps, count];
        if count == 0 {
            return Ok(None);
        }
        if count != 1 {
            return Err(());
        }
        let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
        if app.is_null() {
            return Err(());
        }
        let terminated: bool = msg_send![app, isTerminated];
        if terminated {
            return Ok(None);
        }
        let pid: i32 = msg_send![app, processIdentifier];
        let date: *mut AnyObject = msg_send![app, launchDate];
        let url: *mut AnyObject = msg_send![app, executableURL];
        if pid <= 0 || date.is_null() || url.is_null() {
            return Err(());
        }
        let launched_at: f64 = msg_send![date, timeIntervalSinceReferenceDate];
        let bytes: *const c_char = msg_send![url, fileSystemRepresentation];
        if !launched_at.is_finite() || bytes.is_null() {
            return Err(());
        }
        let executable = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(bytes).to_bytes()));
        let hidden: bool = msg_send![app, isHidden];
        Ok(Some(RunningPlayer {
            process: Process { pid, launched_at },
            executable,
            hidden,
        }))
    })
}

fn is_supported(executable: &Path) -> bool {
    let Ok(expected) = Path::new(EXECUTABLE_PATH).canonicalize() else {
        return false;
    };
    if executable.canonicalize().ok().as_ref() != Some(&expected) {
        return false;
    }
    let info = Path::new(BUNDLE_PATH).join("Contents/Info.plist");
    let Ok(value) = plist::Value::from_file(info) else {
        return false;
    };
    let Some(info) = value.as_dictionary() else {
        return false;
    };
    let field = |name: &str| info.get(name).and_then(plist::Value::as_string);
    field("CFBundleIdentifier") == Some(BUNDLE_ID)
        && field("CFBundleShortVersionString") == Some("1.17.1")
        && field("CFBundleVersion") == Some("1.17.1.4421")
}

fn owned(value: CFTypeRef) -> Option<CFType> {
    (!value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
}

fn is_element(value: &CFType) -> bool {
    value.type_of() == unsafe { AXUIElementGetTypeID() }
}

struct Queries {
    deadline: Instant,
}

impl Queries {
    fn open(&self) -> bool {
        Instant::now() < self.deadline
    }

    fn attribute(&self, node: &CFType, name: &str) -> Option<CFType> {
        if !self.open() {
            return None;
        }
        let name = CFString::new(name);
        let mut value = ptr::null();
        let result = unsafe {
            AXUIElementCopyAttributeValue(
                node.as_CFTypeRef(),
                name.as_concrete_TypeRef(),
                &mut value,
            )
        };
        let value = owned(value);
        (result == AX_SUCCESS).then_some(value).flatten()
    }

    fn element(&self, node: &CFType, name: &str) -> Option<CFType> {
        self.attribute(node, name).filter(is_element)
    }

    fn matches(&self, node: &CFType, attribute: &str, expected: &str) -> bool {
        self.attribute(node, attribute)
            .and_then(CFType::downcast_into::<CFString>)
            .is_some_and(|value| value == CFString::new(expected))
    }

    fn array_count(&self, node: &CFType, attribute: &str) -> Option<usize> {
        if !self.open() {
            return None;
        }
        let name = CFString::new(attribute);
        let mut count = 0;
        let error = unsafe {
            AXUIElementGetAttributeValueCount(
                node.as_CFTypeRef(),
                name.as_concrete_TypeRef(),
                &mut count,
            )
        };
        (error == AX_SUCCESS)
            .then(|| usize::try_from(count).ok())
            .flatten()
    }

    fn elements(
        &self,
        node: &CFType,
        attribute: &str,
        offset: usize,
        count: usize,
    ) -> Option<Vec<CFType>> {
        if !self.open() || count > MAX_CHILDREN {
            return None;
        }
        let attr = CFString::new(attribute);
        let mut array = ptr::null();
        let status = unsafe {
            AXUIElementCopyAttributeValues(
                node.as_CFTypeRef(),
                attr.as_concrete_TypeRef(),
                offset as isize,
                count as isize,
                &mut array,
            )
        };
        if array.is_null() {
            return None;
        }
        let array = unsafe { CFArray::<CFTypeRef>::wrap_under_create_rule(array) };
        if status != AX_SUCCESS || array.len() as usize != count {
            return None;
        }
        array
            .iter()
            .map(|reference| {
                if reference.is_null()
                    || unsafe { CFGetTypeID(*reference) != AXUIElementGetTypeID() }
                {
                    return None;
                }
                Some(unsafe { CFType::wrap_under_get_rule(*reference) })
            })
            .collect()
    }

    fn children(&self, node: &CFType, offset: usize, count: usize) -> Option<Vec<CFType>> {
        self.elements(node, "AXChildren", offset, count)
    }

    fn window(&self, application: &CFType) -> Option<CFType> {
        self.element(application, "AXFocusedWindow")
            .or_else(|| self.element(application, "AXMainWindow"))
            .or_else(|| {
                // Bilibili can lose both attributes when it isn't active.
                // A single exposed window is still subject to player and CG checks.
                (self.array_count(application, "AXWindows")? == 1)
                    .then(|| self.elements(application, "AXWindows", 0, 1)?.pop())
                    .flatten()
            })
    }

    fn bounds(&self, node: &CFType) -> Option<Rect> {
        let position = self.attribute(node, "AXPosition")?;
        let size = self.attribute(node, "AXSize")?;
        let value_type = unsafe { AXValueGetTypeID() };
        if position.type_of() != value_type || size.type_of() != value_type {
            return None;
        }
        let mut origin = CGPoint::default();
        let mut extent = CGSize::default();
        let decoded = unsafe {
            AXValueGetValue(
                position.as_CFTypeRef(),
                AX_POINT,
                ptr::addr_of_mut!(origin).cast(),
            ) != 0
                && AXValueGetValue(
                    size.as_CFTypeRef(),
                    AX_SIZE,
                    ptr::addr_of_mut!(extent).cast(),
                ) != 0
        };
        let rect = Rect {
            x: origin.x,
            y: origin.y,
            width: extent.width,
            height: extent.height,
        };
        (decoded && rect.is_valid()).then_some(rect)
    }

    fn player(&self, node: &CFType) -> bool {
        self.matches(node, "AXRole", "AXGroup") && self.matches(node, "AXDescription", PLAYER_LABEL)
    }

    fn time(&self, node: &CFType) -> Option<u64> {
        let value = self
            .attribute(node, "AXValue")?
            .downcast_into::<CFString>()?;
        if value.char_len() > 11 {
            return None;
        }
        parse_time(&value.to_string())
    }

    fn progress(&self, clock: CFType, player: CFType) -> Option<Reading> {
        let children = self.children(&clock, 0, 5)?;
        let position_node = &children[0];
        let separator = &children[2];
        let duration_node = &children[4];
        if ![position_node, separator, duration_node]
            .iter()
            .all(|node| self.matches(node, "AXRole", "AXStaticText"))
            || !self.matches(separator, "AXValue", "/")
        {
            return None;
        }
        let position = self.time(position_node)?;
        let duration = self.time(duration_node)?;
        (duration > 0 && position <= duration).then(|| Reading {
            player,
            clock,
            separator_node: separator.clone(),
            duration_node: duration_node.clone(),
            position,
            duration,
        })
    }
}

fn parse_time(value: &str) -> Option<u64> {
    let digits = |part: &str| {
        if !(1..=3).contains(&part.len()) || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()
    };
    let two_digits = |part: &str| {
        let n = digits(part)?;
        (part.len() == 2 && n < 60).then_some(n)
    };
    let mut parts = value.trim().split(':');
    let head = digits(parts.next()?)?;
    let tail = parts.next()?;
    match parts.next() {
        None => Some(head * 60 + two_digits(tail)?),
        Some(sec) if parts.next().is_none() => {
            Some(head * 3600 + two_digits(tail)? * 60 + two_digits(sec)?)
        }
        Some(_) => None,
    }
}

struct Reading {
    player: CFType,
    clock: CFType,
    separator_node: CFType,
    duration_node: CFType,
    position: u64,
    duration: u64,
}

impl Reading {
    fn same_source_as(&self, previous: &Self) -> bool {
        // Bilibili replaces the elapsed text object during ordinary playback,
        // even across equal sampled seconds. The timeline validates its value.
        self.player == previous.player
            && self.clock == previous.clock
            && self.separator_node == previous.separator_node
            && self.duration_node == previous.duration_node
            && self.duration == previous.duration
    }
}

struct PathToClock {
    children: Vec<usize>,
    player_depth: usize,
}

struct Located {
    path: PathToClock,
    reading: Reading,
}

fn read_path(query: &Queries, window: &CFType, path: &PathToClock) -> Option<Reading> {
    let mut node = window.clone();
    let mut player = None;
    for (depth, &index) in path.children.iter().enumerate() {
        node = query.children(&node, index, 1)?.pop()?;
        if depth + 1 == path.player_depth && query.player(&node) {
            player = Some(node.clone());
        }
    }
    query.progress(node, player?)
}

fn discover(query: &Queries, window: &CFType) -> Option<Located> {
    struct Visit {
        node: CFType,
        path: Vec<usize>,
        player: Option<(usize, CFType)>,
    }
    let mut pending = vec![Visit {
        node: window.clone(),
        path: Vec::new(),
        player: None,
    }];
    let mut found = None;
    let mut count = 0;
    while let Some(mut visit) = pending.pop() {
        count += 1;
        if count > MAX_NODES || !query.open() {
            return None;
        }
        let children_count = query.array_count(&visit.node, "AXChildren").unwrap_or(0);
        if children_count == 0 {
            continue;
        }
        if visit.player.is_none() && query.player(&visit.node) {
            visit.player = Some((visit.path.len(), visit.node.clone()));
        }
        if children_count >= 5 {
            if let Some((depth, player)) = &visit.player {
                if let Some(reading) = query.progress(visit.node.clone(), player.clone()) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(Located {
                        path: PathToClock {
                            children: visit.path.clone(),
                            player_depth: *depth,
                        },
                        reading,
                    });
                }
            }
        }
        if children_count > MAX_CHILDREN || visit.path.len() >= MAX_DEPTH {
            return None;
        }
        for (index, child) in query
            .children(&visit.node, 0, children_count)?
            .into_iter()
            .enumerate()
            .rev()
        {
            let mut path = visit.path.clone();
            path.push(index);
            pending.push(Visit {
                node: child,
                path,
                player: visit.player.clone(),
            });
        }
    }
    found
}

fn hit(
    query: &Queries,
    system: &CFType,
    pid: i32,
    window: &CFType,
    player: &CFType,
    x: f64,
    y: f64,
) -> Hit {
    if !query.open() {
        return Hit::Unknown;
    }
    let mut value = ptr::null();
    let status = unsafe {
        AXUIElementCopyElementAtPosition(system.as_CFTypeRef(), x as f32, y as f32, &mut value)
    };
    let value = owned(value).filter(is_element);
    let Some(value) = value.filter(|_| status == AX_SUCCESS) else {
        return Hit::Unknown;
    };
    let mut owner = 0;
    if unsafe { AXUIElementGetPid(value.as_CFTypeRef(), &mut owner) } != AX_SUCCESS || owner <= 0 {
        return Hit::Unknown;
    }
    if owner != pid {
        return Hit::Other;
    }
    // Never query the window or ancestry of another app.
    let Some(hit_window) = query.element(&value, "AXWindow") else {
        return Hit::Unknown;
    };
    if hit_window != *window {
        return Hit::Other;
    }
    let mut node = value;
    for _ in 0..=MAX_DEPTH {
        if node == *player {
            return Hit::Target;
        }
        if node == *window {
            return Hit::Other;
        }
        let Some(parent) = query.element(&node, "AXParent") else {
            return Hit::Unknown;
        };
        node = parent;
    }
    Hit::Unknown
}

struct Candidate {
    window: CFType,
    path: PathToClock,
    reading: Reading,
}

pub(super) struct Reader {
    system: Option<CFType>,
    process: Option<(Process, bool)>,
    candidate: Option<Candidate>,
    cg_window: Option<u32>,
    source: u64,
}

impl Reader {
    pub(super) fn new() -> Self {
        Self {
            system: None,
            process: None,
            candidate: None,
            cg_window: None,
            source: 0,
        }
    }

    fn reset(&mut self) {
        self.candidate = None;
        self.cg_window = None;
    }

    pub(super) fn sample(&mut self) -> Sample {
        if !trusted() {
            self.reset();
            self.process = None;
            return Sample::Untrusted;
        }
        let deadline = Instant::now() + SAMPLE_BUDGET;
        let target = match running_player() {
            Ok(Some(target)) => target,
            result => {
                self.reset();
                self.process = None;
                return if result.is_ok() {
                    Sample::Missing
                } else {
                    Sample::Unknown
                };
            }
        };
        if self.process.map(|(process, _)| process) != Some(target.process) {
            self.reset();
            self.process = Some((target.process, is_supported(&target.executable)));
        }
        if !self.process.is_some_and(|(_, supported)| supported) {
            return Sample::Missing;
        }
        if target.hidden {
            self.reset();
            return Sample::Invisible;
        }
        if self.system.is_none() {
            self.system = owned(unsafe { AXUIElementCreateSystemWide() }).filter(|system| {
                // The system-wide object sets this process's AX messaging default.
                (unsafe {
                    AXUIElementSetMessagingTimeout(system.as_CFTypeRef(), IPC_TIMEOUT_SECONDS)
                }) == AX_SUCCESS
            });
        }
        let result = self.read_player(target.process.pid, &Queries { deadline });
        if matches!(result, Sample::Invisible) {
            self.reset();
        }
        result
    }

    fn read_player(&mut self, pid: i32, query: &Queries) -> Sample {
        let Some(system) = self.system.as_ref().filter(|_| query.open()) else {
            return Sample::Unknown;
        };
        let Some(application) = owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Sample::Unknown;
        };
        let window = query.window(&application);
        let Some(window) = window.filter(|window| query.matches(window, "AXRole", "AXWindow"))
        else {
            self.reset();
            return Sample::Unknown;
        };
        if query
            .attribute(&window, "AXMinimized")
            .and_then(CFType::downcast_into::<CFBoolean>)
            .is_some_and(bool::from)
        {
            return Sample::Invisible;
        }

        let mut changed = false;
        let previous = self.candidate.take();
        let cached = previous.filter(|candidate| candidate.window == window);
        self.candidate = cached
            .and_then(|cached| {
                let reading = read_path(query, &window, &cached.path)?;
                changed = !reading.same_source_as(&cached.reading);
                Some(Candidate { reading, ..cached })
            })
            .or_else(|| {
                changed = true;
                let located = discover(query, &window)?;
                Some(Candidate {
                    window,
                    path: located.path,
                    reading: located.reading,
                })
            });
        if changed {
            self.cg_window = None;
        }
        let Some(candidate) = &self.candidate else {
            return Sample::Unknown;
        };
        let Some(window_bounds) = query.bounds(&candidate.window) else {
            return Sample::Unknown;
        };
        let Some(video_bounds) = query.bounds(&candidate.reading.player) else {
            return Sample::Unknown;
        };
        let result = visibility::check(window_bounds, video_bounds, pid, |x, y| {
            hit(
                query,
                system,
                pid,
                &candidate.window,
                &candidate.reading.player,
                x,
                y,
            )
        });
        if !query.open() {
            return Sample::Unknown;
        }
        match result {
            Visibility::Invisible => Sample::Invisible,
            Visibility::Unknown => Sample::Unknown,
            Visibility::Visible(cg_window) => {
                if self.cg_window != Some(cg_window) {
                    self.cg_window = Some(cg_window);
                    self.source = self.source.wrapping_add(1);
                }
                Sample::Visible(Progress {
                    source: self.source,
                    position: candidate.reading.position,
                    duration: candidate.reading.duration,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_time, Reading};
    use core_foundation::{base::TCFType, string::CFString};

    #[test]
    fn elapsed_updates_keep_the_source_but_clock_replacements_do_not() {
        let node = |name: &str| CFString::new(name).as_CFType();
        let reading = |position| Reading {
            player: node("player"),
            clock: node("clock"),
            separator_node: node("separator"),
            duration_node: node("duration"),
            position,
            duration: 2074,
        };
        let previous = reading(63);
        assert!(reading(63).same_source_as(&previous));
        assert!(reading(64).same_source_as(&previous));
        let mut changed = reading(64);
        changed.duration_node = node("replacement duration");
        assert!(!changed.same_source_as(&previous));
    }

    #[test]
    fn parses_the_bilibili_time_formats_without_accepting_other_text() {
        for (clock, seconds) in [
            ("00:00", 0),
            ("34:34", 2074),
            ("0:00:01", 1),
            ("1:18:08", 4688),
            ("120:59", 7259),
        ] {
            assert_eq!(parse_time(clock), Some(seconds), "{clock}");
        }
        for clock in [
            "1",
            "01:1",
            "01:60",
            "1:60:00",
            "00:02 / 34:34",
            "01:02:03:04",
        ] {
            assert_eq!(parse_time(clock), None, "{clock}");
        }
    }
}
