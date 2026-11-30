# Work order 322: `codex-login.v2`, a Codex login whose admission hook reads the account's usage under its own levers, released as agent-codex 0.2.7 (DEC-094, DEC-098, DEC-099, DEC-121, DEC-124, the usage guard's first package order)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`. This order
needs no network, and every crate it builds is cached: run cargo offline, and if a crate is
missing, stop and report, and fetch nothing. Run one cargo command at a time, and not
`tools/gate.py` or the whole engine suite. Never print a whole large file, case, diff or log: use
`head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`,
never print an environment variable's value, and never read or print a key, a token or any
credential, even one a test made. Run no `conduit` outside a test, no `codex` or `claude`, and
sign in nowhere: every implementation a test meets is scripted. Open, list or sweep no store but
one a test makes in a temporary directory: never the dogfood's. Prefix each `python3` with
`PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local path, user,
machine or account name, or private repository name.

Decision 9 releases the package, and so moves the fixtures and expectations of three cases, as
orders 260, 279 and 296 moved them, while none of their promises changes. List in `vectors` each
of those three, its promises and whether it passes; add no case. Put `CARGO_NET_OFFLINE=true` on
each cargo command that builds a package, and write an archive as `dist/NAME.tar.gz#SHA256`.
Every account, plan, credit and balance in a test is a fake value.

## What and why

