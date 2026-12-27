# The repair of a core that takes no commands

This page is for the driver, or the user, at the moment when the core is down. The reasons are in
[flow 8 §8](flows/flow-08-recovery.md#8-a-core-that-cannot-take-commands). The commands are those of
an instance that `tools/dev-live.sh` runs. When the core gets its systemd units, only the lines that
start, stop and read the log change.

Do the steps in their order. Stop at the first one after which the core boots and ticks, and go to
[step 7](#7-record-it).

## Is this the right page?

Run everything from the folder of the instance, the one that has `.local/live`, in one shell:

```sh
live=$PWD/.local/live; cfg=$live/core.toml; bin=$PWD/target/debug
tools/dev-live.sh cli status | grep '^last event'
tail -n 20 "$live/core.log"
```

| what you see | what to do |
|---|---|
| The status answers | This page is not for you. The core takes commands: [flow 8 §7](flows/flow-08-recovery.md#7-the-drivers-path-when-something-is-stuck) |
| `the boot waits for Postgres` | Only Postgres is down. Run `tools/dev-live.sh postgres`. The core goes on by itself |
| `another core holds this database` | A second core runs. The line names its process. End the one that should not run |
| `waits in the migration of the schema` | A dump or another session holds a lock. Wait until it ends |
| `keep: it ended with ... and stays down` | A crash loop. Go on with step 1 |
| `core: transport error` from the status, and another last line in the log | Go on with step 1 |

## 1. Stop the core

```sh
date -u +%FT%TZ                      # note it: the start of the repair
tools/dev-live.sh stop core          # with the word `core`
```

- **Without the word `core` it stops Postgres and the daemon too**, and the daemon has the running
  jobs.
- `keep` starts a core again 5 s after it ended. Without this step it does that in the middle of your
  repair, with whatever binary is in `target/debug` then.
- Note each thing that you do from here on, in one line each. Step 7 asks for them.

## 2. Save the evidence

No later step starts without the dump.

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
cp -p "$live/core.log" "$live/core.log.$stamp"
cp -p "$bin/factory-core" "$live/factory-core.$stamp"     # a build overwrites it
"$bin/factory-core" dump --config "$cfg"; echo "exit $?"
```

- **`has no [backup] section`**: add one at the end of `core.toml`. Take a folder on another disk, and
  make it first. An older binary refuses a config with this section.

  ```toml
  [backup]
  dir = "/<a folder on another disk>"
  pg_bin = "/<home>/.theseus/postgresql/<version>/bin"
  ```

- **`parsing ...: line N`**: `core.toml` is broken, and that alone keeps a core down. Repair the line
  first, then make the dump.
- **Exit 1, and a line that says `dumped`**: there is a dump, and the store has a hole or a changed
  schema. Read the line, and note it for step 7. The dump counts for this step.
- **Exit 1 without a dump**: do not go on. If `pg_dump` itself fails, the disk or Postgres is the
  fault.
- A dump works on a log that the core cannot read.
- **`core.log` can hold a secret.** Do not paste it into an issue, a pull request, or a text of step 7.
  The next line puts its end into the log of events, without the lines that can hold a secret. It needs
  `state_dir` in `core.toml`, the path of a folder that exists, above the first `[section]`. Without it,
  leave this out.

  ```sh
  tail -c 60000 "$live/core.log" | "$bin/factory-core" crash-marker --config "$cfg" --exit-status <status>
  ```

  The next boot records it, and the alert `repair-unrecorded` then gives the number for step 7.

**The journal of an earlier crash loop** is in the marker that a boot has recorded, or in its event. The
number is the one in the alert:

```sh
jq -r .journal_tail <state_dir>/crash-loop-<number>.json.recorded
psql "$(cat "$live/pg/url")" -Atc \
  "select payload->>'journal_tail' from events where idempotency_key = 'crash-loop/<number>'"
```

`psql` is in the folder of `pg_bin`.

## 3. Repair the environment

```sh
df -h "$live" /tmp                   # a full disk
ss -ltnp | grep -E ':(7443|54329) '  # who has the ports of the core and of Postgres
"$bin/fc-dev" replay-check --url-file "$live/pg/url"   # reads the log and changes nothing
```

- **The check names an event that does not decode**: the fault is in the code or in the version, and no
  start helps. Go to step 4 or 5.
- **`the stored projection differs from the state the events rebuild`**: the stored state is damaged.
  `forget-projection` repairs that, and it is a part of each start below. After it the check says
  `no projection is stored` until the core has booted, and that is right.
- **Do not delete the files in `tls/`.** The core would make a new CA, and no daemon trusts it.

Then [start the core](#start-the-core).

## Start the core

Do this after each of the steps 3 to 6:

```sh
"$bin/factory-core" forget-projection --config "$cfg"
tools/dev-live.sh core
tail -f "$live/core.log"             # until `listening on`; end it with Ctrl-C
tools/dev-live.sh cli status | grep '^last event'; sleep 40; tools/dev-live.sh cli status | grep '^last event'
```

- `forget-projection` deletes the stored state, and the boot makes it again from the log. A damaged
  state would survive the repair without it. It deletes no event.
- **Compare the last event that it prints with the one in the name of the dump.** A lower number means
  that `database_url` names another database, where the core would boot as an empty factory. Correct the
  URL before you start anything.
- **`another core holds this database`**: a core still runs. If you have just stopped it, run the
  command again.
- The boot says nothing while it folds the log.
- The core ticks when the second number after `last event` is higher than the first. A core that
  answers and does not tick is not repaired.
- `tools/dev-live.sh cli status` lists the boots of the last 24 h. One that is a minute old, and that
  you did not make, means that the core still ends and starts again.

## 4. Go back to the previous binary

Only when the fault began with a new version. The version in the log does not tell you: it is
`0.1.0` for every build. The time of the binary and that of the checkout do:

```sh
ls -l --time-style=long-iso "$live/factory-core.$stamp"
git reflog --date=iso -n 10
```

No build keeps the one before it, so build the old commit beside this checkout, and let it read the
log before it runs:

```sh
git worktree add --detach ../factory-core-before <commit>
cargo build --manifest-path ../factory-core-before/Cargo.toml -p fc-core -p fc-cli -p fc-testkit --bins
../factory-core-before/target/debug/fc-dev replay-check --url-file "$live/pg/url"
```

- **`does not decode: unknown event type`**: this way is closed. The log has an event that the old
  binary does not know. A binary from before #191 cannot read a log with `core.crash_looped`, and one
  from before #185 none with `surgery.opened`. Go to step 5.
- **`FAILED: the log has events and no projection is stored`** is no hindrance: the state that is stored
  belongs to the newer version. The check has read every event, and that is what you need to know.
- A line that says that the rules decide something else now is no hindrance either. The other version
  decided it.

Then take out of `core.toml` what the old binary does not know, and put it in place:

```sh
cp -p "$cfg" "$cfg.$stamp"
"$bin/factory-core" forget-projection --config "$cfg"    # the old binary may not have the command
install -m 755 ../factory-core-before/target/debug/{factory-core,core,fc-dev} "$bin/"
```

| the binary is from before | take out |
|---|---|
| the dump (#169) | the section `[backup]` |
| the record of a surgery (#185) | `factory_repo` |
| the marker of a crash loop (#191) | `state_dir` |
| the page (#197) | the section `[page]` |

A core that finds a key that it does not know names its line and does not start, so a key that you
forget costs one start. Start the core as [above](#start-the-core), without `forget-projection` when the
old binary does not have it. Put the keys back when a newer binary runs.

## 5. Fix the code

The pull request goes through the merge queue and the required checks. `gates` runs without the core.
The driver has the change reviewed and posts `review`
([flow 8 §7.3](flows/flow-08-recovery.md#73-a-code-fix-while-the-core-runs)). Then, on the merged
commit:

```sh
git pull --ff-only
tools/dev-live.sh build
```

An event that does not decode gets an upcaster, and an event that breaks a rule gets a fixed rule. If
GitHub is down too, build a branch that passed `scripts/check.sh`. Its pull request still lands through
the gates afterwards. Then [start the core](#start-the-core).

## 6. Repair the store

Two changes are allowed. The first is `forget-projection`, which you have run already. The second is a
dump, in a new database:

```sh
"$bin/factory-core" restore --config "$cfg" --dump <the dump> --into <a new name>
```

**No core boots on a restored database yet.** Its boot does not exist. So a restore repairs nothing today.
Do it only to look at the data, change nothing else, and bring it to the user.

## 7. Record it

The core takes commands again. Record the repair now: without the record nobody looks for the cause.

```sh
tools/dev-live.sh cli status         # the alerts `repair-unrecorded` have the numbers of the crash loops
tools/dev-live.sh cli surgery open --direct \
  --reason '<what was wrong>' \
  --started <the time of step 1> --ended "$(date -u +%FT%TZ)" \
  --step '<the first thing that you did>' --step '<the second>' \
  --from-version <commit> --to-version <commit> \
  --store-change projection-rebuilt \
  --dump <the path of the dump> \
  --crash-loop <number> --crash-loop <number>
tools/dev-live.sh cli surgery close <S-n> --outcome resolved
```

- **A time needs its offset**, as `Z` or `+01:00`. A time of your clock with a `Z` behind it is an hour
  or two wrong, and is refused only when it lies in the future.
- `--store-change` is `projection-rebuilt` when you ran `forget-projection`, else `none`.
- Give `--crash-loop` once for each alert that this repair is for, and leave it out when there is none.
- `--tried` is for ordinary actions that you tried before. `--same-as <T-n>` adds the repair to the bug
  of an earlier one.
- **No secret and no line of `core.log` goes into these texts.** The log of events keeps them for ever,
  and the run on the bug reads all but the path of the dump.
- **Refused, because no repo gets the bug**: the refusal says what to add to `core.toml` or which repo to
  enrol. Do that, and run the command again.
- A core from before this command does not know `--direct`. Keep your notes until a newer one runs.

## Never, also not now

- Change or delete a row of `events`.
- Start a job or merge a pull request by hand in place of the core.
- Bypass a required check, or change the ruleset.
- Do what cannot be undone, such as deleting the only copy of a database. Bring that to the user.
