pub mod config;
pub mod diff;
pub mod engine;
pub mod gui;
pub mod metadata;
pub mod pricing;
pub mod profiles;
pub mod state;
pub mod tools;
pub mod types;

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_CONTEXT_CAP: usize = 1_000_000;
pub const DEFAULT_MAX_TURNS: usize = 25;
pub const DEFAULT_MAX_RETRIES: usize = 3;
pub const DEFAULT_RETRY_BASE_MS: u64 = 250;
pub const DEFAULT_REQUEST_TIMEOUT_S: u64 = 120;
pub const DEFAULT_ACCEPTANCE_TIMEOUT_S: u64 = 600;
pub const DEFAULT_TOOL_OUTPUT_CAP: usize = 4096;
pub const DEFAULT_MAX_SESSION_TOKENS: u64 = 250_000;
pub const MAX_CHILDREN: usize = 5;
pub const MAX_DEPTH: usize = 3;
pub const CANCELLED: &str = "cancelled by user";


pub use config::credential::Credential;
pub use diff::{diff_stats, format_diff_entry, parse_unified_diff, unified_diff, DiffClass, DiffEntry, DIFF_MAX_LINES};
pub use config::derive_provider;
pub use engine::{calibrate_ratio, compact_history, create_workspace, create_worktree_workspace, estimate_tokens, load_session_history, load_session_history_report, message_tokens_with_ratio, open_workspace_editor, remove_workspace, rename_workspace, run_agent_turn, run_loop, run_root, run_root_json, tok_per_s, Engine};
pub use engine::http::parse_usage;
pub use gui::model::{is_markdown_line, send_notification, soft_break_long_tokens, Notification, NotificationTracker};
pub use gui::theme::{Theme, ThemeMode};
pub use gui::{gui_main, GuiState};
pub use metadata::{model_context_limit, model_context_limit_cancel, parse_context_length};
pub use pricing::{estimate_cost, parse_pricing, Pricing};
pub use state::{default_state_dir, ensure_workspace, format_tree, load_state, reconcile_stale_status, save_state};
pub use types::{Agent, ChannelEventSink, Config, EngineEvent, EventSink, FallbackModel, FunctionCall, IoEventSink, Message, PendingApproval, PermissionMode, Runtime, SessionInfo, State, StderrWriter, ToolCall, UiPrefs, Usage, VerifyCacheEntry, VerifyResult, Wait, WaitReply, Workspace};
