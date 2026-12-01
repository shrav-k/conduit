# Work order 428: the expiries of one retention check are one write of the state, and a commit that changes nothing writes nothing

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the whole engine suite. Never print a whole
large file, case, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential, even one a test made. Run no `conduit` outside a test, no
`codex` or `claude`, and sign in nowhere: every implementation a test meets is scripted. Open,
copy or read no store but one a test makes in a temporary directory: never the dogfood's. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute
local path, user, machine or account name, or private repository name.

## What and why

**Today**, on `main`, `Store::write_state` (`engine/crates/shell/src/store.rs`) serializes the
whole `State` and its output times, and `atomic_write_inner` writes a temporary file, fsyncs it,
renames it over `state.json` and fsyncs the directory. `Shell::persist` (`engine/crates/shell/src/lib.rs`) calls it once per transition.
Two of its callers write more than they need to:

- **N1, one write per expired output.** `Shell::commit_input` runs `Shell::retention` before its
  step (but for `recover`) and again after it. `retention` sorts the retained outputs oldest
  first and, for each one due by age or by the size cap, steps one `expire-outputs` input and
  calls `persist`: N due outputs are N whole writes. The core's `requests::expire` removes the
  outputs, pushes one decision (`expire-kept-result`, OPS-009, OPS-034, DL10) and keeps no record.
- **N2, a commit that changes nothing still writes.** `persist` writes whatever the step returned,
  so a `list-tools` commit, whose step (`access::list`) only builds a reply, rewrites the file.

**Measured** on a store of about 1 GB (the dogfood, 2026-11-30, read-only): after the store sat
idle past the 7-day output age, the first call's commit spent 2,299 of 2,302 samples in
`commit_input` -> `retention` -> `persist` -> `write_state`; the file was rewritten 63 times in
about 127 s, about 2.0 s a rewrite, once for each output expired, while the call waited for
hundreds of them. Before that day no commit had written more than once. Over its last 385 commits
above 900 MB the write had a median of 4.3 s; 594 `list-tools` commits each wrote the whole file,
one of them with a step of 68 µs and a write of 5.1 s. Order 311 shrinks that state at its first
open, but N writes of a smaller file are still N writes.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 6, a
repeat of an invocation whose outputs expired is never dispatched to recover them (OPS-009,
OPS-034); 7, no record, reply or attribution changes, and every record is
still durable before the reply that follows it. None at risk: the state each step sees, the
records and the replies are the same; only the number of writes falls.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)).
Yes: it is the least change to today's file (DEC-142 keeps it until the state chain replaces it),
and existing practice gives both halves. Databases group the changes of one commit into one log
write; the Kubernetes API server's storage skips the write of an update that leaves the object
unchanged. Not taken: the core reporting "unchanged" (it would also save the serialization, but
touches every step's path); folding the first check's expiries into the step's own write (the
step's retries reread the store, and would lose them); a non-cryptographic hash (a collision
would skip a write a promise needs); keeping the last bytes written (a second copy of the state
in memory); the state chain itself (DEC-138 to DEC-142, DEC-144), which ends whole-file writes.

**When it runs.** On `main`. Through Conduit: one Codex worker turn, the blind Codex verifier and
Claude reader at once, one fix turn, the gate (DEC-046, DEC-071, DEC-033). No behaviour
changes, so the order is the coordinator's, open to the owner's strike ([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)):
the batching per check, the digest, the test names and the test-only counter.

**Shared files.** With an order in flight on these functions or rows, the later to merge
rebases, keeps every insertion in a shared row, and reruns `promise_standing.py --write`.

