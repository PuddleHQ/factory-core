//! The boots of the core in `core status` (flow 8 §13).

use fc_proto::operator::v1 as pb;

/// The most boots with a line of their own. A crash loop makes hundreds.
const SHOWN: usize = 10;

pub(crate) fn lines(status: &pb::StatusReply) -> Vec<String> {
    let mut lines: Vec<String> = status.boots.iter().take(SHOWN).map(line).collect();
    let others = status.boots.len().saturating_sub(SHOWN);
    if others > 0 {
        let at_least = if status.more_boots { "at least " } else { "" };
        lines.push(format!("boot {at_least}{others} more in the last 24 h"));
    }
    lines
}

fn line(boot: &pb::BootStatus) -> String {
    let after = if boot.down_for.is_empty() {
        ", the first one".to_owned()
    } else {
        format!(", down for {}", boot.down_for)
    };
    format!(
        "boot {} version {} rules {}{after}",
        boot.at, boot.core_version, boot.rules_version
    )
}
