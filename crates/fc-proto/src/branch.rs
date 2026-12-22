//! What a branch name on the wire may be. The core checks an integration
//! branch with this when a repo is enrolled, and the daemon checks every
//! branch a command names with it, so the core never records a name that the
//! daemon then refuses on every `Assign`.
#![warn(clippy::pedantic)]

/// A ref is a file under `.git`, and 255 bytes is the longest file name of
/// the usual file systems.
pub const MAX_BYTES: usize = 255;

/// The characters `git check-ref-format` refuses, beside control characters.
const GIT_REFUSES: [char; 8] = [' ', '~', '^', ':', '?', '*', '[', '\\'];

/// The characters a shell reads wherever they stand unquoted. Git takes
/// them in a branch name.
const SHELL_READS: [char; 11] = ['|', '&', ';', '<', '>', '(', ')', '$', '`', '"', '\''];

/// Passes a name that `git check-ref-format --branch` passes, unless it is
/// longer than [`MAX_BYTES`], is `@`, or has a character a shell reads.
///
/// # Errors
///
/// The name and the rule it breaks, as text for the operator or a log.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "git refuses a ref part that ends with `.lock` in exactly this case"
)]
pub fn check(name: &str) -> Result<(), String> {
    let bad_part = |part: &str| part.is_empty() || part.starts_with('.') || part.ends_with(".lock");
    let why = if name.is_empty() {
        "is empty"
    } else if name.len() > MAX_BYTES {
        "is longer than 255 bytes"
    } else if name.starts_with('-') {
        "starts with '-'"
    } else if name == "HEAD" || name == "@" {
        "is a name git reads as HEAD"
    } else if name.split('/').any(bad_part) {
        "has a part between '/' that is empty, starts with '.' or ends with '.lock'"
    } else if name.ends_with('.') || name.contains("..") || name.contains("@{") {
        "ends with '.', or has '..' or '@{'"
    } else if name.contains(|c: char| c.is_control() || GIT_REFUSES.contains(&c)) {
        "has a control character, a space or one of ~ ^ : ? * [ \\"
    } else if name.contains(SHELL_READS) {
        "has one of | & ; < > ( ) $ ` \" ', which a shell reads"
    } else {
        return Ok(());
    };
    Err(format!(
        "{name:?} is not a branch name the factory takes: it {why}"
    ))
}