**Stop rule** (the coordinator's D1). Stop, change nothing further, and report only for a
contradiction between promises (give both), a step that needs a change outside Scope, or a file
outside Scope. Where this order's wording contradicts a promise it does not change, the promise
governs: apply it and list it under `own_choices`, beside any choice no decision governs.

## The decisions

Read first OPS-009, OPS-034, OPS-013, REC-002, REC-003, REC-007 and IMP-007 (`spec/conventions/`);
DL2 and DL10 in `spec/implementation-defined.yaml` with their rows in `engine/CONFORMANCE.md`;
and each function the decisions name.

1. **What bounds this order.** No promise's observable behaviour changes. In particular:
   - OPS-009, OPS-034 and DL10's retained results: the same outputs expire, by the same tests of
     age and size, oldest first, at the same two checks of each commit, before the same step; a
     repeat's step sees the same state as today, and once an output is gone a repeat reports
     conflict as today.
   - REC-002, REC-003 and REC-007: an expiry keeps no record, so none is grouped or delayed; every
     transition that adds a record changes the state's bytes and is written, fsynced and renamed,
     with the directory fsynced, before memory advances and before any reply or intent of it.
   - IMP-007 and OPS-013: a crash or a failed write during a check loses only expiries, none of
     them durable yet; the outputs stay until the next check (the open's recover commit runs one
     before any request) expires them again. An output is then kept longer, never removed
     earlier, and nothing is dispatched.
   - DL2: memory advances only to a state the file durably holds.
2. **N1: one write per retention check.** `Shell::retention` builds and sorts its list as today,
   keeps `total` as today, and steps the `expire-outputs` input of each due output in that order,
   each on the state the previous one returned, in memory, adding each step's time to
   `step_time`. When at least one expired, it calls `persist` once, with the last transition,
   then sets `stored.state` to that transition's state; when none did, it writes nothing, as
   today. A failed step or write returns its error as today, and leaves the cache empty, so the
   next commit reads the file again (DL2). `persist`'s output times are computed from the last
   state, as today. Nothing else in `commit_input` changes: two checks, the same places, the
   second after the step's write and replies as today. `retry_held` and the record-fault path
   keep one write per transition.
3. **N2: no write when the bytes are those last written.** `Store` keeps the SHA-256 (the `sha2`
   crate the shell already depends on) of the bytes it last wrote to `state.json` and made
   durable. `write_state` serializes as today, then: where that digest is present and equals the
   new bytes' digest, it writes nothing and returns their length; otherwise it clears the digest,
   writes as today, and sets the digest only once `atomic_write_inner` returns success. The
   digest is cleared by every `Store::read`, so the first write after an open, a failure or any
   reread of the file is always made. It is held in memory only, never written, logged or
   printed. `write_state` still empties the cache first, as today.
4. **What the measures say.** `write_state` returns the serialized length and whether it wrote
   the file. `CommitMeasures::written` sets `stateBytes` to the length either way, adds the
   elapsed time (serialization, digest and any write) to `writeMicros`, and adds one to `writes`
   only for a write made. `commit-measures.jsonl` keeps its fields; a commit that wrote nothing
   has `writes` 0.
5. **Test-only.** `Store` gets a counter, under `#[cfg(test)]`, of the calls `write_state` makes
   to `atomic_write_inner`, whatever their result, and a `#[cfg(test)]` method that clears the
   digest of decision 3. An injected `WriteFault` is consumed only by a write made.
6. **Tests.** Write them first, in `engine/crates/shell/src/tests.rs`, run them on
   the code with only decision 5 added (its digest clear a no-op until decision 3) and report
   each failing line. No other test's name contains a new test's name.
   - `a_commit_that_expires_many_outputs_writes_the_state_once`: on `established`, two calls
     completed through a `Scripted` executor, as
     `retention_cap_oldest_first_and_age_survive_restart` makes them, leave at least two retained outputs (assert it, and print the count). Set
     `max_output_age` to zero, read the counter, and submit `list-tools`: every retained output
     is gone, the counter rose by exactly 1, and the commit's measures line has `writes` 1 and a
     `stateBytes` equal to the file's size. `assert_memory_equals_disk` holds. Today it rises by
     one more than the number of outputs.
   - `a_commit_that_changes_nothing_leaves_the_state_file_untouched`: on `established`, submit
     `list-tools` once, then note `state.json`'s bytes, its modification time and its inode
     (`MetadataExt::ino`) and the counter. Submit `list-tools` again: the reply is as before; the
     bytes, time and inode are the same; the counter has not moved; the measures line has
     `writes` 0 and a `stateBytes` equal to the file's size. Then a `begin` of
     `project.file.write.v1` by `agent-b` with `Deferred`, as `memory_equals_disk_after_fault`
     makes one, changes the state: the counter rises and the inode changes. Today the second
     `list-tools` rewrites the file.
   - `a_failed_expiry_write_keeps_every_output_for_the_next_commit`: as the first test, with the
     outputs counted, then a `WriteFault::Write` set before `shell.commit` of `list-tools`: the
     commit fails with "injected state write failure", `assert_memory_equals_disk` holds and
     every output is still retained. A second `list-tools` expires them all, with the counter up
     by exactly 1 and `writes` 1 on its line. Today the second
     commit writes once per output, and once more.
   - **Existing tests** change only where they counted writes, or injected a fault into a commit
     that now writes nothing:
     - `commit_measures_one_line_per_commit`: the `list-tools` line has `writes` 0, the others 1;
       its `stateBytes` check stands. Before the fault it sets, the test clears the digest
       (decision 5), so the failing commit still writes and fails.
     - `state_write_fault_is_private_to_its_store_and_state_file`: it clears the digest before
       the `list-tools` that must fail.
     - `retention_cap_oldest_first_and_age_survive_restart`: each earlier line has `writes` at
       most 1; `complete_writes` is 2; `invoke_writes` is 1, plus 1 where the invoke's commit
       expired any output, which the test reads by counting outputs before and after it.
     - Any other test that fails only because an unchanged commit no longer writes or consumes a
       fault gets the one-line digest clear before that commit. Report each, and why.
7. **The document** (`engine/CONFORMANCE.md`). Wrap nothing: each row is one line.
   - In the row "DL2: storage", after "After a failure, the file is read again.", add: "From
     order 428, a transition whose serialized state equals the bytes the store last wrote and
     made durable, which it knows by their SHA-256 until it next reads the file, writes nothing:
     the file already holds them, and memory advances." Replace "`writes` (its transition's and
     each expiry's)" with "`writes` (the writes of `state.json` it made, none where nothing
     changed)". Add `` `a_commit_that_changes_nothing_leaves_the_state_file_untouched` `` to its
     evidence cell.
   - In the row "DL10: retained results", after "until within both limits.", add: "From order
     428, the expiries of one check are written together, in one write of the state, before
     memory advances; a failed write keeps them all for the next check." Add
     `` `a_commit_that_expires_many_outputs_writes_the_state_once` `` and
     `` `a_failed_expiry_write_keeps_every_output_for_the_next_commit` `` to its evidence cell.

   Then run `python3 tools/promise_standing.py --check`, and `--write` if it fails because a
   promise ID entered the shell's sources. No fragment under `spec/changes/` and none under
   `conformance/expected-failures/`: `spec/` and every case stay as they are.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
d=engine/crates/shell/src
grep -c '^## DEC-029, ' docs/decisions/log.md  # 1
k $d/lib.rs 'fn retention(' 'let input = json!({"kind":"expire-outputs","invocation":id});' 'measures.written(self.persist(writer, stored, &t)?);' 'fn written(&mut self, (bytes, elapsed): (usize, Duration))'  # 1 1 1 1
k $d/store.rs 'pub fn write_state(' ') -> std::result::Result<usize, StateWriteError> {' 'pub fn read(&self) -> Result<Stored> {'  # 1 1 1
grep -c '^sha2 = "0.10"' engine/crates/shell/Cargo.toml  # 1
sed -n '/^pub(crate) fn expire(t: &mut Transition, id: &str)/,/^}/p' engine/crates/core/src/requests.rs | grep -c -e 'expire-kept-result' -e 'records'  # 1: a decision, no record
k $d/tests.rs 'fn commit_measures_one_line_per_commit()' 'fn state_write_fault_is_private_to_its_store_and_state_file()' 'fn retention_cap_oldest_first_and_age_survive_restart()' 'fn assert_memory_equals_disk('  # 1 1 1 1
grep -rlE 'fn (a_commit_that_expires_many_outputs_writes_the_state_once|a_commit_that_changes_nothing_leaves_the_state_file_untouched|a_failed_expiry_write_keeps_every_output_for_the_next_commit)\(' engine | wc -l | tr -d ' '  # 0
k engine/CONFORMANCE.md 'After a failure, the file is read again.' "\`writes\` (its transition's and each expiry's)" 'expire oldest completion first through expire-outputs until within both limits.' 'From order 428,'  # 1 1 1 0
ls spec/changes conformance/expected-failures | grep -c '^428-'  # 0
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change, in `engine/crates/shell/src/`: `lib.rs` (`retention`, `persist`'s return,
`CommitMeasures`), `store.rs` (`write_state`, `read`, the digest and decision 5) and `tests.rs`
(the three tests and decision 6's changes to existing ones); `engine/CONFORMANCE.md` (decision
7); `engine/STANDING.md` only by the tool. An existing test elsewhere in `engine/crates/shell/`
changes only under decision 6's last point.

Not: the core (`expire-outputs` stays one invocation per input), the loader, the conformance
crate, `spec/`, a case, `conformance/`, `docs/`, `IN_FORCE.md`, `packages/`, `tools/`, a
`Cargo.toml` or `Cargo.lock`, `retry_held` and the record-fault path, the store's format (version
1), `commit-measures.jsonl`'s fields, and the `Config` defaults. Report anything else that needs
changing.

