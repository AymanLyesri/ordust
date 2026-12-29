use super::{GuiState, TranscriptLine};

pub fn matching_lines(lines: &[TranscriptLine], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let q = query.to_ascii_lowercase();
    lines.iter().enumerate()
        .filter(|(_, l)| l.text.to_ascii_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

impl GuiState {
    pub fn open_search(&mut self) {
        self.search_open = true;
        let len = self.search_matches().len();
        self.search_index = self.search_index.min(len.saturating_sub(1));
    }

    pub fn close_search(&mut self) {
        self.search_open = false;
        self.search_query.clear();
        self.search_index = 0;
        self.follow_output();
    }

    pub fn set_search_query(&mut self, query: String) {
        self.search_query = query;
        self.search_index = 0;
        self.focus_match();
    }

    pub fn next_search_match(&mut self, delta: isize) {
        let len = self.search_matches().len();
        if len == 0 {
            self.search_index = 0;
            return;
        }
        self.search_index = ((self.search_index as isize + delta).rem_euclid(len as isize)) as usize;
        self.focus_match();
    }

    pub fn search_matches(&self) -> Vec<usize> {
        matching_lines(self.active_lines().unwrap_or(&[]), &self.search_query)
    }

    pub fn search_status(&self) -> String {
        let len = self.search_matches().len();
        if len == 0 { "0/0".into() } else { format!("{}/{}", self.search_index + 1, len) }
    }

    pub fn current_match(&self) -> Option<usize> {
        self.search_matches().get(self.search_index).copied()
    }

    fn focus_match(&mut self) {
        if let Some(line) = self.current_match() {
            self.scroll = line + 1;
            self.auto_follow = false;
        } else {
            self.follow_output();
        }
    }
}
