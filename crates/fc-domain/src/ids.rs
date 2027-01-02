//! Identifiers and the small value types every event and rule shares.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;

/// A string that is not a valid id of the expected kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseIdError {
    pub expected: &'static str,
    pub got: String,
}

impl fmt::Display for ParseIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "expected an id like {}<n>, got {:?}",
            self.expected, self.got
        )
    }
}

impl std::error::Error for ParseIdError {}

/// An id allocated by the core: a prefix and a number, written `T-12`.
/// The number orders the ids by allocation, which string order would not.
macro_rules! numbered_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }

        impl FromStr for $name {
            type Err = ParseIdError;
            fn from_str(s: &str) -> Result<Self, ParseIdError> {
                s.strip_prefix($prefix)
                    .and_then(|n| n.parse().ok())
                    .map($name)
                    .ok_or_else(|| ParseIdError { expected: $prefix, got: s.to_owned() })
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

numbered_id!(
    /// `T-<n>`, from the state's task counter.
    TaskId, "T-"
);
numbered_id!(
    /// `J-<n>`, where `n` is the sequence number of the job's `job.created`
    /// event, so a replay allocates the same ids (F5-J1).
    JobId, "J-"
);
numbered_id!(
    /// `V-<n>`, one above the highest number in the state (flow 2 §1.4).
    JudgmentId, "V-"
);
numbered_id!(
    /// `M-<n>`, one above the highest number in the state (flow 11 §1.1). The
    /// number says nothing about the place in the sequence.
    MilestoneId, "M-"
);
numbered_id!(
    /// `GL-<n>`, one above the highest number in the state (flow 11 §1.1).
    GoalId, "GL-"
);
numbered_id!(
    /// `a<n>`: an acceptance criterion, counted inside its goal.
    CriterionId, "a"
);

numbered_id!(
    /// `S-<n>`, one above the highest number in the state (F8-J9).
    SurgeryId, "S-"
);

/// `V-<n>.<k>`: the finding at place `k` of a judgment's `evidence`, counted
/// from 1 (F2-J23). It is computed and never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindingId {
    pub judgment_id: JudgmentId,
    pub place: usize,
}

impl fmt::Display for FindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.judgment_id, self.place)
    }
}

/// An id chosen outside the core: a name with one meaning.
macro_rules! named_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                $name(s.to_owned())
            }
        }
    };
}

named_id!(
    /// A host enrolled with `core host add`.
    HostId
);
named_id!(
    /// `owner/repo`.
    RepoName
);
named_id!(
    /// A usage pool, e.g. `subscription:<account>`.
    PoolId
);
named_id!(
    /// A runtime a daemon offers, e.g. `claude-cli`.
    RuntimeName
);
/// A decision (flow 2), written `D-<n>`. A row can need an id that no
/// decision has. The ids stand in the order of their numbers, which the order
/// of their texts is not (F2-J133).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DecisionId(pub String);

impl DecisionId {
    pub(crate) fn numbered(number: u64) -> Self {
        Self(format!("D-{number}"))
    }

    /// `None` for a text that a run of an old core put in the place of an id.
    pub(crate) fn number(&self) -> Option<u64> {
        let digits = self.0.strip_prefix("D-")?;
        let is_number = digits.bytes().all(|byte| byte.is_ascii_digit());
        digits.parse().ok().filter(|_| is_number)
    }
}

impl Ord for DecisionId {
    fn cmp(&self, other: &Self) -> Ordering {
        // Of two numbers, the one with more digits is the higher one.
        (self.0.len(), &self.0).cmp(&(other.0.len(), &other.0))
    }
}

impl PartialOrd for DecisionId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for DecisionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for DecisionId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

named_id!(
    /// What a goal has to reach, as a row names it that builds it: the id of a criterion or of
    /// a part of the spec.
    ItemId
);

impl From<CriterionId> for ItemId {
    fn from(id: CriterionId) -> Self {
        Self(id.to_string())
    }
}

named_id!(
    /// An option of a decision, such as `A` (flow 2 §4). An option that is
    /// still the same in a new draft keeps its id.
    OptionId
);

pub type Tags = BTreeSet<String>;

/// One run of a job on one host: the key of an attempt and of its reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AttemptRef {
    pub job_id: JobId,
    pub attempt: u32,
}

impl fmt::Display for AttemptRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.job_id, self.attempt)
    }
}

/// A pull request: the structured `prs` entry (Q2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PrRef {
    pub repo: RepoName,
    pub number: u64,
}

impl fmt::Display for PrRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo, self.number)
    }
}