## Done when

The first group prints otherwise today and passes after. The second group are guards, which pass
today and must still pass. Run each existing test you changed by name, once, too. Do not run the
whole engine suite.

```sh
ok='^test result: ok\. 1 passed'
for t in a_commit_that_expires_many_outputs_writes_the_state_once a_commit_that_changes_nothing_leaves_the_state_file_untouched a_failed_expiry_write_keeps_every_output_for_the_next_commit; do (cd engine && cargo test --offline --release -p conduit-shell --lib "$t" 2>&1 | grep -c "$ok"); done  # 1 three times; today 0
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
k engine/CONFORMANCE.md 'From order 428,' "\`writes\` (its transition's and each expiry's)" a_commit_that_expires_many_outputs_writes_the_state_once a_commit_that_changes_nothing_leaves_the_state_file_untouched a_failed_expiry_write_keeps_every_output_for_the_next_commit  # 2 0 1 1 1; today 0 1 0 0 0
```

```sh
export PYTHONDONTWRITEBYTECODE=1
s() { (cd engine && cargo test --offline --release -p conduit-shell --lib "$1" 2>&1 | grep -c "^test result: ok\. $2 passed"); }
s commit_measures_one_line_per_commit 1  # 1
s state_write_fault_is_private_to_its_store_and_state_file 1  # 1
s retention_ 3  # 1: the retention tests, cap, age and restart
s memory_equals_disk_after 5  # 1: the write-fault tests
s record_cannot_be_kept 2  # 1: REC-007 under failed writes
s held_copy_ 3  # 1: the open still writes its compaction
s package_store_tests:: 9  # 1: the open's move still writes
s usage_tests:: 4  # 1: an explicit expire-outputs input
(cd engine && cargo fmt --all -- --check)
(cd engine && cargo clippy --offline -p conduit-shell --all-targets -- -D warnings)
n=$(git ls-files -o --exclude-standard -- engine); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, three times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
for t in check_roadmap check_model_account; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE; echo "exit $?"  # Vector delta: 0 changes; 0 flips; 0 undeclared; 0 errors. then exit 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(engine/crates/shell/src/[a-z_]+\.rs|engine/crates/shell/tests/[a-z_0-9]+\.rs|engine/(CONFORMANCE|STANDING)\.md)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd engine && cargo test --offline --release -p conduit-shell --lib 2>&1 | grep -c '^test result: ok\.')  # 1: the shell's own tests
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release -p conduit-conformance --test vectors)  # the whole vectors test, once, last
```

