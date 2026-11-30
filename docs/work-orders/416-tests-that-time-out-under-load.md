# Work order 416: the engine's tests wait for what they wait for, not for a fixed time

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. The
shell's tests start cargo themselves (ten `Command::new("cargo")` in `tests/`), which `--offline`
does not reach: give every cargo command `CARGO_NET_OFFLINE=true` in its environment, as the
commands below do, so each cargo a test starts inherits it. Run one cargo command at a time, and
not `tools/gate.py` or the whole engine suite. Never print a whole large file, case, diff or log:
use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or
`export -p`, never print an environment variable's value, and never read or print a key, a token
or any credential, even one a test made. Run no `conduit` outside a test, no `codex` or `claude`,
and sign in nowhere: every implementation a test meets is scripted. Do not set
`CONDUIT_TEST_NPM`. Open, copy or read no store but one a test makes in a temporary directory:
never the dogfood's. Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write
is public: no absolute local path, user, machine or account name, or private repository name. The
shell is zsh, which does not split an unquoted variable: the commands below pass cargo's arguments
one by one through `"$@"`; keep them so.

## What and why

**Whose order.** No decision names it. The coordinator's, from two failed gate runs on
2026-11-24, open to the owner's strike (DEC-029; HOW-WE-WORK rule 6).

**Today.** The merge gate runs the engine's tests on the Mac while four or five Agents build and
test beside it ([DEC-203](../decisions/log.md#dec-203-2026-11-24-a-fifth-pair-on-the-mac-this-week-on-the-business-seat)).
A test that gives another thread or process a fixed time fails when the machine is slow, though
nothing is wrong. On 2026-11-24 two gate runs failed this way, by the coordinator's account (the
records are kept privately): one in the shell's agents tests, and `apply_case_09_t7_restore_unflagged`
with `management.replace.v1: request timed out`, which is the 30 s `WAIT` of `Engine::call` in
`engine/crates/shell/tests/plan_apply_support/mod.rs`. Each costs a whole re-run of the gate, 30 to
55 minutes in the one serial merge queue. The agents test's own waits are 600 s; what it waits on
through `conduit call` is the store's `Config::default()` (`initialize_timeout` 30 s,
`call_timeout` 120 s). The core, the loader and the conformance crate hold no such wait; the
model checker's `FULL.time` is a search budget that reports truncation, not a wait.

**What it costs.** Nothing when nothing is wrong: a wait ends when its condition holds, polled as
today. A real hang costs up to 600 s per wait before the run fails, against 5 to 45 s today.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): none
served and none at risk: no promise, case, package or engine source but tests changes. A gate FAIL
comes to mean a change broke something, so each merged order's run tests that order.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice: wait for the condition, bounded only against a hang, as Gomega's
`Eventually`, Awaitility's `await().atMost(...).until(...)` and Kubernetes'
`wait.PollUntilContextTimeout` do, and as this tree's `until` in `tests/runner.rs` already does
("This bounds a hang, not the speed of startup, cancellation or cleanup."). Not taken:

- an environment variable that scales the waits: one more setting the gate must carry and a
  worker can forget;
- retrying a failed test (`cargo nextest --retries`): hides a real race and costs the queue time;
- fewer test threads in the gate, or the gate alone on the Mac: the load is the Agents', outside
  the gate's control, and each run would be slower;
- a paused clock (`tokio::time::pause`) everywhere: it serves only in-process async waits, not
  child processes; `session_tests.rs` keeps it where it serves.

**When it runs.** On `main`. Through Conduit: one Codex worker turn, the blind Codex verifier, one
fix turn, the gate (DEC-046, DEC-071, DEC-033); no Claude reader, since it changes tests alone
(DEC-189). By ruling 89, each decision says what must hold; how is yours. The coordinator's, open
to the owner's strike (DEC-029): the two bounds, the message's words, the helper's forms and
place, the fixtures whose configured timeouts rise, the per-wait split of decision 5, the kept
list, the delayed-progress case, the load and the split.

