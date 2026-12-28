use ordust::gui::model::{at_bottom, clamp_scroll_px, follow_after_scroll, scroll_after_delta, BOTTOM_TOLERANCE_PX};

fn tick(offset: f32, max: f32, delta: f32) -> (bool, f32) {
    let next = scroll_after_delta(offset, max, delta);
    (at_bottom(next, max), next)
}

#[test]
fn wheel_up_from_bottom_disengages_auto_follow() {
    let (auto_follow, offset) = tick(-400.0, 400.0, 40.0);
    assert_eq!(offset, -360.0);
    assert!(!auto_follow);
    assert!(!follow_after_scroll(true, offset, 400.0));
}

#[test]
fn wheel_down_to_bottom_reengages_auto_follow() {
    let (auto_follow, offset) = tick(-360.0, 400.0, -40.0);
    assert_eq!(offset, -400.0);
    assert!(auto_follow);
    assert!(follow_after_scroll(true, offset, 400.0));
}

#[test]
fn partial_scroll_up_stays_disengaged() {
    let mut offset = -400.0;
    for delta in [40.0, 40.0, 40.0] {
        let (following, next) = tick(offset, 400.0, delta);
        assert!(!following);
        offset = next;
    }
    assert_eq!(offset, -280.0);
    let (following, next) = tick(offset, 400.0, -40.0);
    assert!(!following);
    assert_eq!(next, -320.0);
    let (following, next) = tick(next, 400.0, -80.0);
    assert!(following);
    assert_eq!(next, -400.0);
}

#[test]
fn pixel_and_line_deltas_respect_tolerance() {
    let line_height = 20.0;
    let (auto_follow, offset) = tick(-400.0, 400.0, BOTTOM_TOLERANCE_PX - 0.5);
    assert!(auto_follow);
    let (auto_follow, offset) = tick(offset, 400.0, BOTTOM_TOLERANCE_PX + 1.0);
    assert!(!auto_follow);
    let (auto_follow, offset) = tick(offset, 400.0, -3.0 * line_height);
    assert!(auto_follow);
    assert_eq!(offset, -400.0);
}

#[test]
fn scroll_after_delta_clamps_bounds() {
    assert_eq!(scroll_after_delta(-400.0, 400.0, 1000.0), 0.0);
    assert_eq!(scroll_after_delta(0.0, 400.0, -1000.0), -400.0);
    assert_eq!(clamp_scroll_px(-100.0, 400.0), -100.0);
    assert!(at_bottom(0.0, 0.0));
    assert!(follow_after_scroll(true, 0.0, 0.0));
    assert!(!follow_after_scroll(false, 0.0, 0.0));
}

#[test]
fn stale_auto_follow_guard_refuses_programmatic_jump() {
    let offset = -100.0;
    let max = 400.0;
    assert!(!follow_after_scroll(true, offset, max));
    assert_eq!(clamp_scroll_px(offset, max), -100.0);
    assert_eq!(offset, scroll_after_delta(offset, max, 0.0));
}
