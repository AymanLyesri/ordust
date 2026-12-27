use crate::State;

pub fn window_title(state: &State) -> String {
    let count = |status: &str| state.agents.iter().filter(|a| a.status == status).count();
    format!(
        "ordust · {} workspaces · {} agents · {} working · {} blocked · {} error",
        state.workspaces.len(),
        state.agents.len(),
        count("working"),
        count("blocked"),
        count("error"),
    )
}
