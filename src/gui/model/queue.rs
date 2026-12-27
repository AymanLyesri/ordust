use super::shorten;

pub fn format_queue_detail(prompts: &[String]) -> Option<String> {
    if prompts.is_empty() {
        return None;
    }
    let items: Vec<String> = prompts.iter().take(3).enumerate()
        .map(|(i, p)| format!("{}) {}", i + 1, shorten(&p.replace(['\r', '\n'], " "), 48)))
        .collect();
    let suffix = if prompts.len() > 3 {
        format!(" +{} more", prompts.len() - 3)
    } else {
        String::new()
    };
    Some(format!("queue ({}): {}{}", prompts.len(), items.join(" | "), suffix))
}
