//! Read-only window metadata and AX hit testing for the actual video surface.

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::display::CGDisplay;
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen,
    kCGWindowLayer, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly,
    kCGWindowNumber, kCGWindowOwnerPID,
};

const BOUNDS_TOLERANCE: f64 = 2.0;
const MAX_WINDOWS: isize = 512;

macro_rules! log_visibility {
    ($($arg:tt)*) => {
        #[cfg(debug_assertions)]
        crate::log_debug!($($arg)*);
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn from_cg(rect: CGRect) -> Self {
        Self {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    pub(super) fn is_valid(self) -> bool {
        [self.x, self.y, self.right(), self.bottom()]
            .into_iter()
            .all(f64::is_finite)
            && self.right() > self.x
            && self.bottom() > self.y
    }

    fn right(self) -> f64 {
        self.x + self.width
    }

    fn bottom(self) -> f64 {
        self.y + self.height
    }

    fn contains(self, other: Self, tolerance: f64) -> bool {
        other.x >= self.x - tolerance
            && other.y >= self.y - tolerance
            && other.right() <= self.right() + tolerance
            && other.bottom() <= self.bottom() + tolerance
    }

    fn approximately_matches(self, other: Self) -> bool {
        (self.x - other.x).abs() <= BOUNDS_TOLERANCE
            && (self.y - other.y).abs() <= BOUNDS_TOLERANCE
            && (self.width - other.width).abs() <= BOUNDS_TOLERANCE
            && (self.height - other.height).abs() <= BOUNDS_TOLERANCE
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = self.right().min(other.right()) - x;
        let height = self.bottom().min(other.bottom()) - y;
        (width > 0.0 && height > 0.0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Target,
    Other,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Visibility {
    Visible(u32),
    Invisible,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WindowAnchor {
    FrontmostCandidate,
    Unresolved,
    FocusedForeground,
}

impl WindowAnchor {
    pub(super) fn from_focus(active: bool, selected_is_focused: bool) -> Self {
        if active && selected_is_focused {
            Self::FocusedForeground
        } else {
            Self::Unresolved
        }
    }
}

#[derive(Clone, Debug)]
struct Window {
    id: u32,
    pid: i32,
    layer: i64,
    bounds: Rect,
    alpha: f64,
    on_screen: bool,
}

/// Preserve CoreGraphics' front-to-back order. Only enough metadata is read
/// to associate the player and account for every potential window above it.
fn windows(on_screen_only: bool) -> Option<Vec<Window>> {
    let options = kCGWindowListExcludeDesktopElements
        | if on_screen_only {
            kCGWindowListOptionOnScreenOnly
        } else {
            0
        };
    let Some(list) = copy_window_info(options, kCGNullWindowID) else {
        log_visibility!(
            "video presence visibility: reason=cg_list_unavailable onscreen_only={on_screen_only}"
        );
        return None;
    };
    if list.len() > MAX_WINDOWS {
        log_visibility!("video presence visibility: reason=cg_list_limit count={} limit={MAX_WINDOWS} onscreen_only={on_screen_only}", list.len());
        return None;
    }
    // Framework-owned dictionary keys, retained for the duration of parsing.
    let (id, owner, layer, bounds, alpha, on_screen) = unsafe {
        (
            CFString::wrap_under_get_rule(kCGWindowNumber),
            CFString::wrap_under_get_rule(kCGWindowOwnerPID),
            CFString::wrap_under_get_rule(kCGWindowLayer),
            CFString::wrap_under_get_rule(kCGWindowBounds),
            CFString::wrap_under_get_rule(kCGWindowAlpha),
            CFString::wrap_under_get_rule(kCGWindowIsOnscreen),
        )
    };
    let mut result = Vec::with_capacity(list.len() as usize);
    for item in list.iter() {
        if item.is_null() {
            return None;
        }
        // Window info dictionaries contain CFString keys and CFType values.
        let dict: CFDictionary<CFString, CFType> =
            unsafe { CFDictionary::wrap_under_get_rule((*item).cast()) };
        let number = |key: &CFString| dict.find(key)?.downcast::<CFNumber>();
        let window_bounds = dict.find(&bounds)?.downcast::<CFDictionary>()?;
        let rect = Rect::from_cg(CGRect::from_dict_representation(&window_bounds)?);
        if rect.width == 0.0 || rect.height == 0.0 {
            continue;
        }
        let window_alpha = number(&alpha)?.to_f64()?;
        if !rect.is_valid() || !(0.0..=1.0).contains(&window_alpha) {
            return None;
        }
        let onscreen = if on_screen_only {
            true
        } else if let Some(value) = dict.find(&on_screen) {
            bool::from(value.downcast::<CFBoolean>()?)
        } else {
            false
        };
        let window_id = u32::try_from(number(&id)?.to_i64()?).ok()?;
        if window_id == kCGNullWindowID {
            return None;
        }
        result.push(Window {
            id: window_id,
            pid: number(&owner)?.to_i32()?,
            layer: number(&layer)?.to_i64()?,
            bounds: rect,
            alpha: window_alpha,
            on_screen: onscreen,
        });
    }
    Some(result)
}

impl Window {
    fn matches(&self, pid: i32, window_bounds: Rect) -> bool {
        self.pid == pid && self.layer == 0 && self.bounds.approximately_matches(window_bounds)
    }
}

/// Check that the clipped rectangle union covers the video region. Checking
/// each horizontal span separately keeps overlapping covers from double counting.
fn union_covers(video: Rect, covers: &[Rect]) -> bool {
    let mut edges = vec![video.x, video.right()];
    for cover in covers {
        edges.extend([cover.x, cover.right()]);
    }
    edges.sort_unstable_by(f64::total_cmp);
    edges.dedup();

    edges.windows(2).all(|span| {
        let left = span[0];
        let right = span[1];
        let mut intervals: Vec<_> = covers
            .iter()
            .filter(|cover| cover.x <= left && cover.right() >= right)
            .map(|cover| (cover.y, cover.bottom()))
            .collect();
        intervals.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));

        let mut covered_to = video.y;
        for (top, bottom) in intervals {
            if top > covered_to {
                return false;
            }
            covered_to = covered_to.max(bottom);
            if covered_to >= video.bottom() {
                return true;
            }
        }
        false
    })
}

fn classify(
    target: &Window,
    above: &[Window],
    video: Rect,
    mut hit_test: impl FnMut(f64, f64) -> Hit,
) -> Visibility {
    if target.alpha == 0.0 {
        log_visibility!("video presence visibility: reason=target_transparent window={target:?}");
        return Visibility::Invisible;
    }
    if target.alpha < 1.0 {
        log_visibility!("video presence visibility: reason=target_translucent window={target:?}");
        return Visibility::Unknown;
    }

    let mut overlap = false;
    let mut full_alpha_covers = Vec::new();
    for window in above.iter().filter(|window| window.alpha > 0.0) {
        if let Some(covered) = video.intersection(window.bounds) {
            overlap = true;
            if window.alpha == 1.0 {
                full_alpha_covers.push(covered);
            }
        }
    }

    let expected = if !overlap {
        Hit::Target
    } else if union_covers(video, &full_alpha_covers) {
        // Window alpha is not a per-pixel opacity map. Independent AX hits
        // must also agree before treating the clip as fully covered.
        Hit::Other
    } else {
        log_visibility!(
            "video presence visibility: reason=partial_or_translucent_cover target_id={} overlapping_windows={:?}",
            target.id,
            above.iter().filter(|window| window.alpha > 0.0 && video.intersection(window.bounds).is_some()).take(8).collect::<Vec<_>>()
        );
        return Visibility::Unknown;
    };
    const GRID: [f64; 3] = [1.0 / 6.0, 0.5, 5.0 / 6.0];
    for (_row_index, row) in GRID.into_iter().enumerate() {
        for (_column_index, column) in GRID.into_iter().enumerate() {
            let x = video.x + video.width * column;
            let y = video.y + video.height * row;
            let actual = hit_test(x, y);
            if actual != expected {
                log_visibility!("video presence visibility: reason=grid_hit_mismatch target_id={} row={} column={} x={x:.1} y={y:.1} expected={expected:?} actual={actual:?}", target.id, _row_index + 1, _column_index + 1);
                return Visibility::Unknown;
            }
        }
    }
    match expected {
        Hit::Target => Visibility::Visible(target.id),
        _ => {
            log_visibility!(
                "video presence visibility: reason=fully_covered target_id={} verified_hits=9",
                target.id
            );
            Visibility::Invisible
        }
    }
}

pub(super) fn check(
    window_bounds: Rect,
    video_bounds: Rect,
    pid: i32,
    anchor: WindowAnchor,
    hit_test: impl FnMut(f64, f64) -> Hit,
) -> Visibility {
    if !window_bounds.is_valid() || !video_bounds.is_valid() {
        log_visibility!("video presence visibility: reason=invalid_ax_bounds pid={pid}");
        return Visibility::Unknown;
    }
    if !window_bounds.contains(video_bounds, BOUNDS_TOLERANCE) {
        log_visibility!("video presence visibility: reason=player_outside_ax_window pid={pid} tolerance={BOUNDS_TOLERANCE}");
        return Visibility::Unknown;
    }
    let Ok(display_ids) = CGDisplay::active_displays() else {
        log_visibility!("video presence visibility: reason=display_enumeration_failed pid={pid}");
        return Visibility::Unknown;
    };
    let mut intersecting = display_ids.into_iter().filter_map(|id| {
        let display = CGDisplay::new(id);
        let bounds = Rect::from_cg(display.bounds());
        bounds.intersection(video_bounds).map(|_| (display, bounds))
    });
    let Some((display, display_bounds)) = intersecting.next() else {
        log_visibility!("video presence visibility: reason=no_display_intersection pid={pid}");
        return Visibility::Unknown;
    };
    let multiple_displays = intersecting.next().is_some();
    if multiple_displays || !display_bounds.contains(video_bounds, 0.0) {
        log_visibility!("video presence visibility: reason=player_outside_one_display pid={pid} multiple_displays={multiple_displays} display_bounds={display_bounds:?}");
        return Visibility::Unknown;
    }
    if display.is_asleep() {
        log_visibility!("video presence visibility: reason=display_asleep pid={pid}");
        return Visibility::Invisible;
    }
    if !display.is_active() {
        log_visibility!("video presence visibility: reason=display_inactive pid={pid}");
        return Visibility::Unknown;
    }
    let Some(ordered) = windows(true) else {
        log_visibility!(
            "video presence visibility: reason=cg_onscreen_metadata_unavailable pid={pid}"
        );
        return Visibility::Unknown;
    };
    if !ordered
        .iter()
        .any(|window| window.matches(pid, window_bounds))
    {
        let Some(all) = windows(false) else {
            log_visibility!(
                "video presence visibility: reason=cg_all_metadata_unavailable pid={pid}"
            );
            return Visibility::Unknown;
        };
        let mut matching = all
            .iter()
            .filter(|window| window.matches(pid, window_bounds));
        return match (matching.next(), matching.next()) {
            (Some(window), None) if !window.on_screen => {
                log_visibility!(
                    "video presence visibility: reason=matched_window_offscreen window={window:?}"
                );
                Visibility::Invisible
            }
            _ => {
                log_visibility!(
                    "video presence visibility: reason=no_unique_onscreen_cg_match pid={pid} tolerance={BOUNDS_TOLERANCE} same_pid_cg_windows={:?}",
                    all.iter().filter(|window| window.pid == pid).take(8).collect::<Vec<_>>()
                );
                Visibility::Unknown
            }
        };
    }
    classify_candidates(&ordered, window_bounds, video_bounds, pid, anchor, hit_test)
}

fn classify_candidates(
    ordered: &[Window],
    window_bounds: Rect,
    video_bounds: Rect,
    pid: i32,
    anchor: WindowAnchor,
    hit_test: impl FnMut(f64, f64) -> Hit,
) -> Visibility {
    let matches: Vec<_> = ordered
        .iter()
        .enumerate()
        .filter(|(_, window)| window.matches(pid, window_bounds))
        .collect();
    let Some(&(first_index, first)) = matches.first() else {
        return Visibility::Unknown;
    };
    if !first.bounds.contains(video_bounds, BOUNDS_TOLERANCE) {
        log_visibility!("video presence visibility: reason=player_outside_cg_candidate window={first:?} tolerance={BOUNDS_TOLERANCE}");
        return Visibility::Unknown;
    }
    #[cfg(debug_assertions)]
    {
        let back_index = matches.last().unwrap().0;
        log_visibility!(
            "video presence visibility order: pid={pid} front_index={first_index} back_index={back_index} candidates={:?}",
            matches.iter().map(|(index, window)| (*index, window.id, window.alpha, window.bounds)).collect::<Vec<_>>()
        );
        for (index, window) in ordered.iter().enumerate().take(back_index) {
            if !window.matches(pid, window_bounds) && window.alpha > 0.0 {
                if let Some(intersection) = video_bounds.intersection(window.bounds) {
                    let band = if index < first_index {
                        "above_front_candidate"
                    } else {
                        "between_candidates"
                    };
                    log_visibility!(
                        "video presence visibility order: overlap_index={index} band={band} window={window:?} intersection={intersection:?}"
                    );
                }
            }
        }
    }
    if matches.len() == 1 {
        return classify(first, &ordered[..first_index], video_bounds, hit_test);
    }

    // Bilibili can expose separate home/player CG windows with equal geometry.
    // Geometry cannot identify their individual CG IDs. Positive evidence must
    // instead come from hit_test, whose caller checks both the exact AXWindow
    // and ancestry through the selected player (not merely a matching PID).
    if matches.iter().any(|(_, window)| {
        window.alpha != 1.0
            || !window.on_screen
            || !window.bounds.contains(video_bounds, BOUNDS_TOLERANCE)
    }) {
        log_visibility!("video presence visibility: reason=unsuitable_same_geometry_candidates pid={pid} candidates={:?}", matches.iter().take(8).map(|(_, window)| window).collect::<Vec<_>>());
        return Visibility::Unknown;
    }
    let last_index = matches.last().unwrap().0;
    // FrontmostCandidate policy does not require application or keyboard focus.
    // Only geometry ahead of the front candidate can occlude it. Positive
    // classification still requires all nine exact AXWindow/player hits.
    // Legacy unresolved mode retains its conservative group envelope.
    let cover_boundary = match anchor {
        WindowAnchor::FocusedForeground | WindowAnchor::FrontmostCandidate => first_index,
        WindowAnchor::Unresolved => last_index,
    };
    log_visibility!("video presence visibility anchor: mode={anchor:?} pid={pid} front_index={first_index} back_index={last_index} cover_boundary={cover_boundary}");
    let above: Vec<Window> = ordered[..cover_boundary]
        .iter()
        .filter(|window| !window.matches(pid, window_bounds))
        .cloned()
        .collect();
    // This number is only a continuity token for the candidate group. It is
    // never asserted to be the CG ID of the selected AX player or used for a
    // native window operation. Keep it stable across sibling z-order changes.
    let association_token = match anchor {
        WindowAnchor::FocusedForeground | WindowAnchor::FrontmostCandidate => first.id,
        WindowAnchor::Unresolved => matches.iter().map(|(_, window)| window.id).min().unwrap(),
    };
    let representative = Window {
        id: association_token,
        ..first.clone()
    };
    classify(&representative, &above, video_bounds, hit_test)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: Rect = Rect {
        x: -100.0,
        y: 50.0,
        width: 100.0,
        height: 80.0,
    };

    fn window(id: u32, x: f64, width: f64, alpha: f64) -> Window {
        Window {
            id,
            pid: 1,
            layer: 0,
            bounds: Rect { x, width, ..VIDEO },
            alpha,
            on_screen: true,
        }
    }

    #[test]
    fn uncovered_window_requires_all_video_hits_to_agree() {
        let target = window(42, VIDEO.x, VIDEO.width, 1.0);
        let beside = window(1, VIDEO.right(), 50.0, 1.0);
        let mut points = Vec::new();
        assert_eq!(
            classify(&target, &[beside], VIDEO, |x, y| {
                points.push((x, y));
                Hit::Target
            }),
            Visibility::Visible(42)
        );
        assert_eq!(points.len(), 9);
        assert!(points.iter().all(|&(x, y)| x < 0.0 && y > VIDEO.y));
        assert_eq!(
            classify(&target, &[], VIDEO, |_, _| Hit::Other),
            Visibility::Unknown
        );
        assert_eq!(
            classify(&target, &[], VIDEO, |_, _| Hit::Unknown),
            Visibility::Unknown
        );
    }

    #[test]
    fn adjacent_and_overlapping_covers_use_the_union() {
        let target = window(42, VIDEO.x, VIDEO.width, 1.0);
        let left = window(1, -100.0, 68.0, 1.0);
        let right = window(2, -40.0, 40.0, 1.0);
        assert_eq!(
            classify(&target, &[left, right], VIDEO, |_, _| Hit::Other),
            Visibility::Invisible
        );

        // Their summed area exceeds the video area, but the rightmost strip
        // remains outside the union.
        let left = window(1, -100.0, 79.0, 1.0);
        let right = window(2, -40.0, 27.0, 1.0);
        assert_eq!(
            classify(&target, &[left, right], VIDEO, |_, _| Hit::Other),
            Visibility::Unknown
        );
    }

    #[test]
    fn transparent_cover_and_disagreeing_hits_remain_unknown() {
        let target = window(42, VIDEO.x, VIDEO.width, 1.0);
        let translucent = window(1, VIDEO.x, VIDEO.width, 0.5);
        let opaque = window(1, VIDEO.x, VIDEO.width, 1.0);
        assert_eq!(
            classify(&target, &[translucent], VIDEO, |_, _| Hit::Other),
            Visibility::Unknown
        );
        // A window in front may have per-pixel transparency or allow
        // hit-through even when its window-level alpha is one.
        assert_eq!(
            classify(&target, &[opaque], VIDEO, |_, _| Hit::Target),
            Visibility::Unknown
        );
    }

    #[test]
    fn same_geometry_siblings_use_exact_ax_player_hits() {
        let front = window(14995, VIDEO.x, VIDEO.width, 1.0);
        let back = window(14993, VIDEO.x, VIDEO.width, 1.0);
        let mut hits = 0;
        assert_eq!(
            classify_candidates(
                &[front, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::Unresolved,
                |_, _| {
                    hits += 1;
                    Hit::Target
                }
            ),
            Visibility::Visible(14993)
        );
        assert_eq!(hits, 9);
    }

    #[test]
    fn same_geometry_homepage_or_unknown_hits_cannot_confirm_playback() {
        for answer in [Hit::Other, Hit::Unknown] {
            assert_eq!(
                classify_candidates(
                    &[
                        window(14995, VIDEO.x, VIDEO.width, 1.0),
                        window(14993, VIDEO.x, VIDEO.width, 1.0)
                    ],
                    VIDEO,
                    VIDEO,
                    1,
                    WindowAnchor::Unresolved,
                    |_, _| answer,
                ),
                Visibility::Unknown
            );
        }
        let mut hits = 0;
        assert_eq!(
            classify_candidates(
                &[
                    window(14995, VIDEO.x, VIDEO.width, 1.0),
                    window(14993, VIDEO.x, VIDEO.width, 1.0)
                ],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::Unresolved,
                |_, _| {
                    hits += 1;
                    if hits == 9 {
                        Hit::Other
                    } else {
                        Hit::Target
                    }
                },
            ),
            Visibility::Unknown
        );
    }

    #[test]
    fn overlays_between_matching_siblings_are_not_discarded() {
        let front = window(14995, VIDEO.x, VIDEO.width, 1.0);
        let back = window(14993, VIDEO.x, VIDEO.width, 1.0);
        let partial_cover = window(9, VIDEO.x, VIDEO.width / 2.0, 1.0);
        assert_eq!(
            classify_candidates(
                &[front, partial_cover, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::Unresolved,
                |_, _| { Hit::Target }
            ),
            Visibility::Unknown
        );
        let front = window(14995, VIDEO.x, VIDEO.width, 1.0);
        let back = window(14993, VIDEO.x, VIDEO.width, 1.0);
        let mut full_cover = window(9, VIDEO.x, VIDEO.width, 1.0);
        full_cover.pid = 2;
        assert_eq!(
            classify_candidates(
                &[front, full_cover, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::Unresolved,
                |_, _| { Hit::Other }
            ),
            Visibility::Invisible
        );
    }

    #[test]
    fn transparent_ambiguous_sibling_is_not_a_positive_match() {
        assert_eq!(
            classify_candidates(
                &[
                    window(14995, VIDEO.x, VIDEO.width, 1.0),
                    window(14993, VIDEO.x, VIDEO.width, 0.5)
                ],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::Unresolved,
                |_, _| Hit::Target,
            ),
            Visibility::Unknown
        );
    }

    #[test]
    fn sibling_reordering_keeps_the_group_continuity_token() {
        for ids in [[14993, 14995], [14995, 14993]] {
            assert_eq!(
                classify_candidates(
                    &[
                        window(ids[0], VIDEO.x, VIDEO.width, 1.0),
                        window(ids[1], VIDEO.x, VIDEO.width, 1.0)
                    ],
                    VIDEO,
                    VIDEO,
                    1,
                    WindowAnchor::Unresolved,
                    |_, _| Hit::Target,
                ),
                Visibility::Visible(14993)
            );
        }
    }

    #[test]
    fn focused_player_ignores_rear_windows_between_same_size_siblings() {
        let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
        let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
        let mut rear = window(13047, VIDEO.x, VIDEO.width / 2.0, 1.0);
        rear.pid = 2;
        let mut calls = 0;
        assert_eq!(
            classify_candidates(
                &[front, rear, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::FocusedForeground,
                |_, _| {
                    calls += 1;
                    Hit::Target
                }
            ),
            Visibility::Visible(17050)
        );
        assert_eq!(calls, 9);
    }

    #[test]
    fn foreground_anchor_still_rejects_front_partial_and_full_covers() {
        for hit in [Hit::Target, Hit::Other, Hit::Unknown] {
            let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
            let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
            let mut cover = window(99, VIDEO.x, VIDEO.width / 2.0, 1.0);
            cover.pid = 2;
            assert_eq!(
                classify_candidates(
                    &[cover, front, back],
                    VIDEO,
                    VIDEO,
                    1,
                    WindowAnchor::FocusedForeground,
                    |_, _| hit
                ),
                Visibility::Unknown
            );
        }
        let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
        let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
        let mut cover = window(99, VIDEO.x, VIDEO.width, 1.0);
        cover.pid = 2;
        assert_eq!(
            classify_candidates(
                &[cover, front, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::FocusedForeground,
                |_, _| Hit::Other
            ),
            Visibility::Invisible
        );
    }

    #[test]
    fn focused_group_cannot_pass_with_a_wrong_or_missing_ax_hit() {
        for bad in [Hit::Other, Hit::Unknown] {
            let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
            let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
            let mut calls = 0;
            assert_eq!(
                classify_candidates(
                    &[front, back],
                    VIDEO,
                    VIDEO,
                    1,
                    WindowAnchor::FocusedForeground,
                    |_, _| {
                        calls += 1;
                        if calls == 9 {
                            bad
                        } else {
                            Hit::Target
                        }
                    }
                ),
                Visibility::Unknown
            );
        }
    }
    #[test]
    fn foreground_anchor_requires_both_activity_and_the_exact_selected_focus() {
        assert_eq!(
            WindowAnchor::from_focus(true, true),
            WindowAnchor::FocusedForeground
        );
        assert_eq!(
            WindowAnchor::from_focus(false, true),
            WindowAnchor::Unresolved
        );
        assert_eq!(
            WindowAnchor::from_focus(true, false),
            WindowAnchor::Unresolved
        );
        assert_eq!(
            WindowAnchor::from_focus(false, false),
            WindowAnchor::Unresolved
        );
    }
    #[test]
    fn recorded_180753_foreground_order_is_not_a_rear_cover() {
        let bounds = Rect {
            x: 0.0,
            y: 38.0,
            width: 1512.0,
            height: 944.0,
        };
        let video = Rect {
            x: 1.0,
            y: 87.0,
            width: 1131.0,
            height: 894.0,
        };
        let make = |id, pid, bounds| Window {
            id,
            pid,
            layer: 0,
            bounds,
            alpha: 1.0,
            on_screen: true,
        };
        let ordered = [
            make(17050, 17121, bounds),
            make(
                19100,
                54177,
                Rect {
                    x: 61.0,
                    y: 83.0,
                    width: 715.0,
                    height: 692.0,
                },
            ),
            make(
                13047,
                57706,
                Rect {
                    x: 940.0,
                    y: 55.0,
                    width: 480.0,
                    height: 864.0,
                },
            ),
            make(
                13055,
                57706,
                Rect {
                    x: 0.0,
                    y: 482.0,
                    width: 54.0,
                    height: 54.0,
                },
            ),
            make(17048, 17121, bounds),
        ];
        assert_eq!(
            classify_candidates(
                &ordered,
                bounds,
                video,
                17121,
                WindowAnchor::Unresolved,
                |_, _| Hit::Target
            ),
            Visibility::Unknown
        );
        let mut hits = 0;
        assert_eq!(
            classify_candidates(
                &ordered,
                bounds,
                video,
                17121,
                WindowAnchor::FocusedForeground,
                |_, _| {
                    hits += 1;
                    Hit::Target
                }
            ),
            Visibility::Visible(17050)
        );
        assert_eq!(hits, 9);
    }
    #[test]
    fn focus_independent_policy_accepts_exact_player_hits_with_rear_windows() {
        let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
        let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
        let mut rear = window(99, VIDEO.x, VIDEO.width / 2.0, 1.0);
        rear.pid = 2;
        let mut hits = 0;
        assert_eq!(
            classify_candidates(
                &[front, rear, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::FrontmostCandidate,
                |_, _| {
                    hits += 1;
                    Hit::Target
                }
            ),
            Visibility::Visible(17050)
        );
        assert_eq!(hits, 9);
    }

    #[test]
    fn focus_independent_policy_does_not_allow_wrong_hits_or_real_front_covers() {
        for wrong in [Hit::Other, Hit::Unknown] {
            let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
            let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
            let mut hits = 0;
            assert_eq!(
                classify_candidates(
                    &[front, back],
                    VIDEO,
                    VIDEO,
                    1,
                    WindowAnchor::FrontmostCandidate,
                    |_, _| {
                        hits += 1;
                        if hits == 9 {
                            wrong
                        } else {
                            Hit::Target
                        }
                    }
                ),
                Visibility::Unknown
            );
        }
        let front = window(17050, VIDEO.x, VIDEO.width, 1.0);
        let back = window(17048, VIDEO.x, VIDEO.width, 1.0);
        let mut cover = window(99, VIDEO.x, VIDEO.width / 2.0, 1.0);
        cover.pid = 2;
        assert_eq!(
            classify_candidates(
                &[cover, front, back],
                VIDEO,
                VIDEO,
                1,
                WindowAnchor::FrontmostCandidate,
                |_, _| Hit::Target
            ),
            Visibility::Unknown
        );
    }
}