Your report gives, per decision, what changed and where: each new test's failing line on the
unchanged code, then its passing line, with the output count the first test printed; each
existing test you changed, and why; your own choices; and every check's last line. Stage nothing.

## What follows

- **The dogfood.** Its engine is pinned before orders 311 and 312, so this order reaches it only
  with a re-pin, under DEC-143's gate (an owner's word or a dated amendment of experiment 028).
  From then its `commit-measures.jsonl` has lines with `writes` 0 and lines where one write
  stands for many expiries: a reading of the measures across the re-pin says so.
- **Reads that still serialize.** A commit that changes nothing still serializes and hashes the
  whole state. Ending that needs the core to say a step changed nothing, or the state chain
  (DEC-142's SQLite store, DEC-144's size report), which writes only what changed.

## Record

Run on 2026-11-30 and 2026-12-01 through Conduit itself, in Pacific time, on `main` at
`38a13b6b`. Drafted by the coordinator on 2026-11-30 from the diagnosis of the dogfood's slow
first call after its idle days.

**Worker-3's turn**, a Codex worker in a new conversation, 23:40 to 23:59 on 2026-11-30, built the
order in `lib.rs`, `store.rs`, `tests.rs` and `engine/CONFORMANCE.md`. With only decision 5 added,
the first and third new tests printed "retained outputs: 13" and failed with 14 writes for 1
(tests.rs:809 and :859), and the second failed on a changed modification time (tests.rs:829); after
the change each passed. It changed the three existing tests decision 6 names, and no other. Its
choices: the existing retention test now commits its invoke apart from driving its completion, to
count the outputs right after that commit; it built `target/release/conduit` offline, because two
`package_store_tests::` tests need the binary and `--lib` does not build it; the start check's
counts all matched. The shell's own tests (218 passed, 1 ignored) and the whole vectors test
passed; `engine/STANDING.md` needed no change.

