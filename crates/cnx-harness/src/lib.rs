#[cfg(not(any(feature = "codex-harness", feature = "cnx-native")))]
compile_error!("Enable at least one runtime feature: codex-harness or cnx-native");

pub mod harness;
pub mod headless;
pub mod mcp_server;
#[cfg(feature = "cnx-native")]
pub mod pi_harness;

#[cfg(feature = "codex-harness")]
pub use harness::CodexHarnessServer;
pub use harness::{JsonRpcRequest, JsonRpcResponse};
pub use headless::{
    build_structured_review_prompt, collect_git_diff_for_review, load_image_attachment_from_path,
    parse_ai_review_findings, parse_headless_args, validate_json_against_schema, AiReviewFinding,
    HeadlessArgs, HeadlessCommand, ReviewSeverity,
};
#[cfg(feature = "cnx-native")]
pub use pi_harness::PiHarnessServer;
