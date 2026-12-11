//! Bounded Accessibility activation and playback queries for Bilibili.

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
const IPC_TIMEOUT_SECONDS: f32 = 2.0;
const ACTIVATION_TIMEOUT_SECONDS: f32 = 0.25;
const AX_RETRY: Duration = Duration::from_secs(15);
const MAX_WINDOWS: usize = 8;
const KNOWN_CLOCK_PATH: &[usize] = &[0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 9, 3, 0];
const AX_PREPARATION: Duration = Duration::from_secs(3);
const MAX_DEPTH: usize = 60;
const MAX_NODES: usize = 12_000;
const CHILD_PAGE_SIZE: usize = 40;
const MAX_CHILDREN_PER_NODE: usize = MAX_NODES;

const AX_SUCCESS: i32 = 0;
const AX_CANNOT_COMPLETE: i32 = -25204;
const AX_ATTRIBUTE_UNSUPPORTED: i32 = -25205;
const AX_NO_VALUE: i32 = -25212;
const AX_POINT: u32 = 1;
const AX_SIZE: u32 = 2;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, timeout_seconds: f32) -> i32;
    fn AXUIElementSetAttributeValue(element: CFTypeRef, name: CFStringRef, value: CFTypeRef)
        -> i32;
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

#[cfg(debug_assertions)]
pub(super) fn log_trust_identity() {
    use objc2::rc::Retained;
    use objc2_foundation::NSString;

    if !crate::logger::verbose() {
        return;
    }
    objc2::rc::autoreleasepool(|_| {
        // NSBundle describes the running .app, including QA overrides to its plist.
        let bundle: Retained<AnyObject> = unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle_id: Option<Retained<NSString>> =
            unsafe { msg_send![&*bundle, bundleIdentifier] };
        let bundle_path: Retained<NSString> = unsafe { msg_send![&*bundle, bundlePath] };
        let executable = std::env::current_exe().ok();
        crate::log_debug!(
            "video presence AX identity: pid={} bundle={:?} path={:?} executable={executable:?} trusted={}",
            std::process::id(),
            bundle_id.as_deref(),
            &*bundle_path,
            trusted(),
        );
    });
}

pub(super) enum Sample {
    Untrusted,
    Missing,
    Preparing,
    Unknown(Unconfirmed),
    Invisible,
    Visible(Progress),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unconfirmed {
    AmbiguousProcess,
    AxConnection,
    WindowRootMissing,
    AxBudgetExhausted,
    AxChildrenUnavailable,
    AxTreeUnavailable,
    TimelineMissing,
    TimelineAmbiguous,
    WindowGeometryUnavailable,
    VisibilityUnknown,
}

pub(super) struct Progress {
    pub(super) observed_at: Instant,
    pub(super) source: u64,
    pub(super) position: u64,
    pub(super) duration: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct Process {
    pid: i32,
    started_at: ProcessStart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProcessStart {
    Kernel { seconds: u64, microseconds: u64 },
    Foundation { timestamp_bits: u64 },
}

fn validated_kernel_start(
    pid: i32,
    reported_pid: u32,
    bytes: i32,
    seconds: u64,
    microseconds: u64,
) -> Option<ProcessStart> {
    (pid > 0
        && reported_pid == pid as u32
        && bytes == std::mem::size_of::<libc::proc_bsdinfo>() as i32
        && seconds > 0
        && microseconds < 1_000_000)
        .then_some(ProcessStart::Kernel {
            seconds,
            microseconds,
        })
}

fn kernel_process_start(pid: i32) -> Option<ProcessStart> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        )
    };
    // Capture errno before logging or any other system call can replace it.
    let _error = (bytes <= 0).then(std::io::Error::last_os_error);
    if bytes != std::mem::size_of::<libc::proc_bsdinfo>() as i32 {
        #[cfg(debug_assertions)]
        crate::log_debug!("video presence process identity: stage=kernel_query pid={pid} reason=unexpected_byte_count returned_bytes={bytes} expected_bytes={} os_error={_error:?}", std::mem::size_of::<libc::proc_bsdinfo>());
        return None;
    }
    let info = unsafe { info.assume_init() };
    let start = validated_kernel_start(
        pid,
        info.pbi_pid,
        bytes,
        info.pbi_start_tvsec,
        info.pbi_start_tvusec,
    );
    #[cfg(debug_assertions)]
    crate::log_debug!("video presence process identity: stage=kernel_query pid={pid} returned_bytes={bytes} reported_pid={} start_seconds={} start_microseconds={} valid={}", info.pbi_pid, info.pbi_start_tvsec, info.pbi_start_tvusec, start.is_some());
    start
}

fn process_start(kernel: Option<ProcessStart>, foundation: Option<f64>) -> Option<ProcessStart> {
    // Prefer the same kernel identity on every poll, so launchDate appearing
    // or disappearing later cannot repeatedly invalidate a live player.
    kernel.or_else(|| {
        foundation
            .filter(|date| date.is_finite())
            .map(|date| ProcessStart::Foundation {
                timestamp_bits: date.to_bits(),
            })
    })
}

