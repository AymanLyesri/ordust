use ordust::gui::model::{follow_list, new_list, page_scroll_delta, reengage_follow, scroll_by_user, PAGE_SCROLL_RATIO};

fn list_with(count: usize) -> gpui::ListState {
    let list = new_list(count);
    follow_list(&list);
    list
}

#[test]
fn wheel_up_from_bottom_disengages_follow() {
    let list = list_with(100);
    assert!(list.is_following_tail());
    let _ = scroll_by_user(&list, -40.0);
    assert!(list.logical_scroll_top().item_ix < 100);
    assert!(!list.is_following_tail());
}

#[test]
fn scrolling_back_to_bottom_reengages_follow() {
    let list = list_with(100);
    let _ = scroll_by_user(&list, -4000.0);
    assert!(!list.is_following_tail());
    assert!(list.logical_scroll_top().item_ix < 100);
    let _ = scroll_by_user(&list, 4000.0);
    assert!(list.is_following_tail());
}

#[test]
fn partial_scroll_up_stays_disengaged() {
    let list = list_with(100);
    let _ = scroll_by_user(&list, -100.0);
    assert!(!list.is_following_tail());
    let _ = scroll_by_user(&list, 40.0);
    assert!(!list.is_following_tail());
    let _ = scroll_by_user(&list, 4000.0);
    assert!(list.is_following_tail());
    reengage_follow(&list);
    assert!(list.is_following_tail());
}

#[test]
fn page_scroll_delta_is_symmetric_and_bounded() {
    let viewport = 600.0;
    let down = page_scroll_delta(viewport, true);
    let up = page_scroll_delta(viewport, false);
    assert_eq!(down, viewport * PAGE_SCROLL_RATIO);
    assert_eq!(down, -up);
    assert!(page_scroll_delta(10.0, true) >= 20.0);
    let list = list_with(100);
    let _ = scroll_by_user(&list, up);
    assert!(!list.is_following_tail());
    let _ = scroll_by_user(&list, down);
    assert!(list.is_following_tail());
}
