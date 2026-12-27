use super::{GuiState, TreeRow};
use crate::Agent;

pub(super) fn remove_from_view(view: &mut GuiState, agent_id: &str) {
    let mut ids = vec![agent_id.to_string()];
    let mut i = 0;
    while i < ids.len() {
        let parent = ids[i].clone();
        for a in &view.state.agents {
            if a.parent_id.as_deref() == Some(&parent) && !ids.contains(&a.id) {
                ids.push(a.id.clone());
            }
        }
        i += 1;
    }
    let removed = view.state.agents.iter().find(|a| a.id == agent_id).cloned();
    let parent_id = removed.as_ref().and_then(|a| a.parent_id.clone());
    let workspace = removed.as_ref().map(|a| a.workspace.clone());
    let mut siblings: Vec<&Agent> = view.state.agents.iter()
        .filter(|a| a.parent_id == parent_id && !ids.contains(&a.id))
        .collect();
    siblings.sort_by_key(|a| (a.created, a.id.clone()));
    let target = removed.as_ref().and_then(|r| siblings.iter().find(|a| a.created > r.created).copied())
        .or_else(|| parent_id.as_deref().and_then(|pid| view.state.agents.iter().find(|a| a.id == pid)))
        .or_else(|| siblings.iter().rev().next().copied())
        .map(|a| a.id.clone());
    view.state.agents.retain(|a| !ids.contains(&a.id));
    for id in &ids {
        view.transcripts.remove(id);
        view.history_tokens.remove(id);
        view.queued.remove(id);
    }
    view.rebuild_rows();
    if let Some(id) = target {
        view.select_agent(&id);
    } else if let Some(ws) = workspace {
        view.selected = view.rows.iter().position(|r| matches!(r,
            TreeRow::Workspace { workspace, .. } if workspace.id == ws)).unwrap_or(0);
    }
    view.follow_output();
}
