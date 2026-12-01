# Work order 426: the gate ends a cargo row that has gone silent, not one that is slow

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network and changes no Rust. Run no
`tools/gate.py` on the tree itself, no cargo command of your own (the tool tests may start one,
offline), and not the engine suite. Never print a whole large
file, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`,
`set` or `export -p`, never print an environment variable's value, and never read or print a key,
a token or any credential. Run no `conduit`, `codex` or `claude`. Prefix each `python3` with
`PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local path, user, machine
or account name, or private repository name.

## What and why

**Whose order.** No decision names it. The coordinator's, from the gate runs of 2026-11-23 to
2026-11-25, open to the owner's strike ([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does);
HOW-WE-WORK rule 6). Its one choice, how a row's limit is set, was the coordinator's, from the
options below: the coordinator chose A, and this text applies A. The owner has not ruled on it:
your report lists under `own_choices` that option A, with its 40 and 180 minutes, was the
coordinator's choice, open to the owner's strike.

**Today.** `tools/gate.py` gives every cargo row (each Rust directory's clippy and test, and the
engine's) one wall-clock limit of 90 minutes: `execute([cargo, *arguments], log, 90, ...)` and
`result_row(row, result, log, clock, 90)` at :1870 and :1872, which `run_command` (:623) turns
into a deadline (:647) whose passing ends the row's process group and fails the row with
`timeout_words(90)`, "ended after 90 minutes, with its process group" (:1051). No flag or setting
changes it. The gate's own records, kept privately, show what that limit does:

- **On a quiet machine** the engine's test row took 2,467 to 3,617 s (41 to 60 minutes) in the
  twenty merges up to order 323's second half, most of them between 2,470 and 2,840 s, at
  1-minute load averages mostly of 1.4 to 2.5 at the start.
- **Under load** it took longer: order 403's passed at 4,476 s (load 35 at the start, 82 over 15
  minutes), order 317's at 5,285 s, 115 s inside the limit; orders 313 (5,412 s; 15-minute load
  49 at the start, 102 at the end) and 318 (5,402 s) failed at the limit while their tests were
  still passing. Each failure cost the whole row again in the one serial merge queue.
- **On a hang** the limit is the only end: on 2026-11-23, order 282's rows
  `rust packages/agent-claude-code test` and `rust packages/agent-codex test` both ran to
  5,400.1 s on an idle machine (load 1.2), a hang the 90 minutes found only at their end.

A wall-clock limit cannot tell a slow row from a stuck one: under load it ends rows that are
making progress, and on a hang it waits 90 minutes. A stuck row prints nothing; a slow one keeps
printing. cargo and libtest write a line per crate compiled and per test finished, and libtest
writes "has been running for over 60 seconds" once for a long test; since order 416, every wait
in the engine's tests is bounded at 600 s, or 1,800 s for a package build inside a test, and
panics naming what it waited for.