**Shared files.** Any engine order that adds a test with a fixed wait: whichever merges later
rebases and uses the helper.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), or a file outside
Scope's list that must change. Stop and report, too, where a wait in decision 4 turns out to be a
test's subject (give the assertion that needs it to fire). Where this order's wording contradicts
a promise it does not change, the promise governs: apply it and list it under `own_choices`, with
every choice no decision governs.

## The decisions

Read first, in `engine/crates/shell/`: `tests/runner.rs` from `until` to `call_count`, and its
`scripted_server` modes; `tests/plan_apply_support/mod.rs`'s `Engine`; `tests/s2.rs` from `WAIT`
to `http`; and each site decisions 4 and 5 name.

1. **What holds.** Every wait in the shell's tests for something another thread, task or process
   does ends when that thing happens. Its bound is reached only by a hang, and there the test
   panics naming what it waited for. Each test checks all it checks today: no assertion, condition
   or test is removed, renamed, `#[ignore]`d, retried or made conditional; no bound is shortened; a
   check inside a wait today (`serve exited before readiness`, `stub exited before readiness`,
   `serve exited during setup`) stays inside it. A wait with no bound today gains the helper's
   bound only where decision 4 names it; any other you find stays as it is and goes in the report
   with its file, line and class.
2. **The bounds.** Two, named once in the helper: `HANG`, 600 s, the bound of `runner.rs`'s
   `until` and most 600 s waits today; and `BUILD_HANG`, 1,800 s, for an offline cargo build of a
   package and the S2 scenario lock, which waits for other scenarios to finish. No environment
   variable reads or scales them.
3. **One helper**, in `engine/crates/shell/tests/wait_support/mod.rs`. The integration tests reach
   it by `mod wait_support;`; a support module that uses it (`plan_apply_support`,
   `runtime_support`, `run_v2`) declares it inside itself by `#[path = "../wait_support/mod.rs"]`,
   so the test files that include that module do not change; the lib's test modules reach it by
   one `#[cfg(test)] #[path = "../tests/wait_support/mod.rs"] mod wait_support;` in `src/lib.rs`.
   It gives a polled wait for a condition, an async wait for a future, and a wait for a child
   process to exit that kills the child at the bound. Each takes words naming what it waits for
   and, at its bound, panics with `waited <N> s for <what>`, for a child adding its exit state. The
   local helpers (`until`, `until_for`, `deadline`, `wait`, `wait_for`, `ready`, `wait_changes`,
   `line`) call it or give way to it. Three tests of it live in `src/tests.rs`, run once:
   - `wait_names_what_it_waited_for`: a condition never true, a bound of zero; the panic's text
     names the words.
   - `wait_kills_a_child_at_its_bound`: a child that sleeps, a bound of zero; the panic names it
     and the child has exited after.
   - `wait_passes_progress_slower_than_a_fixed_bound`, the controlled case: another thread makes
     a condition true 2 s after it starts. Waited at a 1 s bound, standing for today's fixed
     bounds, it panics with `waited 1 s for` and the words; waited at `HANG`, the same delayed
     condition returns between 2 s and 10 s after its start. A wait at `HANG` whose own check
     fails inside it (as `stub exited before readiness` does) panics with that check's words, not
     the bound's, within 1 s.
