# Work order 435b: a client's token is accepted as its Interface at the loopback address, records name the client, and removal refuses it at once (IFC-022, IFC-042, CLT-002, CLT-003; DEC-074)

> **One question for the owner after the merge, not before dispatch.** Once this order merges,
> how should the dogfood engine's store, started before order 435, get root's two client
> operations so that the second contributor's UI can be tried against it (DEC-218)?
> 1. **Root adopts them (recommended).** Root registers and opens a Conduit of its own that lists
>    the two operations, as experiment 034 did. Cost: two requests and a dated amendment of
>    experiment 028; the tools are named `clients.admit-client.v1` and `clients.remove-client.v1`;
>    and the path has run only on a scratch store, not on the live one, whose inspection did not
>    answer within 110 seconds on 2026-12-04.
> 2. **Replace the store with a new one.** Cost: the owner present for three sign-ins, about 45
>    to 60 minutes; live record history stays only in the old store, which is moved aside.
> 3. **Try the UI against a new demo store only.** Cost: the trial does not use the dogfood
>    engine's services, which DEC-218's "that's a good test" asked for.
>
> With it, a second part: on the dogfood store, is the UI admitted as a client of root, which
> the coordinator's reading of DEC-218 allows, or under an Interface of its own that opens no
> login Resource of the owner's, as DEC-122 and DEC-128 suggest (recommended)? A client of root
> holds every grant root holds, and DEC-128 has every client of root be the owner's and a
> program a model drives act through an Interface of its own; whether the UI drives a model is
> not recorded. This build does not bear on DEC-122: it admits no one on the dogfood store.
>
> **Also left to the owner, not blocking.** (a) The records export and a client's token: this
> order keeps `/records` to root's own token, answers a client's token there 401 as `main` does
> today, and records no read (decision 4). REC-001 and DL8 have a read that presents an admitted
> client's token recorded, and DEC-112's status names the client token's engine order; DEC-156
> and `spec/README.md` ("settled by its own order") put the export for root's clients in an
> order of its own. That order serves and records it, and settles which rule a refused read
> names: `record.v1`'s `ruleId` must be a promise ID, and no promise yet refuses an export read.
> (b) A restore from a backup taken while a client was admitted admits it again (decision 7
> says so in `docs/clients.md`); whether the engine keeps a revocation outside state is the
> owner's question.

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order needs no network, and every crate it builds is
cached: run cargo offline, give every cargo command `CARGO_NET_OFFLINE=true` in its environment,
and if a crate is missing, stop and report, and fetch nothing. Run one cargo command at a time, and
not `tools/gate.py`. Never print a whole large file, case, diff or log: use `head`, `tail`,
`grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`, never print an
environment variable's value, and never read or print a key, a token or any credential, even one
a test made: a test compares a token's bytes and prints only a count or a length. Write no literal
token, key or key-like string into any file: every token a test meets is one the engine signs in a
temporary store. Run no `conduit` binary, no `codex` or `claude`, start no `serve` but the one a
test starts in its own process, signal no process, and sign in nowhere. Open no store but one a
test makes in a temporary directory: never the dogfood's, never a store under the default
configuration directory. Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you
write is public: no absolute local path, user, machine or account name, or private repository
name.

## What and why

