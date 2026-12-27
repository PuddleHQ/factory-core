# The repair of a core that takes no commands

This page is for the driver, or the user, at the moment when the core is down. The reasons are in
[flow 8 §8](flows/flow-08-recovery.md#8-a-core-that-cannot-take-commands). The commands are those of
an instance that `tools/dev-live.sh` runs. When the core gets its systemd units, only the lines that
start, stop and read the log change.

Do the steps in their order. Stop at the first one after which the core boots and ticks, and go to
[step 7](#7-record-it). When none helps, go to [step 8](#8-when-nothing-helps).

## Is this the right page?

Run everything from the folder of the instance, the one that has `.local/live`:

```sh
grep '^database_url' .local/live/core.toml | grep -cF "\"$(cat .local/live/pg/url)\""
tools/dev-live.sh cli status | grep '^last event'
tail -n 20 .local/live/core.log
```

Take the first row that fits:

| what you see | what to do |
|---|---|
| The `grep` says 0 | `database_url` names another database, and a core that holds that one is healthy. Go on with step 1, and **stop no other core** |
| The status answers | This page is not for you. The core takes commands: [flow 8 §7](flows/flow-08-recovery.md#7-the-drivers-path-when-something-is-stuck) |
| `another core holds this database`, also behind `the boot waits for Postgres` | [Two cores](#two-cores) |
| `the boot waits for Postgres`, or `the boot begins again` | Only Postgres is down. Run `tools/dev-live.sh postgres`. The core goes on by itself. If it does not, go on with step 1 |
| `waits in the migration of the schema`, or `the boot folds the log` | A dump holds a lock, or the log is long. Wait |
| `keep: it ended with ... and stays down` | A crash loop. Go on with step 1 |
| `core: transport error` from the status, and another last line in the log | Go on with step 1 |

### Two cores

The `grep` says 1, so this core waits at its own database. The core that holds it has a wrong URL. Find it
by the process of Postgres in the newest line of the log, also when its folder is gone. `psql` is in
`~/.theseus/postgresql/<version>/bin`.

```sh
psql "$(cat .local/live/pg/url)" -Atc 'select client_port from pg_stat_activity where pid = <process>'
ss -tnp | grep ':<client_port> ' | grep factory-core    # `pid=` is the core that holds this database
ps -o pgid=,args= -p <pid>                              # its group, and its `core.toml`
ps -o args= -p <group>                                  # what leads the group
```

- **`dev-live.sh keep` leads it**: `kill -- -<group>`, with the minus, ends `keep` and the core.
- **Something else, or nothing**: `kill <pid>`, without the minus. The group can be the shell of a person.
- **`factory-core forget-projection` in the line of the core**: end nothing, and wait until it has ended.

The core of this folder goes on by itself within half a minute. Correct `database_url` in the other
`core.toml` before that core starts again. **Tell the user that events of another factory can be in this
log**: that core booted here.

- **Its `core.toml` is the one of this folder**: two cores ran here, and no URL is wrong.
- **No line from `psql`**: that core has just ended. Take the process of the next line of the log.
- **No line from `ss`**: the core that holds the database is on another machine. Go to
  [step 8](#8-when-nothing-helps).
- **Do not end the process of Postgres that the log names.** It is only the connection of a core. That core
  starts again and can take the database first, so the right one can be the one that stays out.

## 1. Stop the core

```sh
cat >.local/live/repair.sh <<EOF
live="$PWD/.local/live"; cfg="$PWD/.local/live/core.toml"; bin="$PWD/target/debug"
stamp=$(date -u +%Y%m%dT%H%M%SZ); started=$(date -u +%FT%TZ)
EOF
. .local/live/repair.sh
tools/dev-live.sh stop core          # with the word `core`
```

- **Write that file once for a repair, and load it in each new shell** with `. .local/live/repair.sh`. An
  agent has a new shell for each call. The names and the two times in it are used below. One that is left
  from an earlier repair is overwritten, and that is right.
- **Without the word `core` it stops Postgres and the daemon too**, and the daemon has the running
  jobs.
- `keep` starts a core again 5 s after it ended. Without this step it does that in the middle of your
  repair, with whatever binary is in `target/debug` then.
- Note each thing that you do from here on, in one line each. Step 7 asks for them.

## 2. Save the evidence

No later step starts without the dump.

```sh
df -h "$live" /tmp                                        # 1 GB free, or make room first
grep '^database_url' "$cfg" | grep -cF "\"$(cat "$live/pg/url")\""     # 1, or the URL is wrong
cp -p "$cfg" "$cfg.$stamp"                                # before you edit it
cp -p "$live/core.log" "$live/core.log.$stamp"
cp -p "$bin/factory-core" "$live/factory-core.$stamp"     # a build overwrites it
"$bin/factory-core" dump --config "$cfg"; echo "exit $?"
```

- **The disk is full**: the folder `target/` of another checkout can go. **Never delete anything in
  `pg/data`**, also not a file that looks like a log. Those are the database.
- **`has no [backup] section`**: add one at the end of `core.toml`, and make its folder first. The user has
  yet to choose the folder (question 6 in [STATUS.md](../STATUS.md)). Until then take this one, which no
  other account can read, and tell the user. It is on the same disk, so the loss of that disk takes the
  database and the dump. An older binary refuses a config with this section.

  ```sh
  install -d -m 700 ~/.local/share/factory-core/dumps
  ls -d ~/.theseus/postgresql/*/bin
  ```

  ```toml
  [backup]
  dir = "/<home>/.local/share/factory-core/dumps"
  pg_bin = "/<home>/.theseus/postgresql/<version>/bin"
  ```

- **The `grep` says 0, or the dump says `relation "events" does not exist`**: `database_url` in `core.toml`
  names another database. The right one is in `$live/pg/url`. Correct it, then make the dump. That can be
  the whole fault. With the wrong one, this page would dump and repair the database of another factory.
  If the core ran with it, tell the user: its events are in that log.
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
  leave this out. `<status>` is the number in `keep: it ended with <number>`.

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

**Read the last lines before `keep:`.** If they name a setting, correct it in `core.toml`. The dump and
the check below do not find a wrong setting: they do not use it.

```sh
grep -v '^keep:' "$live/core.log" | tail -n 3
ss -ltnp | grep -E ':(7443|54329) '
"$bin/fc-dev" replay-check --url-file "$live/pg/url"   # reads the log and changes nothing
```

- **`ss` has one line now**, with `:54329` and `postgres`. Without it Postgres is down: run
  `tools/dev-live.sh postgres`. A line with `:7443` is a program that has the port of the core:
  `users:` names it, and the log says `Address already in use`.
- **The check names an event that does not decode**: the fault is in the code or in the version, and no
  start helps. Go to step 4 or 5.
- **`the stored projection differs from the state the events rebuild`**: the stored state is damaged.
  `forget-projection` repairs that, and it is a part of each start below. After it the check says
  `no projection is stored` until the core has booted, and that is right.
- **`FAILED: the decisions after input <n> diverge`**: the rules decide something else today than the log
  has. A core boots on such a log, so this is not why it is down. Note it for step 7.
- **A panic, with exit 101**: the check changes nothing, and the fault is in the code. Go to step 4 or 5.
- **Do not delete the files in `tls/`.** The core would make a new CA, and no daemon trusts it.

Then [start the core](#start-the-core).

## Start the core

Do this after each of the steps 3 to 6. First delete the stored state:

```sh
"$bin/factory-core" forget-projection --config "$cfg"; echo "exit $?"
```

Give this call up to 10 minutes. **Go on only after `exit 0`**, and when the last event is the right one:

```sh
tools/dev-live.sh core
for i in $(seq 50); do tools/dev-live.sh cli status 2>/dev/null | grep '^last event' && break; sleep 2; done
tail -n 3 "$live/core.log"
sleep 40; tools/dev-live.sh cli status | grep '^last event'
```

The loop ends when the core answers, or after 100 s. Run the loop again while the last line of the log says
that the boot folds.

- `forget-projection` deletes the stored state, and the boot makes it again from the log. A damaged
  state would survive the repair without it. It deletes no event.
- **Both fold the whole log, and say first how many events it has. Do not stop them.** With the debug
  build that `tools/dev-live.sh` runs, count on up to a minute for each 100,000 events, for each of the two.
- **`forget-projection` says at which event the log ends. Compare that with `events in all` of the check in
  step 3**, which reads `$live/pg/url` and not `core.toml`. Another number means that `database_url` names
  another database, where the core would boot as another factory. Correct the URL before you start anything.
- **`nothing is deleted`**: the stored state is as it was, and the rest of the line says why.
  - `another core holds this database`: a core still runs. If you have just stopped it, run the
    command again.
  - `stored event <n> does not decode`: this binary cannot make the state from the log. Go to step 4
    or 5. A core that still has its stored state can boot all the same, so do not delete that by hand.
  - `another session of Postgres holds a lock`: somebody left a transaction open. This names it, and
    the end of that session ends the lock:

    ```sh
    psql "$(cat "$live/pg/url")" -c \
      "select pid, application_name, state, query from pg_stat_activity
       where state <> 'idle' and pid <> pg_backend_pid()"
    ```

  - `this database was restored`: go to [step 6](#6-repair-the-store).
- **`nobody knows whether the stored state is deleted`**: run the command again.
- **A panic, with exit 101 and without `nothing is deleted`**: nothing is deleted all the same. The fault is
  in the code. Go to step 4 or 5.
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
- **`FAILED: the decisions after input <n> diverge`** is no hindrance either. The other version decided it.

Then copy `core.toml` as the new version has it, and take out of it what the old binary does not know:

```sh
cp -pn "$cfg" "$cfg.new.$stamp"      # -n: a second time does not overwrite it
```

| the binary is from before | take out |
|---|---|
| the dump (#169) | the section `[backup]` |
| the record of a surgery (#185) | `factory_repo` |
| the marker of a crash loop (#191) | `state_dir` |
| the page (#197) | the section `[page]` |

A binary that finds a key that it does not know names its line and does nothing, so a key that you
forget costs one try. Delete the stored state, and put the old binary in place:

```sh
../factory-core-before/target/debug/factory-core forget-projection --config "$cfg"
install -m 755 ../factory-core-before/target/debug/{factory-core,core,fc-dev} "$bin/"
```

- **Use the command of the old binary.** The new one folds the log with its own code, and deletes nothing
  when that is where the fault is.
- **`unrecognized subcommand`**: the old binary is from before #200. Run the command of the new one, before
  the `install` and with the new `core.toml`:
  `"$bin/factory-core" forget-projection --config "$cfg.new.$stamp"`.
  If that deletes nothing, go on without it.

Then start the core as [above](#start-the-core), without its first command. Put the keys back when a newer
binary runs. They are in `$cfg.new.$stamp`.

## 5. Fix the code

The pull request goes through the merge queue, and needs two checks: `gates`, which runs without the core,
and `review`. An agent that did not write the change reviews it
([flow 8 §7.3](flows/flow-08-recovery.md#73-a-code-fix-while-the-core-runs)). After a pass:

```sh
scripts/post-review-status.sh <head> success '<the verdict in one line>'
gh pr merge <n> --auto --match-head-commit <head>
scripts/post-review-status.sh --queue <n> success '<the same verdict>'
```

- `<head>` is the whole commit id that was reviewed.
- **The third line is needed too.** The queue tests a commit of its own, and without `review` on that one the
  pull request never lands. The command says `is not in the merge queue` until `gates` has passed on the
  head. Run it again until it says `review: success on ...`.
- The queue makes a new commit when a pull request in front of this one falls out. Then run the third line
  again. `gh pr view <n> --json state` says `MERGED` at the end.

Then, on the merged commit:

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
echo "ended=$(date -u +%FT%TZ)" >>"$live/repair.sh"; . "$live/repair.sh"     # once
tools/dev-live.sh cli status         # the alerts `repair-unrecorded` have the numbers of the crash loops
tools/dev-live.sh cli surgery open --direct \
  --reason '<what was wrong>' \
  --started "$started" --ended "$ended" \
  --step '<the first thing that you did>' --step '<the second>' \
  --from-version <commit> --to-version <commit> \
  --store-change projection-rebuilt \
  --dump <the path of the dump> \
  --crash-loop <number> --crash-loop <number>
tools/dev-live.sh cli surgery close <S-n> --outcome resolved
```

When `close` has answered, the times of this repair can go:

```sh
rm .local/live/repair.sh
```

- **When no answer comes, run the same command again with `--idem-key <the key that it printed>`.** With a new
  key it files a second bug. That is why `$ended` is set once: another time under the same key is refused.
- **A time needs its offset**, as `Z` or `+01:00`. A time of your clock with a `Z` behind it is an hour
  or two wrong, and is refused only when it lies in the future.
- `--store-change` is `projection-rebuilt` when you ran `forget-projection`, else `none`.
- Give `--crash-loop` once for each alert that this repair is for, and leave it out when there is none.
  `crash loop <number> is in <S-n> already` in the answer means that it was recorded before. Drop the new
  bug only when the answer gives the command for it: then the first bug is still open.
- `--tried` is for ordinary actions that you tried before. `--same-as <T-n>` adds the repair to the bug
  of an earlier one.
- **No secret and no line of `core.log` goes into these texts.** The log of events keeps them for ever,
  and the run on the bug reads all but the path of the dump.
- **Refused, because no repo gets the bug**: the refusal says what to add to `core.toml` or which repo to
  enrol. Do that, and run the command again.
- A core from before this command does not know `--direct`. Keep your notes until a newer one runs.

## 8. When nothing helps

Leave the core down. That loses nothing: the log is in Postgres and in the dump, and work that a merge needs
waits.

```sh
tools/dev-live.sh stop core
```

Then tell the user what you saw, with the lines of the log that matter and no secret in them, what you did in
which order, and the path of the dump. Do not try a step that this page does not have.

## Never, also not now

- Change or delete a row of `events`, or a file in `pg/data`.
- Start a job or merge a pull request by hand in place of the core.
- Bypass a required check, or change the ruleset.
- Do what cannot be undone, such as deleting the only copy of a database. Bring that to the user.
