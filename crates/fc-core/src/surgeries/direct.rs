//! `core surgery open --direct` (flow 8 §8): the record of a repair by hand, as a
//! person tells it afterwards.

use crate::operator::MAX_SHOWN_REASON;
use crate::stops::{echoed, time, utc};
use fc_domain::Timestamp;
use fc_domain::model::{DirectRepair, StoreChange};
use fc_proto::operator::v1 as pb;

/// The refusal names the option of the CLI that is wrong.
pub(super) fn read(told: &pb::DirectRepair, now: Timestamp) -> Result<DirectRepair, String> {
    let started_at = at("--started", &told.started_at)?;
    let ended_at = at("--ended", &told.ended_at)?;
    if ended_at < started_at {
        return Err("--ended is before --started".into());
    }
    if ended_at > now {
        return Err(format!(
            "--ended is after now, which is {}. Look at the offset from UTC",
            utc(now)
        ));
    }
    let steps: Vec<String> = told.steps.iter().map(|it| it.trim().to_owned()).collect();
    if steps.is_empty() || steps.contains(&String::new()) {
        return Err("a direct repair needs --step once for each thing that was done".into());
    }
    let store_change = match told.store_change.as_str() {
        "none" => StoreChange::None,
        "projection-rebuilt" => StoreChange::ProjectionRebuilt,
        "restored" => StoreChange::Restored,
        other => {
            return Err(format!(
                "--store-change {} is not none, projection-rebuilt or restored",
                echoed(other)
            ));
        }
    };
    Ok(DirectRepair {
        started_at,
        ended_at,
        steps,
        from_version: short("--from-version", &told.from_version)?,
        to_version: short("--to-version", &told.to_version)?,
        store_change,
        dump_ref: short("--dump", &told.dump_ref)?,
    })
}

fn at(option: &str, text: &str) -> Result<Timestamp, String> {
    time(text).ok_or_else(|| {
        format!(
            "{option} {} is no time with its offset from UTC: write it as 2026-12-24T18:00+01:00, \
             or as 2026-12-24T17:00Z",
            echoed(text)
        )
    })
}

fn short(option: &str, text: &str) -> Result<String, String> {
    let text = text.trim();
    match text.chars().count() {
        0 => Err(format!("a direct repair needs {option}")),
        1..=MAX_SHOWN_REASON => Ok(text.to_owned()),
        length => Err(format!(
            "{option} has {length} characters, at most {MAX_SHOWN_REASON}"
        )),
    }
}

pub(super) fn shown(repair: &DirectRepair) -> String {
    format!(
        "from {} to {}, with the dump {}\n{}",
        utc(repair.started_at),
        utc(repair.ended_at),
        repair.dump_ref,
        repair.told()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repair_that_ends_now_is_over_and_one_that_ends_later_is_not() {
        let told = pb::DirectRepair {
            started_at: "2026-12-24T03:10+01:00".into(),
            ended_at: "2026-12-24T03:40+01:00".into(),
            steps: vec![" stopped it\n".into()],
            from_version: "aec7608".into(),
            to_version: "7567e34".into(),
            store_change: "none".into(),
            dump_ref: "a.dump".into(),
        };
        let ends = Timestamp(1_798_080_000_000);

        let now = read(&told, ends).map(|repair| (repair.ended_at, repair.steps));
        let earlier = read(&told, Timestamp(ends.0 - 1));

        assert_eq!(now, Ok((ends, vec!["stopped it".into()])));
        let refused = "--ended is after now, which is 2026-12-24T02:39:59Z. Look at the offset \
                       from UTC";
        assert_eq!(earlier, Err(refused.into()));
    }
}
