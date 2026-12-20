//! The daemon → core spool (flow 5 §3.2, J83): one append-only JSONL file per
//! `boot_id`, one gap-free `seq` series per file. An entry stays until the
//! core acks its seq; an ack rewrites the file without the acked prefix.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fc_proto::hostlink::v1::{DaemonMsg, FinishedAttempt, SpoolCursor, daemon_msg::Body};
use prost::Message;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Line {
    seq: u64,
    /// The `DaemonMsg` protobuf, hex encoded.
    pb: String,
}

struct BootLog {
    boot_id: String,
    path: PathBuf,
    file: File,
    pending: VecDeque<DaemonMsg>,
    last_seq: u64,
}

pub struct Spool {
    dir: PathBuf,
    /// Oldest series first; the last one is this boot's.
    logs: Vec<BootLog>,
    dirty: bool,
}

/// Messages fsynced at once; the rest are synced by `flush` every 100 ms.
fn durable(body: &Body) -> bool {
    matches!(
        body,
        Body::Accept(_)
            | Body::Started(_)
            | Body::Result(_)
            | Body::Death(_)
            | Body::CleanupDone(_)
    )
}

impl Spool {
    /// Loads every earlier series under `dir` and starts a new one for `boot_id`.
    pub fn open(dir: &Path, boot_id: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut names: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        names.sort();
        let mut logs = Vec::new();
        for path in names {
            let Some(old_boot) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.split_once('-'))
                .map(|(_, b)| b.to_owned())
            else {
                continue;
            };
            let pending = read_entries(&path)?;
            if pending.is_empty() {
                fs::remove_file(&path)?;
                continue;
            }
            let last_seq = pending.back().map_or(0, |m| m.seq);
            let file = OpenOptions::new().append(true).open(&path)?;
            logs.push(BootLog {
                boot_id: old_boot,
                path,
                file,
                pending,
                last_seq,
            });
        }
        let started_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let path = dir.join(format!("{started_ms:020}-{boot_id}.jsonl"));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        sync_dir(dir)?;
        logs.push(BootLog {
            boot_id: boot_id.to_owned(),
            path,
            file,
            pending: VecDeque::new(),
            last_seq: 0,
        });
        Ok(Self {
            dir: dir.to_owned(),
            logs,
            dirty: false,
        })
    }

    /// Gives `body` this boot's next seq, writes it, and fsyncs it if it is
    /// one of the durable kinds. Returns the seq.
    pub fn append(&mut self, body: Body) -> io::Result<u64> {
        let fsync = durable(&body);
        let log = self
            .logs
            .last_mut()
            .expect("the current series always exists");
        let msg = DaemonMsg {
            boot_id: log.boot_id.clone(),
            seq: log.last_seq + 1,
            ts_host: Some(SystemTime::now().into()),
            body: Some(body),
        };
        let line = serde_json::to_string(&Line {
            seq: msg.seq,
            pb: hex(&msg.encode_to_vec()),
        })?;
        log.file.write_all(format!("{line}\n").as_bytes())?;
        if fsync {
            log.file.sync_data()?;
        } else {
            self.dirty = true;
        }
        log.last_seq = msg.seq;
        log.pending.push_back(msg);
        Ok(log.last_seq)
    }

    /// The 100 ms batch sync of the non-durable kinds.
    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty {
            self.logs.last().expect("current series").file.sync_data()?;
            self.dirty = false;
        }
        Ok(())
    }

    /// Drops the entries of `boot_id` up to `seq`. An earlier boot's series
    /// with nothing left is deleted.
    pub fn ack(&mut self, boot_id: &str, seq: u64) -> io::Result<()> {
        let Some(i) = self.logs.iter().position(|l| l.boot_id == boot_id) else {
            return Ok(());
        };
        let is_current = i + 1 == self.logs.len();
        let log = &mut self.logs[i];
        let before = log.pending.len();
        while log.pending.front().is_some_and(|m| m.seq <= seq) {
            log.pending.pop_front();
        }
        if log.pending.len() == before {
            return Ok(());
        }
        if !is_current && log.pending.is_empty() {
            fs::remove_file(&log.path)?;
            self.logs.remove(i);
            return sync_dir(&self.dir);
        }
        let tmp = log.path.with_extension("tmp");
        let mut out = File::create(&tmp)?;
        for m in &log.pending {
            let line = serde_json::to_string(&Line {
                seq: m.seq,
                pb: hex(&m.encode_to_vec()),
            })?;
            out.write_all(format!("{line}\n").as_bytes())?;
        }
        out.sync_all()?;
        fs::rename(&tmp, &log.path)?;
        sync_dir(&self.dir)?;
        log.file = OpenOptions::new().append(true).open(&log.path)?;
        if is_current {
            self.dirty = false;
        }
        Ok(())
    }

    /// Per series: the highest seq spooled (`RegisterRequest.spool`).
    #[must_use]
    pub fn cursors(&self) -> Vec<SpoolCursor> {
        self.logs
            .iter()
            .map(|l| SpoolCursor {
                boot_id: l.boot_id.clone(),
                last_seq: l.last_seq,
            })
            .collect()
    }

    /// Every unacked `Result` and `Death`, oldest series first
    /// (`RegisterRequest.finished`, J106): the attempt has ended, and the core
    /// has not yet committed how.
    #[must_use]
    pub fn finished(&self) -> Vec<FinishedAttempt> {
        self.logs
            .iter()
            .flat_map(|l| &l.pending)
            .filter_map(|m| {
                let (job_id, attempt) = match m.body.as_ref()? {
                    Body::Result(r) => (&r.job_id, r.attempt),
                    Body::Death(d) => (&d.job_id, d.attempt),
                    _ => return None,
                };
                Some(FinishedAttempt {
                    job_id: job_id.clone(),
                    attempt,
                    boot_id: m.boot_id.clone(),
                    seq: m.seq,
                })
            })
            .collect()
    }

    /// Unacked entries after the given per-boot cursors, oldest series first.
    pub fn after(&self, sent: &dyn Fn(&str) -> u64) -> Vec<DaemonMsg> {
        self.logs
            .iter()
            .flat_map(|l| {
                let from = sent(&l.boot_id);
                l.pending.iter().filter(move |m| m.seq > from).cloned()
            })
            .collect()
    }
}