4. **The waits that change** go through the helper at `HANG` (at `BUILD_HANG` where marked):

   | Where | What it waits for | Today |
   | --- | --- | --- |
   | `plan_apply_support/mod.rs` `Engine::start`, `call`, `close` | server ready; root MCP initialization; each tool call's reply; server task end | 30 s |
   | `agents.rs` `run_agents`; `cli` | engine port; each `conduit call` child (no bound today) | 600 s; none |
   | `s2.rs` build, `until`, `http`, stub, `cli`, serve start and stop, Agent connect, `tools/list`, call; `SCENARIO` lock; `s2_filter_current_read`'s wait for the clock to pass the filter's deadline (:1254) | build (BUILD); progress; each HTTP request; stub ready; each `conduit` child; port; exit; replies; lock (BUILD); the clock | 480 s; 20 s; 900 s; 30 s |
   | `github.rs` build, `cli`, serve start and stop, stand-in exit | build (BUILD); each `conduit` child; port; exits | 480 s; 5 s (30 s `submit`); 20 s |
   | `http_bridge.rs` `line`; the bounded waits of ten tests (:85, :102, :133, :196, :228, :256, :306, :367, :398, :448, :581, the last in `bridge_session_404_exits_while_stdin_stays_open`); the unbounded child waits at :246, :436, :481, :558 | a bridge's line; a bridge child's exit | 5, 10, 15 s; none |
   | `local_process.rs` `until`; `local_process_gate_admits_only_the_engine` | progress; the gate's two refused requests | 45 s; 5 s |
   | `provider_calls.rs` `deadline` | progress | 45 s |
   | `runtime_support/mod.rs` `wait`; `secrets.rs` `until` | progress | 15 s |
   | `sections.rs`, `working_copy.rs` `serve`, `cli.rs` (3), `serve.rs` (`changed`, group end, ready lines, server exits) | port, ready line, group end, exit | 30 s; 60 s; 600 s; `serve_prints_one_ready_line_once_it_answers` 10 s |
   | `install_closure.rs` `Lab::new`; `install_serializes_manifest_replacement` | ready line; both installs reaching the lock; both results | 90 s; 30 s |
   | `context.rs` `start` | ready line | 90 s |
   | `runner.rs` `until`, `until_for` (180 s in `serve_signal_during_setup_ends_run_and_starts_no_later_part`), that test's own startup loop (:815-829, outside `until`), `sign_in_relays_url_from_rmcp_stdio_provider` | conditions; server exit; the first setup run's pid; engine bound | 600 s; 180 s; 600 s; 10 s |
   | `src/server_tests.rs` `ready`, `wait_changes`, task ends in five tests, the 600 s waits; `sign_in_wait_end_is_submitted_at_expiry`'s wait for its task (:43); `relayed_sign_in_starts_the_expiry_timer`'s wait for the expiry in the trace (:1373) | port; changes; server task end; the expiry's task; the trace | 600 s; 60 s; 10 s; 4 s |
   | `src/https_tests.rs` `start`, `finish`; `src/tests.rs` `crash_test`; `src/runner.rs` tests' `wait_for`, `exec_output` | port; task end; child; fixture; exec child | 30 s; 600 s; 20 s; 5 s |

   Beside them, the stores the tests open are given longer waits for work a test expects to
   succeed: `initialize_timeout` and `call_timeout` at `HANG` in `Engine::start`'s store, in
   `agents.rs`'s `setup_s1`, in `local_process.rs`'s `open` (10 s today), and in
   `provider_calls.rs`'s and `run_v2/mod.rs`'s fixtures (5 s today), but in a test whose assertion
   needs one of them to fire, which keeps its value: name each.
