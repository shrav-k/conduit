# Work order 425: the packages' tests wait for what they wait for, not for a fixed time

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, give every cargo command `CARGO_NET_OFFLINE=true` in its environment so
that a cargo a test starts inherits it, and if a crate is missing, stop and report, and fetch
nothing. Run one cargo command at a time, and not `tools/gate.py` or the engine suite. Never print
a whole large file, diff or log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential, even one a test made. Run no `conduit`, `codex` or
`claude`, sign in nowhere, and touch no real keychain item but one a test makes. Prefix each
`python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local
path, user, machine or account name, or private repository name. The shell is zsh, which does not
split an unquoted variable: keep the commands below as written.

## What and why

**Whose order.** No decision names it. The coordinator's, from a failed gate run on 2026-11-24,
open to the owner's strike ([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does);
HOW-WE-WORK rule 6). It is [order 416](416-tests-that-time-out-under-load.md)'s method applied to
the packages, which 416's scope left out.

**Today.** The merge gate runs each changed package's `cargo test --release` on the Mac beside the
Agents' builds. A test that gives another task or process a fixed time fails when the machine is
slow, though nothing is wrong. On 2026-11-24 order 318's gate failed so, by the coordinator's
account (the records are kept privately), in the row `rust packages/provider-local-process test`
after 89 s: `ready` in `packages/provider-local-process/tests/runtime.rs` (:152 to :166) polls
for the fixture's `pids.json` inside `timeout(WAIT, ...)`, `WAIT` being 8 s (:41), and panicked
with `test run did not start` (:165). The run had started; the machine was loaded (averages of 60
to 100 on 12 cores that evening). Each such failure costs a whole re-run of the gate in the one
serial merge queue. The same shape stands in twelve crates under `packages/`: 258 sites match
`Duration::from_(secs|millis)\(`, `recv_timeout\(` or `timeout\(` in their tests (the Start
check counts them), most of them waits of 3 to 30 s for a server, a reply, a file or a child.

**What it costs.** Nothing when nothing is wrong: a wait ends when its condition holds, polled as
today. A real hang costs up to 600 s per wait before the test fails, against 3 to 30 s today, and
the failure names what it waited for.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
none served and none at risk: no promise, case, package source, contract or README changes; only
tests. A gate failure comes to mean a change broke something.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice and by this tree's own: wait for the condition, bounded only against a hang,
as Gomega's `Eventually`, Awaitility's `await().atMost(...).until(...)` and Kubernetes'
`wait.PollUntilContextTimeout` do, and as order 416 made the engine's tests do
(`engine/crates/shell/tests/wait_support/mod.rs`). Not taken: an environment variable that scales
the waits; retrying a failed test; fewer test threads in the gate; one shared test crate for the
packages (each package is a standalone crate with its own lockfile, and depends on no other
directory: `packages/agent-claude-code/README.md:7` says so of one, and none has a path
dependency); a paused clock where a real process is awaited.

**When it runs.** On `main` at `38a13b6b` or later. Through Conduit: one Codex worker turn, the
blind Codex verifier, one fix turn, the gate (DEC-046, DEC-071, DEC-033); no Claude reader, since
it changes tests alone (DEC-189). By ruling 89 each decision says what must hold; how is yours.
The coordinator's, open to the owner's strike: the bound, the helper's forms and place, the kept
list's classes, the split, the load run.

**Shared files.** Order 427, if it merges first, adds one test to
`packages/provider-local-process/tests/runtime.rs` and changes nothing else there: whichever
merges later rebases and keeps both. Any order adding a package test with a fixed wait uses the
helper after this one merges.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), or a file outside
Scope's list that must change. Stop and report, too, where a wait this order moves turns out to be
a test's subject (give the assertion that needs it to fire). Where this order's wording
contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, with every choice no decision governs.

## The decisions

Read first `engine/crates/shell/tests/wait_support/mod.rs` (order 416's helper, the model here),
then in `packages/provider-local-process/tests/runtime.rs` the items `WAIT`, `ready`, `starts`
and `gone`, and in each crate below its tests' support modules.

1. **What holds.** In the tests of the twelve crates of decision 4, every wait for something
   another thread, task or process does ends when that thing happens. Its bound is reached only
   by a hang, and there the test panics with `waited <N> s for <what>`, naming what it waited for.
   Each test checks all it checks today: no assertion, condition or test is removed, renamed,
   `#[ignore]`d, retried or made conditional; no bound is shortened; a check made inside a wait
   today stays inside it. A wait with no bound today stays unbounded and goes in the report with
   its file, line and class.
2. **The bound.** One, `HANG`, 600 s, as the engine's. No environment variable reads or scales it.
3. **One helper per crate**, `tests/wait_support/mod.rs`, byte-identical in every crate that uses
   it, with `#![allow(dead_code)]` as the engine's. It gives three forms, each taking words naming
   what it waits for and the bound: a polled wait for a condition (`until`, as the engine's, with
   its pause); an async wait for a future (`future`, through `tokio::time::timeout`); and a wait
   for a `std::process::Child` that kills it at the bound and adds its exit state (`child`). It
   needs only `std` and `tokio`'s `time` feature, which every crate's tests already use; no
   `Cargo.toml` or `Cargo.lock` changes. An async child's exit is awaited through `future`.
   Integration tests reach it by `mod wait_support;`; a support module that needs it declares it
   by `#[path = "../wait_support/mod.rs"]`, as 416's support modules do;
   `packages/runtime-provider-kit/src/gate/tests.rs` (a test module, declared by `mod tests;` at
   `src/gate.rs:359`) declares it inside itself by `#[path = "../../tests/wait_support/mod.rs"]`,
   so `src/gate.rs` does not change; where that path does not resolve, use the nearest form that
   compiles within `tests.rs` and name it. Three tests of it live in
   `packages/provider-local-process/tests/wait_support_tests.rs`, a new target:
   - `wait_names_what_it_waited_for`: a condition never true, a bound of zero; the panic's text
     names the words.
   - `wait_kills_a_child_at_its_bound`: a child that sleeps, a bound of zero; the panic names it
     and the child has exited after.
   - `wait_passes_progress_slower_than_a_fixed_bound`, the controlled case: another thread makes
     a condition true 2 s after it starts. Waited at a 1 s bound, standing for today's fixed
     bounds, it panics with `waited 1 s for` and the words; waited at `HANG`, the same delayed
     condition returns between 2 s and 10 s after its start. The async form shows the same with a
     future that completes after 2 s.
4. **The waits that change** go through the helper at `HANG`, crate by crate (today's bounds in
   brackets):
   - `provider-local-process`: `tests/runtime.rs`'s `WAIT` [8 s] in `call` (:129), `ready`,
     `starts`, `gone`, the client's start (:254) and close (:272), the waits at :474, :541 and
     :1189, `command.output()` (:634) and the wait at :1243; `tests/support/tls.rs`'s `WAIT`
     [5 s] (:34, :235).
   - `runtime-provider-kit`: `tests/support/mod.rs`'s `eventually` [3 s] and its task end (:500)
     [3 s]; `tests/runtime.rs`'s `tokio::time::timeout(Duration::from_secs(3), ...)` waits for a
     notification, a call's reply or a handle's end (all on a real clock: none of its tests is
     paused), but where one is a test's subject (a call that must be refused or answered before
     something else happens): keep that one and name it; `src/gate/tests.rs`'s `WAIT` [5 s].
   - `provider-ssh-runtime`: `tests/executor.rs`'s two 10 s waits; `tests/support/settle.rs`'s
     `settled` [5 s], keeping its comment's reason; in `tests/runtime.rs`, the real-clock wait of
     `stop_published_during_staging_refuses_start_and_drops_remote_material` (:700) [2 s]. Its
     2 s waits in `dropped_staging_cleans_immediately_on_a_live_master` (:570) and
     `session_end_sends_stop_without_waiting_for_the_kit` (:589) may be their tests' subject
     ("immediately", "without waiting"): read each, keep it where a longer bound would let the
     behaviour under test pass when it should fail, and say which and why.
   - `github`: `tests/mcp.rs`'s `WAIT` [5 s] and the starts at :122, :577 and :600;
     `tests/schema_drift.rs`'s `wait` [5 s].
   - `git`, `provider-file`, `provider-keychain` (`tests/common/mod.rs`, `tests/mcp.rs`, and
     `tests/keychain.rs`'s 30 s command), `provider-local-directory`, `provider-local-machine`:
     each server start [15 s], call [5 to 30 s] and stderr read [20 s].
   - `scenario-s2-linear` and `scenario-s2-linear-adapter`: each client start and call [10 s],
     child wait [5 s, 8 s], line read [10 s], HTTP client `.timeout(...)` to the test's own stub
     [5 s, 8 s] and server end [8 s]; `scenario-s4-effect`'s two polled loops [20 s].
5. **The waits that stay.** Name each in the report, with its class:
   - **A paused clock.** Every wait in a test that runs under `start_paused` or
     `tokio::time::pause` (`provider-ssh-runtime`'s `tests/drainer.rs` and the six paused tests
     of its `tests/runtime.rs`, at :514, :620, :753, :794, :839 and :1103, the waits at :867 and
     :879 among them; `runtime-provider-kit` has none today): its timers advance with the test,
     not the machine, and a long bound there could fire at once while a real process is awaited.
     Its `advance` calls stay.
   - **A value under test.** A deadline, grace, lifetime, interval or keep-alive a test passes to
     the code and checks (`max_lifetime`, `drain_interval`, `stop_timeout`, a `start(...)`
     deadline, `keepalive_*`, the `deadlines_compare_offsets_repeat_reads_and_judge_each_call`
     values, `scenario-s2-linear-adapter`'s deadline at :511 and its `started.elapsed() < 8 s`
     at :756); and the elapsed-time assertions of `provider-ssh-runtime/tests/drainer.rs`
     (:783, :826).
   - **An absence window**, which passes sooner under load and cannot fail by it: the 60 ms and
     80 ms reads that expect nothing (`runtime-provider-kit/src/gate/tests.rs` :298, :634,
     :1033); `scenario-s2-linear`'s 600 ms sleep (:588). Name each, and where one turns out to be a progress wait, move it and say so.
   - **A scripted hang**: the fixtures' long sleeps (`provider-local-process/tests/fixtures/run.rs`
     :14, :74).
   - **A file time**, not a wait: `provider-local-directory/tests/mcp.rs:118`.
6. **Not this order: the two Agent packages.** `agent-claude-code` and `agent-codex` (about 140
   sites in `tests/wrapper.rs` and `tests/fixtures/client.rs`, with many deadlines under test) are
   order 425b's, drafted after this one merges with the same helper. Change nothing in them.
7. **What runs first.** Before any change, the baseline: `provider-local-process`'s
   `--test runtime` under decision 8's load, once; report it, failing or not. Then write the
   helper and its three tests, and run them before migrating any wait.
8. **Under load.** Decision 3's controlled case tells the old waits from the new; the load run is
   supplementary evidence. After the change, each of `provider-local-process`,
   `runtime-provider-kit` and `github` once, built first, then run with the gate's four test
   threads while twice the machine's cores of busy loops run beside it, none of them cargo. Report
   cargo's exit status, the wall time, each `test result` line whole and each failure line.

## Start check

From the repository root:

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
p=packages
git merge-base --is-ancestor 38a13b6b HEAD; echo "base $?"  # base 0
git status --short | wc -l | tr -d ' '  # 0
k $p/provider-local-process/tests/runtime.rs 'const WAIT: Duration = Duration::from_secs(8);' '.expect("test run did not start")' 'async fn ready(root: &Path, id: &str) -> Vec<i32> {'  # 1 1 1
k $p/provider-local-process/tests/support/tls.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 1
k $p/runtime-provider-kit/tests/support/mod.rs 'pub async fn eventually(mut condition: impl FnMut() -> bool) {'  # 1
k $p/provider-ssh-runtime/tests/support/settle.rs 'let until = Instant::now() + Duration::from_secs(5);'  # 1
k $p/github/tests/mcp.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 1
k $p/runtime-provider-kit/src/gate/tests.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 1
grep -rhoE 'Duration::from_(secs|millis)\(|recv_timeout\(|[^_a-z]timeout\(' $p/{git,github,provider-file,provider-keychain,provider-local-directory,provider-local-machine,provider-local-process,provider-ssh-runtime,runtime-provider-kit,scenario-s2-linear-adapter,scenario-s2-linear,scenario-s4-effect}/tests $p/runtime-provider-kit/src/gate/tests.rs | wc -l | tr -d ' '  # 258
find $p -path '*/tests/wait_support' | wc -l | tr -d ' '  # 0
grep -rl 'fn wait_names_what_it_waited_for' $p | wc -l | tr -d ' '  # 0
command -v cargo rustc | wc -l | tr -d ' '  # 2
```

Where a line prints otherwise, stop, change nothing and report it. A line other than `258` for the
count means waits were added or removed since this order was written: list the new ones by
decision 4's or 5's class before going on.

## Scope

Change only, in the twelve crates `git`, `github`, `provider-file`, `provider-keychain`,
`provider-local-directory`, `provider-local-machine`, `provider-local-process`,
`provider-ssh-runtime`, `runtime-provider-kit`, `scenario-s2-linear-adapter`, `scenario-s2-linear`
and `scenario-s4-effect` under `packages/`: files under `tests/`, the new
`tests/wait_support/mod.rs` among them, and the new
`packages/provider-local-process/tests/wait_support_tests.rs`; and
`packages/runtime-provider-kit/src/gate/tests.rs`.
Change nothing else: no package source outside a test module, no `Cargo.toml` or `Cargo.lock`, no
README, `contracts.yaml` or `conduit.yaml`, no archive, nothing in `agent-claude-code`,
`agent-codex` or `scenario-s2-linear-restrictions`, not `engine/`, `spec/`, `conformance/`,
`docs/` or `tools/`. No promise changes, so no fragment under `spec/changes/` and none under
`conformance/expected-failures/`.

**Where it splits.** If one turn cannot finish it, 425 keeps the helper, its three tests, the
baseline and `provider-local-process`, `runtime-provider-kit` and `provider-ssh-runtime`; 425a,
after 425 merges, takes the other nine crates with the same helper.

## Done when

The first group prints otherwise today and passes after; the second, guards, passes today and
after. Run the load runs once, last.

```sh
c() { d=$1; shift; (cd packages/$d && CARGO_NET_OFFLINE=true cargo test --offline --release "$@" 2>&1 | grep -c '^test result: ok\.'); }
c provider-local-process --test wait_support_tests  # 1; 0 today (no such target)
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
p=packages
k $p/provider-local-process/tests/runtime.rs 'const WAIT: Duration = Duration::from_secs(8);'  # 0; 1 today
k $p/provider-local-process/tests/support/tls.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 0; 1 today
k $p/github/tests/mcp.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 0; 1 today
k $p/runtime-provider-kit/src/gate/tests.rs 'const WAIT: Duration = Duration::from_secs(5);'  # 0; 1 today
ls $p/*/tests/wait_support/mod.rs | xargs -n1 cmp $p/provider-local-process/tests/wait_support/mod.rs | wc -l | tr -d ' '  # 0: every copy the same
ls $p/*/tests/wait_support/mod.rs | wc -l | tr -d ' '  # the number of crates that use it, 12 unless you name one that needed none
```

```sh
export PYTHONDONTWRITEBYTECODE=1
for d in git github provider-file provider-keychain provider-local-directory provider-local-machine provider-local-process provider-ssh-runtime runtime-provider-kit scenario-s2-linear-adapter scenario-s2-linear scenario-s4-effect; do
  (cd packages/$d && cargo fmt -- --check && CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1)
  (cd packages/$d && CARGO_NET_OFFLINE=true cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked' | sort | uniq -c | tail -3)
done  # for each: clippy's Finished line, then only "test result: ok." lines
git diff --stat -- 'packages/*/Cargo.toml' 'packages/*/Cargo.lock' | wc -l | tr -d ' '  # 0
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^packages/(git|github|provider-file|provider-keychain|provider-local-directory|provider-local-machine|provider-local-process|provider-ssh-runtime|runtime-provider-kit|scenario-s2-linear-adapter|scenario-s2-linear|scenario-s4-effect)/tests/' | grep -vxF packages/runtime-provider-kit/src/gate/tests.rs | wc -l | tr -d ' '  # 0
```

The load run, last: build, then the load function, defined and run in one shell. The same function
gives decision 7's baseline before any change: `load provider-local-process --test runtime`. Its
loops start from `sh`, not as the calling zsh's own background jobs, which zsh would run at a lower
priority (`BG_NICE`); it kills them by the pids it recorded, never by a pattern.

```sh
load() {  # load <crate> <cargo test arguments...>
  p=$1; shift; d=$(mktemp -d); c=$(( $(sysctl -n hw.ncpu) * 2 ))
  (cd packages/$p && CARGO_NET_OFFLINE=true cargo test --offline --release --no-run "$@" 2>&1 | tail -1)
  sh -c 'i=0; while [ "$i" -lt "$1" ]; do (while :; do :; done) & echo $!; i=$((i+1)); done' sh "$c" >"$d/pids"
  b=$(date +%s)
  (cd packages/$p && CARGO_NET_OFFLINE=true RUST_TEST_THREADS=4 cargo test --offline --release "$@" >"$d/log" 2>&1); r=$?
  e=$(( $(date +%s) - b ))
  kill $(cat "$d/pids") 2>/dev/null; sleep 1
  echo "$p: status $r; $e s; ok $(grep -c '^test result: ok\.' "$d/log"); loops left $(for q in $(cat "$d/pids"); do kill -0 "$q" 2>/dev/null && echo "$q"; done | wc -l | tr -d ' ')"
  grep '^test result:' "$d/log"
  grep -E '^test .* FAILED$|panicked at|waited [0-9]+ s for|^error' "$d/log" | head -40
  rm -rf "$d"
}
for p in provider-local-process runtime-provider-kit github; do load $p; done  # each: status 0, loops left 0, only "test result: ok." lines
```

Your report gives, per decision, what changed and where; each wait you moved to the helper, by
file and line, and the bound it had; each wait you kept, by file, line and decision 5's class; each
unbounded wait left unbounded; the baseline's and each load run's lines; your own choices; and
every check's last line. Stage nothing.

## What follows

- **425b, the Agent packages.** `agent-claude-code` and `agent-codex` take the same helper, with
  their many deadlines under test kept by name. A gate run of 2026-11-23 (order 282) ended both
  rows at the gate's 90 minutes on an idle machine: an unbounded wait there is a hang to find,
  which the helper's bound would name.
- **The providers' own deadlines** that a loaded machine can overrun are not tests: the
  local-process provider's three-second stop confirmation is order 427's.
- The coordinator reads the next five gate runs that test a package for a failure naming
  `waited`: each is a hang to find, not a load.

## Record

Run on 2026-11-30 and 2026-12-01 through Conduit itself, in Pacific time, on `main` at
`38a13b6b`. Order 427 has not merged, so `provider-local-process/tests/runtime.rs` holds no test
of it.

**Worker-4's turn**, a Codex worker in a new conversation, 23:57 to 00:29, finished all twelve
crates without the split: the helper `tests/wait_support/mod.rs`, byte-identical in the twelve,
its three tests in `provider-local-process/tests/wait_support_tests.rs`, and the waits of
decision 4 moved to `HANG`. The Start check printed as expected, but for the status count (1, the
order's own file). The baseline, `provider-local-process --test runtime` under load before any
change, passed (status 0, 23 s, 18 passed). The final load runs passed: `provider-local-process`
status 0 in 69 s, `runtime-provider-kit` status 0 in 8 s, `github` status 0 in 9 s, every
`test result` line ok, no failure line, no loop left. Its own choices: `future` for the existing
asynchronous polling loops, keeping their pauses and checks, and `until` for the real-clock flock
wait; `eventually` takes words naming its condition; the keychain test's safety latch kept by an
unwind guard around the settings query; whole HTTP response and body operations wrapped, so the
helper's bound, not a competing client timeout, names a hang; the paused-clock exception read as
covering virtual-clock waits, with `provider-ssh-runtime`'s `settled` still moved, on the real
clock, as decision 4 lists it; the load function's `rm -rf` cleanup refused by its command runner,
so the runs were made without it and their temporary logs kept. It also moved, as progress waits,
two fixed sleeps in `provider-ssh-runtime/tests/runtime.rs` that decision 4 does not list; the
fix turn restored them.

**Two blind reads**, both at 00:32. The Codex verifier, `root-verifier-4.turn.v1`, asked for three
musts and one should: in `runtime-provider-kit/tests/runtime.rs`, the cancellation test, the
channel-end and gate-end waits and the configured-lifetime test, moved to `HANG`, could pass by
the harness's own 30 s `max_lifetime` cleanup, which their 3 s bounds had excluded; and the
`duplicate_mod` allowances sat on whole test crates. The Claude reader, `root-reader-a.turn.v1`,
read it at the coordinator's word though the order names no Claude reader (DEC-189). It asked for
one must, the two `provider-ssh-runtime` sleeps: they wait out the backend's own reconnect
backoff, and polling every 10 ms weakened what the tests check; three shoulds (a 3 s reply wait at
`runtime-provider-kit/tests/runtime.rs:114` left unnamed; words generated from test names,
generic or repeated within a test, where `future` panics inside the helper; `starts` lost its
explicit message) and one nit (the kept 2 s waits and the stubs' `barrier/wait` timeouts not
named).

**The fix turn**, worker-4, 00:42 to 01:01, answered all nine in 18 files under `tests/`. The
coordinator's rulings: a wait whose test's subject is that something happens before the
harness's 30 s lifetime cleanup could do it stays at its old 3 s bound, named; every other moved
wait in `runtime-provider-kit` is read by the same test; the two sleeps and their single calls are
restored as on the base, kept as "a value under test"; no regression test is owed for a test's
own bound. It kept at 3 s, as "the test's subject", the waits found (`tests/runtime.rs` :527, :543, :558
and the cancellation block at :1654) and, by its audit, thirteen more (`tests/runtime.rs` :275,
:587, :674, :804, :811, :901, :922, :1328, :1494, :1527, :1540, :1702 and
`tests/support/mod.rs:503`), and moved :114 to `HANG`. Its choices: `eventually` takes an explicit
bound, so each kept caller names its 3 s; `starts` panics at `HANG` naming the count it waits for,
where it returned a short count before, with its doc comment saying so; the helper itself
unchanged. Running `github`'s suite it met a race in its stand-in's log, a reader seeing a
partly written JSON line, and fixed it in `github/tests/fixtures/stand_in.rs` by writing each
line whole, the parser's assertion kept. The load runs were not repeated.

**The first confined re-read**, the Codex verifier in a fresh conversation, 01:02 to 01:06, found
the four musts fixed, the two sleeps identical to the base's, `:114` rightly moved, the stand-in
change in scope and weakening nothing, and the twelve helpers identical. It left one must: two
notification waits, in `stop_v1_during_own_drain_cancels_waiting_start` and
`another_calls_drain_before_operation_lock_does_not_cancel_start`, which the unrelated 30 s
interval drain could fire at `HANG`.

**The coordinator's fix under ruling 87**: those two waits, and the same-shaped wait of
`stop_overtakes_run_paused_in_initial_ledger_read` that the re-read did not name, back to the
base's `tokio::time::timeout(Duration::from_secs(3), ...)`, each with an expect and a comment
naming its subject. The three tests, `cargo fmt` and `cargo clippy` pass.

**The second confined re-read**, the Codex verifier in a fresh conversation, 01:08 to 01:09,
passed with no finding: the three waits restore the base's bound around the base's future, and
no moved notification wait in the crate is left that the interval drain can fire.

**Open to the owner's strike**: the order's own choices (the bound, the helper's forms and place,
the kept list's classes, the split, the load run); the coordinator's rulings above, and with
them the cost that about twenty `runtime-provider-kit` waits stay at 3 s, as their tests'
subjects, and can still fail on a loaded machine; the third restored wait; the reader's read
against the order's "no Claude reader"; and each own choice of the worker's named above.

**Leftover shoulds and nits**: none; every finding was taken. The load runs stand from the
build, before the fix turn.

The gate's run on the squash is the coordinator's, at the merge.