**The owner's words.** [DEC-074](../decisions/log.md#dec-074-2026-11-22-the-owners-app-is-roots-client-then-its-own-interface-by-steps):
"Client now, own Interface by steps (Recommended)".
[DEC-090](../decisions/log.md#dec-090-2026-11-22-a-client-uses-the-conduit-cli-until-dec-074s-client-token-exists):
"Through the CLI only (Recommended)".
[DEC-108](../decisions/log.md#dec-108-2026-11-23-the-client-token-first-then-the-web-ui):
"Client token, then the page (Recommended)".
[DEC-125](../decisions/log.md#dec-125-2026-11-23-one-token-per-client-now-expiry-later-documented):
"Let's do one token for now, we can add expiry later but I don't want to slow down development".
[DEC-127](../decisions/log.md#dec-127-2026-11-23-in-v0-a-clients-token-is-a-file-the-owner-hands-over):
"Key file only in v0".
[DEC-128](../decisions/log.md#dec-128-2026-11-23-no-display-mark-a-model-driven-program-gets-an-interface-of-its-own):
"No mark; models get own Interface".
[DEC-131](../decisions/log.md#dec-131-2026-11-23-clients-use-plain-http-on-loopback-for-now):
"Plain http on loopback (Recommended)".
[DEC-217](../decisions/log.md#dec-217-2026-12-02-the-second-contributors-app-plugs-into-his-own-engine):
"His own engine (Recommended)".
[DEC-218](../decisions/log.md#dec-218-2026-12-02-the-second-contributors-ui-is-tested-on-this-machine-against-the-dogfood-engine):
"We will also be using his repo to test his ui on this machine"; then "It's ok if it connects to
this dogfood engine and services, that's a good test". What these decisions land as, in the log's
words and not the owner's: a client of root presents "a token whose subject is root with a claim
naming the client and no scope; Conduits alone decide (IFC-022); records name the client"
(DEC-074); "direct MCP comes with DEC-074's client token" (DEC-090); the token "is revoked by
removing the client" (DEC-125). Order 308 wrote these into `spec/`, and order 435 built the
admission and the file. This order builds the acceptance.

**Today**, on `main` at `6033770d` or later. Root admits a client with `admit-client.v1`, and
`clients/<client-id>.jwt` holds its token: `sub` the Interface's SPIFFE ID, `aud` the loopback
address, `client_id` (`Authority::admitted_client_token`, `engine/crates/shell/src/identity.rs:157`;
`sign_claims`, `:168`). The core keeps the clients on their Interface in `_clients`
(`engine/crates/core/src/clients.rs:57-79`), which inspection shows as `status.clients`
(`records.rs:520`) and `Store::admitted_client_files` reads (`store.rs:710`).
`Authority::verify` (`identity.rs:331`) maps a token to `Identity::Instance` or `Unreadable`.
`verified_instance` (`:339`) refuses every token that carries `client_id` (`:355`, order 435's
decision 6), so `/mcp` answers 401. `Shell::verify_token` and `verify_https_token`
(`engine/crates/shell/src/lib.rs:434`, `:460`) check against the last committed state. In
`engine/crates/shell/src/server.rs`: `unauthorized` (`:757`); `verified_instance` (`:764`)
picks the audience by listener and maps any identity but an instance to none; `origin_allowed`
(`:791`); `records` (`:801`) serves `GET /records` to root's Interface alone; `authenticate`
(`:833`) records a rejection and answers 401 with no instance, and 403 for a foreign `Origin`.
The established identity travels as a bare instance ID: in `Authenticated` (`:287`), as a
session's owner in `sessions` (`:308`, checked at `:890-900`) and into `record_rejection`
(`:732`). A `tools/list_changed` task and a `listen` subscription end only when the instance no
longer exists (`:438-442`, `:508-509`).
`conduit_core::access::Identity` (`engine/crates/core/src/access.rs:10`) is `none`,
`instance {id}` or `unreadable`, with `deny_unknown_fields`. In it, `Unreadable` reports
unavailable under ACC-037 and `None` refused under IFC-032 (`:314`, `:315`), and `established`
(`:309-326`), inside the deciding transition, refuses under IFC-022 an instance that no longer
exists. `Identity::Instance` is built or matched without `..` across `engine/crates/core/src/`
and `engine/crates/shell/src/` (`tests.rs:1359` among them), and built in one file outside them,
`engine/crates/conformance/src/lib.rs` (`:910`, `:1320`, `:1395`). `decide` fills a
record's `caller` (`:1449-1466`). No record has `data.client`; `record.v1` already describes it
(`spec/core/results.yaml:194-218`). A secret's value read for a run is taken in
`Shell::commit_input` (`lib.rs:821`) and handed to the run's intent (`:1019-1051`).
`engine/STANDING.md` shows CLT-001 to CLT-003 "case passes" and IFC-042 "no case, no reason".
Experiment 034 (2026-12-04, A1 to A4) shows that on a store whose root `management` Conduit lacks
the two operations, root can register and open a Conduit `clients` that lists them, and admit
and remove through `clients.admit-client.v1` and `clients.remove-client.v1`. The Interface's
`status.clients` and the file then behave as through `management`.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
2, the client reaches only what its Interface's open Conduits grant, and removal revokes at once;
7, every request with the token is attributed to its Interface and names the client; 8, the
app is a client of an Interface holding grants, root's or another's. At risk, as DL13 states:
2, the token has no expiry (DEC-125) and goes over plain http (DEC-131). A client of root acts
as root (DEC-074, DEC-128), so it holds every grant root holds.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
IFC-042 and CLT-003 already have the engine accept the token, and the second contributor's app is
blocked on it (DEC-108, DEC-217). Existing practice: an OAuth access token with `client_id`
(RFC 9068), checked against server state on each request. Not taken: a browser `Origin` allowance
(IFC-036; the web UI's browser leg is a cookie, DEC-130), the https address (IFC-042 refuses the
token there), a scope (DEC-128), an expiry (DEC-125, DEC-126).

**Whose order and when it runs.** The spec's, as orders 308 and 435 left it; the owner's
decisions above. On `main`. Through Conduit: one Codex worker turn; the blind Codex verifier and
the Claude reader at once, since `docs/clients.md` is read by a person
([DEC-189](../decisions/log.md#dec-189-2026-11-24-the-claude-reader-reads-text-facing-orders-only));
one fix turn; the gate (DEC-030, DEC-033). The coordinator's choices, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the identity's
member and its shape (decision 3); the check of the admission inside the deciding transition
(decision 3); sessions and open streams bound to the client (decision 2); the narrower reading at
`/records`, which keeps it to root's own token and answers a client's token 401, unrecorded, as
`main` does today, and leaves the read REC-001 records to the records-read order (decision 4;
see the top); that any token this store signed carrying `client_id` counts under CLT-002,
admitted or not, after surrounding whitespace is trimmed, and that the read ends `unavailable`
naming CLT-002 (decision 5); that `client` lives only in records and invocation values, never in
a typed member of `State` or `Stored` (decision 3); the test names; decision 6's sixth test,
through a Conduit of root's own; the widened scope to `docs/clients/` (decision 7), whose link
breaks when `docs/clients.md`'s heading changes, and to `engine/crates/conformance/src/lib.rs`,
whose three constructions of `Identity::Instance` must compile; and `docs/clients.md`'s words.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, or a case that changes. Where this order's wording contradicts a promise it
does not change, the promise governs: apply it and list it under `own_choices`, with every choice
no decision governs.

**What it does not do.** No upgrade behaviour for a store started before order 435, and no change
to the answer `a_store_started_before_this_order_answers_by_its_existing_rules` records. No PND
case flips. No endpoint for an admitted client (DEC-156): `/records` stays root's own token's,
and a client's token there is answered 401 and not recorded, as on `main` today. That leaves
REC-001's record of a read presenting an admitted client's token unbuilt, as it is today; the
records-read order (DEC-112, DEC-156) serves and records it. No HTTP API (DEC-154), no expiry,
no revocation kept outside state, no TLS on loopback, no `conduit --client FILE` (DEC-136).

## The decisions

Read first IFC-022, IFC-032, IFC-036, IFC-042, CLT-001 to CLT-003, REC-001, REC-002, ACC-032,
ACC-034, ACC-037, SEC-010, SEC-012, DL8 and DL13 (`spec/implementation-defined.yaml`),
`record.v1`'s description in `spec/core/results.yaml`, and in `engine/CONFORMANCE.md` the rows
"DL8: records" (line 33) and "DL13: admitted clients' files" (line 44) and line 97.

1. **What bounds this order.** The spec as written. What a request presents says who asks and
   nothing more: the Interface's open Conduits decide (IFC-022), and a client adds no rule.
   Root's helper token and run tokens keep every behaviour they have.
2. **Acceptance** (`identity.rs`, `lib.rs`, `server.rs`). Replace order 435's guard
   (`identity.rs:355`). At the `http` loopback listener, a token carrying `client_id` that is
   valid in every other way establishes the Interface its `sub` names, but only while that
   Interface exists and one of its admitted clients holds that ID. The request's identity is
   then that Interface with that client. Otherwise it establishes none, and the request is
   answered 401 with no tool result (IFC-032); its record holds no caller. Where it cannot be read
   whether the Interface or the admission exists, the request is decided as an instance token's
   is today in that case (ACC-037); the client adds no path of its own. A `client_id` on a `sub`
   that is no Interface establishes none. At the https listener a client's token establishes none
   (its audience is the loopback address) and is answered 401. Each request is checked against
   the last committed state, so a removal refuses the next request, and the deciding transition
   checks the admission again (decision 3). Acceptance reads the Interface's admitted clients
   alone: it does not ask which Conduit admitted the client. A token whose `client_id` names a
   client admitted under another Interface than its `sub` establishes none.
   The server carries the pair (instance, client) wherever it carries the instance ID today: in
   `Authenticated`, as a session's owner in `sessions`, and into `record_rejection`. A session is
   continued only by a request presenting the same pair, so a session root's helper token opened
   is not a client's, nor the reverse. Each record of a request rejected before dispatch (a
   foreign `Origin`'s 403, the -32021 capability answer, a payload too large, a session that is
   not the sender's, an unreadable call) names the client where the request presented an
   admitted client's token (REC-002). A client's `tools/list_changed` task and `listen`
   subscription end, and its session closes, once its admission no longer holds, as they end
   once the instance no longer exists; a dispatched invocation runs to its end (CLT-003,
   ACC-034).
3. **The identity reaches the core.** `Identity`'s `instance` gains an optional `client`,
   `{id, name}`, which the shell fills from the admission it checked. The vectors' inputs, which
   carry none, stay valid. Every record of a request that presents a client's token names it in
   `data.client`, `{id, name}`, beside `data.caller` (REC-002, `record.v1`). `usage.client` is
   untouched, and a token naming no client gives no `client`. Access decisions do not use
   `client` to widen or narrow a grant, but `established` (`access.rs:309`) checks it as it
   checks the instance, in the same transition: where the identity names a client that is not
   among the established Interface's `_clients`, the request establishes none and is refused
   under IFC-022 with no caller (IFC-022: "none once either is removed"; CLT-003). This closes
   the window between the shell's check of the headers and the decision. `client` lives only in
   records and in invocation values (`Vec<Value>`); add no typed member to `State`
   (`engine/crates/core/src/lib.rs:104`) or `Stored` (`engine/crates/shell/src/store.rs:30`),
   both `deny_unknown_fields`, so that a build before this order still opens the store: a step
   that needs one is a stop. Report each member this adds to what the store writes, an
   in-flight invocation's among them, and whether a build before this order opens a store that
   holds it.
4. **`/records`, kept as today.** The narrower reading, the coordinator's, open to the owner's
   strike (see the top). `records` (`server.rs:801`) serves the export to root's own token
   alone: a token carrying `client_id`, admitted or not, of root or of another Interface, is
   answered 401 with no body, as on `main` today, and no export is read. Nothing is recorded,
   as today. This leaves REC-001's record of a read presenting an admitted client's token
   unbuilt, as it is on `main`; the order that serves the export to root's clients (DEC-156)
   records it (DEC-112). This order changes nothing at `/records` but keeping a client's token
   out, so the stop rule's "the promise governs" does not apply here: do not build REC-001's
   record of that read in this order, since a refused read's `ruleId` is a decision not yet made
   (see the top). Report it under `own_choices`.
5. **No Agent's run gets one** (CLT-002). Where the engine reads a secret for an Agent's run and
   the value, with surrounding whitespace trimmed, is a token this store signed that carries
   `client_id` (CLT-002 forbids "any part of the token"), the read does not succeed: it ends with
   the reason `unavailable` and `ruleId` `CLT-002`, as `secrets::complete` ends a read under
   IFC-037 (`engine/crates/core/src/secrets.rs:456-457`), and SEC-012 then governs. The path: the
   value arrives at `Shell::commit_input` (`lib.rs:821`) in a `complete` input; the shell, which
   alone holds the key, checks the signature and `client_id` there and tells the core so in the
   completion it submits; the core, which knows the instance the read serves, ends the read under
   CLT-002 where that instance is an Agent, and completes it as today where it is a Resource. A
   Resource's run reads the same file as any secret (DEC-109). Nothing logs, records or prints
   the value. If `Input::Complete` or the completion changes, `engine/crates/core/src/lib.rs` and
   `requests.rs` change with it. Name in the report each file and function changed.
6. **Tests first**, in `engine/crates/shell/src/client_tests.rs` (order 435's file). Run them
   before decisions 2 to 5, and report each failing line, then its passing line. Each sends real
   HTTP to the loopback listener with the token from the file, as
   `a_token_naming_a_client_is_refused_until_acceptance` does today, and prints no token.
   - `a_client_of_root_is_root_and_its_records_name_the_client`: root admits `app`. With its
     token, MCP `initialize`, `tools/list` and `tools/call` of `management.inspect.v1` succeed.
     The tools listed equal those root's helper token lists. Every record of the call has
     `caller` root's ID and `client` `{id, name: "app"}`, and the same call with root's helper
     token has no `client`. A `tools/call` with the client's token and a foreign `Origin` answers
     403, and its record names the client. The client's token cannot continue a session that
     root's helper token opened (401), nor the reverse. `GET /records` with the client's token
     answers 401 with no export, and with root's helper token still gives the export (decision 4).
   - `a_client_of_another_interface_reaches_only_its_conduits`: root registers an Interface
     `operator` (as `engine/crates/shell/tests/apply_replace.rs` does) and opens to it one Conduit
     to `management` listing `list.v1` alone, then admits `app` of `operator`. With its token,
     `tools/list` gives that one tool, and `list.v1` succeeds with `caller` `operator`'s ID and
     `client` named. A call of `management.admit-client.v1` is not dispatched, reports refused,
     and its record names `caller` `operator`'s ID and the client. `GET /records` with its token
     answers 401. A token the test signs inside the crate with
     `Authority::admitted_client_token(root's ID, operator's client's ID, the loopback address)`,
     a `sub` of root and a `client_id` admitted under `operator`, answers 401 and its record holds
     no caller (IFC-022).
   - `a_removed_client_is_refused_at_the_next_request`: a `listen` stream (or the GET SSE
     stream) the client's token opened ends when `remove-client.v1` commits. After it, the same
     token answers 401, with no tool result and a record with no caller. An invoke submitted to
     the core directly with an identity naming root and the removed client is refused under
     IFC-022 with no caller, which shows the check inside the deciding transition (decision 3).
     A client of a removed Interface is refused the same way.
   - `a_client_token_is_refused_at_the_https_address`: with an https address configured, as
     `https_tests.rs` configures one, the file's token answers 401 there; that is a guard only,
     since its audience is the loopback address. It also signs, through a `#[cfg(test)]` helper
     in `identity.rs` over `sign_claims`, a token of the admitted client whose audience is the
     https address, and shows it answers 401 at the https listener, so that only the `client_id`
     refuses it. A token whose `client_id` sits on a `sub` that is no Interface (an Agent's ID)
     answers 401 at the loopback address.
   - `no_agent_run_is_given_a_client_token`: an Agent whose run reads a `provider-file` secret
     holding the token's file is not run, and the read ends `unavailable` naming CLT-002; the
     same with the token followed by a newline; a Resource's run reading it is run (as
     `engine/crates/shell/tests/secrets.rs` builds the provider). The refusal's records and
     diagnostic hold no part of the token (print the count). If this needs a package built
     outside the test, it may go in `tests/secrets.rs` instead; say which.
   - `a_client_admitted_through_roots_own_conduit_is_root`: on a store whose root `management`
     Conduit lacks the two operations, built as
     `a_store_started_before_this_order_answers_by_its_existing_rules` builds it, root registers
     and opens a Conduit `clients` listing them, with the two documents of experiment 034
     (`experiments/034-root-adopts-operations/probe/src/main.rs:189-190`). It admits `app`
     through `clients.admit-client.v1`. With the token, `tools/list` equals what root's helper
     token lists, and a call's records name the client. After `clients.remove-client.v1` the
     token answers 401. The test adds no rule; it shows that acceptance does not depend on the
     Conduit that admitted the client.
   - `a_client_token_appears_in_no_reply_record_or_log`: in one store of its own, it admits
     `app`; with the token sends `initialize`, `tools/list` and a `tools/call`, a `GET /records`,
     a request to the https address, and a request after `remove-client.v1`. Then no reply, no
     record of the export, and no file under the store but `clients/<id>.jwt` (while it exists)
     holds the token or its signature part; it prints the counts only. It leaves out the
     provider-file secret, whose file holds the token by design (the previous test checks its
     own records). A unit test cannot read the process's stderr, so the test checks none; the
     report lists every line the diff adds that prints or logs (`eprintln!`, `println!`, a log
     macro) on the paths this order changes, and says that none formats a token.
   - Order 435's `a_token_naming_a_client_is_refused_until_acceptance` is removed, and the report
     says so.
7. **The documents.** In `engine/CONFORMANCE.md`, row "DL13: admitted clients' files": replace
   the sentence "Until order 435b, a token carrying `client_id` establishes no instance at either
   listener and is refused with 401." with decisions 2 to 5 in one sentence or two. In its
   evidence cell, replace `a_token_naming_a_client_is_refused_until_acceptance` with decision 6's
   tests. Line 97, "On the same listener, `/records` verifies root's bearer token and compares
   any Origin header with the endpoint's origin.": say that `/records` accepts root's own token
   alone, that a token carrying `client_id` is answered 401 there and not recorded, and that
   REC-001's record of such a read waits for the records-read order (DEC-112, DEC-156). The DL8
   row's "root's token, the only one accepted for export" then still holds; leave it. In
   `docs/clients.md`:
   - The opening sentence that dates the page: add this order's base.
   - Section 1: a client is either kind, and records name the client.
   - Section 2: the "Not built" row for the token goes, and the heading "Built and not built, as
     of `main` at `83edc85c`" names this order's base. A paragraph after order 435's says how a
     token is had (root's `admit-client.v1`, the file handed over, DEC-127), used and ended
     (`remove-client.v1`, then 401 at the next request, and an open stream of that client ends).
     It adds that removal is the token's only revocation (DL13) and deletes only the engine's
     file, not copies already handed over, so a store restored from a backup taken while the
     client was admitted accepts its token again: remove the client again after a restore.
     `/records` does not yet accept a client's token (decision 4).
   - Every other sentence that says the engine does not yet accept the token goes or is brought
     up to date: line 31's "(order 435b, not built)", line 38's "no request is accepted with that
     token yet", and line 169's "waits for the engine to accept DEC-074's client token".
   - Section 3, "MCP directly": decision 2 and the three steps under What follows. A call must
     come from a native or backend layer, since a browser's `Origin` still gets 403 (IFC-036).
     A client of root acts as root and receives what root may (DEC-074, DEC-128).

   The rows still "not built" stay. In `docs/clients/demo-store.md`, the sentence at lines
   165-167 that says the engine does not accept the token, and its link to the renamed heading.
   In `docs/clients/changes-since-2026-11-22.md`, the two rows that say the token is not yet
   accepted (lines 46 and 50, the latter's "Not built: the engine accepting" and "do not yet
   connect" among them), and one new row for this order in the table's form. Then run
   `python3 tools/promise_standing.py --write`.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
git status --short | wc -l | tr -d ' '  # 0
git log --oneline | grep -c 'Work order 435:'  # 1
k engine/crates/shell/src/client_tests.rs 'fn a_token_naming_a_client_is_refused_until_acceptance(' 'fn a_store_started_before_this_order_answers_by_its_existing_rules('  # 1 1
k engine/crates/shell/src/identity.rs 'fn verified_instance(' 'claims.get("client_id").is_some()' 'pub(crate) fn admitted_client_token('  # 1 1 1
k engine/crates/shell/src/server.rs 'async fn verified_instance(' 'async fn records(' 'async fn authenticate('  # 1 1 1
k engine/crates/shell/src/lib.rs 'pub fn verify_token(' 'pub fn verify_https_token(' 'fn commit_input('  # 1 1 1
k engine/crates/core/src/access.rs 'Instance { id: String },' 'pub(crate) fn established<'"'"'a>('  # 1 1
grep -c 'Identity::Instance {' engine/crates/conformance/src/lib.rs  # 3
k engine/crates/shell/src/server.rs 'struct Authenticated(String);' 'sessions: Arc<Mutex<BTreeMap<String, String>>>,' 'async fn record_rejection('  # 1 1 1
k engine/crates/core/src/secrets.rs 'return end(t, a, c, i, "unavailable", Some("IFC-037"), None);'  # 1
k engine/CONFORMANCE.md 'Until order 435b, a token carrying `client_id`' "On the same listener, \`/records\` verifies root's bearer token and compares"  # 1 1
grep -cE 'answers it HTTP 401|Today that token is answered HTTP 401' docs/clients.md  # 2
grep -cE '435b, not built|accepted with that token yet|waits for the engine to accept' docs/clients.md  # 3
grep -cE 'Not built: the engine accepting|do not yet connect' docs/clients/changes-since-2026-11-22.md  # 1
k docs/clients/demo-store.md 'built-and-not-built-as-of-main-at-83edc85c'  # 1
grep -c '435b' docs/clients/changes-since-2026-11-22.md  # 2
grep -cE '^## DEC-(074|090|108|125|127|128|131|217|218), ' docs/decisions/log.md  # 9
ls experiments | grep -c '^034-'  # 1
```

Where a line moved, work from where it stands and list it under `own_choices`.

## Scope

Change, in `engine/crates/shell/src/`: `identity.rs`, `lib.rs`, `server.rs`, `client_tests.rs`,
and the secret-read path for an Agent's run (name its file); `engine/crates/shell/tests/secrets.rs`
only if decision 6 says so. In `engine/crates/core/src/`: `access.rs` (the identity, and
`client` beside `caller`), where other records take `caller`, `secrets.rs` if decision 5 ends the
read there, `lib.rs` and `requests.rs` if decision 5 changes the completion, and each place that
builds an `Identity::Instance` or matches it without `..`. In `engine/crates/shell/src/`, also
`tests.rs` (its match at `:1359`) and any other test module there that builds or matches it.
`engine/crates/conformance/src/lib.rs`, its three constructions of `Identity::Instance` alone
(`client: None`, or a constructor such as `Identity::instance(id)` if the core adds one). Also
`engine/CONFORMANCE.md`,
`docs/clients.md`, `docs/clients/demo-store.md` and `docs/clients/changes-since-2026-11-22.md`
(decision 7), and `engine/STANDING.md` by the tool alone.

Not: `spec/`, any case or fragment under `conformance/`, any other change to
`engine/crates/conformance/`, a typed member of `State` or `Stored`, `IN_FORCE.md`, any other
`docs/` file, `docs/clients/tools-at-first-start.json`, `experiments/`, `packages/`, `tools/`, a
`Cargo.toml` or `Cargo.lock`, the Origin check, the https listener's other rules, root's helper
token and run tokens. Report anything else that needs changing.

## Done when

The first group prints otherwise today and passes after. The second are guards.

```sh
for t in a_client_of_root_is_root_and_its_records_name_the_client a_client_of_another_interface_reaches_only_its_conduits a_removed_client_is_refused_at_the_next_request a_client_token_is_refused_at_the_https_address no_agent_run_is_given_a_client_token a_client_admitted_through_roots_own_conduit_is_root a_client_token_appears_in_no_reply_record_or_log; do (cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell "$t" 2>&1 | grep -c '^test result: ok\. 1 passed'); done  # 1, seven times; today 0
grep -c 'fn a_token_naming_a_client_is_refused_until_acceptance(' engine/crates/shell/src/client_tests.rs  # 0
grep -c 'Until order 435b' engine/CONFORMANCE.md  # 0
grep -cE 'answers it HTTP 401|Today that token is answered HTTP 401' docs/clients.md  # 0
grep -c 'does not accept that token' docs/clients/demo-store.md  # 0
grep -cE 'is yet accepted with a client.s token|until order 435b' docs/clients/changes-since-2026-11-22.md  # 0
grep -cE '435b, not built|accepted with that token yet|waits for the engine to accept' docs/clients.md  # 0
grep -cE 'Not built: the engine accepting|do not yet connect' docs/clients/changes-since-2026-11-22.md  # 0
grep -c "verifies root's bearer token and compares any Origin" engine/CONFORMANCE.md  # 0
```

```sh
export PYTHONDONTWRITEBYTECODE=1
(cd engine && cargo fmt --all -- --check)
(cd engine && CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings 2>&1 | tail -1)  # Finished
(cd engine && CARGO_NET_OFFLINE=true cargo run --offline --release -p conduit-conformance -- .. access-client 2>&1 | tail -1)  # 2 cases passed
n=$(git ls-files -o --exclude-standard); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths check_roadmap check_model_account check_parts; do python3 tools/$t.py | tail -1; done  # Errors: 0, six times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: 0$'  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE; echo "exit $?"  # 0 changes; 0 flips; 0 undeclared; 0 errors; then exit 0
git diff --check  # prints nothing
for x in 'engine/crates/core/src/lib.rs:pub struct State {' 'engine/crates/shell/src/store.rs:pub(crate) struct Stored {'; do f=${x%%:*}; h=${x#*:}; [ "$(git show HEAD:$f | sed -n "/^$h/,/^}/p")" = "$(sed -n "/^$h/,/^}/p" $f)" ] && echo same; done  # same, twice: no typed member added to State or Stored
git status --short -uall | sed 's/^...//' | grep -vE '^(engine/crates/(core|shell)/src/[a-z_/]+\.rs|engine/crates/conformance/src/lib\.rs|engine/crates/shell/tests/secrets\.rs|engine/(CONFORMANCE|STANDING)\.md|docs/clients\.md|docs/clients/(demo-store|changes-since-2026-11-22)\.md)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 CARGO_NET_OFFLINE=true cargo test --offline --release 2>&1 | grep -E '^test result:|FAILED|panicked' | sort | uniq -c)  # the whole engine suite, once, last: only "test result: ok." lines
```

Your report gives, per decision, what changed and where; each test's failing line, then its
passing line; the reason the engine gave for the refused calls; decision 3's members and whether
a build before this order opens a store holding them; your own choices; and every check's last
line. Stage nothing.

## What follows

**What the second contributor's app can do the day this merges**, on an engine built at or after
this order whose store was first started at or after order 435 (DEC-217's own engine is one). It
runs on the engine's machine as a native or backend process, not a browser page, and speaks MCP
over Streamable HTTP to the engine's loopback address as its own client:

1. The engine's owner, as root: `conduit call management.admit-client.v1
   '{"interface":"root","name":"contributor-app"}'`. The result names the client's ID and
   `file`, a path under the store's directory; the token is never printed.
2. The owner copies that file, mode 0600, to where the app reads it.
3. The app sends `initialize`, `tools/list` and `tools/call` (such as `management.list.v1` with
   `{}`) to the URL in `context.json`, `http://127.0.0.1:3000/mcp` by default, with the header
   `Authorization: Bearer` followed by the file's content. Every record names its client. After
   `management.remove-client.v1`, the next request answers 401.

A client of root acts as root: every grant root holds, the reserved operations among them. For
an app that should reach less, root registers an Interface for it, opens only the Conduits it
needs, and admits the client under that Interface.

- **The dogfood engine (DEC-218).** It serves a build without this order, and its store was
  started before order 435, so its root `management` lacks the two operations (ACC-001). Trying
  the UI against it needs the owner's word on a re-pin, as under DEC-213 and DEC-224, and the
  owner's answer on how that store gains the operations (the question at the top; on 2026-12-04
  the owner asked, by the coordinator's account and as a question rather than a ruling, whether
  the store could be replaced with a new one now; no decision log entry holds it). If root adopts
  them, step 1 above calls `clients.admit-client.v1`. Admitting the UI on the dogfood store is a
  later act, after the owner's answer to the top question's second part: as a client of root,
  which the coordinator's reading of DEC-218 allows, or under an Interface of its own that opens
  no login Resource of the owner's (DEC-122, DEC-128). This build admits no one there and does
  not bear on DEC-122.
- **What it does not give.** The HTTP API with OpenAPI (DEC-154): MCP only. A browser page calling
  the engine: a foreign `Origin` still gets 403 (IFC-036; DEC-130 gives the browser leg to the web
  UI package). The records export with a client's token: `/records` answers it 401 (decision 4);
  the read served to admitted clients of root (DEC-156) and recorded (DEC-112, REC-001) is the
  records-read order's. The evidence read (PND-017; DEC-156), so no codes or fingerprints reach a
  client yet: `requests-sign-in-device-code` stays an expected failure until DEC-103's device code
  (PND-005). The secret read (DEC-155), the web UI package (DEC-109, DEC-110), expiry (DEC-125,
  DEC-126), TLS on loopback (DEC-131), `conduit --client FILE` (DEC-136). No case checks
  `data.client` or IFC-042's acceptance; a later order may add one.
- **Next.** DEC-103's device code and the evidence read, which flip the PND case; the records
  read served to root's clients and recorded, which also settles the rule a refused read names;
  then DEC-154's HTTP API.
- **Engine update:** needed. Not `one-way`, since the guard keeps `State` and `Stored`
  unchanged and `client` lives only in record and invocation values; if the worker reports a
  build before this order cannot open a store this one wrote, the coordinator revisits it.

## Record

Run on 2026-12-04 through Conduit itself, in Pacific time, on `main` at `6033770d`. Dispatched
after the owner chose on 2026-12-04 to replace the dogfood store once this order lands. The
text's "Open before dispatch" paragraph, which said none, was left out of this copy at dispatch.
Drafted by the coordinator.

**Worker-1's turn**, a Codex worker in a new conversation, 01:44 to 03:04, carried out the whole
order without a stop. The seven tests of decision 6 first failed on 401 where 200 was expected
and pass; order 435's `a_token_naming_a_client_is_refused_until_acceptance` is removed;
`no_agent_run_is_given_a_client_token` is in `engine/crates/shell/tests/secrets.rs`, with the
real provider-file package. Beyond the files the order names, the core's `explain.rs`,
`inventory.rs`, `lifecycle.rs`, `records.rs` and `stop.rs` changed, each for an
`Identity::Instance` construction or match or a record's caller. Decision 5 runs through a
completion the shell marks as a client token and the core ends under CLT-002; it is not stored.
The whole engine suite passed once, at the end of the turn.

**Two blind reads**, 03:06, in new conversations. The Codex verifier, `root-verifier-1.turn.v1`
(03:06 to 03:11), found five musts: a removal committed between a request's authentication and
its handler's subscription left a new session or `listen` stream of the removed client open; a
client's request decided but not yet dispatched (waiting on implementation discovery or an
admission wait) still dispatched after its removal; a sign-in's `requestState` was bound to the
Interface alone, so another client or the helper token could take it (IFC-049); registration's
object-change records lacked `data.client`; a failed discovery's request-ended record lost the
client. The Claude reader, `root-reader-a.turn.v1` (03:06 to 03:10), found one must, one should
and four nits: `docs/clients.md` did not say what DL13 states, that a token with no expiry sent
over plain http reaches whatever program holds the port when the engine does not, nor that
programs of the engine's user can read its file; the page read as if commit `6033770d` accepts
the token; and the nits on "everything root may" (not `/records`), removal of the Interface also
revoking, DEC-136's unbuilt client flag, and line width.

**The fix turn**, worker-1 in the same conversation, 03:11 to 03:32, took every finding, nits
included, each with a regression that failed first: handlers subscribe before checking the
admission (a test-only gate reproduces the race); `requests.rs` and `admission_ask.rs` refuse a
removed client's undispatched request under IFC-022 with no caller; a sign-in's state is owned by
the pair (Interface, client); registration and failed-discovery records name the client;
`docs/clients.md` carries the two sentences, citing DL13, DEC-125 and DEC-131. **The confined
re-read**, the Codex verifier in a fresh conversation, 03:32 to 03:36, passed with no finding.

**The coordinator's rulings and choices**, open to the owner's strike, none an owner ruling: the
order's own (listed in "Whose order and when it runs"); every must, the should and the nits
accepted; a request decided but not dispatched is not "a dispatched invocation" under decision 2,
so it ends refused under IFC-022 once its client's admission no longer holds; a sign-in's
`requestState` is bound to the pair (Interface, client), as IFC-049 says; the fix turn's scope
widened to any file under `engine/crates/core/src/` and `engine/crates/shell/src/` for these
fixes alone; only this paragraph of the order's top block left out of its copy.

**What the store holds.** The build adds `records[].data.client` and `invocations[].client`
(each `{id, name}`), an in-flight invocation's and those kept in earlier attempts' snapshots
among them; `State` and `Stored` are unchanged. The worker and the verifier read that a build at
`266f3067` reads records and invocations as `Vec<Value>` and so opens such a store; neither ran
that build against one.

**Open to the owner**: the two questions at the top of this order.

**Leftover shoulds and nits**: none.

The gate's run on the squash is the coordinator's, at the merge.