5. **The waits that stay.** Each test below keeps the values that are its subject, named here;
   every other wait in it for progress goes through the helper at `HANG` (those in decision 4's
   table are named there). Where a value moved to `HANG` turns out to be what an assertion needs
   to fire, keep it and name it.
   - `runner.rs`: `shutdown_reports_a_run_that_traps_term_stopped_after_kill` (2 s grace, at least
     the grace; its `stop_grace` values), `shutdown_reports_a_run_that_exits_on_term_before_the_grace`
     (under 60 s; its `stop_grace` values), `shutdown_submits_nothing_for_a_group_not_seen_absent`
     (1 s grace), the two `dispatch_deadline_` tests (1 s call); `scripted_server`'s 3,600 s sleep
     is the hang it scripts.
   - `runner.rs` `deadlines_exit_repair_write_and_cancel`, by mode: `initialize_timeout` 1 s in
     `no-initialize` alone, whose failed setup needs it, and `HANG` in the six others, whose setups
     succeed; `call_timeout` 400 ms in `hang` alone, whose held call ends only by it, and `HANG` in
     `exit`, `repair`, `repair-list-error`, `error-write` (each ends its call by exit or error) and
     in `cancel` (30 s today; its call ends by the cancel).
   - `provider_calls.rs`:
     `runtime_provider_cancel_during_bridge_initialize_ends_group_without_stopping_provider_run`
     (10 s for the cancelled group, under its 30 s initialize).
   - `s2.rs`: `s2_dependent_call_after_close` (`AWARE_REQUEST_DEADLINE`, the package's 2 s, and
     the barrier's `timeout_ms`, kept below the wait as today); `s2_filter_current_read` (the
     filter's 25 s deadline; its 30 s wait for the clock is decision 4's).
   - `http_bridge.rs`: `bridge_get_events_reconnect_with_a_bound_and_posts_complete_concurrently`
     (at least 950 ms between GETs; its `line`s, `wait` and child wait are decision 4's).
   - `src/server_tests.rs`: `sign_in_wait_end_is_submitted_at_expiry` (the 300 ms expiry at :41
     and `>= 250 ms` at :47); `relayed_sign_in_starts_the_expiry_timer` (the 300 ms
     `sign_in_wait_limit` at :1354); `authentication_waiting_for_commit_does_not_block_async_worker`
     whole (its 2 s bound at :2732, the 100 ms it measures, and the holder's 4 s, which ends in a
     release, not a failure); `retired_agent_consumer_stream_ends_and_other_consumer_remains`
     (150 s, below the idle limits); `s1_http_consumers_authority_records_and_private_t7_changes`'s
     30 s ping period; `src/server/session_tests.rs`, on a paused clock.
   - absence checks, which pass sooner under load and cannot fail by it: `server_tests.rs`'s two
     100 ms (:815, :881, in `s1_http_consumers_authority_records_and_private_t7_changes`),
     `install_closure.rs`'s 1 s `early` (in `install_serializes_manifest_replacement`), and
     `serve.rs`'s 300 ms (in `real_npm_serve_s1_tokens_access_t7_and_shutdown`, which returns
     early unless `CONDUIT_TEST_NPM` is set: unchanged and not run here).
   - the stop graces (`secrets.rs` 100 ms, `local_process.rs` 500 ms), which end in a kill, not a
     failure; `context.rs`'s 2 s options, values the test checks; `working_copy.rs`'s `Drop`.
   - outside the shell, unchanged: `a_large_file_is_read_in_time_proportional_to_its_size`
     (loader), a time bound; `commit_latency_on_s1`, `#[ignore]`d, a measure, not run here.
6. **What runs first.** Before the load run, by name: the three helper tests; the two tests that
   failed; each test of decision 5 that keeps a value and runs without `--ignored` or
   `CONDUIT_TEST_NPM`, the absence checks' two tests and the loader's among them. Done when gives
   them. `commit_latency_on_s1` and `real_npm_serve_s1_tokens_access_t7_and_shutdown` are not run.
7. **Under load.** Decision 3's controlled case is the check that tells the old waits from the new;
   the load run is supplementary evidence. The whole shell suite once, built first, then run with
   the gate's four test threads while twice the machine's cores of busy loops run beside it, none
   of them cargo: the scheduling delay four or five building Agents give. Report cargo's exit
   status, the wall time, the count of targets run against the 29 expected (the lib, two bins, 25
   integration tests, the doc-tests), each `test result` line whole, and each failure line. Before
   changing anything, run the `apply` and `agents` targets once under the same load (2 targets)
   and report the same: a baseline, failing or not.

## Start check

