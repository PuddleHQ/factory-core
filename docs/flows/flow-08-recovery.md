# Flow 8 — Recovery and resilience (minimal)

*Drafted 2026-12-22, minimal scope for the cut-down MWE
([04-strategy.md — Steps](../04-strategy.md#steps)). Sources: `STATUS.md`
2026-12-22 (the answers F8-Q1 to F8-Q5, the core runner, the driver's surgery
limits), [the prepared questions](questions-flows-02-04-08-11.md#flow-8-recovery-and-resilience-minimal),
the skeleton's restart order (J88), [flow 5](flow-05-jobs-and-runtimes.md)
(re-registration, death causes, the usage probe), [flow 6](flow-06-landing.md)
(GitHub intents) and the code in `crates/`. **Signed off by the user on 2026-12-22.***

**Labels** as in [flow 5](flow-05-jobs-and-runtimes.md): `verified`,
`confirmed`, `judgment`. New judgments are numbered F8-J*n* and listed in
[§12](#12-judgments-introduced-by-this-flow). Every one is a reversible
default. **Scope tags:** **[S]** built in the walking skeleton, **[MWE]**,
**[v1]**.

## 0. The flow in one paragraph

The event log in Postgres is the only state the core needs. After a crash,
a power loss or a sleep, the machine starts its services, the core waits for
Postgres, loads its state, records `core.booted`, takes the daemons back,
finishes its open GitHub intents and ticks. Running attempts are killed and
relaunched from their briefs. A usage stop ends by itself after the reset.
None of this needs a human step. When the core crashes again and again, systemd
stops restarting it, and the driver repairs it. The driver repairs a core that
still takes commands through recorded commands only. It repairs a core that
takes none directly, and records the repair afterwards.

## 1. Where the parts run [MWE]

**Everything runs on this WSL machine for now**: the core, the daemon and the
usage probe (confirmed 2026-12-22, core runner; the probe follows from F8-Q5 A,
"on the core's host"). This temporarily overrides the confirmed rule that the
core does not run on the user's desktop or WSL
([02-constraints.md — Resilience](../02-constraints.md#resilience)). That rule
is still the target. Deployment comes later, and `claude-sandbox` is available
when separation is wanted.

What the override costs until then: when the PC is off or asleep, the whole
factory is down, and nothing on the machine can say so (§6).

| part | runs as | restarts |
|---|---|---|
| Postgres | a system service | systemd |
| `factory-core` | a system service with `Restart=always`, after Postgres | systemd, with the crash-loop guard (§5) |
| `factory-daemon` | a system service with `Restart=always`, running as the user who is logged in to `claude` | systemd; the daemon restarts the usage probe itself (J97) |
| WSL | a Windows boot task | Windows |

- **System services, not user units** (confirmed, F8-Q1 A, F8-Q3 A). The
  experiment's `systemctl --user` units died with the WSL login on 12-01
  (verified, E3).
- **The boot task starts WSL without a Windows login** (confirmed, F8-Q3 A) and
  keeps one process open in it. Microsoft's documentation says that "systemd
  services will NOT keep your WSL instance alive", and that an idle instance
  stops after 15 s unless `instanceIdleTimeout` is -1 (verified, docs,
  2026-12-22). So the setup does both: the boot task holds a process, and
  `.wslconfig` turns the idle stop off (**judgment**, F8-J1).
- **systemd already runs** in this WSL instance: `/etc/wsl.conf` sets
  `systemd=true`, version 257 (verified on the machine, 2026-12-22). The
  service units and the boot task do not exist yet. Today
  `tools/dev-live.sh` starts the processes by hand. It starts the core again when the
  core ends, and stops at the fifth start in 10 min (§5). It does not start the daemon or
  Postgres again.
- **The daemon's unit kills its whole control group on stop**, which is
  systemd's default. No runtime outlives its daemon, so nothing unsupervised
  keeps running. Adoption in v1 needs `KillMode=process` instead
  (**judgment**, F8-J1).
- **The PC must not go to sleep on its own.** This is a Windows power setting
  and part of the setup (**judgment**, F8-J1). If it sleeps anyway, §3 applies.

## 2. The boot sequence

Steps 2 to 6 are J88's order. Steps 1 and 3b are new.

| step | action | if it fails | tag |
|---|---|---|---|
| 1 | Connect to Postgres. Retry after 1, 2, 4 … up to 30 s, without a limit and without exiting (**judgment**, F8-J2) | keep waiting; no listener is open yet. What Postgres refuses for good ends the start (§3, F8-J16). Another core that holds the database is waited for too (§3, F8-J19) | [MWE] |
| 2 | Migrate the schema. Load the projection, or rebuild it from the events when it is behind the log or from another state version | exit; §5. When the connection is lost, begin again at step 1 (§3, F8-J25). A schema that a newer version made is refused, and not changed (**judgment**, F8-J18) | [S] |
| 3 | Append `core.booted` ([flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue)) | exit; §5 | [S] |
| 3b | For each crash-loop marker in `state_dir`, append `core.crash_looped`, then rename the file (§5) | A marker or folder that does not read is named on stderr, and the boot goes on (F8-J24). A failed append: exit; §5 | [MWE] |
| 4 | Open the listener. Take back the daemons that register, and accept operator commands | — | [S] |
| 5 | Resume the open GitHub intents: read GitHub first, record the read-back, and repeat the call only if the read shows that it did not happen | retry with backoff, 1 s doubling to 5 min (verified, `effects.rs`) | [S] |
| 6 | Tick, and poll GitHub | — | [S] |

What each part finds after the boot:

- **Running attempts** are killed on re-registration and relaunched fresh from
  the brief, with cause `core-restart`, not counted (confirmed, G17, batch 7;
  counting J78). An attempt that ended while the core was down keeps its
  result, because the daemon replays it from its spool (J106).
- **Hosts** get no placement until they register in this boot. A host's silence
  counts from the boot at the earliest, so no host is lost because the core was
  down (J88).
- **Merges** that happened meanwhile appear in the next GitHub poll
  ([flow 6 §6](flow-06-landing.md#6-reading-github-the-truth-the-cadence-the-rate-limit-s)).
- **Backoffs and usage resets** are times in the state, compared with the clock
  on every pass. One that ended during the outage counts as ended on the first
  tick.
- **The last pass of a killed core** can still commit in Postgres after the kill.
  The lock of F8-J19 is held until that has ended, so step 1 waits for it, and the
  boot starts from the whole log. Step 2 waits for an open pass too, before it
  reads: a binary from before the lock does not hold it. That wait has no limit,
  and the core prints one line before it.
- **Repeating a boot is safe.** A crash at any step leaves the log whole,
  because each pass commits as one transaction, and the next boot starts at
  step 1 again.

Every core restart costs the progress of the running attempts, a planned
restart for a new version included. The driver therefore switches versions when
few attempts run. Adoption removes this cost [v1].

## 3. What fails and what recovers it

"Human step" means a step by the driver or the user.

| failure | noticed by | recovery | lost | human step |
|---|---|---|---|---|
| The core crashes once | systemd | restart, §2 | the progress of running attempts | none |
| The core crashes again and again | the systemd start limit | stopped, then repaired (§5, §8) | the factory waits | the driver |
| The daemon crashes | systemd; the core sees a new `boot_id` | restart; attempts relaunch, not counted | the progress of running attempts | none |
| The usage probe dies | the daemon | restarted with backoff (J97) | nothing | none |
| Postgres is down | the core's next query fails | the core exits once and waits at step 1; daemons spool; §2 when Postgres is back | nothing recorded | none, if Postgres restarts |
| WSL stops, or the PC loses power and comes back | the boot task | all services start, §2 | the progress of running attempts | none |
| The PC stays off | nobody, until §6 has a channel | — | time | the user turns it on |
| The PC sleeps | the clock gap (below) | the core restarts itself, §2 | the progress of running attempts | none, once the PC wakes |
| The network or GitHub is down | the effect runner, the poller, the daemon | intents retry; `network` deaths back off and do not count ([flow 5 §7.1](flow-05-jobs-and-runtimes.md#71-causes)) | nothing | none |
| A usage limit | the limit error or the feed | resume after the reset (§4) | time | none |
| The `claude` login expires | the pool goes `stale` | — | time | the user logs in |
| The database is lost or damaged | step 2 fails | restore a dump (§9) | the events since the dump | the driver |

**Waiting for Postgres** (confirmed, J64: the core waits, with no launches and
no state changes). The writer exits with code 70 on any store error, which drops a
state that it can no longer trust. If the next boot exited too, the start limit of §5
would leave the core stopped for good after an outage of a few minutes, which needs a
human step. So the boot waits at step 1 (`connect` in `crates/fc-core/src/boot.rs`). An
outage then costs one restart, however long it lasts (**judgment**, F8-J2). Each try that
fails prints one line with the reason. A server that takes the connection and does not
answer in 10 s counts as a failed try.

**What no wait ends** (**judgment**, F8-J16). A URL that does not parse or names no host, a
refused user or password, and a database that does not exist stay wrong until a person
acts. The core exits with code 1 and prints what Postgres said, so that the unit becomes
`failed` and somebody looks. A URL that does not parse is not shown, and neither is any
part of it, because it can hold the password. Everything else counts as an outage. That
includes a URL without a password when Postgres asks for one, and `sslmode=require`
against a server without TLS. Those wait without an end, although only a
person can put them right. Such an error in the wrong group costs a line in the log every
30 s, and not a core that stays down.

**One core for one database** (**judgment**, F8-J19). A core takes an advisory lock on the
connection that its writer uses, before it migrates or reads anything
(`connect_as_core` in `crates/fc-store/src/lib.rs`). A second core on the same database
waits as for an outage, and each try prints which process of Postgres holds the lock, and
since when.

- **A core that died** holds it no longer than its connection. The kernel closes that with the
  process, and Postgres then ends the session, once a query that runs in it has ended. The
  next boot loses a second at most in the usual case. When Postgres runs on another machine
  and the core's machine is gone, nothing closes the connection. Postgres notices that by its
  own `tcp_keepalives_*`, after more than 2 h with the usual settings. Whoever moves Postgres
  sets them to about a minute.
- **A connection that ends** ends the core at once, with code 70. The writer watches it. The
  next pass would notice too, but up to 15 s later, and the effect runner could call GitHub
  meanwhile beside the core that has taken the lock.
- **A connection that is lost without a word** still looks whole to the core, as when the
  network between two machines fails or a firewall forgets the connection. Postgres can have
  ended the session meanwhile and given the lock to another core. So the core's connection has
  short keepalives and a `tcp_user_timeout`: it ends within 25 s, and the core with it. For
  those 25 s two cores can run. A socket on the same machine cannot be lost this way.
- **A proxy** that keeps the core's side open after it has lost Postgres hides the loss from the
  keepalives, because the proxy answers them. The core then waits in its next pass, 15 s later
  at most. It records nothing more, and so starts nothing new, and the limit on an answer ends it.
- **A call without an answer** (**judgment**, F8-J21). Each pass, and each search for a key, has
  120 s for its answer (`crates/fc-store/src/limit.rs`). Then the core ends with code 70 and a
  line that names the event or the search. The limit is `CLOCK_GAP`, because a pass that takes
  longer ends the core at the next one anyway (F8-J3). On 2026-12-26 a tick took up to 1.3 s with
  1,000 waiting tasks of 2 kB each, and up to 10 s with 4,000, in a debug build on a machine with
  a load of 70. An input has two such passes. The calls of a boot before `core.booted` have a
  watch and no limit, because a migration and the wait for an open pass can take as long as they
  need (the table below).
- **A quiet connection** is not ended by the server: the core sets `idle_session_timeout` and
  `idle_in_transaction_session_timeout` to 0 for its session. It is quiet in a transaction while
  it folds a long log.
- **A pooler** that gives a session to several clients, as PgBouncer does in transaction mode,
  breaks the lock. The core needs a connection of its own.
- **Beside a running core** go `factory-core dump` and `fc-dev replay-check`. They are readers
  and take no lock of a core.
- **The lock does not say whose database it is** (**judgment**, F8-J27, not built). A core with the
  `database_url` of another factory, whose core is down, boots there, writes `core.booted` into
  that log and goes on with its work. A core should refuse that, before it writes anything.

**Calls that can stay without an answer.** The other side can stand still, or a connection can be
lost without a word. Then a call waits for ever, and nobody hears of it. So each call to something
outside has a limit, or a reason to have none. A limit on time is only for a call that has an
answer soon. Work that can rightly take long has a limit on the time in which nothing happens.

| who | call | limit | what follows, and who is told |
|---|---|---|---|
| core | the first connection of a boot | 10 s for each try | the next try (F8-J2), a line in the log |
| core | the migration and the read of the state | the watch (below) | the boot begins again at step 1, a line in the log |
| core | a pass, a search for a key | 120 s (F8-J21) | exit 70 and a restart, a line in the log |
| core | `gh auth token` | 60 s | exit 1, a line in the log |
| `crash-marker` | the end of the journal on stdin | 10 s | the marker is written with what came by then (§5) |
| core | the TLS of a client | 30 s | the core closes the connection |
| core | a client that is gone | 10 min without an answer to a ping | the core closes the connection. The lease and `HOST_LOST` tell of the host, as before |
| core | GitHub | the limits of the HTTP client | the intent is retried (§2, step 5) |
| `forget-projection` | everything after its connection | the watch, and 10 s for a lock of another session | exit 1. The message says that nothing is deleted, or after a lost commit that nobody knows (§8) |
| `dump`, `restore` | a new connection | 30 s | exit 1, a message |
| `dump`, `restore` | everything after it | the watch | exit 1. The half dump goes, and the message of a restore says what is left or not known (§9) |
| daemon | the connection to the core, with its TLS | 30 s | the next try ([flow 5 §3.4](flow-05-jobs-and-runtimes.md#34-reconnect)), a line in the log |
| daemon | `Register`, `Link` and each message of the core | 10 min of silence (F5-J160) | a new `Register`, a line in the log |
| daemon | `claude --version`, `mise which claude` | 60 s | the runtime is not available, and `core status` shows why. The daemon asks again at each new session and every 5 min ([flow 5 §1.5](flow-05-jobs-and-runtimes.md#15-runtime-availability)) |
| daemon | a call of `tmux` | 10 s | `UsageProbe` with `DOWN` and the reason, and a restart with backoff |
| daemon | `tmux kill-server`, when it stops | 5 s | the daemon exits, a line in the log: the session of the probe may run on |
| daemon | git for a worker's worktree and for a cleanup | 4 min in which it does nothing (F5-J159) | `Reject` with `WORKTREE_FAILED`, or the worktree is kept. Both name the command |
| daemon | git for a run that only reads | `judged_placement_s` | `Reject` with `WORKTREE_FAILED` |
| daemon | the remote head after a run | `remote_head_try_s`, three times | the `Result` goes out without a remote head (F5-J80), a line in the log |
| `core` | the connection, with its TLS | 30 s | exit 1, a message with the address |
| `core` | each command | 30 s without an answer to a ping, or 5 min | exit 1. The message says that the command can be recorded, and to repeat it with the same key. After `core host add` no repeat shows the token, so the message says to revoke the host and to enrol it under another name |

These have none:

- **The removal of a tree in the daemon**: `rm -rf`, and its own removal of a directory. A big
  checkout takes long, and on a slow disk the deletion looks like standing still. One that does stand
  still is stuck in the kernel, and no signal ends it there. The daemon's log names a removal and a git
  that run for longer than 10 s.
- **A git that waits for a disk.** It counts as busy (F5-J159), also when the disk never answers. No
  signal ends that wait either. It holds the mirror, so each later placement and each cleanup of the repo
  on that host waits as well. The daemon's log names the git, and each wait for the mirror, after 10 s. The core ends
  each of these attempts 10 min after its `Accept` or dispatch, and raises the alert `start-deadline` on
  the host ([flow 5 §7.5](flow-05-jobs-and-runtimes.md#75-hung-runs)). A person has to look at the disk.
- **The statements of a restore that wait at a lock.** Only a person knows whether the session that
  has the lock may go (§9).
- **`fc-dev replay-check`.** Only its connection has a limit, of 30 s. A person starts it, waits for it
  and can end it, and it changes nothing.
- **The read of the dump at the start of a restore.** `pg_restore --file=-` and the hash read a local
  file and ask no Postgres, so no watch is over them.
- **The own connection of `pg_dump` and of `pg_restore`.** The watch ends them when Postgres does not
  answer. When only their connection is lost, the kernel notices after about 2 h, and behind a proxy
  that hides the loss nobody does.
- **The run of an attempt.** The wall clock and the rule for a hung run are its limits
  ([flow 5 §7.5](flow-05-jobs-and-runtimes.md#75-hung-runs)).
- **The credential helper and the MCP server of a run.** The daemon answers them within 20 s and 10 s,
  and a daemon that is gone has closed the socket.
- **`factory-core token-hash`** reads what a person types.

**The watch** (**judgment**, F8-J25; `Watch` in `crates/fc-store/src/limit.rs`). No length of time
tells a wait for a lock from a lost connection. So while the call runs, the core opens a new
connection every 10 s and asks Postgres whether the session of the call is still there. As long as it
is, the call goes on: it waits for a lock, or has much to do. When the session is gone, no answer can
come any more. The call also ends after 2 min in which no new connection had an answer. Each of them may
take 30 s. One that fails at once is silence too: the session can still live, and a short fault must not
end a restore of hours. A Postgres that refuses the new connection does answer. A second core waits for
the first at step 1 and not here.

**A clock gap is a restart** (**judgment**, F8-J3). The core records a tick at least
every 15 s. Before each pass the writer measures the gap (`begin_pass` in
`crates/fc-core/src/writer.rs`), from the later of two times: the last recorded pass,
and the `core.booted` of this boot. A tick that did not settle counts as a pass, because
its `input.refused` shows that the core ran (J124). If more than CLOCK_GAP (2 min)
passed, the process was not running: the PC slept, WSL was suspended, or a query hung.
It records nothing, exits with code 70, and boots through §2. A clock that went back is
no gap. The outage before a boot is not a gap, because the boot itself is the restart
that the rule asks for. Measured from the last pass alone, the first tick after any
outage over 2 min would exit again, and so would every boot after it. The effect runner
resumes the GitHub intents beside the ticks (verified, `serve` in
`crates/fc-core/src/lib.rs`), so a slow GitHub does not delay the first tick. Without
this rule the first tick after a sleep would see hours of silence. It would declare the
host lost, and could kill a worker as past its 3 h wall clock, which counts against the
task. An input that arrives in the gap is not lost: a daemon sends it again, and an
operator repeats the command with the same key.

## 4. Resume after a usage stop

(Confirmed 2026-12-19: the core reads the reset time from the limit error and
resumes by itself. Confirmed 2026-12-20: a stale feed launches nothing.)

1. A limit error stops the pool until `reset_at`. Without a reset time the stop
   lasts 1 h (J132).
2. Each pass compares `reset_at` with the clock. No timer or one-shot wake
   exists that a restart could lose (verified, `Pool::state`).
3. After the reset, a sample older than 20 min makes the pool `stale`. The
   probe prompts every 10 min, and a dead probe restarts within at most 10 min.
   So the first fresh sample, and with it the first launch, comes about 20 min
   after the reset at the latest (inferred from the intervals, not measured).
4. If the machine was off at the reset, the same comparison runs after the
   boot.

The evidence for making this a rule: usage limits caused 158.8 h of the
experiment's downtime against 17.9 h for session deaths, and every reset waited
for a human to restart the loop (verified, M §1; E3 §6).

## 5. The crash-loop guard [MWE]

(Confirmed, F8-Q4 A: systemd restarts with backoff, and after N restarts in M
minutes it stops and notifies.)

- **The numbers** (**judgment**, F8-J4): the first restart waits 5 s, growing in
  4 steps to 60 s (`RestartSec`, `RestartSteps`, `RestartMaxDelaySec`). At most
  5 starts are allowed in 10 min (`StartLimitBurst`, `StartLimitIntervalSec`).
  The next one is refused, and the unit is `failed`. That the unit fails only
  at the limit, and not at each crash, is expected and checked by test 3 of §14.
- **The marker** (**judgment**, F8-J4). The unit's `OnFailure=` starts a small
  separate unit. It runs `factory-core crash-marker`, which writes
  `crash-loop-<failed_at>.json {failed_at, core_version, exit_status,
  journal_tail}` to the core's state directory, and it sends the
  notice of §6 when a channel exists. The core cannot do this itself, because
  it is not running. The unit is not built yet, the command is.
- **After the repair**, the boot records the marker as `core.crash_looped`,
  with `failed_at` in its idempotency key, so a crash between the append and
  the rename records it once. An alert `repair-unrecorded` stands until a
  surgery names that crash loop: `core surgery open --crash-loop <failed_at>` (§8).
- **What trips it.** A version that fails at startup, a failing migration, an
  event that does not decode, or a rule that does not settle at the current
  time (J131, exit 70). A Postgres outage does not (§3).
- **A slow loop does not trip it**, for example a crash every 5 min. The UI
  lists the boots of the last 24 h, and the driver reads that list.

**The marker command** (**judgment**, F8-J24):
`factory-core crash-marker --config <file> --exit-status <status> [--state-dir <folder>]`, with
the end of the journal on stdin.

- **The folder** is `state_dir` in `core.toml`, an absolute path. It must exist, and no part of
  the path may be a link. Without the key no crash loop is recorded, and each boot says so.
  `--state-dir` is for a config that cannot be read, which is itself a reason for a crash loop.
- **Each marker has its own name.** A second crash loop before the repair, two commands at once
  and a clock that went back overwrite nothing. A name that is taken moves `failed_at` on by 1 ms.
  A file `<name>.partial` keeps its time for one command, and the last step refuses a name that is
  taken. Each boot names a partial file that a killed command left. A person removes it.
- **The file** is written under another name and synced, and gets its own name last. Only its
  owner can read it. So the command runs as the user of the core.
- **The command ends by itself.** It reads stdin for at most 10 s and 64 MiB. It needs no
  Postgres. When it can write no marker it says why and ends with code 1.
- **The boot renames** a recorded marker to `<name>.recorded`, and one that is no marker to
  `<name>.unreadable`. A link or a folder in the place of a marker stays. Each is named on stderr,
  and none stops the boot, whatever stands in the file: the guard would else make a crash loop of
  its own.
- **After a restore** (§9) a marker with the name `.recorded` is not recorded again, also when the
  dump is older than its event. One that no boot has recorded is recorded by the first boot.

**No secret goes into the event** (**judgment**, F8-J24). Nothing takes a text out of `events`
again, and the journal can go on into the prompt of a run. So the command leaves out each line
that can hold a secret, and says how many. The boot does the same again with its own config.
Only the event has the result, so a replay never searches again.

- **By value**: the password in `database_url` and in the URLs of `[remotes]`, a user name or a
  setting of 16 characters or more in such a URL, because a token can stand there, the credential
  of GitHub in a file, and the TLS key. A piece of 8 characters is enough. No core starts with a
  login in a URL of `[remotes]` ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)), but
  that refusal can itself be the crash loop, and the journal can have the login from before.
- **By its hash**: the token of an operator. A person can have made it, for example with
  `openssl rand -hex 20` or `uuidgen`, and then it has the form of a commit or of a UUID. The core
  compares the hash of each word of letters, digits and `-` with those in `operator_tokens`, and
  also that of all that stands between two spaces or quotes. The token of a host needs none of
  this: the core makes it, and it starts with `fch_`.
- **By form**, for what the core does not know or has only as a hash:
  - tokens of GitHub, Claude, hosts and operators, JSON web tokens and private keys;
  - a URL with a login;
  - the value after a name with `pass`, `pwd`, `secret`, `token`, `api_key`, `private_key`,
    `authorization` or `credential` in it, and after `Bearer` and `Basic`. The name can go on, as in
    `secret_key=x` and `passwords: x`;
  - 16 letters and digits or more with at least 4 changes between digits, small letters and
    capitals.
- **In each spelling**: in quotes, in JSON, in the debug form of Rust, percent-encoded, as a list
  of bytes, with colours, titles and other codes of a terminal, and split over lines. The text is
  also looked at with those codes left in it, because `ESC[password=x` is no code. Only the last
  form is not looked for there: a commit after a colour code would have it. So a colour adds
  nothing to a word. One that is written out as text, such as `\u{1b}[32m`, is part of the word, and
  a commit after it is left out.
- **A commit and a UUID stay**, because a person needs them: 40 small hex digits, and a UUID. Two
  secrets can have such a form. The token of an operator is found by its hash. A token of GitHub
  from before 2021 has the form of a commit. In a file it is known by its value. When the token
  comes from `gh auth token`, the command does not know it, and a commit goes too.
- **At the ends.** The tail has at most 16 KiB of whole lines, and at most 2,000 bytes of each. The
  first line goes when something was cut before it, because it can be the rest of a secret.
- **The exit status and the version** are looked at in the same way. One with a secret is
  `left-out`. Without a config that can be read, so is a commit or a UUID.
- **When in doubt, nothing.** When the config, or a secret that it names, cannot be read, the event
  has no journal at all and says why. A relative `tls_dir` without a key in it counts as one: the
  core can have been started in another folder.
- **The search has an end.** A text can be made to take long, and a supervisor ends a slow command.
  The command searches a journal for at most 5 s, and a boot the journals of all its markers
  together for 5 s, the newest first, because the last crash is the one that a person repairs. After
  that the event has no journal at all and says why. The exit status and the version are searched
  apart, each at most 256 bytes long, so the event keeps them. An ordinary journal takes a small part
  of this time.
- **What it does not find** is a secret that the config does not name, that has none of these forms,
  and that has no such name before it:
  - one of under 16 letters and digits, or one that looks like words;
  - a random password with other characters in it, such as `x7#Kp!2v`: they break it into pieces
    that are too short;
  - a value after another name (`key=x`), or with other words between the name and the value;
  - a token in the path of a URL of `[remotes]`;
  - the token of an operator with other characters than letters, digits and `-`, when something
    stands directly against it, such as the comma in `x_y.z,`;
  - a secret with a rare code of a terminal in it: `ESC *B`, `ESC P` with its text, or one code
    inside another. The same goes for the token of an operator directly after a code that is cut
    off.

  So a secret of the core belongs in its config, where the command sees it. A password that is a
  common word takes many lines with it.

**The update path** (confirmed, F8-Q4: "C planned for the update path (not
immediately for the normal keepalive)"). When a new version fails under
probation, the deployer goes back to the previous version instead of stopping
[v1] ([06-building-blocks.md — Release gate](../06-building-blocks.md#release-gate)).
In the MWE the setup keeps the previous binary next to the current one, and the
driver switches back by hand (§8). A crash that follows no version change never
rolls back (**judgment**, F8-J5).

## 6. Telling someone

**The design** (confirmed, F8-Q1 A and F8-Q2 A): an outside check that the core
pings every minute, and a push service on the user's phone.

- **The ping proves work, not life** (**judgment**, F8-J6). The core pings only
  if it committed a tick in the last minute. A wedged writer, a Postgres outage,
  a crash loop, a sleeping PC and a lost connection all stop the ping. The ping
  is not an event, since no decision reads it.
- **This is also the alert for a Postgres outage** (J64 requires one). The core
  cannot record an alert while its store is down.
- **From inside the core**, `notice.requested` sends an alert to the channel,
  and `notice.sent` is the read-back, as for every other effect. Only alerts
  that need the user are sent: the default is a pool that has been `stale` for
  2 h (**judgment**, F8-J7), and `disarm-failing`, at once: GitHub may then merge a
  head that nobody attested (**judgment**, F6-J37). Alerts that the driver can act on stay in the UI
  and in `core status`.

**There is no push service yet** (confirmed, user, 2026-12-22). Until one is
configured, the core sends no ping and no notice. In that time:

| event | what happens |
|---|---|
| The core was down and came back | An alert `core-was-down` gives the interval, when it was 10 min or longer. The log shows it exactly, from the last recorded tick to `core.booted` (**judgment**, F8-J7) |
| A crash loop | The unit is `failed` and the marker is written. The driver finds it at its next check |
| Postgres stays down | `core status` cannot connect. The driver finds it at its next check |
| The PC or WSL is off | **Nobody is told.** The user notices that the PC is off |

**The driver's check** (**judgment**, F8-J8): while its session runs, the driver
calls `core status` every 15 min. If the call fails, it reads the service state
and the journal. The driver's session runs on the same machine and the same
subscription, so it is no substitute for the outside check.

A channel configured later sends only alerts that still stand, never the
backlog (**judgment**, F8-J7).

## 7. The driver's path when something is stuck

(Confirmed 2026-12-22, "Follow-up, driver disagreement" and "Driver surgery
limits".) The driver takes the first step that works:

1. **Ordinary user actions.** Give a comment or a goal, answer or change a
   decision, drop a task. These are flows 2 and 11. Most cases end here.
2. **Surgery through commands**, when step 1 did not solve it and the core
   takes commands (below).
3. **Direct repair**, when the core takes no commands (§8).

Limits on every surgery (confirmed): state changes go through recorded core
commands and never through database edits; code fixes pass the merge gates;
irreversible actions stay with the user; each surgery files a factory bug.

### 7.1 The surgery record [MWE]

(**judgment**, F8-J9.) `core surgery open --reason <text> --tried <text>`
records `surgery.opened` and returns an id `S-<n>`. In the same transaction the
core creates the factory bug: a maintenance task at P2 on the factory-core repo
with `source: surgery`. `core surgery close <S-n> --outcome
<resolved|failed|escalated> [--detail <text>]` records `surgery.closed`. It also cancels an
`unstick` of this surgery that has not launched
([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J33). A kill that a host was told goes on
after the close. `core surgery list` shows every surgery, and `core status` each open
one with the start of what was tried.

**Where the bug goes** (**judgment**, F8-J22). `factory_repo = "<owner>/<repo>"` in `core.toml`,
above the first section, names the factory-core repo. Without it, or while that repo is not
enrolled, a surgery that needs a new bug is refused, because there is no place for one. One with
`--same-as` needs none. A person would meet that refusal in the middle of a fault. So the boot and `core status`
say it beforehand, each with the line for `core.toml` or the command that enrols the repo.

**The bug does not wait for the end of the surgery** (F8-J22). It is launched as any other row,
because the cause can be found while somebody repairs the instance. The two do not meet: the
prompt of its run, and that of a run that repairs its pull request, say that it changes the
repository and must not touch the running factory. So does the prompt of each row that came out of
that bug, a follow-up or a row of an option, over any number of steps, and that of a repair of its
pull request. An ordinary row is such a row too, once that bug ended as a duplicate of it, or once a
question of that bug closed as a duplicate of the one that the row came from. So are the rows that a
changed answer makes for the work of such a row: the one that takes it back, and the copy.
A run that is at work then reads it only in its next prompt.
Such a row has a text of its own and no word on the surgery. The task that the runs on
the bug and the reviewer read names each surgery for the fault, the newest first, and how far it is.
When the surgeries are too long together, each is cut. Only above about 100 of them the oldest are
left out ([flow 5 §3.10](flow-05-jobs-and-runtimes.md#310-worktrees)).

**A second surgery for the same fault.** Flow 11's exact duplicate key is
`(repo, file, symbol, category)`. A surgery knows none of these, so the core
computes no key for it. The driver names the existing bug instead, with
`--same-as <T-n>`. The core then creates no task and adds the surgery to that one
as evidence (`task.evidence_added`, flow 11's event). The surgery files on the repo of that task.
The core refuses a task that has ended, and names the one that goes on with its work. It refuses
one that has no surgery behind it, itself or through the task whose work it took over or whose copy it is. Only the
next run of the task reads the evidence. A run that goes on does not, and the answer of the
command says so. When the named task ends and no run of it started after the evidence came, nobody
would repair that fault. The core then files a bug of its own for the surgery, in the pass of that
end (F8-J22). Its text names the ended task and each task that its work went to, such as the rows
of the option after a redesign, whose runs read no surgery. Its surgeries that no run read share
the new bug, also when some of them were added to a row that took over the text of the first bug.
Without `--same-as` each surgery
creates its own task, because a duplicate bug costs one task and a lost one costs
the fix.

- `--tried` names the ordinary actions of step 1. The core refuses an empty one.
- The commands of §7.2 need the id of an open surgery.
- If the driver's session dies halfway, the surgery stays open and visible, and
  the next session continues it.
- An opened surgery has the driver class `unstick`, so it counts against the
  handover's "zero driver `unstick` actions"
  ([06-building-blocks.md — Driver](../06-building-blocks.md#driver-bootstrap-operator)).
- On a factory whose product is not factory-core, the bug is a feedback issue on
  the factory-core repo (J61) [v1].

### 7.2 The surgical commands for recovery [MWE]

(**judgment**, F8-J10.)

| command | records | use |
|---|---|---|
| `core task unstick <task> --surgery <S-n> --reason <text>` | `task.unstuck` | the skeleton's command (J80, J98). It also takes a `running` task whose PR cannot be opened, or whose head does not get its `review` status, once `effect-failing` stands for it (F6-J36, F6-J44), or whose armed PR GitHub does not queue, once `pr-not-queued` stands for it (F6-J95), or whose PR somebody merged into another branch than the integration branch (F6-J186). It takes a `blocked: not-reproducible` task with a stuck PR (F6-J103). In the MWE the fixer ladder and the investigator come first. A STOP, the usage limits and pacing hold it as they hold a launch, and it then waits with its binding ([flow 4 §4](flow-04-scheduling.md#4-the-gates), F4-J33) |
| `core attempt kill <job>/<attempt> --surgery <S-n> --reason <text>` | `attempt.kill_requested`, then `attempt.kill_ordered {reason: surgery}` | a run that is stuck in a way the hung-run rules do not see. The attempt relaunches fresh, not counted. A task of a withdrawn goal or a replaced option is dropped instead ([flow 11 §6.1](flow-11-generators-goals.md#61-states)). A run that no host knows yet ends at once. One that ends by itself before the kill reaches it keeps its own end |
| `core host revoke <host> --surgery <S-n> --reason <text>` | `host.revoked` | a host that keeps breaking its attempts. They die `host-lost`, not counted, and start again on another host, but for a task of a withdrawn goal or a replaced option |

**Without an open surgery the core refuses these commands** and prints the next ones: the same
command with each open surgery, the newest first and at most 3, and `core surgery open` for
another fault. Without a `factory_repo` that is enrolled (§7.1) it also says that no new surgery
can be opened, and why. It says first when the command could not work with a surgery either, for example
because the attempt has ended. An `unstick` that a log from before has without a surgery folds as
before, and no close cancels it. Two surgeries can be about one task. A close cancels only the
`unstick` of its own, and its answer names the task. A task has at most one that waits.

**The user can revoke a host without a surgery, and the driver cannot** (**judgment**, F8-J23). A
machine that is sold or replaced has no fault, and a surgery would file a bug for nothing.

**A revoked host never comes back.** Its token opens nothing, its session ends, and its name is not
free again: the machine is enrolled under another one. Nobody can tell its daemon anything, and what
it left on its disk is left to a person. A task whose only checkout was there starts its next run
elsewhere, from the branch that was pushed last. A review that ran there starts again on another
host. The answer names the runs that ended, and the pool when no other host reports its usage. It
says so when no other host is left, because nothing can run then.

**The core counts a run on a revoked host as dead, and its processes go on.** They can still push,
and the end of the daemon does not end them. The answer names the two ways that do:

- Enrol the machine under a new name, and start its daemon with that name, the new token and the
  same `state_dir`. The daemon finds the old runs in its records and ends them.
- Stop the daemon, and end each process that has the `FC_ATTEMPT` of its work root in its
  environment ([flow 5 §7.6](flow-05-jobs-and-runtimes.md#76-the-end-of-a-runs-stream)). The answer
  has the line for a shell.

`core effect retry --reason <text>` needs no surgery. It records `effect.retried`, and the
core tries again every effect on GitHub that it gave up
([flow 6 §6.1](flow-06-landing.md#61-effects-that-keep-failing-s), F6-J36).

There is no command that edits arbitrary state. If a repair needs a state change
that no command offers, the missing command or the wrong rule is the bug, and
the repair is a code fix. A STOP (`core stop set`, `core stop clear`) and the usage limits stay
with the user (confirmed, G36; kept 2026-12-22, F4-J21). The core refuses both commands from the
driver's token.

### 7.3 A code fix while the core runs

The factory fixes its own bug task when it can. When the driver writes the fix
itself, it opens the PR and puts it in GitHub's merge queue. The required checks
`gates` and `review` apply as for every PR
([08-quality-gates.md](../08-quality-gates.md#the-required-checks)). `gates` runs on
GitHub and needs no help from the core. `review` does not: the core posts it only
for its own PRs ([flow 6 §3.1](flow-06-landing.md#31-the-review-job-mwe)). For its
own PR the driver starts an independent reviewer, never the session that wrote the
change, and posts the verdict with `scripts/post-review-status.sh`, on the head and,
with `--queue`, on the commit that the queue tests (**judgment**, F8-J10).

- **The lander does not handle these PRs.** They have no task and no landing
  record, so the core neither arms nor disarms them, and the pre-checks of
  [flow 6 §4](flow-06-landing.md#4-lander-pre-check) do not run. P4 there
  would refuse them, since no running task owns them. The merge queue is still the
  only way in, so the core and the driver share one order of merges.
- **What the pre-checks would have caught.** A deleted spec id (P3) is one that no
  required check covers. The factory-core repo has no spec ids today. The other is the
  core's own review verdict (P8). For a driver PR, GitHub takes the `review` status from
  whoever posts it, and the MWE accepts that risk
  ([flow 6 §3.2](flow-06-landing.md#32-who-can-post-the-review-status-mwe)).
- **A `landing` STOP** does not reach the driver's PR through the core. The driver
  checks for one with `core status` before it enters the queue. In a direct repair
  (§8) the core cannot be asked, and the driver goes on.

## 8. A core that cannot take commands

**When this applies** (confirmed exception; the test **judgment**, F8-J11): the
core's unit is `failed`, or the core does not record `core surgery open`, and
Postgres is up. If only Postgres is down, repair Postgres: the core is waiting
and is not broken.

The driver works in this order and stops at the first step that gives a core
which boots and ticks (**judgment**, F8-J11). [direct-repair.md](../direct-repair.md) has the
commands of each step, and what can go wrong with them:

1. **Stop the core's unit**, so that systemd does not start it halfway.
2. **Save the evidence.** Take a `pg_dump`, and keep the journal and the marker.
   No later step starts without the dump.
3. **Repair the environment**: a full disk, a wrong config value, an expired
   certificate, a port in use.
4. **Go back to the previous binary**, if the failure began with a version
   change. It can read the log, because no version writes what the previous one
   cannot read (J45). That does not hold yet for a migration of the schema. A version knows
   only the schemas that it makes itself, so the version before a migration refuses the
   new one (F8-J18). A release that knows a schema before it makes it needs a number of its
   own for that, and no code has one yet. Only `factory-core run` refuses. A dump and the
   replay check read such a database. A binary from before F8-J18 refuses nothing, and
   goes on with a schema that it does not know. A binary also refuses a config with a key that it does
   not know: take `[backup]` out of `core.toml` before going back to a version without
   the dump (§9), `factory_repo` before going back to one without the surgery record
   (§7.1), `state_dir` before going back to one without the crash-loop marker (§5), and
   `[page]` before going back to one without the page (flow 2 §12).
   J45 does not hold yet for a new event type either: a binary from before that type
   cannot read a log that has one, for example `surgery.opened` or `core.crash_looped`. So the way back is open only
   while the log has no event that the previous binary does not know.
5. **Fix the code.** The PR goes through GitHub's merge queue and the required
   checks. `gates` runs without the core, and the driver has the change reviewed and
   posts `review` as in §7.3. The driver installs the build of the merged commit. If
   the queue or CI is down too, the driver may run the build of a branch that passed
   `scripts/check.sh` locally. The PR still lands through the gates afterwards.
6. **Repair the store.** Two changes are allowed: delete the stored state, which
   the core rebuilds from the events, and restore a dump (§9).

**The first boot after a direct repair rebuilds the state from the events.** The
driver runs `factory-core forget-projection --config <f>` before it starts the core, so a
damaged projection cannot survive the repair (**judgment**, F8-J12). The command deletes the rows
of `projection` and nothing else, that of each version, because the driver can start another
binary next. A core that runs would write its state back at its next pass, so the command is
refused while one holds the database. The stored state can also be the one thing that still lets a
core boot. So the command refuses a restored database and a schema of a newer version, and it folds the
log once before it deletes. When an event does not decode, it names that event and deletes nothing. All
of it is one transaction. Another session that holds a lock, such as a `psql` with an open
transaction, ends it after 10 s. The fold has no limit, and the watch (§3) does not end it: the
session is there. Each error says that nothing is deleted. Only when the answer
to the commit is lost does it say that nobody knows. It also says at which event the log ends:
a driver who has the URL of another database sees it there. Run a second time it changes nothing.

A boot that folds the log says so first, with the number of events, because a long log takes minutes.

**Record it afterwards** (confirmed). As soon as the core takes commands, the
driver runs `core surgery open --direct` with the start and end time, the steps,
the versions before and after, what changed in the store, and the dump's path.
This files the factory bug like any other surgery. After a crash loop the
`repair-unrecorded` alert holds the driver to it.

What the record takes (**judgment**, F8-J26):

- Each part is needed, and `--tried` is not, because a core that takes no commands leaves no
  ordinary action to try. A time without its offset from UTC is refused, and so is an end in the
  future. When there is no dump, `--dump` says why.
- One repair can end several crash loops, so `--crash-loop` can be given more than once. A crash loop
  stays with its first surgery. A second one that names it is taken, because a person can have more
  to tell, and the answer names the first surgery and its bug.
- The run on the bug reads the steps, the versions and what changed in the store. It does not read
  where the dump is: the path can have the name of a person in it, and a run must not open a dump.
- The version is what the person writes, for example a commit. `core.booted` does not tell two builds
  apart.

**Never, also in a direct repair:**

- change or delete a row of `events`. An event that does not decode gets an
  upcaster, and an event that breaks a rule gets a fixed rule;
- start jobs or merge PRs by hand to replace the core's work;
- bypass a required check, or change the ruleset;
- take an irreversible action. The driver brings it to the user. Deleting the
  only copy of a database is one.

**What the wait costs.** While the core is down, running attempts continue and
their results wait in the spool. Armed PRs still merge, because GitHub merges
them. Nothing new starts. If the driver itself has hit the usage limit, the
repair waits for the reset, when the subscription jobs would wait too.

## 9. Backup and restore [MWE]

(Confirmed, J64: without atomic snapshots, a nightly `pg_dump`. Confirmed 2026-12-22,
"This machine is good": while the core is on this machine, Postgres and its dump are here
too. The dump's details and the restore are **judgment**, F8-J13.)

- Postgres survives a crash or a power loss by itself. A dump is only for a lost
  disk, a damaged database or a wrong repair.
- While Postgres runs on this machine, a systemd timer dumps it every night to
  the Windows drive, outside the WSL disk image, and keeps 14 dumps. A failed or
  missing dump raises the alert `backup-stale` after 48 h. The timer reports
  each dump with `core backup report`, which records `store.dumped`.
- `factory-core dump` makes one dump, with the core running or not (**judgment**, F8-J17).
  `[backup]` in `core.toml` says how: `dir` is the folder of the dumps and has no default,
  `pg_bin` is the folder of `pg_dump` and `pg_restore`, and `keep` is how many dumps stay, 14
  when it is left out and at least 2.
- A dump is `factory-<last event>-<UTC time>.dump`, and `<dump>.json` beside it is its mark:
  its last event, how many events it has, a hash over all of them, and the size and the hash of
  the file. `pg_restore` first reads the whole dump, and the events that it finds must be as many
  as the log had. Until the mark is there the file ends in `.partial`. A dump without a mark
  that fits does not count. The reading proves the number of events, and not that the dump
  restores: of 60 dumps with one damaged byte, 11 passed it and did not restore (measured
  2026-12-26). Only a restore into a database proves that. The hash of the file catches
  every damage that comes after the mark.
- Only then does the command remove dumps: its own oldest ones over `keep`, by their last event,
  so a clock that went back changes nothing. It removes a dump only when the new one **contains**
  it: the first events of the new log, as many as the old dump has, give the hash in the mark of
  the old dump. A last event number, or the last boot, would not do. After a restore, or on a
  copy of the database, another log has other events under the same numbers, and a lost event
  leaves both as they were. The hash is of what the events say, so it holds in every order.
- A dump that the new one does not contain stays, is not counted in `keep`, and is named in the
  output. It may be the only copy of what a restore lost. A person removes it.
- A log with a hole, so with fewer events than its last number, is dumped, but removes nothing,
  and the command ends with code 1.
- So is a database whose schema a restore would refuse, for example because somebody disabled a
  trigger by hand. The core goes on with such a schema, so without this only the restore would tell,
  and by then each dump from before the change could be gone. The command checks the schema as
  the restore does and names what is missing or changed. It ends with code 1, as for a hole, and
  not with a line and code 0, because a timer shows nobody a line. For the check it makes the
  schema a second time in a transaction that it does not commit, so its user needs the right to
  make a schema in the database. Without that right nothing is proven, and the code is 1 too.
- The file must also still have the size and the hash of its mark, and be the same file at the
  moment that it goes. Everything else in the folder stays. No part of the folder's path may be
  a link, and a link in the folder is never followed.
- One dump of a database runs at a time. A signal ends the command and `pg_dump` with it, and
  the half dump goes. After a `kill -9` the half dump stays, and the next run names it, as it
  names every file that has the name of a dump and no mark that fits.
- `pg_dump` holds a read lock on every table until it ends. The core goes on, but a migration
  that alters `events` waits for it. The boot says so in its log after 2 s.
- The password goes to `pg_dump` in its environment. It is in no argument, log line or name.
- No second copy goes to another machine. Losing the PC's disk therefore loses the state.
- The secrets in the dump are encrypted. Their key is not in the dump, so the
  user keeps a copy of it elsewhere.

**Restore.** The damaged database is not touched, so the restore can be undone: the old
`database_url` still names it. Steps 2 to 5 are not built. Until they are, a restored
database can only be checked and looked at.

1. Restore the dump into a new database (**judgment**, F8-J20):
   `factory-core restore --config <file> --dump <file> --into <name>`.
   - **Only a new one.** The command writes to no database that exists, and has no argument
     that changes this. The name is of small letters, digits and `_`, so it means the same
     with and without quotes, and a name that differs from an existing one only in capitals
     is refused too. The new database is on the server of `database_url`, whose user must be
     allowed to make one.
   - **One core.** The command holds the lock of F8-J19 on the old database until it ends, and
     refuses while a core has it, or another restore. Two cores on two databases would act on
     the same GitHub. The config can name another database than the core that runs, so a core
     on any database of the server refuses the restore. A core of a version from before F8-J19
     takes no lock. The command names every other session on the old database, and goes on. An
     old database that takes no connection cannot be locked. The command then says that a person
     has to stop a core that runs elsewhere, and goes on.
   - **The dump first.** Before anything is made, the dump must have the size and the hash of
     its mark, no hole, and as many events as the mark says. A dump without its mark is
     refused.
   - **A dump is code.** To restore one runs the SQL in it, with the rights of the user of
     `database_url`. A superuser can start any program on the machine that way. The mark proves
     that the dump is not damaged. It does not prove who made it: whoever can write to the
     folder can write a dump and a mark that fits. The planned folder is on the Windows drive,
     where every program of the Windows user can write. So restore only a dump of your own, and
     give the core a user that is no superuser and may make a database.
   - **The name last.** It works in `<name>_restoring_<UTC time>`. There it restores without
     the owners and the rights of the old server, so all of it belongs to the user of
     `database_url`, and a right of another user has to be given again. It compares the hash
     over the events with the mark, and brings the schema to its own version. It makes that
     schema a second time in a transaction that it does not commit, and refuses a database
     in which one of its columns, constraints, indexes, triggers or functions is missing or
     changed. A damaged dump can restore without the constraint on `idempotency_key`, and the
     events do not show it. Not everything shows: what somebody added goes unnoticed, also a
     trigger or a rule that changes what is written. So do an unlogged table, which a crash of
     Postgres empties, and a function with the same text and other attributes. Then it writes the state that the events give, and sets the mark of a restore. Only
     then it renames the database. Postgres refuses that when somebody took the name
     meanwhile. So what has the wanted name is whole and has the mark.
   - **What fails goes away.** On an error or a signal the command drops the database that it
     made in this run, known by its number in Postgres, and no other. What it cannot drop it
     names, with the statement that does. When the connection breaks, Postgres still carries out
     what it got. So a database can come after the command has ended, and the message names
     it. A rename that comes through late ends the restore well. When Postgres cannot be asked
     what became of the rename, or still waits to do it, the message says how to see the end. The
     restore is done when the newest row of `restore_pending` in the wanted database names this
     dump. The name of the database alone does not show it, because a second restore can have
     made that one.
   - **What a signal does not end.** A signal does nothing while the command makes, renames or
     drops the database, and each of these can wait at a lock of another session. A person then
     looks in `pg_stat_activity`: `pg_blocking_pids(pid)` names who holds up a session, and
     `pg_terminate_backend` ends the one that has the lock. After a lost connection the drop can
     wait for the restore's own rename, and `pg_blocking_pids` names that session too. Leave the
     session at `alter database … rename to …` alone: when it comes through, the restore is done.
     `kill -9` ends the command as well. After a `kill -9` the
     temporary database stays, unless Postgres was at the rename and did it. The next restore
     names one that stays the same way. A person drops it.
   - **A dump that is refused for its schema** needs a person. When the old database still
     works, repair it there and run `factory-core dump` again. When only the dump is left:
     1. Restore it by hand into a new database, under a name that no `core.toml` has, with
        `pg_restore --no-owner --no-privileges --exit-on-error --single-transaction`.
     2. Put back each part that the message names.
     3. Run `factory-core dump` with a config whose `database_url` names that database. It ends
        with code 0 once the schema is whole.
     4. Run `factory-core restore` with that dump, and drop the database of step 1.

     **The database of step 1 has no mark of a restore. A core boots on it and goes on as if
     nothing had been lost.** So no core gets its URL, and it does not take the place of step 4.
   - **No core boots on it.** The mark is the table `restore_pending` and a trigger that refuses
     every insert into `events`. A boot reads the table, says why it stops, and ends with code 1.
     The trigger stops a binary that does not know the table, because a boot records
     `core.booted` before it serves or calls anything. `factory-core dump` and
     `fc-dev replay-check` work on such a database: neither changes it.
   - **The end of the mark.** Step 2 removes the trigger `events_wait_for_the_restored_boot`, its
     function `no_event_after_a_restore` and the table in the transaction that records
     `store.restored`. So the mark goes with the record of the lost period, or not at all.
     Nobody removes it by hand: a core would go on as if nothing had been lost.
2. Find the highest task and job numbers in GitHub's branches and PRs and in the
   daemons' ledgers. Boot the core with `--restored --id-floor <n>`. It records
   `store.restored {dump_seq, id_floor}` right after `core.booted`, and gives
   new tasks and jobs only ids above the floor.
3. In the same transaction the core closes every job that is still `active` in the
   dump as `cancelled`, and ends its live attempt as `core-restart`, not counted. It
   creates a new job above the floor for each, with the same kind, mode, task and
   subject and no counted deaths. A `running` task whose attempt ended this way
   returns to `queued` (**judgment**, F8-J14).
4. **Before its first tick**, and so before any launch, the core asks GitHub for the merged
   PRs of each task that is not terminal, by the task's branch `task/T-<n>` (**judgment**,
   F8-J14). The lookup of F6-J3 finds only open PRs, so without this step a task whose PR
   merged after the dump would run again. The core records each merged PR that the task does
   not list yet, links it, and closes the task `done` by the computed path. The task's new
   job is `cancelled`. The brief in the dump may be older than the finish, so it only has
   to exist, as for a `finished_by` close. A task that had not started at the dump has no
   brief at all, and `done` needs one
   ([flow 1 §8](flow-01-task-lifecycle.md#8-refusals-that-make-it-deterministic), refusal
   14). For such a task the core writes a *restore brief* in the same transaction, from
   the recorded observation of the merged PR: its number, merge commit and changed
   files, and the note that the task's own brief was lost with the period after the dump
   (**judgment**, F8-J15). So every `done` row still has a brief, and a follow-up or a
   new draft that reads it finds the PR. A `fix_of` row has no branch of its own. If the
   PR that it fixes has merged, it does not run again and waits for the green run of
   [flow 6 §7](flow-06-landing.md#7-done-semantics). If GitHub cannot be reached, the
   restored core waits and launches nothing.
5. The driver tells the user which period was lost. A mark, a rating or an answer on a
   decision that was recorded in it is gone, so the driver marks the decision again and the
   user answers again
   ([flow 2 §8.1](flow-02-decisions.md#81-every-path-that-could-settle-a-decision);
   **judgment**, F2-J19). The driver adds the lost tasks again. Their PR titles carry the task ids. A PR
   whose head moved after the dump is refused by the head fence
   ([flow 6 §4](flow-06-landing.md#4-lander-pre-check), P1). The driver closes that
   PR on GitHub. Its row then requeues and opens a new one from the same branch
   (J80).

The floor is needed because ids come from the state (F5-J1). A restored core would
otherwise give out a used job id, and the daemon would answer from its ledger that
this job already ran. The floor alone does not protect a job that is in the dump.
That job may have run more attempts after the dump, and the restored core would give
out their numbers again. For a pair that has ended, the daemon starts nothing and
sends nothing (verified, `assign` and `answer_status` in
`crates/fc-daemon/src/link.rs`), so the attempt would hang until its start deadline,
once for each lost attempt. Step 3 prevents that. A task that is in the dump finds
its open PR again by branch name (F6-J3), and step 4 finds a merged one.

## 10. Event catalogue

Inputs and decisions as in [flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue).

| event | type | producer | fields | tag |
|---|---|---|---|---|
| `core.booted` | input | core | those of [flow 5 §9](flow-05-jobs-and-runtimes.md#9-event-catalogue) | [S] |
| `core.crash_looped` | input | core, from the marker | `failed_at`, `core_version`, `exit_status`, `journal_tail` | [MWE] |
| `surgery.opened` | input | driver, user | `surgery_id`, `mode` (`commands` \| `direct`), `reason`, `tried`, `same_as?`, `bug_task`, `crash_loop?` (its `failed_at`), `other_crash_loops[]`, `repair?` with `started_at`, `ended_at`, `steps[]`, `from_version`, `to_version`, `store_change` (`none` \| `projection-rebuilt` \| `restored`) and `dump_ref` | [MWE] |
| `surgery.closed` | input | driver, user | `surgery_id`, `outcome` (`resolved` \| `failed` \| `escalated`), `detail` | [MWE] |
| `attempt.kill_requested` | input | driver, user | `job_id`, `attempt`, `surgery_id`, `reason` | [MWE] |
| `store.dumped` | input | the backup timer | `dump_ref`, `at_seq`, `size` | [MWE] |
| `store.restored` | input | core, at boot | `dump_seq`, `id_floor`. The closed and new jobs are `job.finished` and `job.created` in the same transaction | [MWE] |
| `notice.requested` / `notice.sent` | decision / input (read-back) | core | `notice_id`, `alert`, `channel` / `notice_id`, `outcome` | when a channel exists |
| `alert.raised` | decision | core | new kinds `core-was-down`, `repair-unrecorded`, `backup-stale` | [MWE] |

`surgery.opened` has a `repair` when its `mode` is `direct`, and only then. An event without `mode`
is one in `commands` mode. The first crash loop is in `crash_loop` and the others are in
`other_crash_loops`, so a version from before that field still reads the first one (J45). It also has
`repo`, where the bug goes (F8-J22).

Changes to existing events: `task.created` gets the source `surgery` with its
`surgery_id`; `task.unstuck` and `host.revoked` get an optional
`surgery_id`. `attempt.kill_ordered` gets the reason `surgery`, and flow 5's
closed set of causes gets `surgery`: attested by the core, not counted, no
backoff, relaunched fresh (**judgment**, F8-J10).

`repair-unrecorded` and `backup-stale` clear when their condition ends (J109).
`core-was-down` reports one occurrence and stays until someone acknowledges it.

## 11. Refusals

1. **Exiting because Postgres is unreachable at boot**: no code path. The core
   waits (confirmed, J64; F8-J2).
2. **Recording a tick after a clock gap within one boot**: refused. The core
   restarts (F8-J3). **Counting the time before `core.booted` as a gap**: no code
   path.
3. **Launching on a host that has not registered in this boot**: refused (J88).
4. **Repeating a GitHub write without reading first**: no code path (J88,
   F6-J3).
5. **A surgical command without an open surgery, or a surgery in `commands` mode
   with an empty `tried`**: refused (F8-J9). **A surgery while no enrolled repo can get its
   bug**: refused (F8-J22).
6. **A command that writes arbitrary state**: does not exist (confirmed, no
   database edits; F8-J10).
7. **An update or delete on `events`**: no code path in the core. The core's
   database role has no such right (D-f1; the role **judgment**, F8-J11).
8. **An automatic version rollback after an ordinary crash**: no code path
   (confirmed, F8-Q4).
9. **Resuming a killed run instead of relaunching it**: no code path (verified,
   flow 1 §5).
10. **A new attempt of a job that a restored dump holds**: no code path (F8-J14).
11. **A launch after a restore before the merged PRs are looked up**: no code path
    (F8-J14).
12. **A task closed `done` after a restore without a brief**: no code path. The core
    writes the restore brief (F8-J15).

## 12. Judgments introduced by this flow

- **F8-J1** — the service units, the boot task that holds WSL open, the idle stop
  turned off, the control-group kill, and no automatic sleep.
- **F8-J2** — the boot waits for Postgres without exiting; an outage costs one
  restart.
- **F8-J3** — a gap of more than 2 min since the last recorded pass or this boot's
  `core.booted`, whichever is later, makes the core restart.
- **F8-J4** — the guard's numbers (5 s to 60 s, 5 starts in 10 min) and the
  marker file, recorded as `core.crash_looped`.
- **F8-J5** — in the MWE the driver switches back to the previous binary by hand;
  only a version change can lead to a rollback.
- **F8-J6** — the ping is sent only after a recently committed tick.
- **F8-J7** — which alerts become notices, `core-was-down` from 10 min, and no
  backlog when a channel is added.
- **F8-J8** — the driver checks `core status` every 15 min.
- **F8-J9** — the surgery record; one bug task per surgery unless the driver names
  an existing one; its class `unstick`.
- **F8-J10** — the three surgical commands, no general state edit, and the
  driver's own PRs straight into GitHub's merge queue, outside the lander.
- **F8-J11** — the test for a core that takes no commands, the repair order, and
  the database role.
- **F8-J12** — a rebuild from the events at the first boot after a direct
  repair, and what the command for it refuses (§8). It folds the log itself, which doubles the time.
  Rejected: to delete first and let the boot find out, because the driver then has a core that does
  not boot in place of one that did.
- **F8-J13** — the dump's schedule and age limit, and the restore with an id floor. The
  place was confirmed on 2026-12-22.
- **F8-J14** — a restored core replaces every active job of the dump with a new one
  above the floor, and closes the tasks whose PR merged after the dump before it launches
  anything.
- **F8-J15**: a task that has no brief in the dump and whose PR merged after it gets a
  restore brief, written by the core from the merged PR.
- **F8-J16**: a URL that does not parse or names no host, a refused user or password and a
  missing database end the start with code 1. Everything else counts as an outage, and the
  boot waits, also when the URL has no password or asks for TLS that the server has not.
- **F8-J17**: a dump counts only with a mark beside it that fits its name, size and hash. It is
  removed only when the hash over its events proves that the new dump contains it, and when the
  schema of the database is one that a restore takes. Otherwise the new dump is made, nothing is
  removed, and the code is 1.

- **F8-J18**: a core does not start on a schema that it does not know, because a newer version
  made it. It exits with code 1 and changes nothing. J45 stays, so before the first migration
  a version has to know a schema that it does not make yet (§8 step 4).

- **F8-J19**: a core holds a session lock on its database for as long as it runs. A second one
  waits for it without a limit, and says so. A core whose connection ends stops at once, and
  one whose connection is lost without a word stops within 25 s.

- **F8-J20**: a restore makes a new database and changes no other. It keeps the core of the old
  one away, gives the wanted name last, and marks the database so that no core writes to it
  before a restored boot (§9 steps 2 to 4).
- **F8-J21**: the core ends when Postgres leaves a pass or a search for a key without an answer
  for `CLOCK_GAP`. A core that stands still looks alive to its supervisor. Rejected: a shorter
  limit, because a state that has grown would then end each new core at the same pass.
- **F8-J22**: `factory_repo` in `core.toml` names the repo that gets the bug of each surgery.
  Without it, or while it is not enrolled, no surgery that needs a new bug can be opened, and the boot and
  `core status` say so beforehand. The bug does not wait for the end of the surgery. A surgery that
  a person added to an earlier bug gets its own when that one ends before a run could read of it.
  A row is told to leave the running factory alone by its origin, over any number of steps and over
  each duplicate, because a follow-up has a text of its own (§7.1). The row that takes work back has
  the origin of that work, because it changes the same code.
- **F8-J23**: the user can revoke a host without a surgery, because a machine that leaves has no
  fault. The driver needs one. `core attempt kill` and `core task unstick` need one from both.
- **F8-J24**: the marker command, its limits, a file for each crash loop, and no secret in the
  event (§5). The newest marker is searched first, because a person repairs the last crash. Rejected: one `crash-loop.json`, because a second crash loop before the repair would
  overwrite the first; to replace only the secret in its line, because the rest of the line shows
  where a weak one stood; a boot that stops at a marker that it cannot read; to leave out every
  commit, because the lines about a landing are of no use without it.
- **F8-J25**: a boot, `forget-projection`, a dump and a restore ask on a second connection whether the
  session of their call is still there, and end the call when it is not (§3). A boot begins again and does not exit, for the
  reason of F8-J2. Rejected: a limit on time, because a wait for a lock is right however long it is.
  Rejected: only the keepalives of the connection, because a proxy answers them, and so does the
  kernel of a Postgres that was stopped.
- **F8-J26**: what `core surgery open --direct` takes and what the run on the bug reads of it (§8). The
  state keeps the boots of the last 24 h by the clock of the events, and at most 50, because a crash
  loop makes hundreds and the state is written whole at each pass (§13). A crash loop that has a
  surgery can be named again, and the answer says so. Rejected: a refusal, because the core cannot
  tell whether the second person has something new.
- **F8-J27** (not built): a core refuses a database of another instance (§2). The first boot on an
  empty log draws an id, and the log and a file in `state_dir` keep it. A boot compares the two. It
  refuses when they differ, when the file has an id and the log is empty, and when the log has an id
  and the file is missing. A person takes the last one over with a command, after the loss of the
  folder. A restored database has the id of its log, so it fits. Rejected: the id in `core.toml`,
  because a copy of the file for a second instance takes it along. And the CA in `tls_dir`, because
  an instance with a new CA would look like another one.

## 13. UI view

Rendered from state (confirmed 2026-12-13); the layout is **judgment**.

| where | what it shows | actions |
|---|---|---|
| Status bar | the core's version, up since, the last tick; "no notice channel configured" while there is none | — |
| Boots | the boots of the last 24 h, the last 50 at most, each with its downtime, and the crash loops. `core status` has the last ten and counts the others | acknowledge `core-was-down` |
| Usage | per pool: the stop's reset time, or "waiting for a fresh sample" | — |
| Surgeries | open and closed surgeries, with the reason, what was tried, the repair and the bug task | open the bug task |
| Backup | the newest dump, its age and its place | — |

When the core is down, the page does not load. That is why §6 needs a channel
outside the core.

## 14. Tests that finish this flow

(Confirmed, J50: crash consistency is proven by fault injection.) The skeleton's
`kill -9` tests of dispatch and merge stay. New for the MWE:

1. Stop Postgres for 15 min while an attempt runs. The core comes back without a
   human step, and the attempt's result is applied once. `tests/recovery.rs` of `fc-core` does
   this with an outage of three tries, and the test is the supervisor.
2. Run `wsl --shutdown`, then restart Windows without logging in. All services
   start, and a queued task launches. This also checks the boot task, which is
   unproven.
3. Boot a version that always exits. The unit stops after 5 starts, and the
   marker is recorded once after the repair. `tests/crash_marker.rs` of `fc-core` does the
   command and the boot. The unit is not built.
4. Move the clock 8 h forward under a running attempt. The death is
   `core-restart`, not counted. An ignored test in `tests/recovery.rs` suspends a core for 125 s,
   and is run by hand.
5. Restore a dump that is older than the last task. New ids start above the
   floor, and no second PR opens for a task that has one.
6. End a usage stop while the machine is off. Launches resume after the boot.
7. Stop the core for 10 min and start it. It boots once, records its first tick and
   does not exit. Do the same with a Postgres outage of 10 min. `tests/writer.rs` of `fc-core`
   does the first with a log whose last tick is 10 min old.
8. Restore a dump that holds an active job whose later attempts ran after the dump.
   The work starts again under a new job id, on a daemon that still has its ledger.
9. Restore a dump that holds a running task whose PR merged after the dump. The task
   closes `done`, and nothing launches for it.
10. Restore a dump that holds a `queued` task which had never started, and whose PR merged
    after the dump. The task closes `done` with a restore brief that names the PR, it is
    archived, and nothing launches for it.

## Open questions

None of these blocks the MWE. The default applies until the user answers.

1. **Which push service and which outside check?** The user is looking into it
   (F8-Q2). Until then, nobody is told when the PC is off.
2. **Who starts the driver when its session has ended?** §6 and §8 need a running
   driver session. No source says what starts it after a power loss. Default:
   the user does.

Where Postgres and its dump live was answered on 2026-12-22: on this machine
([§9](#9-backup-and-restore-mwe)). Moving Postgres to the user's server later (G16) is a
dump and a restore.