**What it costs.** Nothing on a row that prints: it runs to its end, up to a hard cap. A hang in
a row ends after 40 minutes of silence, sooner than today's 90. A row that prints and never ends
ends at the cap, 180 minutes, later than today's 90.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
none served and none at risk: no promise, case, package or engine source changes. The gate still
runs every row it runs today, with the same commands, and fails every row whose command fails.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice: CI services end a job on silence, not on its length alone (Travis CI's
10-minute no-output limit, CircleCI's `no_output_timeout`), beside an overall job limit. The
options the coordinator weighed; A is chosen and applied, and B, C and D are recorded only, not to
be applied:

- **A, chosen: a silence limit and a higher cap.** A cargo row ends after 40 minutes in
  which its process group wrote no byte, or at 180 minutes, whichever comes first. 40 minutes
  exceeds the longest wait a test may make without output (1,800 s), so a test's own bound fires
  first and names the hang. The record keeps each row's longest silence, for tuning.
- **B, a flag:** `--row-minutes N`, default 90. Simple, but each queue must remember to pass it,
  and it ends a hang no sooner.
- **C, scale with load:** the limit times the 15-minute load average over the cores at the row's
  start. The load at the start does not predict the load during (313's rose from 49 to 102), and
  a hang is found no sooner.
- **D, a higher fixed limit,** say 180 minutes: a hang costs three hours of the queue.

Not taken in any: retrying a row that timed out; a gate alone on the Mac (DEC-062's measures
come first).

**When it runs.** On `main` at `38a13b6b` or later. Through Conduit: one Codex worker turn, the
blind Codex verifier, one fix turn, the gate (DEC-046, DEC-071, DEC-033); no Claude reader, since
it changes a tool and its tests (DEC-189). By ruling 89 each decision says what must hold; how is
yours. The coordinator's: the option, the two values, the words, the record's field.

**Shared files.** Any order in flight on `tools/gate.py` or `tools/tests/test_gate.py`: the later
to merge rebases.

**Stop rule.** Stop, change nothing further, and report only for a step needing a change outside
Scope (give its failing line) or a file outside Scope that must change. Where this order's wording
contradicts the gate's other behaviour that AGENTS.md describes, AGENTS.md governs: apply it and
list it under `own_choices`, with every choice no decision governs.

## The decisions

Read first, in `tools/gate.py`: `CommandResult`, `end_group`, `read_output`, `run_command`,
`timeout_words`, `gate_row`, `result_row`, `execute` and the cargo rows' `check` (:1840 to
:1872); in `tools/tests/test_gate.py`: `FakeRunner`, the cargo-timeout assertions at :1959 to
:1961 and :2611, and `test_a_command_past_its_timeout_is_ended_with_its_children`.

1. **The limits.** Two constants beside `GRACE`: `ROW_SILENCE_MINUTES = 40` and
   `ROW_LIMIT_MINUTES = 180`. Every cargo row (clippy and test, of each Rust directory and the
   engine) runs under both. No other row changes: the Python rows keep 15 minutes, discovery 5,
   the secrets scan 10, each with no silence limit. No flag or environment variable sets them.
2. **Silence.** `run_command` takes an optional `silence` in seconds (default none: today's
   behaviour). With one, the row's process group is ended, as at its deadline today, once
   `silence` seconds pass in which the reader thread appended no byte to the output; any byte
   counts. The check runs in the wait loop that watches the deadline, at the same 50 ms grain,
   and works the same with and without `cancel`. `CommandResult` gains `silent` (default false),
   true only for a command ended so; `timed_out` stays true for both ends, so every caller that
   fails a timed-out row still fails it. `run_command` also returns the longest silence it saw,
   in whole seconds, as `CommandResult.longest_silence` (default none).
3. **The words and the record.** A row ended by silence fails with "ended after 40 minutes
   without output, with its process group"; a row ended by the cap keeps today's form,
   "ended after 180 minutes, with its process group". Every row gains `silence`, the longest
   silence in whole seconds of a cargo row, null for any other row and for a row not run.
4. **Tests.** Write them first in `tools/tests/test_gate.py`, run them on the unchanged code and
   report each failing line. Each starts a real child through `gate.run_command`, as
   `test_a_command_past_its_timeout_is_ended_with_its_children` does, with small values:
   - `test_a_silent_command_ends_at_the_silence_limit`: a child that prints one line, then sleeps
     30 s, under `timeout=60, silence=1`: the result is `timed_out` and `silent`, within 10 s of
     its start, and the child's group is gone. Today `run_command` takes no `silence`.
   - `test_a_command_that_keeps_printing_outlasts_the_silence_limit`: a child that prints a line
     every 0.2 s for 3 s and exits 0, under `timeout=60, silence=1`: exit 0, not `timed_out`, not
     `silent`, `longest_silence` 0 or 1.
   - `test_the_cap_still_ends_a_command_that_prints`: a child that prints every 0.2 s for 30 s,
     under `timeout=2, silence=1`: `timed_out`, not `silent`, within 10 s.
   - `test_cargo_rows_run_under_the_silence_limit_and_the_cap`: through `FakeRunner`, every cargo
     call has `timeout == 180 * 60` and `silence == 40 * 60`, and no other call has a silence; a
     faked silent result fails the row with decision 3's words, and the record's row has
     `silence`.
   `FakeRunner.__call__` takes and records `silence`. The assertions that name 90 minutes
   (:1959 to :1961, :2611) change to decision 3's words for the cap; no other assertion changes,
   but a test that compares a row's keys gains `silence`. Report each test you changed.

## Start check

From the repository root:

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
git merge-base --is-ancestor 38a13b6b HEAD; echo "base $?"  # base 0
git status --short | wc -l | tr -d ' '  # 0
k tools/gate.py 'result = execute([cargo, *arguments], log, 90, env' 'return result_row(row, result, log, clock, 90)' 'def run_command(args, *, cwd, env, timeout, log, redact=redact_output, cancel=None,' "return f'ended after {minutes} minutes, with its process group'" 'ROW_SILENCE'  # 1 1 1 1 0
k tools/tests/test_gate.py "self.assertEqual(self.row('engine test')['why'], gate.timeout_words(90))" "self.assertIn('ended after 90 minutes', self.row(failure)['why'])" 'def __call__(self, args, *, cwd, env, timeout, log, redact, cancel=None, on_launch=None):' 'def test_a_silent_command_ends_at_the_silence_limit'  # 1 1 1 0
```

Where a line prints otherwise, stop, change nothing and report it. Where a line moved, work from
where it stands and list it under `own_choices`.

## Scope

Change only `tools/gate.py` and `tools/tests/test_gate.py`. Not `AGENTS.md` (it names no row
limit), not `.github/workflows/`, `engine/`, `packages/`, `spec/`, `docs/` or any other tool. No
promise changes, so no fragment under `spec/changes/` and none under
`conformance/expected-failures/`.

## Done when

The first group prints otherwise today and passes after; the second, guards, passes today and
after.

```sh
export PYTHONDONTWRITEBYTECODE=1
for t in test_a_silent_command_ends_at_the_silence_limit test_a_command_that_keeps_printing_outlasts_the_silence_limit test_the_cap_still_ends_a_command_that_prints test_cargo_rows_run_under_the_silence_limit_and_the_cap; do python3 -m unittest discover -s tools/tests -p test_gate.py -k "$t" 2>&1 | tail -1; done  # OK four times; today each errors or fails
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
k tools/gate.py 'ROW_SILENCE_MINUTES = 40' 'ROW_LIMIT_MINUTES = 180' 'without output, with its process group'  # 1 1 1; 0 0 0 today
```

```sh
export PYTHONDONTWRITEBYTECODE=1
python3 -m unittest discover -s tools/tests 2>&1 | tail -1  # OK: the tool tests, as the gate runs them, once
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vxE 'tools/(gate\.py|tests/test_gate\.py)' | wc -l | tr -d ' '  # 0
```

Your report gives, per decision, what changed and where; each new test's failing line on the
unchanged code, then its passing line; each existing test you changed, and why; your own choices;
and every check's last line. Stage nothing.

## What follows

- **The values.** 40 and 180 minutes are set from the records above, not measured silences. The
  coordinator reads `silence` in the next ten gate records of an engine change and, if the longest
  silence of a passing row comes within ten minutes of 40, raises it by a later order.
- **The merge queue's own runner** (order 401's `wo queue`, in experiment 028) calls `gate.py` and
  inherits this; nothing there changes.
- A hang that order 416's bounds leave (an unbounded wait in a package's tests, as order 282's
  rows met) now ends after 40 silent minutes and names no wait; order 425 and its follow-up bound
  the packages' waits.

## Record

Run on 2026-11-30 and 2026-12-01 through Conduit itself, in Pacific time, on `main` at
`38a13b6b`.

**The option is the coordinator's choice, open to the owner's strike.** Option A, a 40-minute
silence limit and a 180-minute cap for each cargo row, was chosen by the coordinator among the
four options above. The owner has not ruled on it, and may strike it or its two values.

**Worker-1's turn**, a Codex worker in a new conversation, 23:57 to 00:08, changed
`tools/gate.py` and `tools/tests/test_gate.py` only. It wrote the four named tests first: on the
unchanged code the three real-process tests failed with `TypeError: run_command() got an
unexpected keyword argument 'silence'` and the cargo test with `AssertionError: 5400 != 10800`;
all four then passed. It changed the existing tests that compare a row's keys, check the cargo
limit's duration and words, or check the merge queue's cap words, and let the freshness tests'
shared helper and `FakeRunner` take and record `silence`. Its own choices: the cargo `fmt` rows
run under both limits, as clippy and test do, through the one shared cargo call; the existing
5400-second assertion was changed despite "no other assertion changes", since the new cap
governs it; byte appends are timed with a monotonic clock under a lock, the longest silence is
truncated to whole seconds and leaves out the termination grace, and an exact tie between the
two limits is reported as the cap; the named process tests also exercise `cancel` and stderr
bytes without a newline.

**Two blind reads**, both 00:11 to 00:17, given the order and the tree but not the worker's
report. The Codex verifier, `root-verifier-1.turn.v1`, asked for one must and one should: the
longest silence left out what was seen while output was still being read after the command's
leader exited, so a row's record could under-report it; and a test asserted a longest silence of
exactly 1 s, which scheduling can move. The Claude reader, `root-reader-a.turn.v1`, found no
must and four nits: the silence words took their minutes from the module constant, not from the
silence the row ran under; nothing in the code said what `silence` means, its unit or when it is
null; the `fmt` rows' limits are the worker's choice and should be listed as one; and the same
exact-1 assertion. The order's "When it runs" names no Claude reader (DEC-189); the coordinator
had it read anyway.

**The fix turn**, worker-1 in the same conversation, 00:18 to 00:26, answered all six findings.
It added `test_longest_silence_includes_output_after_the_leader_exits` (a descendant writes after
a 1.3 s pause, with and without `cancel`; it failed first with `0 not greater than or equal to
1`) and `test_silence_words_use_the_limit_passed_to_the_command` (it failed first, reporting 41
minutes for a 40-minute limit); the cargo check now passes its silence minutes to both `execute`
and `result_row`; the exact assertion is now at least 1 s, with the order's bounds kept, after a
2.1 s delay reproduced the flake; `longest_silence` is annotated `Optional[int]`, since
`/usr/bin/python3` is 3.9, with a comment saying what it holds, in whole seconds, and when it is
none. Its choice: silence is frozen before the process group is ended, so the grace is not
counted, while gaps closed by late output are; the wait to drain the pipe is not.

**The confined re-read**, the Codex verifier in a fresh conversation, 00:27 to 00:30, found the
must fixed with and without `cancel`, its regression failing when the fix is removed, the should
settled without loosening the order's bounds, the silence words unchanged, and nothing outside
the two files: no finding. No must was left for the coordinator.

**The coordinator's rulings**: every must, should and nit accepted; the `fmt` nit needed no code
change, only its listing as the worker's choice. Every guard and test the order names passed;
the tool suite passed with 243 tests. No promise or case changed, so no fragment under
`spec/changes/` or `conformance/expected-failures/`.

The gate's run on the squash is the coordinator's, at the merge.