**The owner's words.**
[DEC-094](../decisions/log.md#dec-094-2026-11-23-usage-is-self-reported-by-packages-and-the-engine-trusts-the-report):
"the codex package itself should define how to calculate usage statistics and levers. Conduit
specifies what must be reported and what contracts must be upheld. The engine then trusts this
reporting".
[DEC-093](../decisions/log.md#dec-093-2026-11-23-the-usage-guard-is-a-feature-conduit-offers-declared-on-the-login-resource-with-explicit-flags):
"we should have an explicit flag for this, and flags for allowing for usage credits etc, this
should be a core feature of conduit being able to tune this".
[DEC-098](../decisions/log.md#dec-098-2026-11-23-an-unknown-usage-report-is-decided-per-account-kind),
"Per account kind (Recommended)": Codex logins refuse after a read, stale after 15 minutes, as
the package's levers.
[DEC-099](../decisions/log.md#dec-099-2026-11-23-a-guarded-hold-tells-the-caller-everything-but-amounts),
"Accept (Recommended)": the caller is told everything but amounts.
[DEC-121](../decisions/log.md#dec-121-2026-11-23-one-login-resource-per-machine-each-with-its-own-levers):
"Per machine is fine, if it's a shared account there should be no drift since it should have the
same value queried under the hood right?"
[DEC-124](../decisions/log.md#dec-124-2026-11-23-the-levers-come-on-new-type-versions), "New Type
versions (Recommended)": `codex-login.v2` carries the levers, the admission hook and its control,
and logins on the old Types have no check. DEC-096 (paid-usage state), DEC-097 (billing), DEC-119
("Not Agents, ever") and DEC-120 ("I don't want to modify how the models operate just police their
usage") stand behind it. Orders 315 to 321 built the engine's half of the guard; this order gives
it the first login Type that states `admission`.

**Today** (order 321's build rebased onto `main`, which holds order 296's agent-codex 0.2.6 and
orders 307 and 314 to 316, with the plain-ask order on top; see *When it runs*), the engine
checks CTR-015 at install and registration, asks a login's `admission-hook.v1` with `{levers,
limits, previous}` (`admission_ask.rs`), as a plain call where the login's item is plain
(PKG-020), bounds the ask at DL21's 30 seconds, keeps the answer (IFC-054) and holds or warns a
call on it (PND-016). No package states `admission` (the Start check's `packages` line), so no
login is guarded. agent-codex 0.2.6's `codex-login.v1` states none, its `login` item serves four
hooks in `--login-resource` mode, and its newest Agent Type is order 296's `codex.v5`.
`read_app_server` starts `codex app-server` with `CODEX_REFRESH_TOKEN_URL_OVERRIDE` set to
`REFRESH_BLOCKED`, for the account check and, since 0.2.4, for `read_rate_limits`, the read after
a `usage-limit` failure, which sends `account/rateLimits/read` with `{}` and keeps, through
`usage::limit`, only a reached window's length and reset. No result of the package carries
`io.github.shrav-k.conduit/limits` (IFC-052). The README and `REFRESH_OVERRIDE_VARIABLE`'s doc
comment still say that the account check's child alone receives the override. The team seats take
turns under DEC-179, three pairs on the Business seat's one login under DEC-203, unguarded until
this Type, the next order's Agent Type and the sitting (DEC-124).

**The probe of 2026-11-24**, on a ChatGPT Business seat with Codex 0.167.1: each of five
refresh-blocked reads of `account/rateLimits/read` left the login file unchanged, while the client
wrote its own working files in the home; the first read answered in 1.2 seconds (139 ms to
initialize), later ones in 0.4 to 0.7 seconds; two overlapping reads on one login both answered;
no read did model work. The seat filled `ordinaryUsageAllowed` (true), one bucket in
`rateLimitsByLimitId` with a weekly primary window (10080 minutes) and a null secondary, `credits`
with `hasCredits` and `unlimited` false, `spendControlReached` false, and a null
`individualLimit` and `rateLimitReachedType`. So the hook may read through a refresh-blocked
app-server, beside the login's other clients, well within DL21. No read ran during a turn.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 1, the
hook decides only whether a turn may start, and nothing of it reaches a turn (DEC-120); 3, one
login per account per machine stays the one shared thing, read in its own home, and the levers
are its configuration alone; 4, the vendor's fields are mapped in the package and its README, and
the engine reads only the core schemas (DEC-105); 6, the hook starts no model work, its read is
one request with no effect, and a report's validity bounds how often it reads; 7, its answer and
its read's limits are kept in its end record (IFC-054, IFC-052). At risk, 5, every management
action available to an agent under a grant: no Agent may hold the control, DEC-119's accepted
cost, which order 321 enforces at open. In use: `codex-login.v1` logins and their Agents keep
working, unchecked, and no earlier document changes.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
DEC-094 gives the measuring and the levers to the package, DEC-124 puts them on a new Type, and
CTR-015 and IFC-054 are musts, since orders 314, 316 and 318, that no package yet meets. By existing
practice, Codex's own app-server offers `account/rateLimits/read` to its clients and documents
`excludeResetCreditDetails` for background usage polls, and its terminal client calls a snapshot
stale after 15 minutes, which DEC-098 takes; and a Kubernetes validating admission webhook answers
allowed or not with a reason, and the API server acts on the answer without checking it, as the
engine acts on this hook's (DEC-094). Not taken: a read after each turn, or a stop mid-turn, in
the Agent's wrapper (DEC-120); `supportsLunaReserve` and the reset-credit and nudge methods, which
have effects; a lever that is an amount, such as a credit budget (DEC-099, CTR-015); the package
keeping the levers (REV-007: the engine stores them, and the hook takes them as input); adding
`admission` to `codex-login.v1` (NAM-024; DEC-124); one levers value shared across machines
(DEC-121: nothing until a second machine runs Agents); a window ID built from the client's bucket
name (IFC-052); and `codex.v6`, the next order's.

**When it runs.** It stacks on orders 307 and 314 to 321 and on the plain-ask order. It runs on
order 321's build rebased onto `main`, which holds order 296, with the plain-ask order on top,
until they merge, then on `main`; the Start check names what each built, not a commit. The
plain-ask order, an engine order drafted beside this one, comes first: the engine sends
`admission-hook.v1` to a plain item as a plain call, with no `server/discover` and no Conduit key,
as PKG-020 gives every call to a plain item that `keyed` does not list, with a case. Before it,
`admission_ask.rs` sends every ask keyed, after discovery, so a plain item's ask ends
`hook-without-extension`, gives no report, and PND-016 holds every call. Through Conduit, in two
halves from the start, each with its own Codex worker turn, the blind Codex verifier, one fix turn
and the gate (DEC-046, DEC-071, DEC-033), 322b with the Claude reader beside its verifier (its
README is text an owner meets; DEC-189): 322a, the hook and the control in the wrapper (decisions
3 to 6, decision 7's last bullet, the five tests in `tests/wrapper.rs` and the fixture), which
changes neither `conduit.yaml` nor `contracts.yaml`, so their copies and every digest stand; then
322b, on 322a's build, the Type, the item, the README and the release (decisions 1, 2, 7's first
two bullets, 8 and 9, and the tests in `tests/package.rs`, `tests/manifest.rs` and `agents.rs`).
Whole, it is twice the size of orders 260 and 279. *In two halves*, after the Done when, gives
each half's differences. By ruling 89, each decision says what must hold; how is yours. The
coordinator's, open to the owner's strike (DEC-029): 0.2.7; the halves, split where the archive
changes; the names `set-admission.v1`, `login-admission.v1`, `admission` and `login-v2`; the
levers `windows` and `staleAfterMinutes` and their bounds; decision 4's window table, its
five-hour row not probed; the decision order and validity of decision 5; the read's 15 seconds;
the words `levers` and `limits` as the method where nothing was read, with no `--version` probe
then; a read during a turn waiting on none; the reading of ruling 86 point 5 in decision 7, which
the guard's design asked to settle by a log entry before this order merges, and which HOW-WE-WORK
rule 6 makes a choice of the coordinator's instead; the README's example levers; and the test
names.

**Shared files.** The guard's next package orders follow in the same files: `codex.v6` in this
package, and `account-home.v2` (order 323) and `claude-code.v6` in agent-claude-code, which move
the same cases, `live-agents/fixture.json`, `engine/examples/s1/conduit.yaml`, `agents.rs` and
`make_archives.rs`. The later to merge rebases, keeps both packages' lines, regenerates the
archives and digests, and declares its own changes.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), or a file outside Scope
that must change. Where decision 10's engine test finds the ask sent keyed or after
`server/discover`, or giving no report, stop and give its failing line: the plain-ask order is the
engine's, not this order's. Where this order's wording contradicts a promise it does not change,
the promise governs: apply it and list it under `own_choices`, with every choice no decision
governs.

## The decisions

Read first CTR-015, CTR-006, IFC-052, IFC-053, IFC-054, PKG-020, PND-016, REV-006, REV-007,
REV-015, NAM-024, PKG-025 and PKG-031; `admission-hook.v1` in `spec/core/operations.yaml`, and
`admission-report.v1`, `limit-report.v1` and `limit-status.v1` in `spec/core/results.yaml`; the
login Type `login-holder.v1` in the case `requests-admission-single-use`'s `valid-documents.json`,
a Type that passes CTR-015; `admission_ask.rs`'s ask, for the hook's input, and the plain-ask
order's case; in the package, `read_app_server`, `read_rate_limits`, `account_within`,
`usage::limit`, `usage::version`, and `main.rs`'s `call_tool` and `run`; the tests
`login_resource_hooks_keep_their_own_home` and
`v2_refresh_override_reaches_only_the_account_check` and the fixture's `rate_limit_server`; orders
260, 279 and 296 for the release; `make_archives.rs`; and `agents.rs`'s
`codex_login_resource_registers_through_the_engine`, `scripted_package` and `run_agents`. Wrap
each insertion at its file's width.

1. **The Type** (DEC-124, CTR-015). Append to `contracts.yaml`, after `history`, in this order:
   the Type `codex-login.v2`, the Operation `set-admission.v1`, the Capability
   `login-admission.v1` (operations `['#set-admission.v1']`) and the Conduit `admission` (that
   capability, the same operations). No earlier document changes. `codex-login.v2` is
   `codex-login.v1` with: a schema of `account` (`{type: string}`) and `admission` (decision 2),
   both required, `additionalProperties: false`; `admission: {levers: /admission, control:
   '#set-admission.v1'}`; `controls: ['#set-admission.v1']`; `offers: ['#login-admission.v1']`;
   `requires` v1's four hooks, then `admission-hook.v1`; and an `implementation` mapping those
   five and `#set-admission.v1` to `#login-v2` (decision 7). Its description keeps v1's two
   sentences and adds that the admission hook answers from the login's kept limits, or reads the
   account's usage through the client with refresh blocked when they are older than
   `staleAfterMinutes`; that no lever is an amount; that only an Interface's client tunes the
   levers, never an Agent (DEC-119); and that no Agent Type of this release lists the Type, so no
   Agent of it can name such a login (CTR-015). `set-admission.v1` has `changes: {levers:
   /admission}`, `startsModelWork: false`, an `effect` saying that it sets the levers the next
   admission ask reads, and an `inputSchema` of `levers` (`{type: object}`) and `revision` (core
   `revision.v1`), `required: [revision]`, `additionalProperties: false`, with no output
   `settings` (CTR-006).
2. **The levers** (DEC-093, DEC-096 to DEC-099, CTR-015). The schema at `/admission` is an object
   requiring `billing` (`enum: [included, paid-from-first-token]`), `paidUsage` (`[allow, refuse,
   refuse-if-possible]`), `whenUnknown` (`[refuse, one-trial, admit]`), `staleAfterMinutes` (an
   integer from 1 to 1440) and `windows`, with `additionalProperties: false` and no `default` at
   or under it. Its `if`/`then` lets `whenUnknown` `admit` stand only beside `paidUsage` `allow`,
   so REV-015 rejects the pair first. `windows` maps a key to an object of `refuseAt`, `warnAt` or
   both, each a number over 0 and at most 100, and nothing else; a key is `default`, a window ID
   (decision 4's table), or one or two segments of one followed by `/*`, such as `codex/*` and
   `codex/codex/*`. For each window, `refuseAt` comes from the most specific key that states one
   (the ID, then the two-segment prefix, then the one-segment prefix, then `default`), and
   `warnAt` likewise, on its own. No lever is an amount of money or credits, a balance or a
   currency; percentages and minutes are not amounts (DEC-099).
3. **When the hook reads** (DEC-094, DEC-098, IFC-054; the probe of 2026-11-24).
   - The hook takes its levers, the login's limits (IFC-053) and `previous` from its input alone,
     keeps no copy of them and reads no configuration. A value is current while its `observedAt`
     is younger than `staleAfterMinutes` on the hook's clock.
   - It reads nothing where decision 5's first rule decides, or where `limits.state` is
     `observed` and each value decision 5 rests on is current: `limits.newest`,
     `signals.usageAllowed`, under `refuse-if-possible` `signals.paidUsage.possible`, and every
     window of `limits.windows`, none `unknown`. Where one is absent, not current or `unknown`, it
     makes one read in the login Resource's own home, as `read_app_server` does: `codex
     app-server` with refresh blocked, `initialize`, `initialized`, then
     `account/rateLimits/read` with params exactly `{"excludeResetCreditDetails": true}`, and no
     other method; at most 15 seconds for the whole exchange; then the app-server's process tree
     is stopped as every read's is.
   - The read takes no lock on the login and waits on no Agent's turn or read, since two
     overlapping reads on one login both answered in the probe. A read during a turn on the same
     login was not probed: that it need wait on none is the coordinator's reading, and a read
     that fails meanwhile is `read-failed` (decision 5). It writes nothing of the login: the login
     file kept its bytes on five reads, while the client wrote its own working files in the home,
     as each read does.
   - A read that cannot start, gets an error answer, ends before its answer or passes 15 seconds
     is decided as `read-failed` or `read-timed-out` (decision 5), never as a failed hook. The
     hook fails, giving no report (IFC-054), only for an input it cannot read or a login Resource
     its own check refuses (retired, or its configuration refused), with a text of the step and
     fixed words, as the account hook's texts are.
   - Its result holds `structuredContent` `{admission: <report>}`, one line of text naming the
     reason and the lever and nothing else, and, where a read answered, that read's report under
     `io.github.shrav-k.conduit/limits` in `_meta` (IFC-052), which the engine keeps and which
     ends no report of this call (IFC-054). Where no read answered, it holds no limits member.
   - `client` is `{name: "codex", version}`, the version from one `--version` probe per run, as
     the usage member's (`usage::version`), made only where a read is: an answer that reads
     nothing starts no client, the probe included. Where the version is unread, the limits member
     is left out and the report's `source.client` is null.
4. **The field map** (IFC-052, DEC-096, DEC-099), from the read's answer, by the fields the probe
   found:
   - `method` is `account/rateLimits/read`, and `observedAt` the hook's time at the answer, in
     RFC 3339 UTC.
   - The snapshots are `rateLimitsByLimitId`'s entries, each named by its key, where it is a
     non-empty object, or else `rateLimits` alone, named by its `limitId`.
   - Each snapshot's `primary` and `secondary`, where an object, is one window. Its `id` is the
     package's fixed word from this table, looked up by the snapshot's name and the window's
     `windowDurationMins`, and never built from the client's text:
     - `codex`, 300: `codex/codex/300m` (the vendor's five-hour window; not probed);
     - `codex`, 10080: `codex/codex/10080m` (the probe's weekly window);
     - `codex`, 15: `codex/codex/15m`, and `codex_other`, 60: `codex/codex-other/60m` (the
       app-server documentation's example).

     `windowMinutes` is that length; `usedPercent` its own; `resetsAt` its Unix seconds in RFC
     3339 UTC, or null; `state` `reached` at 100 or more, else `allowed`; `scope` null. A window
     the table does not name, or whose ID another window of the answer takes too, is left out and
     counted in `windowsOmitted`. An answer that gives no window has `noWindows` `no-event`.
   - `usageAllowed` is `ordinaryUsageAllowed`; where that is null and a snapshot's
     `rateLimitReachedType` is `rate_limit_reached`, `workspace_owner_usage_limit_reached` or
     `workspace_member_usage_limit_reached`, it is false; otherwise null.
   - `paidUsage` is given where a snapshot gives `credits`, `spendControlReached` or a
     `rateLimitReachedType` ending in `_credits_depleted`, a field present as null counting as
     given (IFC-052): `possible` is false where a snapshot gives `spendControlReached` true or such
     a `rateLimitReachedType`, else true where a snapshot's `credits` gives `hasCredits` or
     `unlimited` true, else false where `credits` is given with both false, else null; `inUse` and
     `resetsAt` are null, since no Codex field gives them.
   - Nothing else reaches a member or a text: not `balance`, `individualLimit`, `accountId`,
     `planType`, `limitName`, `normalModelSlug`, `rateLimitUpsell` or `rateLimitResetCredits`. No
     string holds an account, plan, amount, balance, limit or currency (DEC-099).
5. **The decision order and validity** (IFC-054, `admission-report.v1`, DEC-097, DEC-098). The
   hook decides on `usageAllowed` and `paidUsage.possible` from the read where it gave them, else
   from `limits.signals` where current; and on the read's windows where it answered, else on
   `limits.windows` that are current and not `unknown`. S is `staleAfterMinutes` times 60
   seconds; R is S less the age of the oldest value the answer rests on, at least 1. The first
   rule that applies decides; "`paidUsage` refuses" means `refuse` or `refuse-if-possible`.
   1. `paid-from-first-token`: `billing` is `paid-from-first-token` and `paidUsage` is not
      `allow`. Refused; lever `/admission/billing`; `lever-change`; S. It reads nothing, and
      gives `observedAt` null and `source` `{client: null, method: levers}`.
   2. `paid-possible`: `paidUsage` is `refuse-if-possible` and `possible` is true. Refused; lever
      `/admission/paidUsage`; `newer-report`; R.
   3. `included-spent`: `paidUsage` refuses, and `usageAllowed` is false or a window is reached.
      Refused; lever `/admission/paidUsage`. Where a reached window decides, `window` is that
      window, with `at-time`, valid until its reset, or `newer-report` and R where its reset is
      null; where `usageAllowed` false alone decides, `window` is null, `newer-report`, R.
   4. `threshold`: a window is at or over its `refuseAt`. Refused; lever
      `/admission/windows/<key>/refuseAt` for the key that gave it, escaped as RFC 6901 has it
      (`codex/*` is `codex~1*`); `window` that window; `at-time`, valid until its reset, or
      `newer-report` and R where its reset is null.
   5. `cannot-tell`: `usageAllowed` is not given or not current; or, under `refuse-if-possible`,
      `possible` is not; or a `default` `refuseAt` applies and windows were omitted; or the read
      failed. `cannotTell` is `read-failed` or `read-timed-out` for the read, `stale` where only an
      older value gives what is missing, else `not-reported`. Lever `/admission/whenUnknown`. Its
      `observedAt` is the spell: that of the newest `usageAllowed` other than null, the read's or
      `limits.signals`', or null. With `refuse`: refused, `newer-report`, valid 60 seconds after a
      failed read, S after a failed read whose `previous` was also a failed read's, and S
      otherwise. With `one-trial`: where `previous` is not a `cannot-tell` report under
      `one-trial` with the same `observedAt`, admitted by a single-use report (`singleUse` true,
      valid 0 seconds), so once per spell; else refused, `newer-report`, S. With `admit`:
      admitted, valid 60 seconds.
   6. `warning`: a window is at or over its `warnAt`. Admitted; lever
      `/admission/windows/<key>/warnAt`; `window` that window; R.
   7. `within-levers`: admitted; `lever` and `window` null; R.

   Where several windows meet rule 3, 4 or 6, the one with the latest reset decides, a null reset
   counting as latest. A validity until a reset is at least 1 and at most 604800 seconds. Each
   answer gives `paidUsage` as decision 4 maps it, or from `limits.signals`, each member null
   where nothing gives it; `observedAt` the time of the oldest value it rests on, but for rules 1
   and 5 as they say; `source` `{client, method: account/rateLimits/read}` where a read was made,
   `{client: null, method: limits}` where it rests on the kept limits alone, and rule 1's where
   that rule decides; `lifts` null where admitted; `validForSeconds` at most 604800; and
   `singleUse` false but for rule 5's trial. It never gives `paid-in-use`, since no Codex field
   says that paid usage is in use, or `never-observed`, since with no current limits it reads.
   It meets `admission-report.v1` and its five `allOf` rules.
6. **The control** (DEC-119, CTR-006, REV-007). The tool `set-admission` takes `levers` and
   `revision`, refuses any other argument as the other tools do, and succeeds with the text
   `admission levers accepted: the engine stores them, and the login's next admission ask reads
   them`. It applies nothing, keeps no copy, starts no client, writes no file and waits for no
   hook or sign-in in progress: the engine checks the values (REV-015, CTR-015's pair rule),
   stores exactly them (REV-007) and ends the login's report (IFC-054), and no one signs in again.
   The `admission` template is for a Conduit whose consumer is an Interface; the engine refuses
   to open one whose consumer is an Agent (CTR-015, order 321).
7. **The item, the exports and the override.**
   - `conduit.yaml` gains, after `wrapper-v5`, the item `login-v2`: `implements` decision 1's five
     hooks and `#set-admission.v1`; `command` `login`'s, with one more argument of yours after
     `--login-resource`; `plain: true` with no `keyed`, so the engine sends each of its calls
     plain, the admission ask among them (PKG-020; the plain-ask order); `tools` as `login`'s,
     with `admission` for `admission-hook.v1` and `set-admission` for `#set-admission.v1`. It
     lists those six tools. The `login` item stays as it is and lists four.
   - The exports gain, after `history.v1` and before `turn`, `codex-login.v2`,
     `set-admission.v1`, `login-admission.v1` and `admission`, so they still end with `turn`,
     `conversation` and `history`.
   - Three children receive `CODEX_REFRESH_TOKEN_URL_OVERRIDE`, with the shipped
     `REFRESH_BLOCKED` alone: the account check's, the usage-limit read's (since 0.2.4) and the
     admission hook's read. None receives `CODEX_REVOKE_TOKEN_URL_OVERRIDE`, and a value of either
     in the wrapper's own environment reaches no child. Each of the three only reads, with refresh
     blocked, so ruling 86 point 5's purpose holds for each: nothing sends a refresh token to an
     address Conduit did not choose. This reading is the coordinator's.
     `REFRESH_OVERRIDE_VARIABLE`'s doc comment in `src/lib.rs` names those three children in place
     of "the account check's child alone".
8. **The README.**
   - In the opening paragraph, "a login Resource Type" becomes "two login Resource Types", and the
     list gains a login-admission capability with `set-admission.v1`.
   - After `## The login Resource`, a section `## The .v2 login Resource`, for an operator and an
     Agent's author: the levers and their keys, with the values a ChatGPT Business seat takes
     under DEC-098, `{billing: included, paidUsage: refuse, whenUnknown: refuse,
     staleAfterMinutes: 15, windows: {default: {warnAt: 80, refuseAt: 90}}}`; when the hook
     reads, with the probe of 2026-11-24's times, overlap and login file, and that an answer from
     the kept limits reads nothing; a table of the field map, and what is left out; decision 4's
     window table, and that a window outside it is left out and counted, so under a `default`
     `refuseAt` it cannot tell; the decision order, with each reason's `lifts` and validity, a
     failed read refusing for 60 seconds and a second in a row for `staleAfterMinutes`, each
     lifting on a newer report; that a null signal is no answer, so a spent value lapses to
     "cannot tell" and never to "fine"; one trial per spell; that a login left idle until its
     access token lapses can fail every read, since refresh is blocked, as its account check can
     ([the accounts guide](../guides/accounts.md)): under `refuse` it stays held, each later ask
     reading again, and no turn runs to refresh the token; the hold then says "It cannot tell:
     the client's read failed." and that it lifts once a newer observation says otherwise, and it
     ends when root signs the login in again or a lever changes (`one-trial` admits one turn,
     which would refresh it); that no lever, report, limits member or text holds an amount
     (DEC-099); that the hook calls no method with an effect, and changes nothing but the
     client's own working files; one login per account per machine, each with its own report,
     ask, hold, status and levers, two machines' logins of one account reading the same usage and
     declared from one template so that their levers match, while a control tunes one login
     (DEC-121); the control and the `admission` template, for an Interface's client alone
     (DEC-119); and that no Agent names such a login until a later release's Agent Type lists
     `codex-login.v2` (CTR-015).
   - The override paragraph's first sentence names decision 7's three children in place of "The
     account check's child alone receives"; the rest stands.
   - Under `## The standard Conduit templates`, one sentence: from 0.2.7, `admission` grants
     `set-admission.v1` on a `codex-login.v2` login, to an Interface's client.
   - Last, `## Moving to 0.2.7`: install the archive and move the pin; `codex-login.v1` logins and
     their Agents keep working, unchecked, and their status says so (IFC-054); to guard an
     account on a machine, register a `codex-login.v2` Resource for it with its levers, sign it in
     once more (DEC-124), and open a Conduit to it from root's Interface with the `admission`
     template to tune them; its Agents move once a later release's Agent Type lists the Type:
     retire the `.v1` login's Agents, register them again under that Type naming the new login,
     then retire the `.v1` login.
9. **0.2.7** (PKG-025), as orders 260, 279 and 296 moved the package:
   - the version lines of `Cargo.toml`, `Cargo.lock`'s own line and `conduit.yaml`;
   - the copies under `conformance/fixtures/agents/agent-codex/`: `conduit.yaml` and
     `contracts.yaml` byte for byte, `contracts.tar.gz` by `make_archives` in write mode, and the
     README's `at version 0.2.7 (work order 322)`;
   - in `make_archives.rs`, the 0.2.0 surface leaves out the four new names too, so that the
     archive of `registration-agent-v2-account-hook-missing` and
     `conformance/fixtures/install-archives/digests.json` stay byte for byte;
   - the Codex pins and digests: `live-agents/fixture.json`, `engine/examples/s1/conduit.yaml`,
     `agents.rs`'s `("codex.v1", "0.2.6")`, the two `registration-agent-v2-*` cases'
     `codex-install.json`, the binding case's `conduit.json` and each `case.yaml`, the packages
     case's Codex install step gaining the four documents, by kind and name, as its documents 14
     to 17;
   - `docs/work-orders/322-declared.yaml`, as 296's. agent-claude-code and its copies stay as
     they are.
10. **Tests.** Write them first, run them on the unchanged code and report each failing line.
    Bound each wait at 60 seconds. Add to the fixture's `rate_limit_server` a log of each
    request's method and params and of the overrides its child saw; its scripted error answer,
    delay and end before the answer serve as they are.
    - In `tests/wrapper.rs`:
      - `admission_hook_reads_the_documented_shape` (decisions 2 to 4 and 7): a `login-v2` wrapper
        lists `account`, `admission`, `retire`, `set-admission`, `sign-in` and `sign-out`. With a
        login file planted and template values of both overrides in the wrapper's environment,
        `admission` is called with the Business seat's levers above, `limits` `{state: unknown,
        windows: []}` and `previous` null, against two answers. First, the shape Codex's
        app-server documentation gives: `ordinaryUsageAllowed` true, `rateLimitsByLimitId` with
        `codex` (a primary of 15 minutes at 40) and `codex_other` (60 minutes at 10),
        `rateLimits` the `codex` bucket, `credits` `{hasCredits: true, unlimited: false}` with a
        fake `balance`, and a fake `individualLimit`, `planType`, `limitName`, `accountId` and
        `rateLimitResetCredits`. Second, the probe's shape: one bucket, a weekly primary at 0, a
        null secondary, `credits` with both false and `spendControlReached` false. Each gives
        `within-levers` with decision 5's members and `validForSeconds` 899 or 900, and a limits
        member whose windows are `codex/codex/15m` and `codex/codex-other/60m`, then
        `codex/codex/10080m`, with `paidUsage` `{possible: true, inUse: null, resetsAt: null}`,
        then `possible` false, and no `windowsOmitted`. Each made one read, whose params were
        exactly `{"excludeResetCreditDetails": true}` and whose child held `REFRESH_BLOCKED` alone
        and no revoke override; the login file kept its bytes; and the result's whole wire text
        holds none of the fake values. Today `admission` is no tool.
      - `admission_hook_decides_on_kept_limits_without_reading` (decision 3): with `limits`
        observed 2 minutes ago, `signals.usageAllowed` true then and `codex/codex/15m` at 50, no
        client starts, `--version` included, and the answer is `within-levers` with
        `validForSeconds` 779 or 780 and `source` `{client: null, method: limits}`, and holds no
        limits member; with `newest` 2 minutes old but `signals.usageAllowed` 16 minutes old, a
        newer member having given it null, one read is made; and with all of it 16 minutes old,
        one read.
      - `admission_hook_follows_its_decision_order` (decision 5): one sub-case for each rule and
        branch, each giving its reason, `admit`, lever pointer and value, window ID, `cannotTell`,
        `lifts`, validity and `singleUse`: rule 1, reading nothing; `refuse-if-possible` with
        credits; `ordinaryUsageAllowed` false, then a window at 100 with a reset; a window at 92
        under `default` `refuseAt` 90; under `default` `{warnAt: 80, refuseAt: 90}` and
        `codex/codex/15m` `{refuseAt: 95}`, that window at 92 warning on
        `/admission/windows/default/warnAt`; under `codex/*` `{refuseAt: 50}`, the pointer
        `/admission/windows/codex~1*/refuseAt`; a bucket `codex_spark` and a `codex` window of
        120 minutes, both outside the table, counted in `windowsOmitted`, giving `not-reported`
        under a `default` `refuseAt`; a null `ordinaryUsageAllowed`; an error answer, then the
        same with that answer as `previous`; `one-trial` granting, refusing with the trial as
        `previous`, then granting on a newer `usageAllowed`; and `admit` beside `paidUsage`
        `allow`. Each answer has exactly `admission-report.v1`'s eleven members and keeps its five
        `allOf` rules.
      - `admission_read_times_out_and_stops_its_client` (decision 3): a read that answers after
        its bound, shortened for the test as `account_within` takes its deadline, gives
        `read-timed-out` under `refuse`, valid 60 seconds with `newer-report`, and its app-server
        process is gone once the stop's wait ends.
      - `set_admission_keeps_nothing_and_starts_nothing` (decision 6): the control succeeds with
        decision 6's text; no client starts and the login's home keeps its entries; a later
        `admission` call decides on the levers in its own input, not those sent to the control;
        an extra argument is refused.
    - In `tests/package.rs`, `codex_login_v2_keeps_its_shape` (decisions 1, 2 and 7): the Type's
      members as decision 1 gives them, with no `default` under `admission` and the `if`/`then`;
      the control's `changes`, `required` and no `settings`; the capability and the template
      listing `set-admission.v1` alone; the exports' order; and `login-v2`'s six tools.
    - In `engine/crates/shell/tests/agents.rs`, beside
      `codex_login_resource_registers_through_the_engine`:
      - `codex_login_v2_registers_through_the_engine` (decisions 1, 2 and 9): the packed archive
        installs, so CTR-015's install check passes; a project with a Pool's `codex-login.v2`
        Resource holding the Business seat's levers registers; one that adds a `codex.v5` Agent
        naming it is not accepted, with a diagnostic naming CTR-015, `codex.v5` and
        `codex-login.v2`; and one whose levers hold `whenUnknown` `admit` beside `paidUsage`
        `refuse` is not accepted. Today the Type is absent.
      - `codex_login_v2_admission_ask_reaches_the_hook` (decisions 3, 5 and 7; the plain-ask
        order): the packed agent-codex, its `login-v2` item given `--client-program` and the
        scripted client as `scripted_package` gives the Agent items, beside a package of the
        test's own, written in its temporary directory, whose one Agent Type states
        `loginResource` and lists `codex-login.v2` under `admission.loginTypes`, with an item the
        test answers; a Pool's `codex-login.v2` Resource with the Business seat's levers and a
        login file planted in its home; and an Agent of that Type naming it. One call on the
        Agent that starts model work makes the engine ask: the `login-v2` wrapper receives a plain
        `tools/call` of `admission` and no `server/discover`, its client answers the probe's
        shape, the login's status then holds that call's report, `within-levers` and `current`,
        and limits naming `codex/codex/10080m`, and the call is dispatched. Today the Type is
        absent.
    - `wrapper_v2_path_changes_only_the_program`'s item list gains `login-v2`, after
      `wrapper-v5`, and `wrapper_v5_is_wrapper_v4_with_history` reads `wrapper-v5` up to the
      next item, not to the file's end. Any other existing test changes only where it counts the
      package's exports, documents, items or version. Report each, and why.

## Start check

From the repository root. Any line that prints otherwise means stop, change nothing and report it.

```sh
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
x=packages/agent-codex; c=conformance/fixtures/agents/agent-codex
git status --short | wc -l | tr -d ' '  # 0
for n in 094 098 099 121 124; do sed -n "/^## DEC-$n, /,/^## DEC-/p" docs/decisions/log.md | grep -c '^Status: accepted, not done'; done | paste -sd' ' -  # 1 1 1 1 1
grep -c '^- id: CTR-015$' spec/promises/contracts.yaml; grep -c -e '^- id: IFC-052$' -e '^- id: IFC-054$' spec/interface/implementation.yaml  # 1, then 2
k engine/crates/core/src/admission_ask.rs '"levers":login["config"].pointer(place),' '"previous":admission::newest(&t.state, login_id)'; k engine/crates/core/src/explain.rs 'pub(crate) fn admission_warning(tool: &str, form: &Value) -> String {'  # 1 1, then 1: order 321's build
k engine/crates/core/src/admission_ask.rs '"state":"in-progress","plain":false,'  # 0: the plain-ask order; 1 before it
grep -lE 'admission:|admission-hook' $x/contracts.yaml | wc -l | tr -d ' '  # 0: the packages line
k $x/conduit.yaml 'version: 0.2.6' '- codex-login.v1' '- codex-login.v2' '- history.v1 - turn - conversation - history' 'wrapper-v5:' 'login-v2:' 'command: [bin/agent-codex, --login-resource]'  # 1 1 0 1 1 0 1: order 296's build
k $x/Cargo.toml 'version = "0.2.6"'; k $x/Cargo.lock 'name = "agent-codex" version = "0.2.6"'  # 1, then 1
k $x/src/lib.rs 'pub const REFRESH_BLOCKED: &str = "https://refresh.invalid/oauth/token";' '.env(REFRESH_OVERRIDE_VARIABLE, REFRESH_BLOCKED)' '"account/rateLimits/read",' "set on the account check's child alone" 'excludeResetCreditDetails' 'supportsLunaReserve'  # 1 1 1 1 0 0
k $x/src/main.rs '[flag] if flag == "--login-resource" => Mode::LoginResource,'  # 1
k $x/README.md "The account check's child alone receives" '## The login Resource' '## Moving to 0.2.6' '## Moving to 0.2.7' '## The .v2 login Resource'  # 1 1 1 0 0
k $x/tests/wrapper.rs 'async fn login_resource_hooks_keep_their_own_home()' 'async fn v2_refresh_override_reaches_only_the_account_check()'; grep -c 'fn rate_limit_server' $x/tests/fixtures/client.rs  # 1 1, then 1
k $x/tests/manifest.rs '"wrapper-v5",' '"login-v2",'  # 1 0
grep -rlE 'fn (admission_hook_|admission_read_|set_admission_|codex_login_v2_)' $x/tests engine/crates/shell/tests | wc -l | tr -d ' '  # 0
for f in conduit.yaml contracts.yaml; do cmp -s $x/$f $c/$f; printf '%s ' $?; done; D=$(shasum -a 256 $c/contracts.tar.gz | cut -c1-64); git grep -l "sha256:$D" | wc -l | tr -d ' '  # 0 0 7
k $c/README.md 'at version 0.2.6 (work order 296)'; k engine/examples/s1/conduit.yaml 'example.org/conduit/agent-codex: version: 0.2.6'  # 1, then 1
k engine/crates/shell/tests/agents.rs '("codex.v1", "0.2.6")' 'fn codex_login_resource_registers_through_the_engine()' 'fn scripted_package('  # 1 1 1
grep -c '"codex-login.v1"' engine/crates/conformance/examples/make_archives.rs  # 1
PYTHONDONTWRITEBYTECODE=1 python3 -c "import json; c=json.load(open('conformance/language/registration/agent-v2-packages/case.yaml')); print(*[len(s['expect']['reply']['package']['project']['documents']) for s in c['steps']])"  # 11 14
test -e docs/work-orders/322-declared.yaml; echo "declared $?"  # declared 1
```

## Scope

Change, in `packages/agent-codex/`: `contracts.yaml` (appended only), `conduit.yaml`, the version
lines of `Cargo.toml` and `Cargo.lock`, `README.md`, `src/`, and `tests/wrapper.rs`,
`tests/package.rs`, `tests/manifest.rs` and `tests/fixtures/client.rs`; the four files under
`conformance/fixtures/agents/agent-codex/`; `conformance/language/registration/live-agents/fixture.json`,
the two `agent-v2-*` cases' `case.yaml` and `codex-install.json`, and the binding case's
`conduit.json`; `engine/examples/s1/conduit.yaml`; `engine/crates/shell/tests/agents.rs`;
`engine/crates/conformance/examples/make_archives.rs`; and the new
`docs/work-orders/322-declared.yaml`. Change nothing else: not `spec/`, an engine source,
`engine/STANDING.md`, agent-claude-code or its copies, another case or fixture, `docs/` otherwise
(DEC-094 to DEC-124 stay not done), `experiments/` or a dependency. Report anything else that needs
changing.

## Done when

The first group prints otherwise today and passes after. The second group are guards, which pass
today and must still pass. Run each new test by name, once; then the package's tests and the
engine's `agents` tests once each, last.

```sh
export PYTHONDONTWRITEBYTECODE=1
k() { f=$1; shift; for p in "$@"; do tr -s ' \n' '  ' < "$f" | grep -oF -- "$p" | wc -l | tr -d ' '; done | paste -sd' ' -; }
ok='^test result: ok\. 1 passed'; x=packages/agent-codex
for t in admission_hook_reads_the_documented_shape admission_hook_decides_on_kept_limits_without_reading admission_hook_follows_its_decision_order admission_read_times_out_and_stops_its_client set_admission_keeps_nothing_and_starts_nothing; do (cd $x && CARGO_NET_OFFLINE=true cargo test --offline --release --test wrapper -- --exact "$t" 2>&1 | grep -c "$ok"); done  # 1 five times; 0 today
(cd $x && CARGO_NET_OFFLINE=true cargo test --offline --release --test package -- --exact codex_login_v2_keeps_its_shape 2>&1 | grep -c "$ok")  # 1; 0 today
for t in codex_login_v2_registers_through_the_engine codex_login_v2_admission_ask_reaches_the_hook; do (cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test agents -- --exact "$t" 2>&1 | grep -c "$ok"); done  # 1 twice; 0 twice today
k $x/conduit.yaml 'version: 0.2.7' 'login-v2:' 'command: [bin/agent-codex, --login-resource]' '- history.v1 - codex-login.v2 - set-admission.v1 - login-admission.v1 - admission - turn - conversation - history'  # 1 1 1 1; 0 0 1 0 today
grep -cE '^  name: (codex-login\.v2|set-admission\.v1|login-admission\.v1|admission)$' $x/contracts.yaml  # 4; 0 today
k $x/Cargo.toml 'version = "0.2.7"'; k $x/Cargo.lock 'name = "agent-codex" version = "0.2.7"'  # 1, then 1; 0 and 0 today
grep -rqF '"excludeResetCreditDetails"' $x/src; echo "params $?"  # params 0; params 1 today
k $x/src/lib.rs "set on the account check's child alone"  # 0; 1 today
k $x/README.md '## The .v2 login Resource' '## Moving to 0.2.7' "The account check's child alone receives"  # 1 1 0; 0 0 1 today
k $x/tests/manifest.rs '"wrapper-v5", "login-v2",'  # 1; 0 today
k conformance/fixtures/agents/agent-codex/README.md 'at version 0.2.7 (work order 322)'; k engine/examples/s1/conduit.yaml 'example.org/conduit/agent-codex: version: 0.2.7'  # 1, then 1; 0 and 0 today
k engine/crates/shell/tests/agents.rs '("codex.v1", "0.2.7")'  # 1; 0 today
python3 -c "import json; c=json.load(open('conformance/language/registration/agent-v2-packages/case.yaml')); print(*[len(s['expect']['reply']['package']['project']['documents']) for s in c['steps']])"  # 11 18; 11 14 today
out=$(/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/322-declared.yaml); rc=$?; printf '%s\n' "$out" | tail -n 2; echo "exit $rc"  # 0 undeclared, 0 errors; exit 0; today exit 2
```

```sh
export PYTHONDONTWRITEBYTECODE=1
x=packages/agent-codex; c=conformance/fixtures/agents/agent-codex
git diff -U0 HEAD -- $x/contracts.yaml | grep -c '^-[^-]'  # 0: no earlier line changes
for f in conduit.yaml contracts.yaml; do cmp -s $x/$f $c/$f; printf '%s ' $?; tar -xOzf $c/contracts.tar.gz $f | cmp -s - $x/$f; printf '%s ' $?; done; D=$(shasum -a 256 $c/contracts.tar.gz | cut -c1-64); git grep -l "sha256:$D" | wc -l | tr -d ' '  # 0 0 0 0 7
git diff --quiet HEAD -- packages/agent-claude-code conformance/fixtures/agents/agent-claude-code conformance/fixtures/install-archives/digests.json; echo "unchanged $?"  # unchanged 0
(cd engine && cargo run --offline --release -p conduit-conformance --example make_archives -- --check 2>&1 | tail -n 1)  # the same line as before your change
for v in registration-live-agents registration-agent-v2-packages registration-agent-v2-account-binding registration-agent-v2-account-hook-missing; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. $v 2>&1 | grep -c "^PASS $v "); done  # 1 four times
grep -rhoE 'supportsLunaReserve|rateLimitResetCredit/consume|sendAddCreditsNudgeEmail' $x/src | wc -l | tr -d ' '  # 0
(cd $x && cargo fmt --check && CARGO_NET_OFFLINE=true cargo clippy --offline --all-targets -- -D warnings >/dev/null 2>&1); echo "package lint $?"  # package lint 0
(cd engine && cargo fmt --all -- --check && cargo clippy --offline -p conduit-shell -p conduit-conformance --all-targets -- -D warnings >/dev/null 2>&1); echo "engine lint $?"  # engine lint 0
n=$(git ls-files -o --exclude-standard -- packages/agent-codex docs/work-orders); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
python3 tools/check_docs.py | tail -1  # Errors: 0
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
python3 tools/check_private_paths.py | tail -1  # Errors: 0
python3 tools/set_names.py --check | grep -oE 'Errors: [0-9]+$'  # Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(packages/agent-codex/(Cargo\.(toml|lock)|conduit\.yaml|contracts\.yaml|README\.md|src/[a-z_/]+\.rs|tests/(wrapper|package|manifest|fixtures/client)\.rs)|conformance/fixtures/agents/agent-codex/(conduit\.yaml|contracts\.yaml|contracts\.tar\.gz|README\.md)|conformance/language/registration/(live-agents/fixture\.json|agent-v2-packages/(case\.yaml|codex-install\.json)|agent-v2-account-binding/(case\.yaml|codex-install\.json|conduit\.json))|engine/examples/s1/conduit\.yaml|engine/crates/(shell/tests/agents|conformance/examples/make_archives)\.rs|docs/work-orders/322-declared\.yaml)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd $x && CARGO_NET_OFFLINE=true cargo test --offline --release 2>&1 | grep -E '^(test result|error)' | cut -d. -f1 | sort -u)  # test result: ok, the package's tests, once, last
(cd engine && CARGO_NET_OFFLINE=true cargo test --offline --release -p conduit-shell --test agents 2>&1 | grep -c '^test result: ok\.')  # 1: the engine's Agent package tests, once, last
```

**In two halves.** The order is dispatched as 322a, then 322b on 322a's build. Each half changes
only the files of its own decisions within Scope, and runs this Start check and Done when with
these differences.

- 322a: decisions 3 to 6, decision 7's last bullet, the five tests in `tests/wrapper.rs` and the
  fixture. It changes no `conduit.yaml`, `contracts.yaml`, version line, README, copy, pin, case,
  `make_archives.rs` or `agents.rs`, and writes no `322-declared.yaml`: the wrapper serves the six
  tools when started as decision 7's item will start it, and `login`'s command still serves four.
  It needs nothing of the plain-ask order, so its Start check skips that line. In its Done when,
  of the first group, only the wrapper loop, the `params` line and the doc-comment line change;
  the other lines print their values of today, and the vectors line is not run. Every guard runs
  as written; the engine `agents` tests run, though unchanged.
- 322b: decisions 1, 2, 7's first two bullets, 8 and 9, and the tests in `tests/package.rs`,
  `tests/manifest.rs` and `agents.rs`. In its Start check, the `src/lib.rs` line and the
  test-name line print 322a's values (the doc comment's count `0`, `excludeResetCreditDetails`'s
  at least `1`, the test names `1`): report them as they print and go on. In its Done when, the
  wrapper loop, the `params` line and the doc-comment line give their values after from the start.

## What follows

- **`codex.v6`**, the next order: `codex.v5` with `admission.loginTypes: [codex-login.v2]`, its
  turns unchanged (DEC-120), released as 0.2.8, with a test through the engine that a turn on an
  Agent of such a login waits for this hook's ask and is decided on its answer.
- **`account-home.v2` (order 323) and `claude-code.v6`** in agent-claude-code, on the probe's
  Claude results.
- **The CLI's admission view, then the dogfood's dated amendment:** the team-seat logins
  registered under the new Types with DEC-098's levers and signed in once more at one sitting
  (DEC-124), a Conduit from root's Interface to each login's control and none from an Agent
  (DEC-119), and a second machine's login of an account declared from the same template
  (DEC-121).
- **The override reading** of decision 7 stands unless the owner strikes it.

## Record

Run on 2026-11-30 through Conduit itself, in Pacific time, on `main` at 661af903, with the
dogfood's engine re-pinned to that commit that morning. Drafted and checked by the coordinator's
Workflow; built and read on the team seats (DEC-179, DEC-180). A first attempt, on 2026-11-25,
stopped at 322a's start check on the guard's stack, where order 296's baseline was missing, and
changed nothing.

**Worker-4's turns** built 322a, 09:56 to 10:34, and 322b, 10:34 to 11:09, released as
agent-codex 0.2.7. Its own choices: IFC-054's null-signal requirement applied over decision 5's
fallback and order wording, so a null included-usage observation gives `cannot-tell` rather than
an older signal or another refusal; `limit-report.v1`'s omission shape, an omitted count without
`noWindows` when every window is omitted; more than 64 omitted windows read as `read-failed`
rather than a smaller count; conservative aggregation across snapshots, where a false
included-usage signal wins and spend control or depletion wins over available credits;
`--admission` as the launch argument and `src/admission.rs` for the read and the policy; kept
observation times to the fractional second, with existing dependencies only; an empty login-file
placeholder to check unchanged bytes without reading a credential; and cargo run one command at a
time, offline. 322b accepted the split's expected start-check differences and left the
coordinator's order file as the scope guard's one expected exception.

**Two blind reads**, at 11:10. The Codex verifier, `root-verifier-4.turn.v1`, asked for one must:
a kept observation whose included-usage signal was null could admit work under
`whenUnknown: refuse`, since the null-signal rule applied to a fresh read alone and the kept path
reused an older true signal (`src/admission.rs`); a scripted wrapper reproduced the admit. The
Claude reader, `root-reader-a.turn.v1`, asked for no must, five shoulds and two nits, all in the
package README: the lever list did not say what each value does, or that an admitted turn runs to
its end; nothing said what a held or warned caller sees (PND-016, IFC-054); the null signal's
consequence under `one-trial` was not stated; `set-admission`'s `levers` read as a partial update,
though a value replaces all five; and where the limits member sits, and when it is absent, was
wrong or missing. The nits were a doubled conjunction and an unwrapped line.

**One fix turn** by worker-4, 11:16 to 11:34, answered all eight findings. A kept observation now
takes the null-signal rule as a fresh one does, keeping the no-read path and the billing-only
precedence, with a regression test that failed before the fix and passes after it; the README took
the shoulds and the nits. The archive fixtures' digests stand, since neither archive holds the
README; the native archive was rebuilt.

**The confined re-read**, by verifier-4 in a fresh conversation, 11:35 to 11:40, passed with no
finding: the must is fixed for fresh and kept observations, including those kept before the fix
and across restarts, and the digests, fixtures and pins agree.

**The coordinator's rulings and choices.** The must stands: a kept observation is decided exactly
as a fresh one. Every should and nit was accepted. The coordinator's slip: before the first turn,
a turn with an empty message reached worker-4 at 09:48 and ended unknown after 13 seconds, with no
order text sent; the slot was rebuilt fresh before 322a.

**Leftover shoulds:** none.

The gate's run on the squash is the coordinator's, at the merge.
