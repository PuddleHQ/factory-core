//! The daemon → core spool (flow 5 §3.2, J83): one append-only JSONL file per
//! `boot_id`, one gap-free `seq` series per file. An entry stays until the
//! core acks its seq; an ack rewrites the file without the acked prefix.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fc_proto::hostlink::v1::{DaemonMsg, FinishedAttempt, SpoolCursor, daemon_msg::Body};
use fc_proto::link;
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
    /// The bytes of whole lines this process wrote to `file`.
    len: u64,
    /// A failed append may have left part of a line after `len`.
    torn: bool,
}

pub struct Spool {
    dir: PathBuf,
    /// Earlier boots' series with entries left, oldest first.
    earlier: Vec<BootLog>,
    /// This boot's series.
    current: BootLog,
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
    /// Every series, oldest first; this boot's is last.
    fn series(&self) -> impl Iterator<Item = &BootLog> {
        self.earlier.iter().chain(std::iter::once(&self.current))
    }

    /// Loads every earlier series under `dir` and starts a new one for `boot_id`.
    pub fn open(dir: &Path, boot_id: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut names: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
            .collect();
        names.sort();
        let mut earlier = Vec::new();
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
            // An earlier series is only acked, which rewrites its file.
            earlier.push(BootLog {
                boot_id: old_boot,
                path,
                file,
                pending,
                last_seq,
                len: 0,
                torn: false,
            });
        }
        let started_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let path = dir.join(format!("{started_ms:020}-{boot_id}.jsonl"));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        sync_dir(dir)?;
        Ok(Self {
            dir: dir.to_owned(),
            earlier,
            current: BootLog {
                boot_id: boot_id.to_owned(),
                path,
                file,
                pending: VecDeque::new(),
                last_seq: 0,
                len: 0,
                torn: false,
            },
            dirty: false,
        })
    }

    /// Gives `body` this boot's next seq, writes it, and fsyncs it if it is
    /// one of the durable kinds. Returns the seq.
    ///
    /// The one place where a message enters the spool, so the one check of
    /// its size (F5-J53): a message over `link::DAEMON_MSG_MAX` would end
    /// every session that sends it. A `BriefUpdate` over it is refused,
    /// because its run still waits for the answer and can send less. Any
    /// other message is made to fit.
    ///
    /// A failed append spools nothing and its seq goes to the next message.
    /// It may leave part of a line in the file. The next line written behind
    /// that part would not parse on a reload, and its message would be lost,
    /// so the file is first cut back to its last whole line.
    pub fn append(&mut self, body: Body) -> io::Result<u64> {
        let update = matches!(body, Body::BriefUpdate(_));
        let log = &mut self.current;
        let mut msg = DaemonMsg {
            boot_id: log.boot_id.clone(),
            seq: log.last_seq + 1,
            ts_host: Some(SystemTime::now().into()),
            body: Some(body),
        };
        if let Some(oversize) = link::fit(&mut msg) {
            if update {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "its message is {} bytes, and one message carries at most {}: send less in one update",
                        oversize.bytes,
                        link::DAEMON_MSG_MAX
                    ),
                ));
            }
            crate::log(&format!("spool: seq {} was {oversize}", msg.seq));
        }
        let fsync = msg.body.as_ref().is_some_and(durable);
        let line = serde_json::to_string(&Line {
            seq: msg.seq,
            pb: hex(&msg.encode_to_vec()),
        })?;
        let line = format!("{line}\n");
        if log.torn {
            log.file.set_len(log.len)?;
            log.torn = false;
        }
        let written = log.file.write_all(line.as_bytes());
        let written = if fsync {
            written.and_then(|()| log.file.sync_data())
        } else {
            self.dirty = true;
            written
        };
        if let Err(e) = written {
            log.torn = true;
            return Err(e);
        }
        log.len += line.len() as u64;
        log.last_seq = msg.seq;
        log.pending.push_back(msg);
        Ok(log.last_seq)
    }

    /// The 100 ms batch sync of the non-durable kinds.
    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty {
            self.current.file.sync_data()?;
            self.dirty = false;
        }
        Ok(())
    }

    /// Drops the entries of `boot_id` up to `seq`. An earlier boot's series
    /// with nothing left is deleted.
    pub fn ack(&mut self, boot_id: &str, seq: u64) -> io::Result<()> {
        let earlier = self.earlier.iter().position(|l| l.boot_id == boot_id);
        let log = match earlier {
            Some(i) => self.earlier.get_mut(i),
            None if self.current.boot_id == boot_id => Some(&mut self.current),
            None => None,
        };
        let Some(log) = log else {
            return Ok(());
        };
        let before = log.pending.len();
        while log.pending.front().is_some_and(|m| m.seq <= seq) {
            log.pending.pop_front();
        }
        if log.pending.len() == before {
            return Ok(());
        }
        if let Some(i) = earlier
            && log.pending.is_empty()
        {
            fs::remove_file(&log.path)?;
            self.earlier.remove(i);
            return sync_dir(&self.dir);
        }
        let tmp = log.path.with_extension("tmp");
        let mut out = File::create(&tmp)?;
        let mut len = 0;
        for m in &log.pending {
            let line = serde_json::to_string(&Line {
                seq: m.seq,
                pb: hex(&m.encode_to_vec()),
            })?;
            let line = format!("{line}\n");
            out.write_all(line.as_bytes())?;
            len += line.len() as u64;
        }
        out.sync_all()?;
        fs::rename(&tmp, &log.path)?;
        sync_dir(&self.dir)?;
        log.file = OpenOptions::new().append(true).open(&log.path)?;
        (log.len, log.torn) = (len, false);
        if earlier.is_none() {
            self.dirty = false;
        }
        Ok(())
    }

    /// Per series: the highest seq spooled (`RegisterRequest.spool`).
    #[must_use]
    pub fn cursors(&self) -> Vec<SpoolCursor> {
        self.series()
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
        self.series()
            .flat_map(|l| &l.pending)
            .filter_map(|m| {
                let (job_id, attempt) = match m.body.as_ref()? {
                    Body::Result(r) => (&r.job_id, r.attempt),
                    Body::Death(d) => (&d.job_id, d.attempt),
                    Body::Accept(_)
                    | Body::Reject(_)
                    | Body::Started(_)
                    | Body::RuntimeEvent(_)
                    | Body::ResourceSample(_)
                    | Body::BriefUpdate(_)
                    | Body::Heartbeat(_)
                    | Body::UsageSample(_)
                    | Body::TokenRequest(_)
                    | Body::Attachment(_)
                    | Body::CleanupDone(_)
                    | Body::CmdAck(_)
                    | Body::UsageProbe(_) => return None,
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
        self.series()
            .flat_map(|l| {
                let from = sent(&l.boot_id);
                l.pending.iter().filter(move |m| m.seq > from).cloned()
            })
            .collect()
    }
}

fn read_entries(path: &Path) -> io::Result<VecDeque<DaemonMsg>> {
    let mut out = VecDeque::new();
    for line in BufReader::new(File::open(path)?).split(b'\n') {
        // A torn last line (a crash mid-write) does not parse and is dropped:
        // its message was never sent, since sending follows the write. So is
        // a line that is no text: one such byte must not keep the daemon
        // from starting.
        let Ok(l) = serde_json::from_slice::<Line>(&line?) else {
            continue;
        };
        let Some(bytes) = unhex(&l.pb) else { continue };
        if let Ok(mut msg) = DaemonMsg::decode(bytes.as_slice()) {
            // An entry from before the size check of `append`.
            if let Some(oversize) = link::fit(&mut msg) {
                crate::log(&format!(
                    "spool: {}/{} was {oversize}",
                    msg.boot_id, msg.seq
                ));
            }
            out.push_back(msg);
        }
    }
    Ok(out)
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|b| [b >> 4, b & 0xf])
        .filter_map(|n| char::from_digit(n.into(), 16))
        .collect()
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
            notify: std::sync::Arc::default(),
        }
    }

    pub fn send(&self, body: Body) -> io::Result<u64> {
        let seq = self.spool().append(body)?;
        self.notify.notify_one();
        Ok(seq)
    }

    #[expect(
        clippy::expect_used,
        reason = "a panic mid-append can leave last_seq behind the file; spooling on would reuse a seq"
    )]
    pub fn spool(&self) -> std::sync::MutexGuard<'_, Spool> {
        self.spool.lock().expect("spool lock")
    }

    pub async fn changed(&self) {
        self.notify.notified().await;
    }
}