fn read_entries(path: &Path) -> io::Result<VecDeque<DaemonMsg>> {
    let mut out = VecDeque::new();
    for line in BufReader::new(File::open(path)?).lines() {
        // A torn last line (a crash mid-write) does not parse and is dropped:
        // its message was never sent, since sending follows the write.
        let Ok(l) = serde_json::from_str::<Line>(&line?) else {
            continue;
        };
        let Some(bytes) = unhex(&l.pb) else { continue };
        if let Ok(msg) = DaemonMsg::decode(bytes.as_slice()) {
            out.push_back(msg);
        }
    }
    Ok(out)
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

/// The one way a daemon message leaves: spooled first, then picked up by the
/// link's sender, which `notify` wakes.
#[derive(Clone)]
pub struct Outbox {
    spool: std::sync::Arc<std::sync::Mutex<Spool>>,
    notify: std::sync::Arc<tokio::sync::Notify>,
}

impl Outbox {
    #[must_use]
    pub fn new(spool: Spool) -> Self {
        Self {
            spool: std::sync::Arc::new(std::sync::Mutex::new(spool)),
            notify: Default::default(),
        }
    }

    pub fn send(&self, body: Body) -> io::Result<u64> {
        let seq = self.spool().append(body)?;
        self.notify.notify_one();
        Ok(seq)
    }

    pub fn spool(&self) -> std::sync::MutexGuard<'_, Spool> {
        self.spool.lock().expect("spool lock")
    }

    pub async fn changed(&self) {
        self.notify.notified().await;
    }

    /// Wakes the sender without a new message, e.g. after a reconnect.
    pub fn poke(&self) {
        self.notify.notify_one();
    }
}
