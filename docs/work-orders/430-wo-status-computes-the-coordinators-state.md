# Work order 430: `wo status` computes the coordinator's live state, so that no handoff note has to record it

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the engine suite. Never print a whole large
file, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`,
`set` or `export -p`, never print an environment variable's value, and never read or print a key,
a token or any credential. Run no `conduit`, `codex`, `claude` or `gh`, and sign in nowhere. Your
tests run git only in repositories they make in a temporary directory, with git's global and
system configuration off, as `tests/queue.rs` does. Prefix each `python3` with
`PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local path, user,
machine or account name, or private repository name.

## What and why

**The owner's words.**
[DEC-183](../decisions/log.md#dec-183-2026-11-24-the-handoff-files-stay-until-wo-status-computes-the-state):
when the hand-kept handoff files stop -> "Until `wo status` computes it (Recommended)". It lands
as: the coordinator keeps its handoff files current "until the coordinator tool prints the live
state from main, the merge ledger and the store; then they retire, proven by a second cold dry
run from main alone". It amends
[DEC-171](../decisions/log.md#dec-171-2026-11-23-the-coordinator-hands-off-through-written-state-its-kits-rust-replacements-follow-the-guard).
The tool is `wo`, in experiment 028
([DEC-174](../decisions/log.md#dec-174-2026-11-23-the-coordinators-rust-tooling-lives-in-experiment-028)),
and it stays Rust (DEC-132).

**Today.** `wo` has one command family, `wo queue` (orders 401 and 401b): `add`, `run`, `status`
and `retry`. `wo queue status` prints one line per queue entry from `queue.jsonl` and
`ledger.jsonl`, and whether `REMOTE/BASE` holds it, without a fetch. Nothing in `wo` reports
what else the coordinator must know before it acts: which commit `main` is at and which orders it
holds, which worktrees exist, on which branch and whether each has merged, whether a merge or a
gate is running now, which Agent turns are running, and which order texts are written but not
yet on `main`. The coordinator copies each of these by hand into a dated handoff note after every
change, and a successor reads the note and trusts it. A note is wrong as soon as anything moves:
the note of 2026-12-01 had to say which idle client to leave out of a slot check, which worktrees
were left and why, and that no batch, gate or turn ran, each a fact a program can read.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
none served and none at risk. No promise, case, engine source, package or tool under `tools/`
changes. `wo status` reads and changes nothing: no file, ref, index or lock, and it records
nothing.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
DEC-183 orders it, and existing practice gives its form. `git status` and `kubectl get` compute
state from what holds it, and print it for a person or, with a flag, for a program; `git
--no-optional-locks status` reads without refreshing the index. Not taken: a status file the
coordinator keeps (DEC-183 retires exactly that); a daemon or a cache (state would then live in
two places); reading the engine's store in this order (see What follows).

**Whose order and when it runs.** DEC-183 is the owner's; how `wo status` computes the state is
the coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the sources this
order reads and the ones it leaves to a follow-up, the configuration's new key, the output's form,
the exit statuses and the tests. On `main`. Through Conduit: one Codex worker turn, the blind
Codex verifier and the Claude reader at once, one fix turn, the gate (DEC-030, DEC-033).

**What this order does not do.** It does not retire the handoff files: DEC-183 retires them after
the tool also reads the store, and after a second cold dry run from `main` alone. It retires no
handoff file and does not mark DEC-183 done. The coordinator chose to split the work in two
orders: this one now, and order 430b later, which reads the engine's store (What follows). That
split is the coordinator's choice, open to the owner's strike; the owner has not ruled on it, and
the report lists it under `own_choices`. It changes no step of `wo queue`.

**Shared files.** `experiments/028-a78-dogfood/README.md`'s Files table, and the coordinator's
`README.md`, `cli.rs` and `config.rs`: the later of two orders that change them rebases and keeps
both.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step that needs a change outside Scope (give its failing line), or a file outside
Scope that must change. Where this order's wording contradicts a promise or a decision it does
not change, that governs: apply it and list it under `own_choices`, beside every choice no
decision governs.

## The decisions

Read first `experiments/028-a78-dogfood/coordinator/README.md` whole, and in its `src/`:
`cli.rs`, `config.rs`, `store.rs` (`View`), `lock.rs` (`queue_lock_held`, `owner_line`),
`git.rs`, `order_text.rs` and `worktree.rs`; `tests/queue.rs` up to its first test; and in
`tools/gate.py` the functions `target_cache_lock_status` and `claim_target_cache`, and where it
first writes its record (`record = dict(format=1, ...`).

1. **The command.** `wo status --config FILE [--json]`. It reads the same configuration file as
   `wo queue`, refused as `wo queue` refuses it, and the same `clone`, `worktrees`, `state`,
   `remote`, `base` and `legacy_lock`. `wo --help` and the usage name it. It runs no `gh`, no
   gate, no Python and no `conduit`; the only programs it starts are git and `ps`.
2. **It changes nothing.** No fetch: it reads `REMOTE/BASE` as last fetched, and says when that
   was (the clone's `FETCH_HEAD` modification time, UTC, RFC 3339; "could not read" without one).
   Every `git status` it runs is `git --no-optional-locks status`, so no index is refreshed. It
   creates, writes, truncates, renames or removes no file and no directory, and never opens a
   file for writing: `queue.lock` is opened for reading and tried as `queue_lock_held` tries it,
   and a missing one is not made. Every git command takes the queue's fixed `-c` options and runs
   with git's environment as the queue gives it, less the identity, which a read does not need.
3. **The configuration** gains one optional key, `status`, an object whose keys are each
   optional, an unknown one refused as the configuration refuses one now:
   - `turns`: the directory of the coordinator's turn files (decision 6);
   - `drafts`: the directory of order texts written ahead (decision 7);
   - `gate_caches`: a list of the gate's `--target-cache` directories (decision 5).
   Paths are absolute, as every path of the configuration is. A configuration without `status`
   loads as today, and `wo queue` ignores the key.
4. **What it reads, and the line each source gives.** Each line of output begins with its
   source's name, as below, then a colon. A source that is missing, unreadable or malformed gives
   one line, `SOURCE: could not read: WHY`, WHY naming the configuration key or the git command
   that failed and the error, cut to 200 characters. It never guesses a value it could not read,
   and a source that is not configured gives `SOURCE: not configured`. The sources, in this
   order:
   - `main`: the commit `REMOTE/BASE` names, in full, and when it was last fetched.
   - `merged`: the commits on `REMOTE/BASE` whose subject begins `Work order ID:` or
     `Work order ID,`, ID beginning with a digit and running to that `:` or `,` (such as `401b`
     and `323`); for each, the ID, the commit and the pull request's number where the subject
     ends `(#N)`. The person's form prints how many, then the newest ten, newest first; `--json`
     gives all.
   - `queue`: each entry's line exactly as `wo queue status` prints it, by the same code, not a
     copy of it; `empty` with no entry; and whether a run holds `queue.lock` now.
   - `legacy-lock`: where `legacy_lock` is set, `held` and the first line of its `owner` file,
     cut to 200 characters, or `free`.
   - `gate-cache N` (N counting from 1 in `gate_caches`' order): `free`, or `held` with the
     `pid`, `head` and `started` of its `gate.lock`, and whether that process runs now, which
     `ps -p PID -o pid=` decides; a lock it cannot parse is "could not read". No other field of
     the lock is printed.
   - `worktree NAME`, for each worktree the clone lists (`git worktree list --porcelain`) whose
     path is directly under `worktrees`, NAME being its directory's name, in name order: its
     branch or `detached`, its head (12 characters), `clean` or the count of changed paths,
     untracked files included, any rebase, merge, cherry-pick or revert in progress, and, for a
     branch `wo/ID-...` whose ID up to the first `-` begins with a digit (the rule `order_text`
     uses), `merged as COMMIT (#N)` where `merged` names ID and `no merge names ID` otherwise;
     another branch gives `no order ID`. Then its gate: of the records under its `target/gate/`
     (`*.json` directly there), the one whose `head` is the worktree's head, or else the newest by
     `started`, with its `result`, `head` (12 characters), `started` and `finished`; a record
     whose `finished` is null is `incomplete`. With no record, `no gate record`. One more line,
     `worktrees: N others`, counts the clone's worktrees outside `worktrees`, unnamed.
   - `branches`: how many local branches begin `wo/`, and how many of them `merged` names by
     their ID. No branch is listed.
   - `turn TURN` (decision 6).
   - `draft ID` (decision 7).
5. **The gate.** A gate in progress shows as a held `gate.lock` whose process runs, or, in a
   worktree, as an `incomplete` record. The order does not decide that a record is stale: it
   prints both facts, and a held lock whose process does not run says `not running`.
6. **Turns.** The coordinator's turn files are named `TURN-done.txt`, written by its dispatch: a
   first line `start HH:MM:SS`, and, once the turn's call has ended, a line `TURN exit N`. For
   each `*-done.txt` directly under `turns`: TURN is the name less `-done.txt`; a file with no
   `TURN exit N` line is `running`, with its start line's time and the file's modification time
   (UTC); one with it is `ended`, with N and the file's modification time. The person's form
   prints every running turn and the five ended turns modified last; `--json` gives all. Then one
   line, `turns: N without a done file`, counts the names that have a `TURN-args.json` and no
   `TURN-done.txt`, which the tool cannot tell running from ended. It reads no other turn file:
   no message, arguments, result or report. Document this form in the README as the form
   `wo status` reads.
7. **Drafts.** For each `*.md` one directory below `drafts` (`drafts/DIR/FILE.md`) whose name
   up to the first `-` begins with a digit, that prefix is its ID: `on main` where
   `REMOTE/BASE` holds `docs/work-orders/ID-*.md` or `merged` names ID, and `not on main`
   otherwise. The person's form lists the drafts not on main, in ID order, and counts the rest;
   `--json` gives all. It reads no draft's contents.
8. **What it prints, and never.** It prints no file's contents but the lines decisions 4 to 7
   name. It prints no absolute path: a worktree, turn or draft by its name or ID, a configured
   directory by its key (`status.turns`, `gate_caches[2]`), never the value. A message that
   would carry a path names the key instead. Nothing private is compiled in: every location
   comes from the configuration.
9. **`--json`** prints one JSON object and nothing else on standard output: a member per source
   of decision 4 (`main`, `merged`, `queue`, `legacy_lock`, `gate_caches`, `worktrees`,
   `branches`, `turns`, `drafts`), each an object with `source` (the key or git command it read),
   `read` (`true`, `false` or the string `not configured`), `why` (null where read) and its facts,
   the same values as the person's form, lists in full. Document every member in the README.
10. **Exit status.** 0 when every configured source was read; 1 when any could not be; 2 for a
    configuration or usage error, as `wo queue` exits.
11. **Tests first**, in a new `tests/status.rs`, each against a world the test makes in a
    temporary directory (a bare origin, a clone, worktrees, a state directory, turn, draft and
    gate-cache fixtures), never the live machine. Run them on the code with only the command's
    name added to the usage and its parsing, and report each failing line. Fixture helpers that
    `tests/queue.rs` already has may move to a module both use; nothing else in `queue.rs`
    changes. No other test's name contains a new test's name.
    - `status_reads_main_and_merged_orders`: origin holds subjects `Work order 7: a (#1)`,
      `Work order 8b: b (#2)`, `Work order 9, second half: c (#3)` and `Decision 4 done`; after the
      clone's fetch, origin gains one more commit. Both forms name the fetched commit (not
      origin's new one) and the fetch time, and merged IDs 9, 8b and 7 with their numbers, and not
      the decision.
    - `status_reports_worktrees_and_whether_each_merged`: worktrees on `wo/7-x` (merged by
      subject), `wo/10-y` (not), one with an untracked and a changed file, one stopped in a
      rebase, one detached and one on `wo/order-z`; a plain directory under `worktrees` is not
      listed; a worktree outside it is counted, not named. Each line's facts as decision 4 says.
    - `status_reports_the_queue_and_its_locks`: a queue with a merged and a stopped entry gives
      the lines `wo queue status` gives, compared byte for byte; with the test holding
      `queue.lock`, a run holds it; a `legacy_lock` directory with an `owner` file is held, with
      its owner line; without it, free.
    - `status_reports_gate_locks_and_records`: one gate cache whose `gate.lock` names the test's
      own process (running), one naming a child the test has waited for (not running), one free,
      one with a lock that is not JSON (could not read); a worktree with a finished record at its
      head and an older one, and another with only an incomplete record.
    - `status_reports_running_and_ended_turns`: a done file with only its start line (running),
      one with `exit 0`, one with `exit 1`, and a name with only an arguments file (counted).
    - `status_reports_drafts_not_on_main`: a draft whose order text origin holds, one a merge
      subject names, and one neither (not on main); a file not under a subdirectory is ignored.
    - `status_says_could_not_read`: a configuration whose `state`, `status.turns` and one gate
      cache are missing, and a worktree's record that is not JSON: each gives its could-not-read
      line naming its key, the rest still print, and the exit is 1. Unconfigured `status` keys
      give `not configured` and leave the exit 0 in another run.
    - `status_changes_nothing`: before and after `wo status` and `wo status --json`, every file
      and directory under the world's root has the same path, length and modification time,
      every repository's `git for-each-ref` output and each worktree's index file are the same,
      and no file was created.
    - `status_prints_no_absolute_path`: neither form's standard output or standard error, in a
      run with every source configured and one with sources missing, contains the world's root
      path.
12. **The documents.** In the coordinator's `README.md`: a section `## wo status` after
    `## wo queue`, saying decisions 1 to 10 as the README says the queue's (its commands, its
    sources, its files and its output), with the turn-file form of decision 6; the `status` row in
    the configuration's table and in the placeholder example; and the README's opening sentence
    naming `wo status` beside the queue. In `src/lib.rs`, its first doc comment likewise. In
    `experiments/028-a78-dogfood/README.md`, the Files row for `coordinator/README.md` names `wo
    status` too.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
c=experiments/028-a78-dogfood/coordinator
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
grep -c '^## DEC-183, ' docs/decisions/log.md  # 1
k $c/src/cli.rs 'wo queue status --config FILE' 'Some("queue") => queue(&args[1..]),' 'fn status(config: &Config) -> i32 {' 'wo status'  # 1 1 1 0
k $c/src/lock.rs 'pub fn queue_lock_held(path: &Path) -> bool {' 'pub fn owner_line(dir: &Path) -> Option<String> {'  # 1 1
k $c/src/git.rs 'pub fn status_lines(&self)' '--no-optional-locks'  # 1 0
k $c/src/config.rs '"legacy_lock"' '"status"'  # 4 0
sed -n '/^\[dependencies\]/,$p' $c/Cargo.toml | grep -cE '^[a-z_-]+ = '  # 1: serde_json alone
ls $c/tests | paste -sd' ' -  # fixtures queue.rs
grep -c '^## `wo status`' $c/README.md  # 0
k tools/gate.py "json.dump(dict(pid=os.getpid(), head=head, started=started), stream)" "record = dict(format=1, tool=TOOL, started=started, finished=None, result='incomplete',"  # 1 1
grep -c 'coordinator/README.md' experiments/028-a78-dogfood/README.md  # 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change, in `experiments/028-a78-dogfood/coordinator/`: `src/cli.rs` (the command, its usage and
parsing), `src/config.rs` (the `status` key), a new `src/status.rs` (the sources and both
forms), `src/lib.rs` (the module and its doc comment), `src/git.rs` and `src/lock.rs` only to add
read helpers or let `status` reuse theirs, `src/store.rs` only to share `wo queue status`'s line
with `wo status`, a new `tests/status.rs`, a new shared test module only as decision 11 allows
(with `tests/queue.rs` changed only to use it), and `README.md`; and
`experiments/028-a78-dogfood/README.md`'s one Files row.

Not: `Cargo.toml` or `Cargo.lock` (no new dependency; the standard library and `serde_json`
do), `rust-toolchain.toml`, any step of `wo queue`, `tests/fixtures/`, the engine, `spec/`,
`conformance/`, `packages/`, `tools/`, `docs/`, `HOW-WE-WORK.md`, the decision log and any
`.part.yaml`. Report anything else that needs changing.

## Done when

The first group fails today and passes after. The second group are guards. Run each command once.

```sh
c=experiments/028-a78-dogfood/coordinator
for t in status_reads_main_and_merged_orders status_reports_worktrees_and_whether_each_merged status_reports_the_queue_and_its_locks status_reports_gate_locks_and_records status_reports_running_and_ended_turns status_reports_drafts_not_on_main status_says_could_not_read status_changes_nothing status_prints_no_absolute_path; do (cd $c && cargo test --offline --locked --test status "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1 nine times; today 0
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
k $c/README.md '## `wo status`' '`status`' 'TURN exit N' 'could not read'  # each at least 1
```

```sh
export PYTHONDONTWRITEBYTECODE=1
c=experiments/028-a78-dogfood/coordinator
(cd $c && cargo test --offline --locked 2>&1 | grep -E '^test result:' | sort | uniq -c)  # every line ok, none failed; tests/queue.rs's 22 among them
(cd $c && cargo fmt --all -- --check)
(cd $c && cargo clippy --offline --locked --all-targets -- -D warnings)
n=$(git ls-files -o --exclude-standard -- $c); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, three times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
for t in check_roadmap check_model_account check_parts; do python3 tools/$t.py | tail -1; done  # Errors: 0, three times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE "^($c/(src/[a-z_]+\.rs|tests/[a-z_/]+\.rs|README\.md)|experiments/028-a78-dogfood/README\.md)$" | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
```

Your report gives, per decision, what changed and where: each new test's failing line on the
code with only the command's name added, then its passing line; any helper moved out of
`tests/queue.rs`; your own choices; and every check's last line. Stage nothing.

## What follows

- **The store (order 430b, not written).** DEC-183 names the store too. Left out here, each
  needing the engine's CLI and the coordinator's private store: the engine's pin (the
  `conduit --version` line `context.json` records against the build `main` holds), whether serve
  answers, the pending actions per Agent (`conduit pending --agent NAME`), and running turns by
  Agent from the engine itself, which would replace decision 6's turn files. The handoff files
  retire only after it, and after DEC-183's second cold dry run from `main` alone.
- **Slots.** Whether a process has its working directory in each slot (the playbook's `lsof`
  check) is not read here: it needs a process scan that depends on the platform.
- **The queue's ledger.** `wo status` reads `wo queue`'s files, which are empty until the
  coordinator merges through `wo queue` instead of the kit's batch scripts. The queue lacks one
  step those scripts run, moving a branch's expected failures to its fragment (DEC-190); an order
  that adds it lets the queue replace them.

## Record

Run on 2026-12-01 through Conduit itself, in Pacific time, on `main` at `6537a5dd`.

**The split is the coordinator's choice, open to the owner's strike.** This order computes the
state from `main`, the clone's worktrees and branches, the queue's files, the gate's locks and
records, the coordinator's turn files and its drafts; order 430b, not written, reads the engine's
store. This order retires no handoff file and does not mark DEC-183 done. The owner has not ruled
on the split, and may strike it.

**Worker-1's turn**, a Codex worker in a new conversation, 21:03 to 21:14, added
`src/status.rs` and `tests/status.rs`, and changed `src/cli.rs`, `src/config.rs`, `src/git.rs`,
`src/lock.rs`, `src/lib.rs`, `src/store.rs` (the queue's entry line, shared by both commands),
the coordinator's `README.md` and the experiment's Files row. It wrote the nine named tests
first: on the code with only the command's name added each failed (`test ... FAILED`; the queue
test at the configuration's refusal of `status`, the other eight at the parser-only command);
all nine then passed. No helper moved out of `tests/queue.rs`, which is unchanged. Its own
choices: decision 8 governs decision 4 where a queue line would carry an absolute path, which is
then redacted, so such a line is not byte for byte `wo queue status`'s; when several gate records
match a worktree's head the latest `started` wins, then the file name; equal turn modification
times sort by name; a failed list entry keeps its identifier.

**Two blind reads**, 21:16 to 21:19 and 21:16 to 21:21, given the order and the tree but not the
worker's report. The Codex verifier, `root-verifier-1.turn.v1`, asked for two musts: an absolute
path embedded after punctuation in a word (a rejected configuration key, an owner line) was not
redacted; and a missing `queue.jsonl` or `ledger.jsonl` read as an empty journal, so the queue
source reported read and a merged entry could show as pending. The Claude reader,
`root-reader-a.turn.v1`, found no must, five shoulds and three nits: one failed sub-read dropped
facts that were read (a torn gate record hid a worktree's branch and head; a missing
`FETCH_HEAD` hid main's commit); `gate-cache N` counted from 1 while its key counted from 0; the
README did not give each line's literal form; `status_changes_nothing` could not catch an index
refresh, nor exercise existing locks; the person's merged lines were not asserted; and, as nits,
configured paths in diagnostics became `<path>` rather than their key, a word missing in
`src/lib.rs`, and a legacy lock directory without an `owner` file read as could not read.

**The fix turn**, worker-1 in the same conversation, 21:21 to 21:30, answered all ten findings,
each with a test that failed first (for the two musts: "embedded absolute path escaped: rejected
key ..., owner punctuation ..." and "missing journals incorrectly read: queue.jsonl ...,
ledger.jsonl ..."). A failed sub-read now marks only its own fact; gate caches and their keys
both count from 1; the README gives every line's literal form and each entry's `source`; the
index-refresh test was shown to fail with `--no-optional-locks` removed.

**The confined re-reads.** The Codex verifier, in a fresh conversation, 21:31 to 21:35, found
the path must fixed and one must left: a journal that vanished between `queue()`'s first opens
and the store's read still read as empty. The coordinator fixed it (ruling 87): `src/store.rs`
gains `read_queue_required` and `read_ledger_required`, sharing the parser, and `wo status`
reads each journal once through them; `wo queue`'s reads are unchanged. Its regression, run
first in `status_says_could_not_read`, holds the queue's read open on a FIFO and removes the
ledger; it failed first with "a journal that vanished mid-read was read: json=false, json=true".
A second re-read, 21:38 to 21:40, found the must fixed and one must on the regression: it was
ordered by a 500 ms sleep. The coordinator replaced the sleep with the FIFO's open, which returns
only once `wo status` opens it for reading, under a 120-second bound that kills the child; with
the lenient readers it fails, with the required ones it passes. A third re-read, 21:43 to 21:45,
found no finding.

**The coordinator's rulings and choices**, each open to the owner's strike: every must, should
and nit accepted; a missing or unreadable journal is could not read for `wo status` alone (this
replaces the worker's first choice, which kept the queue's empty-file reading); one failed
sub-read keeps the facts that were read, within decision 4; gate caches and their keys count
from 1, so decision 8's `gate_caches[2]` names the second; Scope widened to let `src/store.rs`
share the required journal reads with `wo status`; and the worker's redaction of an absolute path
in a queue line, which reads decision 8 over decision 4's "exactly". The Claude reader read it
as the order's "Whose order and when it runs" names (DEC-030, DEC-033). Every guard and test the order names
passed: the coordinator suite with 17 unit, 22 queue and 9 status tests. No promise or case
changed, so no fragment under `spec/changes/` or `conformance/expected-failures/`. `main` gained
DEC-215 and DEC-216 (dab847f5) after this base; the rebase at the merge takes them.

The gate's run on the squash is the coordinator's, at the merge.