From the repository root:

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
t=engine/crates/shell/tests
git merge-base --is-ancestor 1431aeb9 HEAD; echo "base $?"  # base 0
git status --short | wc -l | tr -d ' '  # 0
k $t/plan_apply_support/mod.rs 'const WAIT: Duration = Duration::from_secs(30);' '{tool}: request timed out'  # 1 1
k $t/runner.rs 'fn until_for(timeout: Duration' 'This bounds a hang, not the speed of startup' 'startup.elapsed() < Duration::from_secs(600)'  # 1 1 1
k $t/s2.rs 'const WAIT: Duration = Duration::from_secs(20);' 'const AWARE_REQUEST_DEADLINE: Duration = Duration::from_secs(2);' 'Duration::from_secs(480)' 'Duration::from_secs(900)'  # 1 1 1 1
k $t/github.rs 'const WAIT: Duration = Duration::from_secs(5);' 'Duration::from_secs(480)'  # 1 1
k $t/local_process.rs 'const WAIT: Duration = Duration::from_secs(45);'  # 1
k $t/provider_calls.rs 'Duration::from_secs(45)' 'call_timeout: Duration::from_secs(5),'  # 1 1
k $t/http_bridge.rs 'tokio::time::timeout(Duration::from_secs(' 'child.wait().await.unwrap()'  # 12 4
grep -rhoE 'Duration::from_(secs|millis)\(|recv_timeout\(|[^_a-z]timeout\(' $t engine/crates/shell/src/server_tests.rs engine/crates/shell/src/https_tests.rs engine/crates/shell/src/tests.rs | wc -l | tr -d ' '  # 214
grep -rlF 'Command::new("cargo")' $t | wc -l | tr -d ' '; grep -rhF 'Command::new("cargo")' $t | wc -l | tr -d ' '  # 8, then 10
ls $t/*.rs engine/crates/shell/src/bin/*.rs | wc -l | tr -d ' '  # 26
grep -rl 'fn wait_names_what_it_waited_for' engine/crates/shell | wc -l | tr -d ' '; test -e $t/wait_support; echo "helper $?"  # 0, then helper 1
command -v cargo rustc | wc -l | tr -d ' '  # 2
```

Where a line prints otherwise, stop, change nothing and report it. A line other than `214` for the
duration count means waits were added or removed since this order was written: list the new ones
by decision 4's or 5's class before going on. A line other than `26` changes the 29 targets
decision 7 expects: give the new count.

## Scope

Change only these files, under `engine/crates/shell/`: the new `tests/wait_support/mod.rs`;
`tests/plan_apply_support/mod.rs`, `tests/runtime_support/mod.rs`, `tests/run_v2/mod.rs`,
`tests/agents.rs`, `tests/s2.rs`, `tests/github.rs`, `tests/http_bridge.rs`,
`tests/local_process.rs`, `tests/provider_calls.rs`, `tests/secrets.rs`, `tests/sections.rs`,
`tests/working_copy.rs`, `tests/cli.rs`, `tests/serve.rs`, `tests/install_closure.rs`,
`tests/context.rs`, `tests/runner.rs`; `src/server_tests.rs`, `src/https_tests.rs`,
`src/tests.rs`; the `#[cfg(test)]` items of `src/runner.rs`; and the one `mod` line in
`src/lib.rs`. Change nothing else: not `src/http_bridge.rs`, whose tests read in-memory bodies
and hold no wait; no shell source outside a test module; not `core`, `loader`, `model-check`,
`conformance`, `packages/`, `spec/`, `docs/`, `tools/`, `engine/CONFORMANCE.md`,
`engine/STANDING.md`, a `Cargo.toml` or `Cargo.lock`. No promise changes, so `spec/CHANGES.md`
gains no line.

**Where it splits.** If one turn cannot finish it, 416 keeps the helper, its three tests and
`tests/`, where both failures were; 416b, after 416 merges, takes the `src/` test modules with the
same helper. Each runs decision 7's load run.

## Done when

The first group prints otherwise today and passes after; the second, guards, passes today and
after. Run the load run once, last.

```sh
s() { n=$1; shift; (cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release "$@" 2>&1 | grep -c "^test result: ok\. $n passed"); }
for t in wait_names_what_it_waited_for wait_kills_a_child_at_its_bound wait_passes_progress_slower_than_a_fixed_bound; do s 1 -p conduit-shell --lib "$t"; done  # 1 three times; 0 today
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
t=engine/crates/shell/tests
k $t/plan_apply_support/mod.rs 'const WAIT: Duration = Duration::from_secs(30);'  # 0; 1 today
k $t/s2.rs 'const WAIT: Duration = Duration::from_secs(20);' 'Duration::from_secs(480)' 'Duration::from_secs(900)'  # 0 0 0; 1 1 1 today
k $t/github.rs 'const WAIT: Duration = Duration::from_secs(5);' 'Duration::from_secs(480)'  # 0 0; 1 1 today
k $t/local_process.rs 'const WAIT: Duration = Duration::from_secs(45);'  # 0; 1 today
k $t/provider_calls.rs 'Duration::from_secs(45)' 'call_timeout: Duration::from_secs(5),'  # 0 0; 1 1 today
k $t/http_bridge.rs 'tokio::time::timeout(Duration::from_secs(' 'child.wait().await.unwrap()'  # 0 0; 12 4 today
k $t/runner.rs 'startup.elapsed() < Duration::from_secs(600)'  # 0; 1 today
```

```sh
export PYTHONDONTWRITEBYTECODE=1
s() { n=$1; shift; (cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release "$@" 2>&1 | grep -c "^test result: ok\. $n passed"); }
s 1 -p conduit-shell --test apply apply_case_09_t7_restore_unflagged  # 1
s 1 -p conduit-shell --test agents live_s1_scripted_agents_call_engine_with_distinct_run_identities  # 1
s 3 -p conduit-shell --test runner shutdown_  # 1
s 2 -p conduit-shell --test runner dispatch_deadline_  # 1
s 1 -p conduit-shell --test runner deadlines_exit_repair_write_and_cancel  # 1
s 1 -p conduit-shell --test provider_calls runtime_provider_cancel_during_bridge_initialize  # 1
s 1 -p conduit-shell --test http_bridge bridge_get_events_reconnect_with_a_bound  # 1
s 1 -p conduit-shell --test s2 s2_dependent_call_after_close  # 1
s 1 -p conduit-shell --test s2 s2_filter_current_read  # 1
s 1 -p conduit-shell --test install_closure install_serializes_manifest_replacement  # 1
s 1 -p conduit-loader --test reading a_large_file_is_read_in_time_proportional_to_its_size  # 1
for t in sign_in_wait_end_is_submitted_at_expiry relayed_sign_in_starts_the_expiry_timer authentication_waiting_for_commit_does_not_block_async_worker retired_agent_consumer_stream_ends_and_other_consumer_remains s1_http_consumers_authority_records_and_private_t7_changes session_keep_alive_outlasts_call_deadline running_call_outlives_rmcp_default_idle_limit; do s 1 -p conduit-shell --lib "$t"; done  # 1 seven times
grep -c 'AWARE_REQUEST_DEADLINE: Duration = Duration::from_secs(2);' engine/crates/shell/tests/s2.rs  # 1
(cd engine && cargo fmt --all -- --check)
(cd engine && CARGO_NET_OFFLINE=true cargo clippy --offline -p conduit-shell --all-targets -- -D warnings)
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
for t in check_docs check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, twice
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | sed 's|^engine/crates/shell/||' | grep -vxE 'tests/(wait_support|plan_apply_support|runtime_support|run_v2)/mod\.rs|tests/(agents|s2|github|http_bridge|local_process|provider_calls|secrets|sections|working_copy|cli|serve|install_closure|context|runner)\.rs|src/(server_tests|https_tests|tests|runner|lib)\.rs' | wc -l | tr -d ' '  # 0
git diff -U0 engine/crates/shell/src/lib.rs | grep -E '^[-+]' | grep -vE '^(\+\+\+|---) ' | paste -sd' ' -  # +#[cfg(test)] +#[path = "../tests/wait_support/mod.rs"] +mod wait_support;
```

The load run, last: build, then the load function, defined and run in one shell. The same function
gives the baseline before any change: `load 2 --test apply --test agents`. Its loops start from
`sh`, not as the calling zsh's own background jobs, which zsh would run at a lower priority
(`BG_NICE`); it kills them by the pids it recorded, never by a pattern.

```sh
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --no-run 2>&1 | tail -1)  # Finished
load() {  # load <expected targets> <cargo test arguments...>
  n=$1; shift; d=$(mktemp -d); c=$(( $(sysctl -n hw.ncpu) * 2 ))
  sh -c 'i=0; while [ "$i" -lt "$1" ]; do (while :; do :; done) & echo $!; i=$((i+1)); done' sh "$c" >"$d/pids"
  b=$(date +%s)
  (cd engine && CARGO_NET_OFFLINE=true RUST_TEST_THREADS=4 cargo test --offline --release -p conduit-shell "$@" >"$d/log" 2>&1); r=$?
  e=$(( $(date +%s) - b ))
  kill $(cat "$d/pids") 2>/dev/null; sleep 1
  echo "status $r; $e s; targets $(grep -cE '^ +(Running|Doc-tests) ' "$d/log") of $n; ok $(grep -c '^test result: ok\.' "$d/log"); loops left $(for p in $(cat "$d/pids"); do kill -0 "$p" 2>/dev/null && echo "$p"; done | wc -l | tr -d ' ')"
  grep '^test result:' "$d/log"
  grep -E '^test .* FAILED$|panicked at|waited [0-9]+ s for|^error' "$d/log" | head -40
  rm -rf "$d"
}
load 29  # status 0; <wall> s; targets 29 of 29; ok 29; loops left 0, then 29 lines "test result: ok. ...", then nothing
```

Your report gives, per decision, what changed and where; each wait you moved to the helper, by
file and line, and the bound it had; each fixture whose configured timeout rose, and each test or
mode that kept one; each wait you found that decisions 4 and 5 do not name, and its class, and
each unbounded wait left unbounded; the baseline's and the load run's first line, `test result`
lines and failure lines; your own choices; and every check's last line. Stage nothing.

## What follows

- **The engine's own client waits** the tests drive are not this order's: `conduit apply`'s
  150 s request (`plan/apply.rs`), `conduit plan`'s 10 s initialize and 15 s call
  (`plan/read.rs`), sign-in's 10 s, `author.rs`'s 2 s connection, and `Config::default()`'s 30 s
  and 120 s in stores this order leaves. A gate failure on one under load is an engine order: a
  behaviour, perhaps a promise.
- **The kept tests** can still fail under load where the time is their subject: S2's 2 s close
  window, the 25 s filter deadline, the 2 s authentication bound, the 1 s initialize of
  `deadlines_exit_repair_write_and_cancel`'s `no-initialize` mode and the 400 ms call of its
  `hang` mode, the 10 s cancelled group, the 300 ms sign-in expiries. A gate failure on one goes
  to a later order, per test (a paused clock, as `session_tests.rs` uses, or a wider window).
- **The absence windows** pass sooner under load: an ordering witness can replace each, later.
- The coordinator reads the next five gate runs for a failure naming `waited`: each is a hang to
  find, not a load.

## Record

Run on 2026-11-24 through Conduit itself, in Pacific time, on `main` at its start, on a machine
loaded by five building pairs (load averages of 30 to 100 on 12 cores): the conditions this order
is about.

**The draft.** The drafter, `root-drafter.turn.v1`, on the Team seat, wrote it; verifier-2 checked
it adversarially (three musts, five shoulds) and the drafter revised it.

**Worker-2's turns**, on the primary ChatGPT account: 416a (the shared wait helper and the `tests/`
migrations; its load run passed all 29 targets with 24 busy loops beside it) and 416b (the `src/`
test modules; its load run passed all 29 targets without busy loops, the machine already loaded).
The worker reported one preserved test, `local_process_run_state_follows_the_provider`, failing
once before passing in the full run.

**One read**, since the order changes test code only (DEC-189). The Codex verifier,
`root-verifier-2.turn.v1`, ran out of its hour on the first attempt under the load; its second
attempt read every diff hunk and asked for one must: a timeout while reading a child's output
skipped the caller's description and the child's exit state. One fix turn by worker-2 answered it
with a test that failed first. The gate's run on the squash is the coordinator's, at the merge.