/// Milliseconds since the Unix epoch, UTC. An integer, so a JSON round trip
/// through Postgres `jsonb` is exact.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Timestamp(pub i64);

/// A length of time in milliseconds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Span(pub i64);

impl Span {
    #[must_use]
    pub const fn secs(n: i64) -> Self {
        Self(n * 1_000)
    }
    #[must_use]
    pub const fn mins(n: i64) -> Self {
        Self(n * 60_000)
    }
    #[must_use]
    pub const fn hours(n: i64) -> Self {
        Self(n * 3_600_000)
    }
    #[must_use]
    pub const fn as_secs(self) -> i64 {
        self.0 / 1_000
    }
}

// Time arithmetic saturates: a time can come from a daemon, and no input
// may panic or wrap the fold.
impl Add<Span> for Timestamp {
    type Output = Self;
    fn add(self, rhs: Span) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

impl Sub<Self> for Timestamp {
    type Output = Span;
    fn sub(self, rhs: Self) -> Span {
        Span(self.0.saturating_sub(rhs.0))
    }
}

impl Add<Self> for Span {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }
}

/// A share in basis points: 9000 is 90 %. An integer for the same reason as
/// [`Timestamp`].
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Bp(pub u32);

impl Bp {
    #[must_use]
    pub const fn pct(n: u32) -> Self {
        Self(n * 100)
    }
}

/// In percent, exactly: `53.6 %`.
impl fmt::Display for Bp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (whole, rest) = (self.0 / 100, self.0 % 100);
        match (rest / 10, rest % 10) {
            (0, 0) => write!(f, "{whole} %"),
            (tenths, 0) => write!(f, "{whole}.{tenths} %"),
            _ => write!(f, "{whole}.{rest:02} %"),
        }
    }
}

/// An amount of host resources: a reservation, a capacity or a measured peak.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub cores_milli: u32,
    pub ram_mb: u64,
    pub disk_mb: u64,
}

impl Size {
    /// The sum, saturating: a host reports its own sizes.
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self {
            cores_milli: self.cores_milli.saturating_add(other.cores_milli),
            ram_mb: self.ram_mb.saturating_add(other.ram_mb),
            disk_mb: self.disk_mb.saturating_add(other.disk_mb),
        }
    }

    /// The larger value of each dimension: how peaks accumulate.
    #[must_use]
    pub fn max(self, other: Self) -> Self {
        Self {
            cores_milli: self.cores_milli.max(other.cores_milli),
            ram_mb: self.ram_mb.max(other.ram_mb),
            disk_mb: self.disk_mb.max(other.disk_mb),
        }
    }

    /// The smaller value of each dimension.
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        Self {
            cores_milli: self.cores_milli.min(other.cores_milli),
            ram_mb: self.ram_mb.min(other.ram_mb),
            disk_mb: self.disk_mb.min(other.disk_mb),
        }
    }

    #[must_use]
    pub fn fits_within(self, capacity: Self) -> bool {
        self.cores_milli <= capacity.cores_milli
            && self.ram_mb <= capacity.ram_mb
            && self.disk_mb <= capacity.disk_mb
    }

    /// This amount times `pct` percent, rounded down and saturating.
    #[must_use]
    pub fn scaled(self, pct: u32) -> Self {
        let scale = |amount: u64| {
            let scaled = u128::from(amount) * u128::from(pct) / 100;
            u64::try_from(scaled).unwrap_or(u64::MAX)
        };
        Self {
            cores_milli: u32::try_from(scale(u64::from(self.cores_milli))).unwrap_or(u32::MAX),
            ram_mb: scale(self.ram_mb),
            disk_mb: scale(self.disk_mb),
        }
    }
}

/// Who caused an event (J47, G36). Written `core`, `daemon:<host>`, `user`,
/// `driver`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Core,
    Daemon(HostId),
    User,
    Driver,
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Core => f.write_str("core"),
            Self::Daemon(host) => write!(f, "daemon:{host}"),
            Self::User => f.write_str("user"),
            Self::Driver => f.write_str("driver"),
        }
    }
}

impl FromStr for Actor {
    type Err = ParseIdError;
    fn from_str(s: &str) -> Result<Self, ParseIdError> {
        match s {
            "core" => Ok(Self::Core),
            "user" => Ok(Self::User),
            "driver" => Ok(Self::Driver),
            other => other
                .strip_prefix("daemon:")
                .filter(|host| !host.is_empty())
                .map(|host| Self::Daemon(HostId::from(host)))
                .ok_or_else(|| ParseIdError {
                    expected: "daemon:",
                    got: s.to_owned(),
                }),
        }
    }
}

impl Serialize for Actor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Actor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
