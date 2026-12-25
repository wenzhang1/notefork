mod fork;
mod parse;

#[cfg(test)]
mod tests;

pub(crate) const SUMMARY_MAX_CHARS: usize = 240;

pub use fork::fork_claude_session;
pub use parse::{parse_claude_session, parse_claude_summary_fast};

pub fn encode_cwd(cwd: &str) -> String {
    cwd.replace('/', "-")
}
