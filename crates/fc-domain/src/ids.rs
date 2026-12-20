//! Identifiers and the small value types every event and rule shares.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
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
named_id!(
    /// A decision a task waits on (flow 2). No decision exists in the skeleton.
    DecisionId
);
named_id!(
    /// A goal a task links (§1.19). No goal exists in the skeleton.
    GoalId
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
    pub const fn secs(n: i64) -> Span {
        Span(n * 1_000)
    }
    pub const fn mins(n: i64) -> Span {
        Span(n * 60_000)
    }
    pub const fn hours(n: i64) -> Span {
        Span(n * 3_600_000)
    }
    pub const fn as_secs(self) -> i64 {
        self.0 / 1_000
    }
}

// Time arithmetic saturates: a time can come from a daemon, and no input
// may panic or wrap the fold.
impl Add<Span> for Timestamp {
    type Output = Timestamp;
    fn add(self, rhs: Span) -> Timestamp {
        Timestamp(self.0.saturating_add(rhs.0))
    }
}

impl Sub<Timestamp> for Timestamp {
    type Output = Span;
    fn sub(self, rhs: Timestamp) -> Span {
        Span(self.0.saturating_sub(rhs.0))
    }
}

impl Add<Span> for Span {
    type Output = Span;
    fn add(self, rhs: Span) -> Span {
        Span(self.0.saturating_add(rhs.0))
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
    pub const fn pct(n: u32) -> Bp {
        Bp(n * 100)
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
    pub fn plus(self, other: Size) -> Size {
        Size {
            cores_milli: self.cores_milli.saturating_add(other.cores_milli),
            ram_mb: self.ram_mb.saturating_add(other.ram_mb),
            disk_mb: self.disk_mb.saturating_add(other.disk_mb),
        }
    }

    /// The larger value of each dimension: how peaks accumulate.
    pub fn max(self, other: Size) -> Size {
        Size {
            cores_milli: self.cores_milli.max(other.cores_milli),
            ram_mb: self.ram_mb.max(other.ram_mb),
            disk_mb: self.disk_mb.max(other.disk_mb),
        }
    }

    pub fn fits_within(self, capacity: Size) -> bool {
        self.cores_milli <= capacity.cores_milli
            && self.ram_mb <= capacity.ram_mb
            && self.disk_mb <= capacity.disk_mb
    }

    /// This amount times `pct` percent, rounded down and saturating.
    pub fn scaled(self, pct: u32) -> Size {
        let scale = |amount: u64| {
            let scaled = u128::from(amount) * u128::from(pct) / 100;
            u64::try_from(scaled).unwrap_or(u64::MAX)
        };
        Size {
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
            Actor::Core => f.write_str("core"),
            Actor::Daemon(host) => write!(f, "daemon:{host}"),
            Actor::User => f.write_str("user"),
            Actor::Driver => f.write_str("driver"),
        }
    }
}

impl FromStr for Actor {
    type Err = ParseIdError;
    fn from_str(s: &str) -> Result<Self, ParseIdError> {
        match s {
            "core" => Ok(Actor::Core),
            "user" => Ok(Actor::User),
            "driver" => Ok(Actor::Driver),
            other => other
                .strip_prefix("daemon:")
                .filter(|host| !host.is_empty())
                .map(|host| Actor::Daemon(HostId::from(host)))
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