#[derive(Default)]
enum Activation {
    #[default]
    New,
    RetryManual {
        retry_at: Instant,
    },
    Manual {
        fallback_at: Instant,
    },
    Fallback,
    Complete {
        retry_at: Instant,
    },
}

impl Activation {
    fn manual_due(&self, now: Instant) -> bool {
        matches!(self, Self::New)
            || matches!(self, Self::RetryManual { retry_at } if now >= *retry_at)
    }

    fn after_manual(now: Instant, status: i32) -> Self {
        if status == AX_CANNOT_COMPLETE {
            Self::RetryManual {
                retry_at: now + AX_PREPARATION,
            }
        } else {
            // Unsupported/NotImplemented can be reported AFTER applying the flag.
            Self::Manual {
                fallback_at: now + AX_PREPARATION,
            }
        }
    }

    fn fallback_due(&self, now: Instant) -> bool {
        matches!(self, Self::Manual { fallback_at } if now >= *fallback_at)
    }

    fn recovery_due(&self, now: Instant) -> bool {
        matches!(self, Self::Complete { retry_at } if now >= *retry_at)
    }

    fn observe_unavailable(&mut self, now: Instant) -> bool {
        if self.fallback_due(now) {
            // Queue the write for the next fresh sample budget; an exhausted
            // discovery scan must not starve activation forever.
            *self = Self::Fallback;
        } else if self.recovery_due(now) {
            *self = Self::New;
        }
        matches!(
            self,
            Self::New | Self::Manual { .. } | Self::RetryManual { .. } | Self::Fallback
        )
    }
}

fn request_accessibility(application: &CFType, _pid: i32, attribute: &str) -> i32 {
    let name = CFString::new(attribute);
    let value = CFBoolean::true_value();
    // Startup activation needs a longer IPC timeout than ordinary polling.
    // Change this application element only, then restore its polling timeout.
    let status = unsafe {
        AXUIElementSetMessagingTimeout(application.as_CFTypeRef(), ACTIVATION_TIMEOUT_SECONDS);
        let status = AXUIElementSetAttributeValue(
            application.as_CFTypeRef(),
            name.as_concrete_TypeRef(),
            value.as_CFTypeRef(),
        );
        AXUIElementSetMessagingTimeout(application.as_CFTypeRef(), IPC_TIMEOUT_SECONDS);
        status
    };
    #[cfg(debug_assertions)]
    crate::log_debug!(
        "video presence AX activation: pid={_pid} attribute={attribute} status={status}"
    );
    status
}

