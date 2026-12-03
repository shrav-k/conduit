# Work order 435: root admits and removes a client, whose one token a private file holds (CLT-001, CLT-003; DEC-074, DEC-127)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`, listing in
`vectors` every case this order changes. This order needs no network, and every crate it builds is
cached: run cargo offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py`. Never print a whole large file, case, diff or
log: use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or
`export -p`, never print an environment variable's value, and never read or print a key, a token
or any credential, even one a test made: a test compares a token's bytes and prints only a count
or a length. Write no literal token, key or key-like string into any file: every token a test
meets is one the engine signs in a temporary store. Run no `conduit` outside a test, no `codex` or
`claude`, and sign in nowhere. Open no store but one a test makes in a temporary directory. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute
local path, user, machine or account name, or private repository name.

## What and why

**The owner's words.** [DEC-074](../decisions/log.md#dec-074-2026-11-22-the-owners-app-is-roots-client-then-its-own-interface-by-steps):
"Client now, own Interface by steps (Recommended)".
[DEC-108](../decisions/log.md#dec-108-2026-11-23-the-client-token-first-then-the-web-ui):
"Client token, then the page (Recommended)".
[DEC-125](../decisions/log.md#dec-125-2026-11-23-one-token-per-client-now-expiry-later-documented):
"Let's do one token for now, we can add expiry later".
[DEC-127](../decisions/log.md#dec-127-2026-11-23-in-v0-a-clients-token-is-a-file-the-owner-hands-over):
"Key file only in v0": "the owner makes a client's token and hands the file to the client".
[DEC-136](../decisions/log.md#dec-136-2026-11-23-the-interface-plans-seven-readings): R3 "token
never on the wire" ("the engine writes a client's token to a file and never returns it in a
response"), R4 "helper token may admit clients". Order 308 wrote these into `spec/`; this order
builds the admission and the file. Order 435b builds the acceptance.

**Today**, on `main` at `ab0ed463` or later. `spec/promises/clients.yaml` holds CLT-001 (line
5), CLT-002 (26) and CLT-003 (42); `spec/core/operations.yaml` holds `admit-client.v1` (line
2076) and `remove-client.v1` (2108), both `reservedToRoot: true` and `deduplicates: true`. No
capability, Type, template or implementation lists either: `spec/core/README.md` says "No
active capability; binding staged for 310", and the order then numbered 310 became another.
The engine names neither (no match under `engine/crates/core/src` or `engine/crates/shell/src`).
`Shell::client_token` (`engine/crates/shell/src/lib.rs:521`) signs a token per instance into
`client-tokens/` with `Authority::token` (`identity.rs:148`): `sub` the instance's SPIFFE ID,
`aud` the loopback address, `iat`, `exp` 100 years on, `jti`. `Authority::verified_instance`
(`identity.rs:325`) checks the signature, audience, expiry and the instance's existence, and
ignores any other claim. Cases `access-client-admitted` and `access-client-removed` fail and are
listed in `conformance/expected-failures/308-client-tokens-of-root.yaml`; `engine/STANDING.md`
shows CLT-001 to CLT-003 as "expected failure".

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, a client is state its Interface holds, inspected in `status.clients` and ended by
`remove-client.v1`; 5, both operations stay reserved to root (ACC-032), as the spec has them; 7,
the records of admission and removal keep the client (REC-002). At risk, as the spec states:
2, the token has no expiry of its own (DEC-125), and a program of the engine's user can read
its file (DL13).

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
the spec is written and the second contributor's app is blocked on it (DEC-108). Existing
practice: an OAuth 2.0 client is server state deleted to revoke (RFC 7592); a Kubernetes service
account token Secret lasts until deleted. Not taken: a token endpoint (DEC-125), an invite
(DEC-127), a scope (DEC-128), an expiry (DEC-125, DEC-126).

**When it runs.** On `main`. Through Conduit: one Codex worker turn, the blind Codex verifier and
the Claude reader at once (it changes `spec/`), one fix turn, the gate (DEC-046, DEC-071,
DEC-033). The coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): where the file is
made (decision 5), the binding's place in each list, the guard of decision 6, the test names.

**Shared files.** With an order in flight on these files or rows, the later to merge rebases,
keeps every insertion and reruns `promise_standing.py --write`.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, or a case outside decision 7's kind of change that fails. Where this order's
wording contradicts a promise it does not change, the promise governs: apply it and list it under
`own_choices`, with every choice no decision governs.

**What it does not do.** The coordinator's interim choices, made before dispatch and open to the
owner's strike; none is an owner ruling, and the report lists each under `own_choices` as the
coordinator's. This order covers stores first started after it, and adds no upgrade behaviour: a
store started before it holds root's management Conduit with the operations listed then, and the
spec has no rule that adds the two to such a store. That rule is an open question to the owner.
Decision 9's last test records what such a store answers today, by the engine's existing rules,
and changes nothing in it. No PND case flips here; whether one should is the owner's question,
and so is how a client's app connects: this order assumes no answer to either. The token file's
place and mode (decision 5) are the coordinator's choice, which the engine states under DL13
(decision 8).

## The decisions

Read first CLT-001 to CLT-003, ACC-032, ACC-033, OPS-009, REC-002, IFC-022, IFC-042 and DL13
(`spec/implementation-defined.yaml:105`), the two operations and `record.v1`'s description in
`spec/core/results.yaml`. Nothing below adds behaviour the spec does not state.

1. **What bounds this order.** CLT-001 and CLT-003 as written: root, on its own behalf, through
   `management`, admits and removes; ACC-032 refuses both to anyone else. The token's file is the
   only place any part of the token is (CLT-002). No request is yet accepted with a client's
   token (decision 6).
2. **The binding** (`spec/core/`). Add `github.com/shrav-k/conduit/core#admit-client.v1` and
   `...#remove-client.v1`, in that order, directly after `...#purge.v1`, in: `object-management.v1`'s
   `operations` (`capabilities.yaml`), `management.v1`'s `requires` (`types.yaml`),
   `root-management`'s `operations` (`templates.yaml`) and the `engine` implementation's
   `implements` (`conduit.yaml`). In `root-management`'s description replace "the two reserved
   to the root Interface among them" with "those reserved to the root Interface among them". In
   `spec/core/README.md`: drop the sentence ending "whose binding order 310 adds.", saying instead
   in its place that both are live and bound, and make each table row's binding cell
   `object-management.v1`, as `declare-lost.v1`'s row has it. Write
   `spec/changes/435-root-admits-and-removes-a-client.md`, one item: "- Changed:
   `object-management.v1`, `management.v1`, `root-management` and the core's implementation list
   `admit-client.v1` and `remove-client.v1` (CLT-001, CLT-003; DEC-074, DEC-127)." No promise
   changes, so no row of `experiments/012-model-checking/account.yaml` changes.
