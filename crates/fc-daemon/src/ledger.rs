//! The daemon's durable claims (flow 5 §2.3, §3.2): one record per
//! `(job_id, attempt)`, written and fsynced before the runtime spawns, and the
//! last core command applied. Both survive `kill -9`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AttemptKey {
    pub job_id: String,
    pub attempt: u32,
}

impl AttemptKey {
    fn file_name(&self) -> String {
        format!("{}.a{}.json", self.job_id, self.attempt)
    }
}

/// Where the worktree of a started attempt lives, as `Started` reported it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub worktree: PathBuf,
    pub branch: String,
    pub base_sha: String,
}

/// The lifecycle of one attempt on this host. Only `Assigned`, `Accepted`
/// and `Started` are live; `Rejected` and `Ended` are terminal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    /// Claimed: nothing has been spawned.
    Assigned,
    Rejected {
        reason: i32,
        detail: String,
    },
    Accepted {
        placed: Placed,
    },
    Started {
        placed: Placed,
        pgid: i32,
        pid: i32,
        started_at_ms: u64,
    },
    /// The terminal `Result` or `Death` is in the spool.
    Ended {
        placed: Option<Placed>,
    },
}

impl Phase {
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::Assigned | Self::Accepted { .. } | Self::Started { .. }
        )
    }

    #[must_use]
    pub fn placed(&self) -> Option<&Placed> {
        match self {
            Self::Accepted { placed } | Self::Started { placed, .. } => Some(placed),
            Self::Ended { placed } => placed.as_ref(),
            Self::Assigned | Self::Rejected { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub key: AttemptKey,
    pub task_id: String,
    pub repo: String,
    pub phase: Phase,
}

impl AttemptRecord {
    /// Whether the attempt judges a head or reads a branch, so that its
    /// directory is no worktree (flow 5 §3.10). Only a job without a task names its directory
    /// after itself, which a placement that was cut off shows too. Its run
    /// writes no branch.
    #[must_use]
    pub fn is_judged(&self) -> bool {
        let on_a_branch = self.phase.placed().is_some_and(|p| !p.branch.is_empty());
        self.task_id == self.key.job_id && !on_a_branch
    }
}

pub struct Ledger {
    dir: PathBuf,
}

impl Ledger {
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir.join("attempts"))?;
        Ok(Self {
            dir: dir.to_owned(),
        })
    }

    pub fn get(&self, key: &AttemptKey) -> io::Result<Option<AttemptRecord>> {
        match fs::read(self.dir.join("attempts").join(key.file_name())) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes the record durably: temp file, fsync, rename, fsync the dir.
    pub fn put(&self, rec: &AttemptRecord) -> io::Result<()> {
        write_durably(
            &self.dir.join("attempts"),
            &rec.key.file_name(),
            &serde_json::to_vec(rec)?,
        )
    }

    pub fn all(&self) -> io::Result<Vec<AttemptRecord>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.dir.join("attempts"))? {
            let path = entry?.path();
            if path.extension().is_some_and(|x| x == "json") {
                out.push(serde_json::from_slice(&fs::read(path)?)?);
            }
        }
        out.sort_by(|a: &AttemptRecord, b| a.key.cmp(&b.key));
        Ok(out)
    }

    pub fn last_cmd_seq(&self) -> io::Result<u64> {
        match fs::read_to_string(self.dir.join("last_cmd_seq")) {
            Ok(s) => Ok(s.trim().parse().unwrap_or(0)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e),
        }
    }

    pub fn set_last_cmd_seq(&self, seq: u64) -> io::Result<()> {
        write_durably(&self.dir, "last_cmd_seq", seq.to_string().as_bytes())
    }
}

fn write_durably(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&tmp, dir.join(name))?;
    File::open(dir)?.sync_all()
}