fn needs_accessibility_recovery(sample: &Sample) -> bool {
    // A finite traversal limit is not evidence that renderer accessibility is
    // disabled. Re-enabling cannot fix the size of an already-exposed tree.
    matches!(
        sample,
        Sample::Unknown(
            Unconfirmed::AxTreeUnavailable
                | Unconfirmed::WindowRootMissing
                | Unconfirmed::AxChildrenUnavailable
        )
    )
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
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: stage=application_query reason=null_application_list");
            return Err(());
        }
        let count: usize = msg_send![apps, count];
        #[cfg(debug_assertions)]
        crate::log_debug!("video presence process identity: stage=application_query bundle={BUNDLE_ID} candidate_count={count}");
        if count == 0 {
            return Ok(None);
        }
        if count != 1 {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: stage=application_query reason=multiple_candidates candidate_count={count}");
            return Err(());
        }
        let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
        if app.is_null() {
            #[cfg(debug_assertions)]
            crate::log_debug!(
                "video presence process identity: stage=application_query reason=null_candidate"
            );
            return Err(());
        }
        let terminated: bool = msg_send![app, isTerminated];
        if terminated {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: stage=application_query reason=terminated_candidate");
            return Ok(None);
        }
        let pid: i32 = msg_send![app, processIdentifier];
        let date: *mut AnyObject = msg_send![app, launchDate];
        let url: *mut AnyObject = msg_send![app, executableURL];
        #[cfg(debug_assertions)]
        crate::log_debug!("video presence process identity: stage=candidate pid={pid} launch_date_present={} executable_url_present={}", !date.is_null(), !url.is_null());
        if pid <= 0 || url.is_null() {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: stage=candidate pid={pid} reason=invalid_pid_or_missing_executable_url");
            return Err(());
        }
        let foundation_start = if date.is_null() {
            None
        } else {
            Some(msg_send![date, timeIntervalSinceReferenceDate])
        };
        let kernel_start = kernel_process_start(pid);
        let Some(started_at) = process_start(kernel_start, foundation_start) else {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: pid={pid} reason=start_time_unavailable launch_date_present={}", !date.is_null());
            return Err(());
        };
        #[cfg(debug_assertions)]
        crate::log_debug!("video presence process identity: stage=selected pid={pid} launch_date_present={} foundation_start={foundation_start:?} identity={started_at:?}", !date.is_null());
        let bytes: *const c_char = msg_send![url, fileSystemRepresentation];
        if bytes.is_null() {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence process identity: stage=executable pid={pid} reason=null_filesystem_representation");
            return Err(());
        }
        let executable = PathBuf::from(OsStr::from_bytes(CStr::from_ptr(bytes).to_bytes()));
        let hidden: bool = msg_send![app, isHidden];
        #[cfg(debug_assertions)]
        crate::log_debug!("video presence process identity: stage=ready pid={pid} executable={executable:?} hidden={hidden}");
        Ok(Some(RunningPlayer {
            process: Process { pid, started_at },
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
    info.get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        == Some(BUNDLE_ID)
}

fn owned(value: CFTypeRef) -> Option<CFType> {
    (!value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
}

fn is_element(value: &CFType) -> bool {
    value.type_of() == unsafe { AXUIElementGetTypeID() }
}

// Traversal is bounded by node/depth/page counts and per-message IPC
// timeouts. There is deliberately no whole-sample wall-clock deadline.
struct Queries;

impl Queries {
    fn attribute(&self, node: &CFType, name: &str) -> Option<CFType> {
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
        let name = CFString::new(attribute);
        let mut count = 0;
        let error = unsafe {
            AXUIElementGetAttributeValueCount(
                node.as_CFTypeRef(),
                name.as_concrete_TypeRef(),
                &mut count,
            )
        };
        match error {
            AX_SUCCESS => usize::try_from(count).ok(),
            AX_ATTRIBUTE_UNSUPPORTED | AX_NO_VALUE => Some(0),
            _ => None,
        }
    }

    fn elements(
        &self,
        node: &CFType,
        attribute: &str,
        offset: usize,
        count: usize,
    ) -> Option<Vec<CFType>> {
        if count > CHILD_PAGE_SIZE {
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

    fn windows(&self, application: &CFType) -> Option<Vec<CFType>> {
        let mut result = Vec::new();
        for attribute in ["AXFocusedWindow", "AXMainWindow"] {
            if let Some(window) = self.element(application, attribute) {
                if !result.contains(&window) {
                    result.push(window);
                }
            }
        }
        if let Some(count) = self.array_count(application, "AXWindows") {
            if count > MAX_WINDOWS {
                return None;
            }
            // Failure to enumerate is not proof that cached windows are current.
            for window in self.elements(application, "AXWindows", 0, count)? {
                if !result.contains(&window) {
                    result.push(window);
                }
            }
        }
        Some(result)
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
        self.matches(node, "AXRole", "AXGroup")
            && (self.matches(node, "AXDescription", PLAYER_LABEL)
                || self.matches(node, "AXTitle", PLAYER_LABEL))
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
        let observed_at = Instant::now();
        let duration = self.time(duration_node)?;
        (duration > 0 && position <= duration).then(|| Reading {
            observed_at,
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
    observed_at: Instant,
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

struct Located<R = Reading> {
    path: PathToClock,
    reading: R,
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

fn choose_window<T: PartialEq>(
    windows: &[T],
    cached: Option<&T>,
    cursor: &mut usize,
) -> Option<usize> {
    if let Some(index) =
        cached.and_then(|cached| windows.iter().position(|window| window == cached))
    {
        return Some(index);
    }
    if windows.is_empty() {
        return None;
    }
    let index = *cursor % windows.len();
    *cursor = (index + 1) % windows.len();
    Some(index)
}

fn known_clock(query: &Queries, window: &CFType) -> Option<Located> {
    let mut node = window.clone();
    let mut player = None;
    for (depth, &index) in KNOWN_CLOCK_PATH.iter().enumerate() {
        node = query.children(&node, index, 1)?.pop()?;
        if query.player(&node) {
            player = Some((depth + 1, node.clone()));
        }
    }
    let (player_depth, player) = player?;
    Some(Located {
        path: PathToClock {
            children: KNOWN_CLOCK_PATH.to_vec(),
            player_depth,
        },
        reading: query.progress(node, player)?,
    })
}

#[derive(Clone, Copy)]
enum DiscoveryRole {
    Other,
    WebArea,
    Player,
}

trait DiscoveryTree {
    type Node: Clone + PartialEq;
    type Reading;
    fn child_count(&self, node: &Self::Node) -> Option<usize>;
    fn role(&self, node: &Self::Node) -> DiscoveryRole;
    fn children(&self, node: &Self::Node, offset: usize, count: usize) -> Option<Vec<Self::Node>>;
    fn progress(&self, node: Self::Node, player: Self::Node) -> Option<Self::Reading>;
}

impl DiscoveryTree for Queries {
    type Node = CFType;
    type Reading = Reading;
    fn child_count(&self, node: &CFType) -> Option<usize> {
        self.array_count(node, "AXChildren")
    }
    fn role(&self, node: &CFType) -> DiscoveryRole {
        let role = self
            .attribute(node, "AXRole")
            .and_then(CFType::downcast_into::<CFString>);
        match role {
            Some(role) if role == CFString::new("AXWebArea") => DiscoveryRole::WebArea,
            Some(role)
                if role == CFString::new("AXGroup")
                    && (self.matches(node, "AXDescription", PLAYER_LABEL)
                        || self.matches(node, "AXTitle", PLAYER_LABEL)) =>
            {
                DiscoveryRole::Player
            }
            _ => DiscoveryRole::Other,
        }
    }

    fn children(&self, node: &CFType, offset: usize, count: usize) -> Option<Vec<CFType>> {
        Queries::children(self, node, offset, count)
    }
    fn progress(&self, node: CFType, player: CFType) -> Option<Reading> {
        Queries::progress(self, node, player)
    }
}

fn discover<T: DiscoveryTree>(
    query: &T,
    window: &T::Node,
) -> Result<Located<T::Reading>, Unconfirmed> {
    struct Visit<N> {
        node: N,
        path: Vec<usize>,
        player: Option<(usize, N)>,
    }
    let mut pending = vec![Visit {
        node: window.clone(),
        path: Vec::new(),
        player: None,
    }];
    let mut found = None;
    let mut count = 0;
    let mut seen = Vec::new();
    let mut web_area_exposed = false;
    let mut unreadable_children = false;
    let mut branch_limited = false;
    let mut player_incomplete = false;
    while let Some(mut visit) = pending.pop() {
        // AX objects form a graph in practice. Like the successful Swift
        // probe, count unique objects (CFEqual for CFType), not repeated edges.
        if seen.contains(&visit.node) {
            continue;
        }
        seen.push(visit.node.clone());
        count += 1;
        if count > MAX_NODES {
            #[cfg(debug_assertions)]
            crate::log_debug!(
                "video presence AX discovery: node limit visited={count} max={MAX_NODES}"
            );
            return Err(Unconfirmed::AxBudgetExhausted);
        }
        let Some(children_count) = query.child_count(&visit.node) else {
            unreadable_children = true;
            player_incomplete |= visit.player.is_some();
            continue;
        };
        if children_count == 0 {
            continue;
        }
        if visit.player.is_none() {
            match query.role(&visit.node) {
                DiscoveryRole::WebArea => web_area_exposed = true,
                DiscoveryRole::Player => {
                    visit.player = Some((visit.path.len(), visit.node.clone()))
                }
                DiscoveryRole::Other => {}
            }
        }
        if children_count >= 5 {
            if let Some((depth, player)) = &visit.player {
                if let Some(reading) = query.progress(visit.node.clone(), player.clone()) {
                    if found.is_some() {
                        return Err(Unconfirmed::TimelineAmbiguous);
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
        if visit.path.len() >= MAX_DEPTH || children_count > MAX_CHILDREN_PER_NODE {
            branch_limited = true;
            player_incomplete |= visit.player.is_some();
        }
        if visit.path.len() >= MAX_DEPTH {
            continue;
        }
        let scan_count = children_count.min(MAX_CHILDREN_PER_NODE);
        for offset in (0..scan_count).step_by(CHILD_PAGE_SIZE).rev() {
            let size = (scan_count - offset).min(CHILD_PAGE_SIZE);
            let Some(children) = query.children(&visit.node, offset, size) else {
                unreadable_children = true;
                player_incomplete |= visit.player.is_some();
                continue;
            };
            for (index, child) in children.into_iter().enumerate().rev() {
                let mut path = visit.path.clone();
                path.push(offset + index);
                pending.push(Visit {
                    node: child,
                    path,
                    player: visit.player.clone(),
                });
            }
        }
    }
    // Unrelated branches may be truncated, but the recognized player must be
    // fully searched to rule out a conflicting clock within that player.
    if !player_incomplete {
        if let Some(located) = found {
            return Ok(located);
        }
    }
    #[cfg(debug_assertions)]
    if branch_limited {
        crate::log_debug!("video presence AX discovery: depth/children limit visited={count} max_depth={MAX_DEPTH} max_children={MAX_CHILDREN_PER_NODE}");
    }
    Err(if branch_limited {
        Unconfirmed::AxBudgetExhausted
    } else if unreadable_children {
        Unconfirmed::AxChildrenUnavailable
    } else if web_area_exposed {
        Unconfirmed::TimelineMissing
    } else {
        Unconfirmed::AxTreeUnavailable
    })
}

fn hit(
    query: &Queries,
    system: &CFType,
    pid: i32,
    window: &CFType,
    player: &CFType,
    (x, y): (f64, f64),
    record: impl FnOnce(&'static str, i32),
) -> Hit {
    let mut value = ptr::null();
    let status = unsafe {
        AXUIElementCopyElementAtPosition(system.as_CFTypeRef(), x as f32, y as f32, &mut value)
    };
    let value = owned(value).filter(is_element);
    let Some(value) = value.filter(|_| status == AX_SUCCESS) else {
        record("invalid_or_failed_ax_hit", status);
        return Hit::Unknown;
    };
    let mut owner = 0;
    let pid_status = unsafe { AXUIElementGetPid(value.as_CFTypeRef(), &mut owner) };
    if pid_status != AX_SUCCESS || owner <= 0 {
        record("ax_hit_pid_unavailable", pid_status);
        return Hit::Unknown;
    }
    if owner != pid {
        record("different_pid", owner);
        return Hit::Other;
    }
    // Never query the window or ancestry of another app.
    let Some(hit_window) = query.element(&value, "AXWindow") else {
        record("ax_hit_window_unavailable", owner);
        return Hit::Unknown;
    };
    if hit_window != *window {
        record("different_ax_window", owner);
        return Hit::Other;
    }
    let mut node = value;
    for _ in 0..=MAX_DEPTH {
        if node == *player {
            record("player_ancestor", owner);
            return Hit::Target;
        }
        if node == *window {
            record("same_window_outside_player", owner);
            return Hit::Other;
        }
        let Some(parent) = query.element(&node, "AXParent") else {
            record("ax_hit_parent_unavailable", owner);
            return Hit::Unknown;
        };
        node = parent;
    }
    record("ax_hit_parent_depth_limit", owner);
    Hit::Unknown
}

fn focused_window_anchor(
    _query: &Queries,
    application: &CFType,
    window: &CFType,
    pid: i32,
    _stage: &'static str,
) -> visibility::WindowAnchor {
    let (application_found, application_terminated, reported_active) = objc2::rc::autoreleasepool(
        |_| unsafe {
            let app: *mut AnyObject = msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
            if app.is_null() {
                return (false, false, false);
            }
            let terminated: bool = msg_send![app, isTerminated];
            let active: bool = msg_send![app, isActive];
            (true, terminated, active)
        },
    );
    let active = application_found && !application_terminated && reported_active;
    // Read once, just as Queries::element did, but preserve the AX status for
    // diagnostics so "no focus" and "focus query failed" are distinguishable.
    let name = CFString::new("AXFocusedWindow");
    let mut value = ptr::null();
    let _focus_read_status = unsafe {
        AXUIElementCopyAttributeValue(
            application.as_CFTypeRef(),
            name.as_concrete_TypeRef(),
            &mut value,
        )
    };
    let focused =
        owned(value).filter(|value| _focus_read_status == AX_SUCCESS && is_element(value));
    let selected_is_focused = focused.as_ref() == Some(window);
    let anchor = visibility::WindowAnchor::from_focus(active, selected_is_focused);
    #[cfg(debug_assertions)]
    {
        let focus_state = if _focus_read_status != AX_SUCCESS {
            "read_failed"
        } else if focused.is_none() {
            "missing_or_invalid_type"
        } else if selected_is_focused {
            "matches_player_window"
        } else {
            "different_window"
        };
        crate::log_debug!(
            "video presence foreground evidence: stage={_stage} pid={pid} application_found={application_found} application_terminated={application_terminated} reported_active={reported_active} effective_active={active} focus_read_status={_focus_read_status} focused_present={} focused_matches_player={selected_is_focused} focus_state={focus_state} focus_mode={anchor:?} permission_policy=FrontmostCandidate",
            focused.is_some()
        );
    }
    anchor
}

struct Candidate {
    window: CFType,
    path: PathToClock,
    reading: Reading,
}

pub(super) struct Reader {
    system: Option<CFType>,
    process: Option<(Process, bool)>,
    activation: Activation,
    window_cursor: usize,
    candidate: Option<Candidate>,
    cg_window: Option<u32>,
    source: u64,
}

impl Reader {
    pub(super) fn new() -> Self {
        Self {
            system: None,
            process: None,
            activation: Activation::default(),
            window_cursor: 0,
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
            self.activation = Activation::default();
            return Sample::Untrusted;
        }
        let query = Queries;
        let target = match running_player() {
            Ok(Some(target)) => target,
            Ok(None) => {
                self.reset();
                self.process = None;
                return Sample::Missing;
            }
            Err(()) => {
                self.reset();
                return Sample::Unknown(Unconfirmed::AmbiguousProcess);
            }
        };
        if self.process.map(|(process, _)| process) != Some(target.process) {
            self.reset();
            self.process = Some((target.process, is_supported(&target.executable)));
            self.activation = Activation::default();
            self.window_cursor = 0;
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
        if self.system.is_none() {
            return Sample::Unknown(Unconfirmed::AxConnection);
        }
        let pid = target.process.pid;
        let Some(application) = owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Sample::Unknown(Unconfirmed::AxConnection);
        };
        if self.activation.manual_due(Instant::now()) {
            let status = request_accessibility(&application, pid, "AXManualAccessibility");
            self.activation = Activation::after_manual(Instant::now(), status);
            return Sample::Preparing;
        }

        if matches!(self.activation, Activation::Fallback) {
            request_accessibility(&application, pid, "AXEnhancedUserInterface");
            self.activation = Activation::Complete {
                retry_at: Instant::now() + AX_RETRY,
            };
            return Sample::Preparing;
        }

        let result = self.read_player(pid, &query, &application);
        if self.candidate.is_some() {
            self.activation = Activation::Complete {
                retry_at: Instant::now() + AX_RETRY,
            };
        }
        let unavailable = needs_accessibility_recovery(&result);
        if unavailable && self.activation.observe_unavailable(Instant::now()) {
            return Sample::Preparing;
        }
        if matches!(result, Sample::Invisible) {
            self.reset();
        }
        result
    }

    fn read_player(&mut self, pid: i32, query: &Queries, application: &CFType) -> Sample {
        let Some(system) = self.system.as_ref() else {
            return Sample::Unknown(Unconfirmed::AxConnection);
        };
        let windows = query.windows(application).unwrap_or_default();
        let cached_window = self.candidate.as_ref().map(|candidate| &candidate.window);
        let Some(index) = choose_window(&windows, cached_window, &mut self.window_cursor) else {
            self.reset();
            return Sample::Unknown(Unconfirmed::WindowRootMissing);
        };
        let mut window = windows[index].clone();
        if self.candidate.is_none() {
            // The successful standalone Swift probe tries this validated path
            // before a general scan. Test every exposed window, not just home.
            let mut known = None;
            for candidate_window in &windows {
                if let Some(located) = known_clock(query, candidate_window) {
                    if known.is_some() {
                        return Sample::Unknown(Unconfirmed::TimelineAmbiguous);
                    }
                    known = Some(Candidate {
                        window: candidate_window.clone(),
                        path: located.path,
                        reading: located.reading,
                    });
                }
            }
            if let Some(candidate) = known {
                window = candidate.window.clone();
                self.cg_window = None;
                self.candidate = Some(candidate);
            }
        }
        if !query.matches(&window, "AXRole", "AXWindow") {
            self.reset();
            return Sample::Unknown(Unconfirmed::WindowRootMissing);
        }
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
        let candidate = match cached.and_then(|cached| {
            let reading = read_path(query, &window, &cached.path)?;
            changed = !reading.same_source_as(&cached.reading);
            Some(Candidate { reading, ..cached })
        }) {
            Some(cached) => cached,
            None => {
                changed = true;
                let located = match discover(query, &window) {
                    Ok(located) => located,
                    Err(reason) => {
                        self.cg_window = None;
                        return Sample::Unknown(reason);
                    }
                };
                Candidate {
                    window,
                    path: located.path,
                    reading: located.reading,
                }
            }
        };
        if changed {
            self.cg_window = None;
        }
        let candidate = self.candidate.insert(candidate);
        // A cold traversal may take several seconds. Re-read the located path
        // now; never publish the position collected earlier in the traversal.
        let Some(fresh) = read_path(query, &candidate.window, &candidate.path) else {
            return Sample::Unknown(Unconfirmed::TimelineMissing);
        };
        if !fresh.same_source_as(&candidate.reading) {
            self.cg_window = None;
        }
        candidate.reading = fresh;
        let Some(window_bounds) = query.bounds(&candidate.window) else {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence AX visibility input: pid={pid} position_s={} duration_s={} reason=ax_window_geometry_unavailable", candidate.reading.position, candidate.reading.duration);
            return Sample::Unknown(Unconfirmed::WindowGeometryUnavailable);
        };
        let Some(video_bounds) = query.bounds(&candidate.reading.player) else {
            #[cfg(debug_assertions)]
            crate::log_debug!("video presence AX visibility input: pid={pid} position_s={} duration_s={} window={window_bounds:?} reason=ax_player_geometry_unavailable", candidate.reading.position, candidate.reading.duration);
            return Sample::Unknown(Unconfirmed::WindowGeometryUnavailable);
        };
        #[cfg(debug_assertions)]
        let mut last_hit = None;
        #[cfg(debug_assertions)]
        let _focus_evidence = focused_window_anchor(
            query,
            application,
            &candidate.window,
            pid,
            "before_visibility",
        );
        let anchor = visibility::WindowAnchor::FrontmostCandidate;
        let result = visibility::check(window_bounds, video_bounds, pid, anchor, |x, y| {
            hit(
                query,
                system,
                pid,
                &candidate.window,
                &candidate.reading.player,
                (x, y),
                |detail, status_or_pid| {
                    #[cfg(debug_assertions)]
                    {
                        last_hit = Some((detail, status_or_pid));
                    }
                    #[cfg(not(debug_assertions))]
                    let _ = (detail, status_or_pid);
                },
            )
        });
        // Focus is diagnostic only. Losing it cannot veto an AX/geometry-
        // verified visible player or reset its playback continuity.
        #[cfg(debug_assertions)]
        if matches!(result, Visibility::Visible(_)) {
            let _ = focused_window_anchor(
                query,
                application,
                &candidate.window,
                pid,
                "after_visibility",
            );
        }
        #[cfg(debug_assertions)]
        if !matches!(result, Visibility::Visible(_)) {
            crate::log_debug!(
                "video presence AX visibility input: pid={pid} position_s={} duration_s={} window={window_bounds:?} player={video_bounds:?} result={result:?} last_ax_hit={last_hit:?}",
                candidate.reading.position,
                candidate.reading.duration
            );
        }
        match result {
            Visibility::Invisible => Sample::Invisible,
            Visibility::Unknown => Sample::Unknown(Unconfirmed::VisibilityUnknown),
            Visibility::Visible(cg_window) => {
                if self.cg_window != Some(cg_window) {
                    self.cg_window = Some(cg_window);
                    self.source = self.source.wrapping_add(1);
                }
                Sample::Visible(Progress {
                    observed_at: candidate.reading.observed_at,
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
    use super::{
        choose_window, parse_time, Activation, Reading, AX_CANNOT_COMPLETE, AX_PREPARATION,
    };
    use core_foundation::{base::TCFType, string::CFString};
    use std::time::{Duration, Instant};

    #[test]
    fn fallback_requires_a_manual_request_and_a_full_preparation_window() {
        let now = Instant::now();
        let fallback_at = now + AX_PREPARATION;
        assert!(!Activation::New.fallback_due(fallback_at));
        let manual = Activation::Manual { fallback_at };
        assert!(!manual.fallback_due(fallback_at - Duration::from_millis(1)));
        assert!(manual.fallback_due(fallback_at));
        assert!(!Activation::Complete {
            retry_at: fallback_at
        }
        .fallback_due(fallback_at));
    }

    #[test]
    fn elapsed_updates_keep_the_source_but_clock_replacements_do_not() {
        let node = |name: &str| CFString::new(name).as_CFType();
        let reading = |position| Reading {
            observed_at: Instant::now(),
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
    #[test]
    fn failed_activation_retries_and_unsupported_still_gets_tree_validation() {
        let now = Instant::now();
        let retry = Activation::after_manual(now, AX_CANNOT_COMPLETE);
        assert!(!retry.manual_due(now));
        assert!(retry.manual_due(now + AX_PREPARATION));
        assert!(!retry.fallback_due(now + AX_PREPARATION));
        let unsupported = Activation::after_manual(now, -25205);
        assert!(!unsupported.manual_due(now + AX_PREPARATION));
        assert!(unsupported.fallback_due(now + AX_PREPARATION));
    }

    #[test]
    fn discovery_rotates_past_home_and_keeps_the_live_player() {
        let mut cursor = 0;
        let windows = ["home", "player"];
        assert_eq!(choose_window(&windows, None, &mut cursor), Some(0));
        assert_eq!(choose_window(&windows, None, &mut cursor), Some(1));
        assert_eq!(
            choose_window(&windows, Some(&"player"), &mut cursor),
            Some(1)
        );
        let reordered = ["player", "home"];
        assert_eq!(
            choose_window(&reordered, Some(&"player"), &mut cursor),
            Some(0)
        );
        assert_eq!(choose_window::<&str>(&[], None, &mut cursor), None);
        assert_eq!(
            choose_window(&["home"], Some(&"player"), &mut cursor),
            Some(0)
        );
    }

    #[test]
    fn an_unsuccessful_fallback_is_not_terminal() {
        let now = Instant::now();
        let complete = Activation::Complete {
            retry_at: now + super::AX_RETRY,
        };
        assert!(!complete.recovery_due(now));
        assert!(complete.recovery_due(now + super::AX_RETRY));
    }
    #[test]
    fn exhausted_discovery_queues_fallback_for_a_fresh_sample() {
        let now = Instant::now();
        let mut activation = Activation::after_manual(now, -25205);
        assert!(activation.observe_unavailable(now + AX_PREPARATION));
        assert!(matches!(activation, Activation::Fallback));
        let mut failed_fallback = Activation::Complete {
            retry_at: now + super::AX_RETRY,
        };
        assert!(!failed_fallback.observe_unavailable(now));
        assert!(failed_fallback.observe_unavailable(now + super::AX_RETRY));
        assert!(failed_fallback.manual_due(now + super::AX_RETRY));
    }
    // These fixtures call the production discovery algorithm, not a second
    // implementation or only a constant assertion.
    struct TreeFixture {
        children: Vec<Vec<usize>>,
        players: Vec<usize>,
        clocks: Vec<usize>,
    }
    impl super::DiscoveryTree for TreeFixture {
        type Node = usize;
        type Reading = usize;
        fn child_count(&self, node: &usize) -> Option<usize> {
            Some(self.children[*node].len())
        }
        fn role(&self, node: &usize) -> super::DiscoveryRole {
            if self.players.contains(node) {
                super::DiscoveryRole::Player
            } else {
                super::DiscoveryRole::WebArea
            }
        }
        fn children(&self, node: &usize, offset: usize, count: usize) -> Option<Vec<usize>> {
            Some(self.children[*node].get(offset..offset + count)?.to_vec())
        }
        fn progress(&self, node: usize, _player: usize) -> Option<usize> {
            self.clocks.contains(&node).then_some(node)
        }
    }

    #[test]
    fn a_clock_survives_a_window_with_more_than_1024_nodes() {
        let mut tree = TreeFixture {
            children: vec![vec![]; 1508],
            players: vec![1],
            clocks: vec![2],
        };
        tree.children[0] = std::iter::once(1).chain(8..108).collect();
        tree.children[1] = vec![2];
        tree.children[2] = vec![3, 4, 5, 6, 7];
        // A broad shallow recommendations tree discards an already-found
        // clock when total visits reach 1025, without hitting depth/page caps.
        for i in 8..108 {
            let start = 108 + (i - 8) * 14;
            tree.children[i] = (start..start + 14).collect();
        }
        assert!(super::discover(&tree, &0).is_ok());
    }

    #[test]
    fn a_player_can_have_more_than_160_children() {
        let mut tree = TreeFixture {
            children: vec![vec![]; 507],
            players: vec![1],
            clocks: vec![501],
        };
        tree.children[0] = vec![1];
        tree.children[1] = (2..=501).collect();
        tree.children[501] = vec![502, 503, 504, 505, 506];
        let located = super::discover(&tree, &0).expect("late clock after child 160");
        assert_eq!(located.reading, 501);
    }

    #[test]
    fn repeated_edges_and_cycles_do_not_consume_the_node_budget() {
        let mut tree = TreeFixture {
            children: vec![vec![]; 10],
            players: vec![1],
            clocks: vec![2],
        };
        tree.children[0] = vec![1];
        tree.children[1] = vec![0, 2, 2];
        tree.children[2] = vec![3, 4, 5, 6, 7];
        let located =
            super::discover(&tree, &0).expect("cycle and duplicate clock are the same AX nodes");
        assert_eq!(located.reading, 2);
    }

    #[test]
    fn different_clocks_remain_ambiguous() {
        let mut tree = TreeFixture {
            children: vec![vec![]; 14],
            players: vec![1],
            clocks: vec![2, 8],
        };
        tree.children[0] = vec![1];
        tree.children[1] = vec![2, 8];
        tree.children[2] = vec![3, 4, 5, 6, 7];
        tree.children[8] = vec![9, 10, 11, 12, 13];
        assert!(matches!(
            super::discover(&tree, &0),
            Err(super::Unconfirmed::TimelineAmbiguous)
        ));
    }
    #[test]
    fn traversal_limits_do_not_trigger_accessibility_reactivation() {
        assert!(!super::needs_accessibility_recovery(
            &super::Sample::Unknown(super::Unconfirmed::AxBudgetExhausted)
        ));
        assert!(!super::needs_accessibility_recovery(
            &super::Sample::Unknown(super::Unconfirmed::TimelineMissing)
        ));
        assert!(super::needs_accessibility_recovery(
            &super::Sample::Unknown(super::Unconfirmed::AxTreeUnavailable)
        ));
    }

    #[test]
    fn genuinely_oversized_unique_trees_still_have_a_finite_bound() {
        let groups = super::MAX_NODES / 100 + 1;
        let leaves = groups * 100;
        let mut tree = TreeFixture {
            children: vec![vec![]; 1 + groups + leaves],
            players: vec![],
            clocks: vec![],
        };
        tree.children[0] = (1..=groups).collect();
        for group in 0..groups {
            let start = 1 + groups + group * 100;
            tree.children[group + 1] = (start..start + 100).collect();
        }
        assert!(matches!(
            super::discover(&tree, &0),
            Err(super::Unconfirmed::AxBudgetExhausted)
        ));
    }
    #[test]
    fn missing_launch_date_uses_stable_kernel_identity_and_detects_pid_reuse() {
        let start = super::ProcessStart::Kernel {
            seconds: 1700000000,
            microseconds: 123456,
        };
        assert_eq!(super::process_start(Some(start), None), Some(start));
        assert_eq!(super::process_start(Some(start), Some(123.0)), Some(start));
        let a = super::Process {
            pid: 92,
            started_at: start,
        };
        let b = super::Process {
            pid: 92,
            started_at: super::ProcessStart::Kernel {
                seconds: 1700000100,
                microseconds: 123456,
            },
        };
        assert!(a != b);
        assert!(super::process_start(None, None).is_none());
        assert!(super::process_start(None, Some(f64::NAN)).is_none());
        assert!(super::process_start(None, Some(123.0)).is_some());
    }

    #[test]
    fn incomplete_or_wrong_pid_kernel_results_are_rejected() {
        let n = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        assert!(super::validated_kernel_start(92, 92, n, 1700000000, 999999).is_some());
        assert!(super::validated_kernel_start(92, 93, n, 1700000000, 0).is_none());
        assert!(super::validated_kernel_start(92, 92, n - 1, 1700000000, 0).is_none());
        assert!(super::validated_kernel_start(92, 92, n, 0, 0).is_none());
        assert!(super::validated_kernel_start(92, 92, n, 1700000000, 1000000).is_none());
    }

    #[test]
    fn kernel_start_is_readable_and_stable_for_this_real_process() {
        let pid = std::process::id() as i32;
        let first = super::kernel_process_start(pid).expect("own libproc start time");
        assert_eq!(super::kernel_process_start(pid), Some(first));
    }
}