3. **Admission, in the core.** As CLT-001 states: an Interface that is a template or retired
   reports invalid; a name already admitted under that Interface reports conflict; each under
   ruleId CLT-001. Otherwise the client gets a new ID from the step's evidence and is kept as
   state of that Interface; every Interface's inspection shows `status.clients`, a list of
   `{id, name}`, empty where none. The result is `{client: {id, name, interface}, file}`, where
   `interface` is the Interface in `object.v1` form and `file` is decision 5's path. The records
   hold no inputs, and only `outputs.client` (REC-002). A repeat under OPS-009 answers the stored
   result. The first build's address is always `http` on loopback (row "DL13: loopback boundary"
   of `engine/CONFORMANCE.md`), so CLT-001's unavailable branch does not arise here: say so in
   decision 8's row.
4. **Removal, in the core.** As CLT-003 states: a name no admitted client of that Interface holds
   reports invalid under CLT-003; otherwise the client leaves the Interface's state and the result
   is `{client}` as admission gave it. When an Interface is removed (LIF-035), its clients go with
   it. A removed name may be admitted again, under a new ID.
5. **The file, in the shell** (DL13's "where the file of CLT-001 is made"). The file is
   `clients/<client-id>.jwt` under the store's directory, and the result's `file` gives that
   path relative to the store's directory. The directory is the engine user's alone (mode 0700),
   and the file is created new, never through a link and never over an existing file, with mode
   0600, its bytes synced before the state that admits the client is written. The token is a
   JWT-SVID signed as `Authority` signs today (ES256, the store's key, `kid` `store`): `sub` the
   Interface's SPIFFE ID, `aud` `[engine_url]` (the `http` loopback address), `client_id` the
   client's ID, `iat`, `jti`, and `exp` as row "DL13: instance proof" sets it for every token;
   no `scope`. Where the file cannot be made, nothing is admitted, the result's outcome is failed,
   its records say so, and no file stays. Where the state cannot be written after the file was
   made, the file is deleted. After a removal is durable, the shell deletes the client's file
   where it is still there; the same holds for an Interface's removal. When the store opens it
   deletes any file under `clients/` that no admitted client names, as the open removes
   identity directories left over (DEC-148). A repeat writes no file. The token's bytes go to
   nothing but that file: no reply, record, measure, diagnostic, log line or other file.
6. **No acceptance yet.** Until order 435b, a token that carries `client_id` establishes no
   instance at either listener: `verified_instance` returns none for it, so it is answered 401
   (IFC-032). Without this guard, today's check would take it as its Interface and keep taking it
   after removal. Order 435b replaces the guard with CLT-003's admission check.
7. **The cases.** Delete `conformance/expected-failures/308-client-tokens-of-root.yaml`: both
   cases pass. The binding lengthens root's management Conduit and the tools presented to root,
   so cases whose expectations list them exactly change. Find each by running its prefix
   (`cargo run --offline --release -p conduit-conformance -- .. PREFIX` from `engine/`) on the
   code with decision 2 alone: candidates are under `conventions/first-start/`, `list/`,
   `inventory/e4/`, `records/`, `access/` and `s1/`, and `language/first-start/protected`.
   Change in each only the inserted operations and tools, and declare each in
   `docs/work-orders/435-declared.yaml`, in [308's form](308-declared.yaml), `kind: expectation`,
   one entry per case with its paths. No flip, no input and no fixture changes: a stored state an
   `initial.json` or `state.json` gives keeps its list. A case failing for another reason is a
   stop.
8. **The document and the standing.** In `engine/CONFORMANCE.md` add one row after "DL13: the
   https address", one line, "DL13: admitted clients' files", stating decision 5's place, modes,
   creation, claims, failure, deletion and the open's sweep; decision 3's unavailable sentence;
   and that until order 435b a token naming a client is refused (decision 6). Its evidence cell
   names the two cases and decision 9's tests. Then run `python3 tools/promise_standing.py
   --write`.
9. **Tests first**, in a new `engine/crates/shell/src/client_tests.rs` (declared in `lib.rs`
   under `#[cfg(test)]`), run on the code with decisions 2 to 4 alone; report each failing line,
   then its passing line. Each compares the token's bytes in memory and prints only counts.
   - `admitting_a_client_writes_one_private_token_file`: on `established`, root admits
     `app`: the result's `file` is `clients/<id>.jwt` for the result's ID; the file is a regular
     file of mode 0600 in a directory of mode 0700; its token verifies against the store's
     `jwks.json` with `sub` root's SPIFFE ID, `aud` the engine's address, `client_id` the ID and
     no `scope`; and no other file under the store, no reply, no record and no measures line
     holds its bytes or its signature part.
   - `a_token_file_that_cannot_be_made_admits_nothing`: with a test-only fault on that write,
     the outcome is failed, root's `status.clients` is empty, `clients/` holds no file, and the
     records end failed; then the same admission without the fault succeeds.
   - `removing_a_client_deletes_its_file_and_a_repeat_writes_none`: an admission repeated with
     one idempotency key leaves one file; removal deletes it; a removed name admitted again gets
     a new ID and a new file.
   - `the_open_deletes_token_files_no_admitted_client_names`: a file placed under `clients/`
     for no client is gone after the store opens again; an admitted client's file stays.
   - `a_token_naming_a_client_is_refused_until_acceptance`: the file's token at `/mcp`
     answers 401 and its record holds no caller.
   - `a_store_started_before_this_order_answers_by_its_existing_rules`, written after the code
     and not first, since it records behaviour rather than adding any: a store whose state holds
     root's management Conduit with the operations listed before this order (the test removes
     the two from that Conduit's list in an established store's state and opens the store again)
     answers root's `admit-client.v1` by the engine's existing rules, whatever they are. The test
     asserts that answer as it is (outcome and ruleId), that `clients/` holds no file and that
     `status.clients` is empty, and the report quotes the outcome and ruleId. Where the engine
     answers otherwise than this paragraph expects, no rule is added: record what it does.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
grep -cE '^## DEC-(074|108|125|127|136), ' docs/decisions/log.md  # 5
grep -cE '^- id: CLT-00[123]$' spec/promises/clients.yaml  # 3
for f in capabilities templates types conduit; do grep -c 'core#admit-client.v1' spec/core/$f.yaml; done | paste -sd' ' -  # 0 0 0 0
grep -c 'binding staged for 310' spec/core/README.md  # 2
grep -rlE 'admit-client|remove-client' engine/crates/core/src engine/crates/shell/src | wc -l | tr -d ' '  # 0
ls conformance/expected-failures/308-client-tokens-of-root.yaml docs/work-orders/308-declared.yaml | wc -l | tr -d ' '  # 2
grep -cE '^\| CLT-00[123] .*\| expected failure \|$' engine/STANDING.md  # 3
k engine/crates/shell/src/lib.rs 'fn client_token(' 'pub fn issue_client_token('  # 1 1
k engine/crates/shell/src/identity.rs 'fn verified_instance(' 'fn signed_token('  # 1 1
ls spec/changes docs/work-orders conformance/expected-failures engine/crates/shell/src | grep -c '^435\|^client_tests'  # 0
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change: `spec/core/capabilities.yaml`, `types.yaml`, `templates.yaml`, `conduit.yaml` and
`README.md` (decision 2 alone); create `spec/changes/435-root-admits-and-removes-a-client.md`;
`engine/crates/core/src/` (admission, removal, inspection, records, refusal text); in
`engine/crates/shell/src/`, `lib.rs`, `store.rs`, `identity.rs`, `server.rs` and the new
`client_tests.rs`; the cases decision 7 finds, under `conformance/`, and their `index.yaml` only
where a title changes; delete `conformance/expected-failures/308-client-tokens-of-root.yaml`;
create `docs/work-orders/435-declared.yaml`; `engine/CONFORMANCE.md` (decision 8);
`engine/STANDING.md` by the tool alone.

Not: `spec/promises/`, `spec/interface/`, `spec/conventions/`, `spec/implementation-defined.yaml`,
`spec/names.yaml`, `IN_FORCE.md`, `docs/clients.md` and every other `docs/` file, `packages/`,
`tools/`, a `Cargo.toml` or `Cargo.lock`, `/records`, the Origin check, the https listener's
rules, root's helper token and run tokens (unchanged). Report anything else that needs changing.

## Done when

The first group prints otherwise today and passes after. The second are guards.

```sh
(cd engine && cargo run --offline --release -p conduit-conformance -- .. access-client 2>&1 | tail -1)  # 2 cases passed; today 0 cases passed; 2 expected failures
for t in admitting_a_client_writes_one_private_token_file a_token_file_that_cannot_be_made_admits_nothing removing_a_client_deletes_its_file_and_a_repeat_writes_none the_open_deletes_token_files_no_admitted_client_names a_token_naming_a_client_is_refused_until_acceptance a_store_started_before_this_order_answers_by_its_existing_rules; do (cd engine && cargo test --offline --release -p conduit-shell --lib "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1, six times
for f in capabilities templates types conduit; do grep -c 'core#admit-client.v1' spec/core/$f.yaml; done | paste -sd' ' -  # 1 1 1 1
grep -cE '^\| CLT-00[123] .*\| case passes \|$' engine/STANDING.md  # 3
ls conformance/expected-failures | grep -c '^308-'  # 0
```

```sh
export PYTHONDONTWRITEBYTECODE=1
(cd engine && cargo fmt --all -- --check)
(cd engine && cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
n=$(git ls-files -o --exclude-standard); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap check_model_account; do python3 tools/$t.py | tail -1; done  # Errors: 0, five times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/435-declared.yaml; echo "exit $?"  # 0 undeclared; 0 flips; 0 errors; then exit 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(spec/core/(capabilities|types|templates|conduit)\.yaml|spec/core/README\.md|spec/changes/435-[a-z-]+\.md|engine/crates/(core|shell)/src/[a-z_]+\.rs|conformance/.+|docs/work-orders/435-declared\.yaml|engine/(CONFORMANCE|STANDING)\.md)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked' | sort | uniq -c)  # the whole engine suite, once, last: only "test result: ok." lines
```

Your report gives, per decision, what changed and where; each case decision 7 changed and why;
each new test's failing line, then its passing line; your own choices; and every check's last
line. Stage nothing.

## What follows

- **Order 435b**, on this order's branch or on `main` once it merges: the engine accepts the
  token as its Interface, records name the client, removal refuses it at once, and no Agent's run
  is given one. How the second contributor's app connects, and whether a PND case flips, are the
  owner's open questions; this order assumes no answer to them.
- **Stores made before this order.** Root's management Conduit is kept in the state with its
  operations, so a store first started before this order does not list the two operations.
  Decision 9's last test records what such a store answers; this order adds no upgrade
  behaviour. The spec has no rule that adds them to an established store; it waits on the owner
  (the coordinator's question).

## Record

Run on 2026-12-02 through Conduit itself, in Pacific time, on `main` at `ab0ed463`. Drafted by
the coordinator; before dispatch the coordinator added the paragraph "What it does not do"
(stores first started after this order only, no upgrade behaviour, decision 9's sixth test
recording what an older store answers, no PND case flipped and no answer assumed on how a
client's app connects) and softened 435b's line under What follows to match.

**Worker-3's turn**, a Codex worker in a new conversation, 14:41 to 14:54, stopped under decision
7: the two cases `access-client-admitted` and `access-client-removed` passed `object: "root"` to
`inspect.v1` as a bare string, which `reference.v1` refuses; they were the only two such inputs in
`conformance/`. With the coordinator's ruling it went on, 14:55 to 15:29, in the same
conversation, and finished the order. It stopped once more at the whole engine suite, run once and
last: `engine/crates/shell/src/tests.rs:2055` lists root's management tools exactly and lacked the
two new ones, a file outside Scope. On the core alone the order's tests failed for missing files
(`client_tests.rs:70`, `:127`, `:149`, `:166`) and passed after the shell's part. The sixth test
records that a store whose root management Conduit lacks the two operations answers root's
`admit-client.v1` refused, ruleId ACC-001, with no file and no client; nothing changes that
answer. Its own choices: clients are kept on their Interface's object in an internal member that
inspection shows as `status.clients` and that declared configuration leaves out; template
inspection keeps its omission of lifecycle status (LIF-012); the tests build a minimal established
store with synthetic machine evidence and read `jwks.json` through the existing identity
materialization, with no run; the file sweep after a commit runs only on reopening or a change of
membership; an extra test covers links, an existing file and state-write faults.

**The cases.** Nine cases changed in expectations alone, each by the two inserted operations or
tools in root's management Conduit and in the tools presented to root: `first-start`,
`first-start-lifecycle-protected`, `first-start-protected`, `first-start-repeat`,
`first-start-root-system`, `first-start-trust-domain`, `list-from-first-start`,
`e4-inventory-from-first-start` and `s1-whole`. The two `access-client` cases changed in one input
each, the reference form above, and now pass;
`conformance/expected-failures/308-client-tokens-of-root.yaml` is deleted. `vector_delta.py`: 46
changes, 0 flips, 0 undeclared, 0 errors.

**Two blind reads**, 15:38 on 2026-12-02, in new conversations. The Codex verifier,
`root-verifier-3.turn.v1`, found two musts: a directory-sync failure after the state's rename
deleted the token file of an admission the record-fault recovery kept, and a removal recovered
the same way left the removed client's file in place. The Claude reader, `root-reader-a.turn.v1`,
found the first of those as its one must, one should (the row did not say plainly who may read
the file) and two nits (where the token never appears was not listed; the row stated the older
store's answer as if settled). Both found the coordinator's two scope rulings right and confined.

**The fix turn**, worker-3, 15:45 to 16:43, changed `lib.rs`, `client_tests.rs` and
`engine/CONFORMANCE.md`. A new token file is now deleted only when the state write did not take
place, and a persisted recovery reconciles client files before the reply, with a retry marker
kept until cleanup succeeds. Four regressions failed first (`client_tests.rs:411`, `:434`, `:459`,
`:476`) and pass. The row now names `clients/` as the directory of mode 0700, says only the
engine's operating-system user can read a file, lists where no part of the token appears, and
says only that it covers stores first started with these bindings. The whole `conduit-shell`
crate passed once.

**The first confined re-read**, the Codex verifier in a fresh conversation, 16:45 to 16:48, found
both musts fixed and one left: a removal whose recovery write also failed at the directory sync
replied succeeded with the file still present. **The coordinator's fix under ruling 87**, made by
a subagent acting for the coordinator outside the Fleet: where the recovery write fails, client
files are reconciled against the state read back from the file before the reply. Two tests,
`a_removal_whose_recovery_write_also_fails_deletes_before_reply` and
`an_interface_removal_whose_recovery_write_also_fails_deletes_before_reply`, queue two
directory-sync faults; both failed first (left 1, right 0) and pass. The client tests (13) and the
shell's library tests (232 passed, 1 ignored) passed. **The second confined re-read**: the verifier in a fresh conversation, 16:53 to 16:55, passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling: the
interim choices of "What it does not do" (new stores only, no upgrade behaviour; the PND case and
how a client's app connects left open; the token file's place and mode, stated under DL13); the
order's own choices (the binding's place in each list, decision 6's guard, the test names); scope
widened to the two `access-client` cases' `inspect.v1` input, declared kind input; scope widened to
`engine/crates/shell/src/tests.rs`'s fixed list of root's management tools, to which the
coordinator added the two names (that test failed first and passes); the reads' musts ruled
defects against CLT-001 and CLT-003, not new behaviour; the recovery-path fix above.

**Open to the owner.** Whether a store started before this order gains the two operations (it
answers refused, ACC-001, today); whether a PND case flips, and how the second contributor's app
connects (decisions 217 to 223 merged after this base; the coordinator checks them against 435b);
the token's lack of an expiry of its own (DEC-125) and its file being readable by any program of
the engine's user (DL13), as the spec states.

**Leftover shoulds and nits**: none.

The gate's run on the squash is the coordinator's, at the merge.
