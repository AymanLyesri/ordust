use gpui::{FollowMode, ListAlignment, ListState, px};

pub const TRANSCRIPT_OVERDRAW_PX: f32 = 600.0;
pub const PAGE_SCROLL_RATIO: f32 = 0.8;
pub const WHEEL_SCROLL_PX: f32 = 20.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptSync {
    pub count: usize,
    pub revisions: Vec<u64>,
    pub splices: usize,
    pub remeasures: usize,
    pub resets: usize,
    pub remeasure_all: usize,
    pub font_size: Option<u32>,
}

pub trait SyncRow {
    fn revision(&self) -> u64;
}

impl TranscriptSync {
    pub fn new(lines: &[impl SyncRow], font_size: f32) -> Self {
        Self {
            count: lines.len(),
            revisions: lines.iter().map(|l| l.revision()).collect(),
            font_size: Some(font_size.to_bits()),
            ..Self::default()
        }
    }

    pub fn sync(&mut self, lines: &[impl SyncRow], list: &ListState, font_size: f32) {
        let font_bits = font_size.to_bits();
        if self.font_size != Some(font_bits) {
            self.font_size = Some(font_bits);
            self.replace(lines, list);
            list.remeasure();
            self.remeasure_all += 1;
            return;
        }
        if self.count != lines.len() {
            let start = (0..self.count.min(lines.len()))
                .take_while(|&i| self.revisions[i] == lines[i].revision())
                .count();
            let mut old_end = self.count;
            let mut new_end = lines.len();
            while old_end > start
                && new_end > start
                && self.revisions[old_end - 1] == lines[new_end - 1].revision()
            {
                old_end -= 1;
                new_end -= 1;
            }
            if old_end > start || new_end > start {
                list.splice(start..old_end, new_end - start);
                self.splices += 1;
            }
            let changed: Vec<usize> = (start..start.min(new_end))
                .filter(|&i| self.revisions[i] != lines[i].revision())
                .collect();
            self.apply_changed(&changed, list);
            self.count = lines.len();
            self.revisions = lines.iter().map(|l| l.revision()).collect();
            return;
        }
        let changed: Vec<usize> = (0..lines.len())
            .filter(|&i| self.revisions[i] != lines[i].revision())
            .collect();
        if !changed.is_empty() {
            self.apply_changed(&changed, list);
            self.revisions = lines.iter().map(|l| l.revision()).collect();
        }
    }

    pub fn replace(&mut self, lines: &[impl SyncRow], list: &ListState) {
        self.count = lines.len();
        self.revisions = lines.iter().map(|l| l.revision()).collect();
        self.resets += 1;
        list.reset(lines.len());
    }

    fn apply_changed(&mut self, indices: &[usize], list: &ListState) {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for &i in indices {
            if let Some(last) = ranges.last_mut() {
                if last.1 == i {
                    last.1 = i + 1;
                    continue;
                }
            }
            ranges.push((i, i + 1));
        }
        for (start, end) in ranges {
            list.remeasure_items(start..end);
            self.remeasures += 1;
        }
    }
}

const UNMEASURED_ITEM_HEIGHT_PX: f32 = 28.0;

pub fn new_list(count: usize) -> ListState {
    ListState::new(count, ListAlignment::Top, px(TRANSCRIPT_OVERDRAW_PX))
        .with_uniform_item_height(px(UNMEASURED_ITEM_HEIGHT_PX))
}

pub fn follow_list(list: &ListState) {
    list.set_follow_mode(FollowMode::Tail);
}

pub fn reengage_follow(list: &ListState) {
    follow_list(list);
}

pub fn scroll_to_item(list: &ListState, ix: usize) {
    list.scroll_to_reveal_item(ix);
    list.pause_following_tail();
}

fn has_layout(list: &ListState) -> bool {
    list.viewport_bounds().size.height > px(0.0)
}

fn at_bottom(list: &ListState) -> bool {
    let count = list.item_count();
    if count == 0 {
        return true;
    }
    if list.logical_scroll_top().item_ix >= count {
        return true;
    }
    list.is_scrolled_to_end() == Some(true)
}

fn headless_top(list: &ListState) -> f32 {
    let count = list.item_count();
    let top = list.logical_scroll_top();
    if top.item_ix >= count {
        count as f32 * UNMEASURED_ITEM_HEIGHT_PX + top.offset_in_item.as_f32()
    } else {
        top.item_ix as f32 * UNMEASURED_ITEM_HEIGHT_PX + top.offset_in_item.as_f32()
    }
}

fn headless_scroll_to(list: &ListState, top_px: f32) {
    let count = list.item_count();
    let clamped = top_px.max(0.0);
    let ix = (clamped / UNMEASURED_ITEM_HEIGHT_PX).floor() as usize;
    if ix >= count {
        follow_list(list);
        return;
    }
    let offset = clamped - ix as f32 * UNMEASURED_ITEM_HEIGHT_PX;
    list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(offset) });
}

pub fn apply_user_scroll(list: &ListState, delta_px: f32) -> bool {
    if delta_px == 0.0 {
        return list.is_following_tail();
    }
    if has_layout(list) {
        if delta_px < 0.0 {
            list.pause_following_tail();
            list.scroll_by(px(delta_px));
            return false;
        }
        if list.is_following_tail() {
            return true;
        }
        list.scroll_by(px(delta_px));
        if at_bottom(list) {
            follow_list(list);
            return true;
        }
        return false;
    }
    let count = list.item_count();
    if count == 0 {
        return list.is_following_tail();
    }
    let following = list.is_following_tail();
    let current = if following {
        count as f32 * UNMEASURED_ITEM_HEIGHT_PX
    } else {
        headless_top(list)
    };
    if delta_px > 0.0 && following {
        return true;
    }
    let next = (current + delta_px).max(0.0);
    if delta_px > 0.0 && next >= count as f32 * UNMEASURED_ITEM_HEIGHT_PX {
        follow_list(list);
        return true;
    }
    list.pause_following_tail();
    headless_scroll_to(list, next);
    list.is_following_tail()
}

pub fn scroll_by_user(list: &ListState, distance: f32) -> f32 {
    let _ = apply_user_scroll(list, distance);
    distance
}

pub fn page_scroll_delta(viewport_px: f32, down: bool) -> f32 {
    let step = (viewport_px * PAGE_SCROLL_RATIO).max(20.0);
    if down { step } else { -step }
}

pub fn wheel_scroll_lines(dy: f32) -> isize {
    (-dy / WHEEL_SCROLL_PX).round() as isize
}