**Two blind reads**, both 00:01 on 2026-12-01, in new conversations. The Codex verifier,
`root-verifier-3.turn.v1`, asked for one must: the DL10 sentence decision 7 dictated, "a failed
write keeps them all for the next check", is false when the directory's fsync fails after the
rename, since the next read then loads the file with the expiries made. The Claude reader,
`root-reader-a.turn.v1`, passed it with one should (the DL2 row did not say that `writeMicros`
counts the serialization and the SHA-256 on a line with `writes` 0, nor that one write may stand
for many expiries) and three nits (the DL10 row did not say what the caller of a failing check
gets, nor that an expiry keeps no record; the new test names followed a link to another file; the
retention test's invoke now committed without fail-closed, unlike a caller's).

**The fix turn**, worker-3, 00:10 to 00:22, changed `tests.rs` and `engine/CONFORMANCE.md` only.
It qualified the DL10 sentence by where the write fails, added
`a_directory_sync_failure_leaves_due_expiries_in_the_renamed_state` (it documents unchanged
behaviour, so it passed before the change, as the coordinator allowed), took the should and all
three nits, and stated no bound on writes per commit, since `retry_held` can write several held
transitions. The shell's own tests passed (219, 1 ignored); the whole vectors test was not rerun,
since no code outside `tests.rs` changed.

**The first confined re-read**, the Codex verifier in a fresh conversation, 00:22 to 00:26, found
the test right and passing, and left two musts in the DL10 row's new words: an unreadable request
whose first check fails keeps its invalid reply (OPS-023), not unavailable; and a covered request
whose first check fails rereads the file in that same commit, not the next one.

**The coordinator's fix under ruling 87**, made by a subagent acting for the coordinator outside
the Fleet, in the row's wording alone: the next read of the file, in the same commit or a later
one, finds the outputs gone; a check's failed write is answered as before this order, the commit
failing or, for a request REC-007 covers, the record-fault path answering as that promise says.
No test can fail first for a change of wording; the directory-fsync test stands for the
behaviour. **The second confined re-read**, the verifier in a fresh conversation, 00:27 to 00:29,
passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike: the order as a whole is the
coordinator's (DEC-029): one write per check, the SHA-256 digest held in memory, the test names and
the test-only counter. The verifier's must was ruled a defect of the order's own wording, not of
behaviour: no persistence code changed, and the directory-fsync test was added. The DL10 row's
final words are the coordinator's. No fragment under `spec/changes/`, as the order says: `spec/`
and every case are unchanged.

**Leftover shoulds and nits**: none.

The gate's run on the squash is the coordinator's, at the merge.
