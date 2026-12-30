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
const HEADLESS_VIEWPORT_PX: f32 = 600.0;

pub fn new_list(count: usize) -> ListState {
    ListState::new(count, ListAlignment::Top, px(TRANSCRIPT_OVERDRAW_PX))
        .with_uniform_item_height(px(UNMEASURED_ITEM_HEIGHT_PX))
}

fn is_at_bottom(list: &ListState) -> bool {
    let count = list.item_count();
    let max_px = (count as f32 * UNMEASURED_ITEM_HEIGHT_PX - HEADLESS_VIEWPORT_PX).max(0.0);
    let top = list.logical_scroll_top();
    let top_px = top.item_ix as f32 * UNMEASURED_ITEM_HEIGHT_PX + top.offset_in_item.as_f32();
    top_px >= max_px - 1.0
}

pub fn follow_list(list: &ListState) {
    list.set_follow_mode(FollowMode::Tail);
    list.scroll_to_end();
}

pub fn scroll_pixels_top(list: &ListState) -> f32 {
    let top = list.logical_scroll_top();
    top.item_ix as f32 * UNMEASURED_ITEM_HEIGHT_PX + top.offset_in_item.as_f32()
}

pub fn scroll_max_pixels(list: &ListState) -> f32 {
    (list.item_count() as f32 * UNMEASURED_ITEM_HEIGHT_PX - HEADLESS_VIEWPORT_PX).max(0.0)
}

pub fn scroll_by_user(list: &ListState, distance: f32) -> f32 {
    let current = scroll_pixels_top(list);
    let max_scroll = scroll_max_pixels(list);
    let desired = (current - distance).clamp(0.0, max_scroll);
    let delta = desired - current;
    list.pause_following_tail();
    list.scroll_by(px(delta));
    delta
}

pub fn scroll_by_user_keeps_follow(list: &ListState, distance: f32) -> (f32, bool) {
    let _ = (list, distance);
    (0.0, false)
}

pub fn reengage_follow(list: &ListState) {
    list.scroll_to_end();
    list.set_follow_mode(FollowMode::Tail);
}

pub fn scroll_to_item(list: &ListState, ix: usize) {
    list.scroll_to_reveal_item(ix);
    list.pause_following_tail();
}

pub fn page_scroll_delta(viewport_px: f32, down: bool) -> f32 {
    let step = -(viewport_px * PAGE_SCROLL_RATIO).max(20.0);
    if down { step } else { -step }
}

pub fn wheel_scroll_lines(dy: f32) -> isize {
    (-dy / WHEEL_SCROLL_PX).round() as isize
}
