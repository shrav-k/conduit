# Work order 438: `wo engine status` reads a pin file and says how far the engine in use is behind `main`

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, give every cargo command `CARGO_NET_OFFLINE=true` in its environment,
and if a crate is missing, stop and report, and fetch nothing. Run one cargo command at a time, and
not `tools/gate.py` or the engine suite. Never print a whole large file, diff or log: use `head`,
`tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`, never print
an environment variable's value, and never read or print a key, a token or any credential. Run no
`conduit`, `codex`, `claude` or `gh`, signal no process, and sign in nowhere. Your tests run git
only in repositories they make in a temporary directory, with git's global and system
configuration off, as `tests/status.rs` does, and read no pin file, store or backup but one a test
made there. Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is
public: no absolute local path, user, machine or account name, or private repository name.

## What and why

**The owner's words.**
[DEC-183](../decisions/log.md#dec-183-2026-11-24-the-handoff-files-stay-until-wo-status-computes-the-state):
"Until `wo status` computes it (Recommended)": the handoff files retire once the coordinator tool
prints the live state from `main`, the merge ledger and the store; order 430's What follows names
the engine's pin among what it left out.
[DEC-224](../decisions/log.md#dec-224-2026-12-03-the-dogfood-engine-is-re-pinned-to-main-again),
"Do it": the second re-pin of the dogfood engine in four days, after DEC-213's. The tool is `wo`,
in experiment 028 ([DEC-174](../decisions/log.md#dec-174-2026-11-23-the-coordinators-rust-tooling-lives-in-experiment-028)),
and it stays Rust (DEC-132).

**Today.** Which commit the dogfood engine was built from is written only in prose, in experiment
028's dated amendments (`661af903` on 2026-11-30, `266f3067` on 2026-12-03). Nothing computes how
many merges the engine in use lacks, or which of them change what it does or the store it keeps.
On 2026-12-03 it lacked order 428's fix, and nothing showed it until someone looked by hand.
`wo status` (order 430) reads no fact about the engine.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
none served and none at risk. No promise, case, engine source, package or tool under `tools/`
changes. The command reads and changes nothing, and controls no process.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes, by
existing practice: a pin kept apart from what is available and compared with it (Terraform's
dependency lock file, moved only by `init -upgrade`; Argo CD's sync status beside its health), and a
check whose exit status says "behind" (`dnf check-update` exits 100 when updates are available).
Not taken: reading the store or `context.json` (private, and the store is what an update may need
to restore); asking the serving engine (needs the root token); a path heuristic such as "touches
`store.rs`" (the order's author knows better than a path, and says so in one line).

**Whose order and when it runs.** DEC-183 and DEC-224 are the owner's; the rest is the
coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the pin file's form
and fields, the configuration's new key, the flag line of decision 6 and its three words, the
output's form, the exit statuses and the test names. On `main`. Through Conduit: one Codex worker
turn, the blind Codex verifier and the Claude reader at once (a README changes,
[DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only)),
one fix turn, the gate (DEC-030, DEC-033).

**What this order leaves out, on purpose.** It builds no release, rehearses nothing on a copy of a
store, stops or starts no engine, takes no backup, restores none and rolls nothing back: those are
later orders, each the owner's to accept. It writes no pin file and adds no command that writes
one: until a later order's update writes it, the coordinator writes it by hand at each re-pin, as
the amendment is written now. It does not check that the pin is true (no process, store or
`context.json` is read). It does not change `wo status`, `wo queue`, any order text already merged
or the order template.

**Shared files.** The coordinator's `README.md`, `cli.rs`, `config.rs` and `lib.rs`, and
`experiments/028-a78-dogfood/README.md`'s Files table: the later of two orders that change them
rebases and keeps both.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step that needs a change outside Scope (give its failing line), or a file outside
Scope that must change. Where this order's wording contradicts a promise or a decision it does not
change, that governs: apply it and list it under `own_choices`, beside every choice no decision
governs.

## The decisions

Read first `experiments/028-a78-dogfood/coordinator/README.md` whole, and in its `src/`: `cli.rs`,
`config.rs`, `status.rs` (`main_state`, `merged`, `safe_error` and the redaction of paths),
`git.rs` (`blob`, `commit`, `is_ancestor`), `order_text.rs` and `lib.rs`; and `tests/status.rs` up
to its first test.

1. **The command.** `wo engine status --config FILE [--json]`. It reads the same configuration file
   as `wo queue` and `wo status`, refused as they refuse it, and the same `clone`, `remote` and
   `base`. `wo --help` and the usage name it; `wo engine` with any other word, or none, is a usage
   error. The only program it starts is git, with the queue's fixed `-c` options, its environment
   less the identity, and `--no-optional-locks`. No fetch: it reads `REMOTE/BASE` as last fetched.
2. **It changes nothing.** It creates, writes, truncates, renames or removes no file or directory,
   opens no file for writing, and takes no lock.
3. **The configuration** gains one optional top-level key, `engine`, an object; an unknown key in
   it is refused as the configuration refuses one now. `pin` (required in `engine`): the absolute
   path of the pin file. `backups` (optional): the absolute path of the directory that holds the
   backups. A configuration without `engine` loads as today; `wo queue` and `wo status` ignore the
   key; `wo engine status` without it exits 2, saying `engine is not configured`.
4. **The pin file** is one JSON object, every key required, an unknown one refused:
   - `format`: `1`;
   - `commit`: the full 40-character commit the engine in use was built from;
   - `serving_since`: when that build started serving, UTC, RFC 3339 with `Z`;
   - `previous`: the full commit of the build that served before it, or `null`;
   - `backup`: the name of the backup taken before the switch, one path component (no `/`, not
     `.` or `..`), or `null`.
   A pin file that is missing or breaks any rule is "could not read", naming the rule.
5. **What it computes.**
   - `engine`: the pin's fields. Where `backup` is set and `engine.backups` is configured,
     `present` when `backups/NAME` is a directory, `missing` otherwise; without `engine.backups`,
     `not checked`.
   - `main`: as `wo status` computes it, by the same code, not a copy of it.
   - `behind`: the commits on `REMOTE/BASE`'s first-parent line after the pinned commit
     (`git rev-list --first-parent PIN..REMOTE/BASE`), counted. A pinned commit the clone does not
     hold, or one that is not an ancestor of `REMOTE/BASE`, is "could not read", saying which.
   - For each of those commits, its flag (decision 6).
6. **How a merge is flagged.** A merge is a work order's when its subject names one, by the rule
   `wo status` uses for `merged` (shared, not copied). Its order text is the one file
   `docs/work-orders/ID-*.md` that the merge commit itself holds (`git ls-tree` and `git cat-file`
   at that commit, never at `main`'s head). Within the text's section `## What follows` (up to the
   next line beginning `## `), the flag is the line that begins exactly `- **Engine update:** `,
   then one word, then `.`, and any text after: `none` (the merge changes nothing the engine in use
   runs), `needed` (it changes what the engine does, and the engine in use lacks that until it is
   updated) or `one-way` (an update across it cannot be undone without the backup, since a build
   before it cannot read the store a build after it writes). No such line: `unflagged`. Two such
   lines, an unknown word, or no single order text: "could not read", naming which. A commit whose
   subject names no work order: `not an order`. Every order text from this one on carries the line,
   this one's below; no merged text is changed.
7. **The person's form**, each line beginning with its source's name and a colon, in this order:

   ```text
   engine: running C since T; previous C|none; backup NAME present|missing|not checked|none
   engine: could not read: WHY
   main: C last fetched T
   behind: up to date
   behind: N commits since the running build
   behind: could not read: WHY
   merge ID C (#N): one-way|needed
   merge ID C (#N): could not read: WHY
   flags: A one-way, B needed, C none, D unflagged, E not an order, F could not read
   ```

   `C` is a full commit, `T` UTC RFC 3339, and the ` (#N)` suffix is left out without a pull
   request number. `merge` lines are printed only for `one-way`, `needed` and could-not-read, newest
   first; `flags` counts all. `main`'s two partial forms are `wo status`'s. WHY is cut to 200
   characters, as `wo status` cuts it. No line holds an absolute path: the pin file and the backups'
   directory are named by their keys (`engine.pin`, `engine.backups`), never their values, and any
   other absolute path in a WHY becomes `<path>`, by `wo status`'s code. No file's contents are
   printed but the pin's fields and the flag's word.
8. **`--json`** prints one JSON object and nothing else on standard output, with members
   `engine`, `main` and `behind`, each with `source`, `read` (`true` or `false`) and `why` (null
   where read), as `wo status` gives them; `engine` adds the pin's five fields and `backup_state`;
   `main` is `wo status`'s member; `behind` adds `count` and `merges`, every commit in range, newest
   first, each with `commit`, `id` (or null), `pr` (or null), `flag` (one of the five words of
   decision 6 or `could not read`) and `why`.
9. **Exit status.** 2 for a usage or configuration error; else 1 when any source or any merge's
   flag could not be read; else 100 when one or more commits are behind; else 0. Add
   `EXIT_BEHIND: i32 = 100` beside the crate's other exit constants.
10. **Tests first**, in a new `tests/engine.rs`, each against a world the test makes in a
    temporary directory (a bare origin, a clone, a pin file, a backups directory), never the live
    machine. Its helpers are its own; it may copy from `tests/status.rs`, which does not change.
    Run them on the code with only the command's name added to the usage and its parsing, and
    report each failing line. No other test's name contains a new test's name.
    - `engine_status_up_to_date`: the pin names the fetched head; exit 0, `behind: up to date`.
    - `engine_status_counts_and_flags_the_merges_behind`: after the pinned commit, origin gains
      `Work order 7: a (#1)` flagged `needed`, `Work order 8b: b (#2)` flagged `one-way`,
      `Work order 9, part: c (#3)` flagged `none`, `Work order 10: d (#4)` with no line, and
      `Decision 4 done`; after the clone's fetch origin gains one more, flagged `one-way`. Both
      forms: 5 behind, the two `merge` lines, `flags: 1 one-way, 1 needed, 1 none, 1 unflagged,
      1 not an order, 0 could not read`, nothing of the unfetched commit; exit 100.
    - `engine_status_reads_the_flag_where_the_merge_put_it`: a flag line outside `What follows`
      is `unflagged`; a later commit that changes an earlier order's line leaves that order's flag
      as its own merge held it; two flag lines, the word `maybe`, and two texts for one ID are
      each "could not read"; exit 1, every other line still printed.
    - `engine_status_refuses_a_bad_pin`: a missing pin file, an unknown key, a 12-character
      commit, a time without `Z`, a `backup` holding `/`, a commit the clone lacks, and one not on
      `main`'s line: each "could not read" naming its rule, exit 1.
    - `engine_status_reports_the_backup`: present, missing, `not checked` and `none`.
    - `engine_status_configuration`: without `engine`, exit 2 and `wo status` and
      `wo queue status` as before; an unknown key under `engine` and a relative `pin` refused.
    - `engine_status_changes_nothing`: before and after both forms, every file and directory
      under the world's root has the same path, length and modification time, every repository's
      `git for-each-ref` output and index are the same, and nothing was created.
    - `engine_status_prints_no_absolute_path`: neither form's standard output or standard error,
      in a run that reads every source and one where the pin and a merge cannot be read, holds the
      world's root path.
11. **The documents.** In the coordinator's `README.md`: a section `` ## `wo engine status` `` after
    `` ## `wo status` ``, saying decisions 1 to 9 as that section says `wo status`'s (the pin
    file's form, the flag line and its three words, the text forms, `--json` and the exit table),
    and what the command leaves out; the `engine` row in the configuration's table and in the
    placeholder example; and the README's opening sentence. In `src/lib.rs`, its first doc comment
    likewise. In `experiments/028-a78-dogfood/README.md`, the Files row for `coordinator/README.md`
    names `wo engine status` too.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
c=experiments/028-a78-dogfood/coordinator
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
grep -c '^## DEC-183, ' docs/decisions/log.md  # 1
grep -c '^## DEC-224, ' docs/decisions/log.md  # 1
k $c/src/cli.rs 'wo status --config FILE [--json]' 'Some("status") => live_status(&args[1..]),' 'wo engine'  # 1 1 0
k $c/src/config.rs '&["legacy_lock", "status"]' '"engine"'  # 1 0
k $c/src/lib.rs 'pub const EXIT_LOCKED: i32 = 3;' 'EXIT_BEHIND'  # 1 0
k $c/src/status.rs 'fn merged(config: &Config, git: &Git'  # 1
k $c/src/git.rs 'pub fn blob(&self, revision: &str, path: &str)' 'pub fn is_ancestor(&self, ancestor: &str, descendant: &str)'  # 1 1
sed -n '/^\[dependencies\]/,$p' $c/Cargo.toml | grep -cE '^[a-z_-]+ = '  # 1: serde_json alone
ls $c/tests | paste -sd' ' -  # fixtures queue.rs status.rs
grep -c '^## `wo status`' $c/README.md  # 1
grep -c '^## `wo engine status`' $c/README.md  # 0
grep -c 'coordinator/README.md' experiments/028-a78-dogfood/README.md  # 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change, in `experiments/028-a78-dogfood/coordinator/`: `src/cli.rs` (the command, its usage and
parsing), `src/config.rs` (the `engine` key), a new `src/engine.rs` (the pin, the range, the flags
and both forms), `src/lib.rs` (the module, `EXIT_BEHIND` and its doc comment), `src/status.rs`
only to let `engine.rs` share `main_state`, `merged`'s subject rule and the redaction, `src/git.rs`
only to add read helpers, a new `tests/engine.rs`, and `README.md`; and
`experiments/028-a78-dogfood/README.md`'s one Files row.

Not: `Cargo.toml` or `Cargo.lock` (no new dependency), `rust-toolchain.toml`, any behaviour of
`wo queue` or `wo status`, `tests/queue.rs`, `tests/status.rs`, `tests/fixtures/`, the engine,
`spec/`, `conformance/`, `packages/`, `tools/`, `docs/` (no merged order text changes),
`HOW-WE-WORK.md` and any `.part.yaml`. Report anything else that needs changing.

## Done when

The first group fails today and passes after. The second group are guards. Run each command once.

```sh
c=experiments/028-a78-dogfood/coordinator
for t in engine_status_up_to_date engine_status_counts_and_flags_the_merges_behind engine_status_reads_the_flag_where_the_merge_put_it engine_status_refuses_a_bad_pin engine_status_reports_the_backup engine_status_configuration engine_status_changes_nothing engine_status_prints_no_absolute_path; do (cd $c && CARGO_NET_OFFLINE=true cargo test --offline --locked --test engine "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1 eight times; today 0
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
k $c/README.md '## `wo engine status`' '- **Engine update:** ' 'serving_since' '| 100 |'  # each at least 1
```

```sh
export PYTHONDONTWRITEBYTECODE=1
c=experiments/028-a78-dogfood/coordinator
(cd $c && CARGO_NET_OFFLINE=true cargo test --offline --locked 2>&1 | grep -E '^test result:' | sort | uniq -c)  # every line ok, none failed; queue.rs's 22 and status.rs's 9 among them
(cd $c && cargo fmt --all -- --check)
(cd $c && CARGO_NET_OFFLINE=true cargo clippy --offline --locked --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
n=$(git ls-files -o --exclude-standard -- $c); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap check_model_account check_parts; do python3 tools/$t.py | tail -1; done  # Errors: 0, six times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE "^($c/(src/[a-z_]+\.rs|tests/engine\.rs|README\.md)|experiments/028-a78-dogfood/README\.md)$" | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
```

Your report gives, per decision, what changed and where: each new test's failing line on the code
with only the command's name added, then its passing line; what `src/status.rs` and `src/git.rs`
now share; your own choices; and every check's last line. Stage nothing.

## What follows

- **The first pin file.** The coordinator writes it by hand, outside the tree, from the
  amendment of 2026-12-03: `266f3067a5d73611d4c87590991fce2d7de7f173`, serving since that
  amendment's start time in UTC, `previous` `661af903`'s full commit, `backup` the name of that
  re-pin's backup. From then on the hand re-pin writes it, until a later order's update does.
- **Later orders, each the owner's to accept.** Building a release beside the old one; a
  rehearsal that opens a copy of the store with the new build; the update itself (wait for idle,
  stop, export, back up, switch, start, check, roll back); a store format number that moves with
  every one-way change, so that an older build refuses a newer store by name. None is written.
- **`wo status`** gains no line here. Whether it prints the `behind` line too is a later choice.
- **Merges before this order** are `unflagged`: their texts are not changed. Order 312's one-way
  change is named in DEC-213; order 435's gap on older stores is order 439's question.
- **Engine update:** none.

## Record

Run on 2026-12-03 through Conduit itself, in Pacific time, on `main` at `09b5b78c`, on the
dogfood engine serving build `266f3067` since 00:10 that day. Drafted by the coordinator.

**Worker-1's turn**, a Codex worker in a new conversation, 23:13 to 23:24, carried out the whole
order without a stop. `src/engine.rs` reads the pin, the first-parent range after it and each
merge's flag from the order text its own commit holds; `src/git.rs` gains three read helpers
(`first_parent_since`, `subject`, `order_text_at`); `src/status.rs` now shares `main_state`, the
order-subject rule (moved out of `merged` as `order_subject`, unchanged), the redaction, the
source and finishing helpers and `main`'s rendering, so `wo status`'s output is unchanged.
`EXIT_BEHIND` is 100. Failing first, on the code with only the command's name added: all eight
tests in `tests/engine.rs` failed (the first, `engine_status_up_to_date` at `tests/engine.rs:107`,
exit 2 for 0); all eight pass, and `queue.rs`'s 22 and `status.rs`'s 9 still pass. Its own
choices: a merge whose flag cannot be read makes `behind` read false and keeps its count and
merges, and a range that cannot be read leaves both out; `serving_since` is checked as a real
calendar date and may carry fractional seconds; an empty or NUL-holding `backup` is refused.

**Two blind reads**, 23:25 on 2026-12-03, in new conversations. The Codex verifier,
`root-verifier-1.turn.v1` (23:25 to 23:27), passed with no finding. The Claude reader,
`root-reader-a.turn.v1` (23:25 to 23:30), found no must, three shoulds (the README's `backup` row
did not say which backup the pin names; nothing said that a flag word is its author's unchecked
statement, that `unflagged` and `not an order` say nothing either way, and that exit 100 does not
mean an update is needed; the bad-pin test's "naming its rule" assertion could not fail for the
missing-`Z` case) and seven nits (the accepted time form and a distinct reason for an impossible
date; `-` for an unknown merge ID; `behind.why` without its source; when `behind` depends on the
other sources; a malformed `engine` object refused by every command; the parser's line and column
for an invalid pin; re-wrapping).

**The fix turn**, worker-1 in the same conversation, 23:31 to 23:36, applied all ten as ruled. The
bad-pin test now asserts each rule's reason in the `engine` or `behind` reason itself, and showed
that each assertion rejects a wrong reason; two regressions failed first (`tests/engine.rs:356`, an
impossible date, and `:263`, the unprefixed `behind.why`) and pass. What the pin accepts, the
flags, the counts and the exit statuses are unchanged. **The confined re-read**, the Codex
verifier in a fresh conversation, 23:37 to 23:39, passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling: the
order's own (the pin file's form and fields, the `engine` key, the flag line and its three words,
the output's form, the exit statuses, the test names); the reader's three shoulds and seven nits
accepted, each as wording or a reason's text, none changing what the command reads, accepts or
counts; the worker's choices above kept.

**Open to the owner.** None beyond the order's own choices.

**Leftover shoulds and nits**: none from the reads. Three lines of the new README section run past
100 characters; no check enforces the width.

The gate's run on the squash is the coordinator's, at the merge.
