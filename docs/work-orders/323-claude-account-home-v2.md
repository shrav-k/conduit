# Work order 323: the Claude Code account home's `.v2` carries the usage levers, an admission hook that decides from its Agents' reported usage and one `/usage` read, and a control, released as agent-claude-code 0.2.6 (DEC-093, DEC-094, DEC-098, DEC-099, DEC-124, the usage guard's P3)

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
list or sweep no store but one a test makes in a temporary directory: never the dogfood's. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute
local path, user, machine or account name, or private repository name.

One rule above changes for this order alone: decision 9's release changes the fixtures of three
registration cases, as order 279's did, so `vectors` lists each of those cases, its promises and
whether it passes. No case's expectations change otherwise, and you add no case.

## What and why

**The owner's words.**
[DEC-093](../decisions/log.md#dec-093-2026-11-23-the-usage-guard-is-a-feature-conduit-offers-declared-on-the-login-resource-with-explicit-flags):
"this guard should be something conduit offers", "on the login resource", "we should have an
explicit flag for this, and flags for allowing for usage credits etc".
[DEC-094](../decisions/log.md#dec-094-2026-11-23-usage-is-self-reported-by-packages-and-the-engine-trusts-the-report):
"the codex package itself should define how to calculate usage statistics and levers. Conduit
specifies what must be reported and what contracts must be upheld. The engine then trusts this
reporting"; this order is that for the Claude login.
[DEC-098](../decisions/log.md#dec-098-2026-11-23-an-unknown-usage-report-is-decided-per-account-kind),
"Per account kind (Recommended)": Claude logins allow one warned trial, stale after 60 minutes,
as levers. [DEC-099](../decisions/log.md#dec-099-2026-11-23-a-guarded-hold-tells-the-caller-everything-but-amounts),
"Accept (Recommended)": everything but amounts.
[DEC-120](../decisions/log.md#dec-120-2026-11-23-the-guard-checks-before-each-turn-and-a-started-turn-runs-to-its-end):
"I don't want to modify how the models operate just police their usage".
[DEC-121](../decisions/log.md#dec-121-2026-11-23-one-login-resource-per-machine-each-with-its-own-levers):
"Per machine is fine, if it's a shared account there should be no drift since it should have the
same value queried under the hood right?".
[DEC-124](../decisions/log.md#dec-124-2026-11-23-the-levers-come-on-new-type-versions), "New
Type versions (Recommended)": `account-home.v2` carries the levers, the admission hook and its
control, and a login on `.v1` stays unchecked. DEC-096, DEC-097 and
[DEC-119](../decisions/log.md#dec-119-2026-11-23-no-agent-tunes-a-logins-usage-levers) ("Not
Agents, ever (Recommended)") stand behind decisions 2 and 6, and DEC-166, as DEC-180 on `main`
amends it, puts the guard's orders first on pairs 1 and 2.

**Today**, on order 321's build (`main` with the decision log through DEC-157, the builds of
orders 307 and 314 to 321, and the log's DEC-158 to DEC-171), the engine asks a guarded login's
`admission-hook.v1` with `{levers, limits, previous}` (`admission_ask.rs`), keeps its answer and
decides each call that starts model work on it (IFC-054, PND-016). No package states `admission`.
agent-claude-code 0.2.5's `account-home.v1` states none, so its logins are unchecked. Its `login`
item lists `account`, `retire`, `sign-in` and `sign-out`; every Agent launch passes
`--disable-slash-commands`; nothing in the package reads `/usage` or reports a limits member.

**The probe of 2026-11-24** ran `/usage` once on the Team seat, with Claude Code 2.1.318 in
stream-json, as the Agents run. It made no model work (API time 0) and answered in 1.7 s. It
carried a `usage_report` with three `rate_limits.limits` rows (kinds `session`, `weekly_all` and
`weekly_scoped`, the last scoped to a model) and `rate_limits.extra_usage` with `is_enabled` true
and `monthly_limit` null. No last-known note appeared. The client wrote its own working files in
the home (`.claude.json` changed; `cache`, `projects` and `sessions` added). So the read works
and `usageRead: when-stale` is offered. And the seat's extra usage is on with no monthly limit
of the seat's own: once included usage is spent, a turn there bills the organization's credits.
The seat's `paidUsage` must refuse, which decision 4 enforces once root declares it.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 1, an
Agent is a participant: no lever, report or read reaches an Agent's turn, and every Agent launch
stays byte for byte (DEC-120); 3, a shared thing is owned once: the read runs in the login's one
account home, copies no credential and adds no per-Agent copy, and each machine's login is its
own Resource, not a copy (DEC-121); 4, nothing assumes a vendor: the vendor's fields stay in this
package's README (DEC-105); 7, attributable: the engine keeps the hook's answer and the read's
limits member in the hook's end record (IFC-054, IFC-052); 9, the guard says it is mediated: the
package reports what the client gave, the engine trusts it (DEC-094), and the README says so. At
risk, 6, nothing starts model work implicitly: the read is a client start that the engine's ask
causes. The probe found it starts no model work, and decision 5 stops it at the first sign of
any. In use, none: no store holds an `account-home.v2` login before the sitting (DEC-124), and
the team seats take turns unguarded under DEC-179, a later log entry on `main`.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
CTR-015 requires `admission-hook.v1` of a Type stating `admission`, and DEC-124 puts it on
`account-home.v2`. By existing practice, a Kubernetes validating admission webhook decides a request
the API server then trusts, bounded by `timeoutSeconds`, with a `failurePolicy` where it cannot
answer, as `whenUnknown` is here; LiteLLM's `soft_budget` warns below `max_budget`, as `warnAt`
below `refuseAt`. The read is the vendor's own `/usage` command, run as the client runs it. Not
taken: a direct call to the vendor's usage endpoint (it needs the login's token outside the client,
a credential copy, test 3); a read on every call (the endpoint is rate limited: a read comes only
with an ask, and an ask only once no report is current, so the report's validity bounds the reads);
the local `stats-cache.json` (totals, no limits); a `models` lever or a stop mid-turn (DEC-120); a
lever that is an amount, such as a credit cap (DEC-099, CTR-015); and a cap on turns per Conduit,
which DEC-118 leaves to v1.

**When it runs.** It stacks on orders 307 and 314 to 321 and runs on 321's build, commit
`45d3480555f0a3d3dc90fd58438641e7cb89c8ee`, until they merge, then on `main`. It is dispatched
in two halves from the start, each through Conduit with its own Codex worker turn, the blind
Codex verifier and the Claude reader at once, one fix turn and the gate (DEC-046, DEC-071,
DEC-033): 323a, the Type, the hook's decision, the control and the release (decisions 1 to 4 and
6 to 9, tests 1 to 4 and 7), under which `usageRead: when-stale` decides as `never`; and 323b, on
323a's branch, the `/usage` read (decision 5, its README parts, tests 5 and 6). Orders 320 and
321, of a like size, were split so. *In two halves*, after the Done when, gives each half's
differences; where the coordinator dispatches the order whole, the Done when holds as written.
Nothing installs 0.2.6 before both halves merge. By ruling 89, each decision says what must hold;
how is yours. The coordinator's choices, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)): the names
`set-admission.v1` (the design's proposal), `admission-controls.v1`, the `admission` template,
the `login-v2` item and its two tools; the levers' ranges and the window keys allowed; thresholds
merged per member; a window over a threshold standing until its reset (decision 4); `allow`
refusing nothing for spent included usage alone; `refuse-if-possible` asking a current
`possible`, and taking a current `inUse` true as possible; a refusal that lifts on a newer report
holding until one comes; the validity table; the `source.method` words; the read's command as the
probe's less `--model`, its 20-second deadline and its fixed directory; a read counted as
observed 60 minutes before it, since the vendor's text says `/usage` may show the bars it loaded
within the past 60 minutes and a fresh read cannot be told from those; the reading that a refresh
by the read, if the client makes one, updates the one home every Agent of the login uses, as a
turn's does; the release as 0.2.6; the README's words; the test names.

**Shared files.** The guard's P1 order (`codex-login.v2` in `packages/agent-codex`) may run beside
this one and changes the same release files: `make_archives.rs`, `agents.rs`'s pins,
`engine/examples/s1/conduit.yaml`, `live-agents/fixture.json` and the two `agent-v2-*` cases. The
later to merge rebases, keeps both, regenerates the archives with `make_archives` in write mode
and reruns `vector_delta.py` with its declared file. The Start check and Done when count the
Claude Code package's own lines alone, so they hold whichever merges first. The guard's P4 order
(`claude-code.v6`) follows on this order's branch.

**Stop rule.** Stop, change nothing further, and report only for a contradiction between promises
(give both), a step needing a change outside Scope (give its failing line), a file outside Scope
that must change, or an engine install or registration that refuses `account-home.v2` for a cause
this order does not name (give the diagnostic). Where this order's wording contradicts a promise
it does not change, the promise governs: apply it and list it under `own_choices`, with every
choice no decision governs.

## The decisions

Read first CTR-006, CTR-013, CTR-015, IFC-006, IFC-052, IFC-053, IFC-054, PND-016, REV-007,
REV-015, NAM-024, PKG-025, PKG-031 and OBS-006; the core schemas `admission-report.v1`,
`limit-report.v1` and `limit-status.v1` (`spec/core/results.yaml`) and `admission-hook.v1`
(`spec/core/operations.yaml`); the example `CTR-015-admission-login.yaml`; orders
[279](279-vendor-client-named-and-checked.md) (its decision 6) and
[321](321-engine-guard-e2b.md) (its What follows). In the package: `account-home.v1` in
`contracts.yaml`, the `login` item in `conduit.yaml`, `Wrapper` in `main.rs`, `account_status` in
`sign_in.rs`, `client_command`, `ClientTree` and `arguments` in `lib.rs`, `usage.rs`,
`limit::utc`, `tests/fixtures/client.rs`, and in `tests/wrapper.rs` `LoginTestWrapper` and
`login_resource_hooks_keep_the_account_home`. In the engine: `make_archives.rs` and `agents.rs`'s
`claude_account_home_registers_through_the_engine`. *S* is the levers' `staleAfterMinutes`, and
*now* the hook's own clock when it answers.

1. **The Type `account-home.v2`** (CTR-015, DEC-124, NAM-024). At the end of `contracts.yaml`, in
   this order: the Operation `set-admission.v1` (decision 6); the Capability
   `admission-controls.v1`, operations `['#set-admission.v1']`; the Conduit `admission`,
   capability `'#admission-controls.v1'`, operations `['#set-admission.v1']`; and the Type
   `account-home.v2`. The Type is `account-home.v1`'s document with these changes alone:
   - the name; the description gains, after its last sentence: "It states `admission`: the
     engine decides each call that starts model work on an Agent of it on its admission hook's
     current report, and asks the hook, with the levers at `admission`, when none is current
     (CTR-015, PND-016). The hook decides from the usage its Agents' turns reported and, under
     `usageRead: when-stale`, from one `/usage` read in the account home that starts no model
     work. The README gives the levers, the decision order and the read.";
   - the schema gains `admission` (decision 2), and `required` becomes `[account, admission]`;
   - `requires` gains `'github.com/shrav-k/conduit/core#admission-hook.v1'` last;
   - `implementation` maps the four hooks, the admission hook and `'#set-admission.v1'`, each to
     `'#login-v2'`;
   - it gains `admission: {levers: /admission, control: '#set-admission.v1'}`,
     `controls: ['#set-admission.v1']` and `offers: ['#admission-controls.v1']`.

   `signIn` and `records` stay as `.v1`'s. Every earlier document stays byte for byte.
   `conduit.yaml`'s `exports` gains, after `claude-code.v5`, `set-admission.v1`,
   `admission-controls.v1`, `admission` and `account-home.v2`.
2. **The levers** (CTR-015, DEC-093, DEC-096 to DEC-099, DEC-120). Under the Type's
   `schema.properties`, beside `account`, exactly:

   ```yaml
      admission:
        type: object
        properties:
          billing: {enum: [included, paid-from-first-token]}
          paidUsage: {enum: [allow, refuse, refuse-if-possible]}
          whenUnknown: {enum: [refuse, one-trial, admit]}
          staleAfterMinutes: {type: integer, minimum: 1, maximum: 1440}
          usageRead: {enum: [never, when-stale]}
          windows:
            type: object
            propertyNames: {pattern: '^(default|claude/\*|claude/(all|opus|sonnet)/\*|claude/all/300m|claude/(all|opus|sonnet)/10080m)$'}
            additionalProperties:
              type: object
              properties:
                warnAt: {type: number, exclusiveMinimum: 0, maximum: 100}
                refuseAt: {type: number, exclusiveMinimum: 0, maximum: 100}
              minProperties: 1
              additionalProperties: false
        required: [billing, paidUsage, whenUnknown, staleAfterMinutes, usageRead, windows]
        additionalProperties: false
        if: {properties: {whenUnknown: {const: admit}}, required: [whenUnknown]}
        then: {properties: {paidUsage: {const: allow}}}
   ```

   No `default` stands at or under `/admission`. No lever is an amount (DEC-099).
3. **The item `login-v2`** (CTR-013, CTR-015, IFC-006). `conduit.yaml` gains, right after `login`
   and before `wrapper-v3`, the item `login-v2` (`claude_code_v5_keeps_its_shape` reads all that
   follows `wrapper-v5:` as that item, so nothing may follow it): `implements` the four hooks of
   `login`, then `'github.com/shrav-k/conduit/core#admission-hook.v1'` and `'#set-admission.v1'`;
   the same binary with an argument of yours that selects this login; `plain: true`; no
   `environment`; `tools` as `login`'s, plus `admission` for the hook and `set-admission` for the
   control. The levers reach the hook only as its input (CTR-015). The `login` item, its argument
   and its four tools stay as they are, so an `account-home.v1` login runs as today.
4. **The hook's decision** (IFC-054, CTR-015, DEC-094, DEC-098, DEC-099). The tool `admission`
   takes `admission-hook.v1`'s input and answers `structuredContent` `{admission: <report>}`,
   that JSON as its one text block, `isError` false, the report meeting `admission-report.v1`.
   Input it cannot read fails the call with one fixed text that quotes nothing, and gives no
   report. Decision 5 runs first where it applies. Then:
   - *Current*: an observation younger than S minutes. *Included usage* is
     `limits.signals.usageAllowed`. A window's thresholds are merged per member: each of `warnAt`
     and `refuseAt` from the most specific key stating it, the exact ID, then `claude/<x>/*`, then
     `claude/*`, then `default`. A window *stands* while its newest observation is current, or,
     whatever its age, while its `resetsAt` is given and later than now: a used share does not
     fall before its window resets. A window whose `state` is `unknown` decides nothing.
   - In this order, the first that holds decides. Where several windows qualify, the one whose
     reset is latest decides (a null reset counts as latest), then the lowest ID.

     | # | `reason` | When | `admit` | `lever` | `window` | `lifts` |
     | --- | --- | --- | --- | --- | --- | --- |
     | 1 | `paid-from-first-token` | `billing` is `paid-from-first-token` and `paidUsage` is not `allow` | false | `/admission/billing` | null | `lever-change` |
     | 2 | `paid-possible` | `paidUsage` is `refuse-if-possible`, and a current `possible` or `inUse` is true (paid usage in use is possible) | false | `/admission/paidUsage` | null | `newer-report` |
     | 3 | `paid-in-use` | `paidUsage` is `refuse` and a current `inUse` is true | false | `/admission/paidUsage` | null | `at-time` at its `resetsAt` where given and later than now, else `newer-report` |
     | 4 | `included-spent` | `paidUsage` is `refuse` or `refuse-if-possible`, and included usage is current and false or a standing window is reached (`state` `reached` or `usedPercent` at 100 or more) | false | `/admission/paidUsage` | the reached window, or null | `at-time` at that window's reset where given, else `newer-report` |
     | 5 | `threshold` | a standing window's `usedPercent` is at or above its merged `refuseAt` | false | `/admission/windows/<key>/refuseAt` | that window | `at-time` at its reset where given, else `newer-report` |
     | 6 | `cannot-tell` | decision 5's read failed; or included usage is absent or not current; or a window with a merged `refuseAt` has a null `usedPercent` and is not reached; or `windowsOmitted` is given while a `default` `refuseAt` applies; or `paidUsage` is `refuse-if-possible` and no current `possible` is given | by `whenUnknown` | `/admission/whenUnknown` | null | a "yes": null; a "no" (under `refuse` or `one-trial`, in either `usageRead` mode): `newer-report` |
     | 7 | `warning` | a standing window's `usedPercent` is at or above its merged `warnAt` | true | `/admission/windows/<key>/warnAt` | that window | null |
     | 8 | `within-levers` | otherwise | true | null | null | null |

   - Rows 1 to 4 keep `admission-report.v1`'s meanings: `paid-in-use` under `refuse` alone,
     `included-spent` and `paid-from-first-token` where `paidUsage` refuses (`refuse` or
     `refuse-if-possible`). Under `allow`, spent included usage refuses nothing by itself, since
     paid usage is allowed: rows 5 to 8 decide, and a reached window still refuses at row 5
     where a merged `refuseAt` applies.
   - `<key>` is the key that gave the threshold, escaped as RFC 6901 escapes it, so
     `claude/opus/*` is `/admission/windows/claude~1opus~1*/refuseAt`. `lever.value` is the
     lever's value. `window` is `{id, usedPercent, resetsAt}` of the deciding window.
   - `cannotTell`, for 6 alone, is the first that holds of: `read-failed` or `read-timed-out`
     from decision 5; `never-observed` where `limits.state` is `unknown` and nothing was read;
     `stale` where the needed value was given but is not current; `not-reported` otherwise.
   - *One trial per spell* (DEC-098). The spell's key is `signals.usageAllowed.observedAt`, or
     null. Under `one-trial`, row 6 gives a trial (`admit` true, `singleUse` true,
     `validForSeconds` 0) unless `previous` is a `cannot-tell` report whose lever is
     `/admission/whenUnknown` at `one-trial` and whose `observedAt` equals the key; then "no".
     Under `refuse` it is "no"; under `admit`, "yes". A "no" lifts on a newer report in either
     `usageRead` mode: a newer `usageAllowed`, from a turn's limits member, starts a new spell.
     A read never ends it, since a read gives no `usageAllowed` (decision 5).
   - *A refusal holds until a newer report* (IFC-054's `newer-report`). Where `previous` is a
     refusal on rows 2 to 5 whose `lifts` is `newer-report`, the value it was decided on (its
     `window`, or else its row's signal) decides rows 2 to 5 as if current while `limits` still
     gives it at `previous`'s `observedAt`. A newer observation of it decides as usual. So such a
     refusal never lapses to row 6, to a trial or to a "yes" while no newer report comes, under
     any `whenUnknown`. An `at-time` refusal is not held: it lifts at its reset.
   - `validForSeconds`, at least 1 and at most 604800 but for a trial: on rows 7 and 8, S × 60
     less the included usage's age; `at-time`, the seconds to that reset; otherwise on rows 2 to
     5, S × 60 less the deciding value's age, or S × 60 on a held refusal; on rows 1 and 6, S ×
     60; and after a read that failed, 60, or S × 60 where `previous` also gave `read-failed` or
     `read-timed-out`.
   - `observedAt`: null on row 1; the deciding window's or signal's `observedAt` on rows 2 to 5
     and 7; the included usage's on 8; the spell's key on 6. `source`: method `/usage` with the
     read's client and version where decision 5 read in this call, else method `limits`, or
     `levers` on row 1, with `client` null. `paidUsage`: the newest `possible` and `inUse` values
     and the `inUse` signal's `resetsAt` (else `possible`'s), each null where none was given.
   - Nothing in the report names an amount, a balance, a credit or a currency. Without a read,
     the hook starts no process and opens no file.
5. **The `/usage` read** (the probe of 2026-11-24; IFC-052, CTR-015, preservation test 6).
   - **When.** Only under `usageRead: when-stale`, where row 1 does not hold and no window or
     signal in `limits` is current (or `limits.state` is `unknown`), once per call; a value held
     under decision 4's hold rule is not current here. Never under `never`.
   - **How.** The client as the account hook finds it (`client_command`), with the login's account
     home as `CLAUDE_CONFIG_DIR` and the hooks' environment, run as its own process group in the
     session's tree (so retirement and shutdown stop it), with exactly these arguments: `--print
     --input-format stream-json --output-format stream-json --verbose --include-partial-messages
     --no-session-persistence --setting-sources "" --settings <file> --strict-mcp-config --tools
     ""`. So no `--model`, `--mcp-config` or `--disable-slash-commands`. Its working directory is
     one fixed path under the run's working directory, the same on every read of the login, that
     holds nothing else and is never the account home, made for the read (0700) and removed after
     it: the client keys the working files it keeps in the account home by working directory, so a
     new path on each read would add an entry to the shared home each time. `<file>` is
     `settings.json` there (0600), `{"disableAllHooks":true}`. Its standard input gets one line, the
     frame a turn sends, with content `/usage`. The read takes the first `usage_report` member at
     any depth of a line, and the client's version from the `system` `init` event's
     `claude_code_version`, as `usage.rs` does. After the `result` line, it closes standard input,
     waits at most two seconds and stops the group, as the account hook's status is stopped. Its
     deadline is 20 seconds from the start, inside DL21's 30, so the hook answers before the
     engine's wait ends; a test may shorten it, as `account_within` does.
   - **Model work stops it.** The first of these stops the group at once and the read fails: a
     `stream_event`; a `system` event with subtype `api_retry`; an `assistant` event whose
     `message.usage` gives a positive token count; a `result` with a positive token count in
     `usage`, an entry in `modelUsage`, a positive `total_cost_usd` or a positive
     `duration_api_ms`. These values are read as signs alone and never reported.
   - **Fails**, as `read-failed`: the client did not start or exited before its result; a line is
     not JSON, not UTF-8 or longer than 1 MiB; a sign of model work; no `usage_report`; no version;
     `rate_limits` null or not an object; no row in `rate_limits.limits`. As `read-timed-out`: the
     deadline passed. A failed read gives no limits member.
   - **The member.** A read that succeeds puts on the hook's result, in `_meta` under
     `io.github.shrav-k.conduit/limits`, one `limit-report.v1` (IFC-052): `client` `{name: claude,
     version}`; `method` `/usage`; `observedAt` the time the report was read less 60 minutes, since
     the vendor's text says `/usage` may show the bars it loaded within the past 60 minutes, no
     last-known note was found, and a fresh read cannot be told from a last-known one;
     `usageAllowed` null, since `/usage` gives no included-usage signal. Rows: `session` is
     `claude/all/300m` (300 minutes); `weekly_all` is `claude/all/10080m` (10080); `weekly_scoped`
     whose `scope.surface` is null and one of whose strings under `scope.model` holds `opus`, ASCII
     case ignored, and none `sonnet`, is `claude/opus/10080m`, scope `opus`, and the same for
     `sonnet`. Every other row, and a second row of one ID, is left out and counted in
     `windowsOmitted` (at most 64; absent at 0). `windowMinutes` comes from this table;
     `usedPercent` is `percent` where it is a number at least 0, else null; `resetsAt` is
     `resets_at` in RFC 3339 UTC where it reads as an RFC 3339 time, else null; `state` is `reached`
     at a `percent` of 100 or more, else `warning` where `severity` is `warning` or `critical`, else
     `allowed`; `scope` is null for `all`. Where `usage_report.rate_limits.extra_usage` (a member of
     `rate_limits`, beside `limits`) is an object, `paidUsage` is `{possible: is_enabled where
     boolean else null, inUse: null, resetsAt: null}`; else it is absent. Nothing else is copied: no
     `group`, `is_active`, `used_credits`, `monthly_limit`, `utilization`, `currency` or client text
     reaches the member, the report, a diagnostic or standard error.
   - **Deciding on it.** Decision 4 then decides on `limits` with the read joined as the newest
     member: a window of the read replaces that ID's where its `observedAt` is later, its
     `possible` likewise, and its `windowsOmitted` counts where it is newer than
     `limits.newest`.
6. **The control `set-admission.v1`** (CTR-006, CTR-015, REV-007, DEC-119, DEC-169). The Operation:
   description "Set this login's usage levers at `/admission` (CTR-015, REV-007). A value stored
   there ends the login's report (IFC-054). No Agent may hold it (DEC-119)."; `startsModelWork:
   false`; `changes: {levers: /admission}`; `inputSchema` an object of `levers` (`{type: object}`)
   and `revision` (`{$ref: github.com/shrav-k/conduit/core#revision.v1}`), both required, nothing
   else; no output `settings`. The tool `set-admission` succeeds with one fixed text the README
   gives, starts no process, reads and writes no file and keeps no copy; arguments it cannot read
   are invalid parameters.
7. **What stays** (DEC-120, IFC-006, DEC-124). No Agent Type, wrapper item, turn argument,
   environment value or run file changes: every Agent launch keeps `--disable-slash-commands`,
   and nothing of the guard reaches a turn. `account-home.v1`, `login` and their tests stay.
   `claude-code.v5` does not list `account-home.v2`, so a `.v5` Agent naming a `.v2` login is
   invalid (CTR-015) until a later release's `.v6` lists it.
8. **The README.** Wrap at its width. Its first paragraph counts two account home Types, a
   control with its capability and template, and names `login-v2`'s two tools. After
   `## The account home Resource`, a section `## The .v2 account home and its usage guard` states:
   - the levers, each with its words and meaning, required and with no default; the pair rule;
     "No lever is an amount of money or credits, a balance or a currency.";
   - the window table, for both sources: decision 5's rows, and the rows a listing Agent Type's
     turns report from each `rate_limit_event` (the `.v6` Agent, a later release):
     `rateLimitType` `five_hour`, `seven_day`, `seven_day_opus` and `seven_day_sonnet` as
     `claude/all/300m`, `claude/all/10080m`, `claude/opus/10080m` and `claude/sonnet/10080m`,
     and `overage` as no window; how keys merge;
   - the field map: from the stream, `usageAllowed` true on `allowed` and `allowed_warning`,
     false on `rejected`; `usedPercent` as `utilization` times 100; `paidUsage.inUse` true only
     from raw `isUsingOverage: true`, an `overage` event, or `rejected` with `overageStatus`
     `allowed` or `allowed_warning`, false only from raw `isUsingOverage: false`;
     `paidUsage.possible` from `overageEnabled` where given, false on `errorCode`
     `credits_required`; `paidUsage.resetsAt` from `overageResetsAt`, or an `overage` event's
     `resetsAt`; from `/usage`, decision 5's map; and the fields never read into any output;
   - the decision order with each row's `lifts` and validity, what `allow` answers once included
     usage is spent, the trial rule (a read never ends a one-trial "no"), `previous`, that a null
     signal is no answer, and that a refusal lifting on a newer report holds until one comes,
     never lapsing to a trial or to fine;
   - a subsection `### The /usage read`: when, the command, its cost (one client start, no model
     work, 1.7 s in the probe of 2026-11-24), the stop on model work, the failures, "A `/usage`
     read counts as observed 60 minutes before the read.", and that, under an S of 60 or less, a
     read is never current, so it serves rows 4 and 5 through standing windows alone. It writes
     the client's own working files in the account home, as a turn does;
   - tuning: the `admission` template for an Interface's Conduit, never an Agent's (DEC-119), the
     control's fixed text, and that, until the engine's storing of a control's values (REV-007)
     is built, `set-admission` stores nothing, so the levers change only by replacing the login;
   - two machines (DEC-121): one login per machine, each with its own levers and report, both
     reading the account's own usage; declare both from one template; a control tunes one login;
   - "A seat whose extra usage is on with no monthly limit of its own states `paidUsage`
     `refuse` or `refuse-if-possible`, never `allow`.", and why: a turn past included usage
     there bills credits with no cap of the seat's own.

   The `Slash commands and skills` row says that only the `.v2` account home's `/usage` read runs
   without the flag. Last, `## Moving to 0.2.6` (DEC-124): install the archive and move the pin;
   a login on `account-home.v1` keeps working, unchecked, and its status says so; to guard one,
   register it under `account-home.v2` with its levers and sign it in once more at the sitting,
   then register its Agents under a Type listing `account-home.v2`, which no Type of 0.2.6 does.
9. **0.2.6** (PKG-025, NAM-024), as order 279's decision 6, for agent-claude-code alone: the
   version lines and the lockfile's own line; the copies under
   `conformance/fixtures/agents/agent-claude-code/`, its archive by `make_archives` in write mode
   and its README's `at version 0.2.6 (work order 323)`; the pins in `live-agents/fixture.json`,
   `engine/examples/s1/conduit.yaml` and `agents.rs`; the two `registration-agent-v2-*` cases,
   the packages case's Claude Code install step's `documents` gaining the four new documents in
   decision 1's order. `make_archives`' 0.2.0 surface leaves out `account-home.v2`,
   `set-admission.v1` and `admission-controls.v1`, as `shared_login_type` leaves out
   `claude-code.v5`. Declare it all in `docs/work-orders/323-declared.yaml`, as 279's.
10. **Tests.** Write them first, run them on the unchanged code and report each failing line. A
    test names no account, reads no credential and starts only the scripted client. Each report
    a test checks is asserted whole, and against one helper of yours that restates
    `admission-report.v1`'s required members, enums and five rules. Bound each wait at 30
    seconds. How the scripted client answers `/usage` from a planted reply, and records its
    arguments and input, is yours.
    1. `account_home_v2_keeps_its_shape` (`tests/package.rs`; decisions 1 to 3 and 6): `.v2`
       equals `.v1` with exactly decision 1's changes; the levers block is decision 2's; the
       Operation, Capability and template are as given; the exports end with decision 1's four;
       `login-v2` equals `login` plus its argument and two tools.
    2. `admission_login_lists_its_tools_and_tunes_by_control` (`tests/wrapper.rs`; decisions 3,
       6 and 7): `login-v2`'s run lists `account`, `admission`, `retire`, `set-admission`,
       `sign-in`, `sign-out`, and `--login-resource` still the four; `set-admission` with the
       seat's levers (What follows) and a revision succeeds with the README's text, starting no
       client and changing nothing in the account home; one with no `levers` is invalid.
    3. `admission_hook_decides_in_the_readme_order` (`tests/wrapper.rs`; decision 4), under
       `usageRead: never`, S 60: one case per row, with a standing reached window observed three
       hours earlier whose reset is later (row 4, `at-time`, validity to the reset); `paid-in-use`
       under `refuse` alone, and a current `inUse` true under `refuse-if-possible` as
       `paid-possible`; `allow` with included usage spent passing row 4, with a current
       `possible` true and with one false; `claude/opus/*`'s `refuseAt` 85 merged with
       `default`'s `warnAt` 80 (row 5, pointer `/admission/windows/claude~1opus~1*/refuseAt`); a
       window with `state` `unknown` deciding nothing; `never-observed`, `not-reported` by a null
       `usedPercent` and by `windowsOmitted`, `stale` at 61 minutes; `refuse-if-possible` with a
       stale `possible`; and row 8's validity, S × 60 less the age. No client starts.
    4. `admission_hook_grants_one_trial_per_spell` (`tests/wrapper.rs`; decision 4): under
       `one-trial`, `previous` null gives the trial; `previous` that trial gives "no" with
       `lifts` `newer-report`, under `never` and under `when-stale` (with a current window, so
       nothing is read); a newer `usageAllowed` starts a new spell, decided on it. The hold: a
       row-4 refusal by `usageAllowed` false, given as `previous` once that value is stale,
       answers row 4 again with validity S × 60 under `one-trial`, not a trial; under `admit`
       and `allow`, a row-5 refusal by a window with no reset, once stale, answers row 5 again,
       not a "yes"; and a newer observation of that value lifts each.
    5. `admission_hook_reads_usage_only_when_stale` (`tests/wrapper.rs`; decisions 4 and 5): a
       planted reply in the probe's shape, plus a row of another kind and one scoped to a surface,
       `percent` 100 on `weekly_all`, `usage_report.rate_limits.extra_usage` with `is_enabled` true,
       `monthly_limit` null and canary values in `used_credits`, `currency` and `group`. Each
       `resets_at` is planted relative to the test's clock, never the probe's date, and with an
       offset as the client gives it, which the read gives in UTC. With S 60, `usageRead:
       when-stale` and `limits` `unknown`: one client start with decision 5's arguments, its home
       the account home, its input one frame `/usage`, its settings file as given; the result's
       member whole (`observedAt` between the read's start and end, each less 60 minutes,
       `windowsOmitted` 2, `paidUsage` `{true, null, null}`); `included-spent` under `refuse`,
       `at-time`, by the standing window; no canary in the reply or the wrapper's standard error;
       the read's directory gone. With S 120, a reply whose rows are all at 10 and
       `refuse-if-possible`: the read is current, so `paid-possible`. Under `one-trial`, with
       `previous` the spell's trial and nothing current, a read that succeeds with no window reached
       still gives "no". With `usageRead: never`, or with a current observation, no client starts.
    6. `admission_usage_read_failures_answer_cannot_tell` (`tests/wrapper.rs`; decision 5): no
       `usage_report`; `rate_limits` null; a line that is not JSON; no version; a `stream_event`
       before the report; a `result` with `duration_api_ms` 5; silence past a shortened deadline.
       Each answers `cannot-tell` with `read-failed` or `read-timed-out`, carries no member and
       leaves no process of the group; under `refuse`, validity 60, or S × 60 where `previous` also
       failed.
    7. `claude_account_home_v2_registers_through_the_engine` (`agents.rs`; CTR-015, REV-015), as
       `claude_account_home_registers_through_the_engine`: the 0.2.6 archive installs; a Pool's
       `account-home.v2` login with the seat's levers registers; one with `whenUnknown` `admit`
       beside `paidUsage` `refuse` reports invalid; and a project whose `claude-code.v5` Agent
       names a `.v2` login reports invalid, its diagnostic naming CTR-015, `claude-code.v5` and
       `account-home.v2`. Report each diagnostic's rule.

    An existing test changes only where decisions 1 and 9 move a list, a count, a version or a
    digest it asserts (`standard_conduit_templates_keep_their_operations`, the pins). Report each.

## Start check

From the repository root:

```sh
j() { tr -s ' \n' '  ' < "$1" | grep -oF -- "$2" | wc -l | tr -d ' '; }
k() { f=$1; shift; for s; do j "$f" "$s"; done | paste -sd' ' -; }
y=packages/agent-claude-code; c=conformance/fixtures/agents/agent-claude-code
git status --short | wc -l | tr -d ' '  # 0
for d in 093 094 096 097 098 099 119 120 121 124; do sed -n "/^## DEC-$d, /,/^## /p" docs/decisions/log.md | grep -c '^Status: accepted, not done'; done | paste -sd' ' -  # 1 1 1 1 1 1 1 1 1 1
k spec/promises/contracts.yaml 'On a Resource Type stating `signIn`, it holds exactly `levers`, a pointer into configuration' "the listed Type's package documents as its hook's input" 'states the rule against `whenUnknown` `admit` beside `paidUsage` `refuse` or `refuse-if-possible` as `if` and `then`'  # 1 1 1
awk '/^  name: admission-hook.v1$/,/^---$/' spec/core/operations.yaml | grep -cE '^      (levers: \{type: object\}|limits: \{\$ref: github.com/shrav-k/conduit/core#limit-status.v1\}|admission: \{\$ref: github.com/shrav-k/conduit/core#admission-report.v1\})$'  # 3
k spec/interface/implementation.yaml "other than the hook's call that gave the report" 'A member IFC-052 drops ends no report.'  # 1 1
grep -c '"previous":admission::newest(&t.state, login_id)' engine/crates/core/src/admission_ask.rs  # 1
echo "$(grep -c '^version: 0\.2\.5$' $y/conduit.yaml) $(grep -c '^version = "0\.2\.5"$' $y/Cargo.toml) $(grep -A1 '^name = "agent-claude-code"$' $y/Cargo.lock | grep -c '^version = "0\.2\.5"$')"  # 1 1 1
echo "$(sed -n '/^exports:/,/^implementations:/p' $y/conduit.yaml | grep -c '^- ') $(grep -cE '^  login:$' $y/conduit.yaml) $(grep -c '^  name: account-home\.v1$' $y/contracts.yaml) $(grep -c -- '--disable-slash-commands' $y/src/lib.rs)"  # 11 1 1 1
grep -rlE 'admission|usageRead' $y | wc -l | tr -d ' '  # 0
k $y/README.md '## The account home Resource' '## Moving to 0.2.5' '| Slash commands and skills | `--disable-slash-commands` | Off |'  # 1 1 1
echo "$(grep -c 'async fn account_status(' $y/src/sign_in.rs) $(grep -c 'claude_code_version' $y/src/usage.rs) $(grep -c 'struct LoginTestWrapper {' $y/tests/wrapper.rs) $(grep -c 'fn standard_conduit_templates_keep_their_operations()' $y/tests/package.rs)"  # 1 1 1 1
grep -rlE 'fn (account_home_v2_keeps_its_shape|admission_login_lists_its_tools_and_tunes_by_control|admission_hook_decides_in_the_readme_order|admission_hook_grants_one_trial_per_spell|admission_hook_reads_usage_only_when_stale|admission_usage_read_failures_answer_cannot_tell|claude_account_home_v2_registers_through_the_engine)\(' $y engine/crates/shell | wc -l | tr -d ' '  # 0
for f in conduit.yaml contracts.yaml; do cmp -s $y/$f $c/$f; printf '%s ' $?; done; D=$(shasum -a 256 $c/contracts.tar.gz | cut -c1-64); git grep -l "sha256:$D" | wc -l | tr -d ' '  # 0 0 7
echo "$(grep -c 'at version 0\.2\.5 (work order 279)' $c/README.md) $(grep -A1 '^  example.org/conduit/agent-claude-code:$' engine/examples/s1/conduit.yaml | grep -c '^    version: 0\.2\.5$') $(grep -c '("claude-code.v1", "0.2.5")' engine/crates/shell/tests/agents.rs) $(grep -c '| "account-home.v1"' engine/crates/conformance/examples/make_archives.rs)"  # 1 1 1 1
PYTHONDONTWRITEBYTECODE=1 python3 -c "import json; c=json.load(open('conformance/language/registration/agent-v2-packages/case.yaml')); print(*[len(s['expect']['reply']['package']['project']['documents']) for s in c['steps'] if s['input']['file'] == 'claude-code-install'])"  # 11
test -e docs/work-orders/323-declared.yaml; echo "declared $?"  # declared 1
h=$(cd engine && rustc -vV | sed -n 's/^host: //p')
for p in engine $y; do (cd $p && cargo metadata --offline --locked --format-version 1 --filter-platform "$h" >/dev/null 2>&1); echo "$p $?"; done  # engine 0, then packages/agent-claude-code 0
(cd engine && cargo run --offline --release -q -p conduit-conformance --example make_archives -- --check 2>&1 | tail -n 1)  # N reproducible archive fixtures verified: keep N
PYTHONDONTWRITEBYTECODE=1 python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: [0-9]*$'  # Errors: 11 until order 318 has merged, as on 321's build; then Errors: 0
```

Where a line prints otherwise, stop, change nothing and report it. A second line other than
stated means a decision moved; a third to sixth, that the guard's spec or engine is not in the
tree; a seventh to eleventh, that the package moved since this order was written (an eighth
showing 15 exports, or a ninth other than `0`, that a release has already added the guard); a
twelfth other than `0`, that a test already exists; a thirteenth to fifteenth, that the
fixtures, pins or cases moved; a sixteenth other than `declared 1`, that the declared file
already exists; a seventeenth or eighteenth, a missing crate; a nineteenth, that the archives
moved; and a twentieth, that the spec's names moved. The twentieth's eleven errors until 318
merges are all `_meta` keys `example.org/admission` in CTR-015's two examples
(`CTR-015-admission-agent.yaml` and `CTR-015-admission-login.yaml`), which order 318's merge
renames; this order changes neither. The fourteenth and fifteenth count the Claude Code pin and
install step alone, so they hold whether or not the guard's P1 order has merged.

The first line, and the Done when's line that counts files outside Scope, count the tree as it is
dispatched, with this order committed to its base. On a review copy where this order's file is
still untracked, each prints 1 more, for that file alone, and other uncommitted files there add
theirs. The coordinator commits the final order to the dispatch base and reruns both lines there
before dispatch; a worker who sees anything but 0 stops as above.

## Scope

Change, in `packages/agent-claude-code/`: `contracts.yaml`, `conduit.yaml`, `Cargo.toml`,
`Cargo.lock` (its own line), `README.md`, `src/` (new modules of yours among them),
`tests/package.rs`, `tests/wrapper.rs` and `tests/fixtures/client.rs`. For decision 9:
`conformance/fixtures/agents/agent-claude-code/` (`conduit.yaml`, `contracts.yaml`,
`contracts.tar.gz`, `README.md`); `conformance/language/registration/live-agents/fixture.json`;
the `claude-code-install.json` and `case.yaml` of `agent-v2-packages` and `agent-v2-account-binding`,
and the latter's `conduit.json`; `engine/examples/s1/conduit.yaml`;
`engine/crates/shell/tests/agents.rs`; `engine/crates/conformance/examples/make_archives.rs`;
`engine/STANDING.md` by the tool alone; and the new `docs/work-orders/323-declared.yaml`. Change
nothing else: not `spec/`, `packages/agent-codex`, another case or fixture, an engine source,
`experiments/`, a dependency or a crate (no new one), or `docs/` beyond the declared file
(DEC-093, DEC-094, DEC-098, DEC-099 and DEC-124 stay not done). Report anything else that needs
changing.

## Done when

The first group prints otherwise today and passes after; the second, guards, passes today and
after. Run both in one shell. Run each existing test you changed by name, once, too. Run the
package's whole suite once, last; never the whole engine suite.

```sh
j() { tr -s ' \n' '  ' < "$1" | grep -oF -- "$2" | wc -l | tr -d ' '; }
k() { f=$1; shift; for s; do j "$f" "$s"; done | paste -sd' ' -; }
y=packages/agent-claude-code; c=conformance/fixtures/agents/agent-claude-code
ok='^test result: ok\. 1 passed'
(cd $y && cargo test --offline --release --test package account_home_v2_keeps_its_shape 2>&1 | grep -c "$ok")  # 1; today 0
for t in admission_login_lists_its_tools_and_tunes_by_control admission_hook_decides_in_the_readme_order admission_hook_grants_one_trial_per_spell admission_hook_reads_usage_only_when_stale admission_usage_read_failures_answer_cannot_tell; do (cd $y && cargo test --offline --release --test wrapper "$t" 2>&1 | grep -c "$ok"); done  # 1 five times; today 0
(cd engine && cargo test --offline --release -p conduit-shell --test agents claude_account_home_v2_registers_through_the_engine 2>&1 | grep -c "$ok")  # 1; today 0
echo "$(grep -c '^version: 0\.2\.6$' $y/conduit.yaml) $(grep -c '^version = "0\.2\.6"$' $y/Cargo.toml) $(grep -cE '^- (set-admission\.v1|admission-controls\.v1|admission|account-home\.v2)$' $y/conduit.yaml) $(grep -c '^  name: account-home\.v2$' $y/contracts.yaml) $(grep -c '^  login-v2:$' $y/conduit.yaml)"  # 1 1 4 1 1; today 0 0 0 0 0
k $y/README.md '## The .v2 account home and its usage guard' '### The /usage read' '## Moving to 0.2.6' 'A `/usage` read counts as observed 60 minutes before the read.' 'No lever is an amount of money or credits, a balance or a currency.' 'states `paidUsage` `refuse` or `refuse-if-possible`, never `allow`.'  # 1 1 1 1 1 1; today 0 0 0 0 0 0
PYTHONDONTWRITEBYTECODE=1 python3 -c "import json; c=json.load(open('conformance/language/registration/agent-v2-packages/case.yaml')); print(*[len(s['expect']['reply']['package']['project']['documents']) for s in c['steps'] if s['input']['file'] == 'claude-code-install'])"  # 15; today 11
echo "$(grep -c 'at version 0\.2\.6 (work order 323)' $c/README.md) $(grep -A1 '^  example.org/conduit/agent-claude-code:$' engine/examples/s1/conduit.yaml | grep -c '^    version: 0\.2\.6$') $(grep -c '("claude-code.v1", "0.2.6")' engine/crates/shell/tests/agents.rs)"  # 1 1 1; today 0 0 0
out=$(PYTHONDONTWRITEBYTECODE=1 /usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/323-declared.yaml); rc=$?; printf '%s\n' "$out" | tail -n 2; echo "exit $rc"  # 0 undeclared, 0 errors; exit 0; today exit 2
```

```sh
export PYTHONDONTWRITEBYTECODE=1
for f in conduit.yaml contracts.yaml; do cmp -s $y/$f $c/$f; printf '%s ' $?; tar -xOzf $c/contracts.tar.gz $f | cmp -s - $y/$f; printf '%s ' $?; done; D=$(shasum -a 256 $c/contracts.tar.gz | cut -c1-64); git grep -l "sha256:$D" | wc -l | tr -d ' '  # 0 0 0 0 7
(cd engine && cargo run --offline --release -q -p conduit-conformance --example make_archives -- --check 2>&1 | tail -n 1)  # the Start check's line
for c2 in registration-live-agents registration-agent-v2-packages registration-agent-v2-account-binding registration-admission-checks; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. $c2 2>&1 | grep -c "^PASS $c2 "); done  # 1 four times
(cd $y && cargo test --offline --release --test wrapper login_resource_hooks_keep_the_account_home 2>&1 | grep -c "$ok")  # 1: the .v1 login runs as before
(cd $y && cargo test --offline --release --test package account_home_types_keep_their_shape 2>&1 | grep -c "$ok")  # 1: account-home.v1 unchanged
for t in claude_account_home_registers_through_the_engine claude_code_v5_registers_through_the_engine; do (cd engine && cargo test --offline --release -p conduit-shell --test agents "$t" 2>&1 | grep -c "$ok"); done  # 1 twice
git diff --quiet HEAD -- spec packages/agent-codex; echo "spec and codex $?"  # spec and codex 0
git diff HEAD -- $y/src/lib.rs | grep -c '^-.*--disable-slash-commands'  # 0: every Agent launch keeps the flag
(cd $y && cargo fmt --check && cargo clippy --offline --all-targets -- -D warnings)
(cd engine && cargo fmt --all -- --check)
(cd engine && cargo clippy --offline -p conduit-shell -p conduit-conformance --all-targets -- -D warnings)
n=$(git ls-files -o --exclude-standard); [ -z "$n" ] || git add -N -- $n
python3 tools/check_decisions.py HEAD WORKTREE | tail -1  # Errors: 0
for t in check_docs check_schemas check_private_paths promise_standing; do python3 tools/$t.py $([ $t = promise_standing ] && echo --check) | tail -1; done  # Errors: 0, four times
python3 tools/set_names.py --check | tail -1 | grep -o 'Errors: [0-9]*$'  # the Start check's twentieth line: Errors: 11 until order 318 has merged, then Errors: 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(packages/agent-claude-code/(Cargo\.(toml|lock)|conduit\.yaml|contracts\.yaml|README\.md|src/.+|tests/(package|wrapper)\.rs|tests/fixtures/client\.rs)|conformance/fixtures/agents/agent-claude-code/[a-zA-Z.]+|conformance/language/registration/(live-agents/fixture\.json|agent-v2-(packages|account-binding)/(claude-code-install\.json|case\.yaml)|agent-v2-account-binding/conduit\.json)|engine/examples/s1/conduit\.yaml|engine/crates/(shell/tests/agents|conformance/examples/make_archives)\.rs|engine/STANDING\.md|docs/work-orders/323-declared\.yaml)$' | wc -l | tr -d ' '  # 0
[ -z "$n" ] || git reset -q -- $n  # stage nothing
(cd $y && cargo test --offline --release 2>&1 | grep -cE '^test result: FAILED|^error')  # 0: the package's own suites, once, last
```

Your report gives, per decision, what changed and where; each new test's failing line on the
unchanged code, then its passing line; each existing test you changed, and why; each
registration diagnostic of test 7 and its rule; the `dist/agent-claude-code.tar.gz#SHA256` line
of `cargo run --release --bin package` with `rustc -vV`'s `host:`; your own choices; and every
check's last line. Stage nothing.

**In two halves.** Where the order is dispatched as 323a and 323b, each half changes only the
files of its own decisions within Scope and runs this Start check and Done when with these
differences. 323b runs on 323a's branch once 323a's fix turn is done.

- 323a: decisions 1 to 4 and 6 to 9; of decision 8, all but the `### The /usage read`
  subsection, the `/usage` rows of the window table and the field map, and the `Slash commands
  and skills` row; of decision 10, tests 1 to 4 and 7. With no decision 5, `usageRead:
  when-stale` decides as `never`, and no `cannotTell` is `read-failed` or `read-timed-out`.
  323a makes the release, 0.2.6 (decision 9), and writes the declared file. In its Done when,
  the wrapper loop runs tests 2 to 4 (`1` three times; today `0`), and the README line gives
  `1 0 1 0 1 1` (today `0 0 0 0 0 0`). Every other line is as written.
- 323b: decision 5; of decision 8, the parts 323a leaves out; of decision 10, tests 5 and 6. In
  `packages/agent-claude-code/` it changes only `README.md`, `src/`, `tests/wrapper.rs` and
  `tests/fixtures/client.rs`: no contract, manifest, version, fixture, pin or case, so the
  release stays 323a's. Its Start check runs the first six lines and the seventeenth to
  twentieth as written. In place of the seventh to sixteenth, it runs the first Done-when
  group's lines but its cargo lines, each at 323a's after value (the README line at
  `1 0 1 0 1 1`), and these two:
  `grep -cE 'fn (admission_hook_reads_usage_only_when_stale|admission_usage_read_failures_answer_cannot_tell)\(' $y/tests/wrapper.rs`
  prints `0`, and `test -e docs/work-orders/323-declared.yaml; echo "declared $?"` prints
  `declared 0`. In its Done when, the wrapper loop gives `1` five times (today `1 1 1 0 0`), and
  the README line gives `1 1 1 1 1 1` (today `1 0 1 0 1 1`). Every other line of the first group
  prints its after value today too, the vector line as `0 changes` and `exit 0`.

## What follows

- **P4, `claude-code.v6`**, on this branch: `claude-code.v5` with
  `admission.loginTypes: ['#account-home.v2']`; each `rate_limit_event` in a turn's stream
  reported as limits by this README's stream rows, changing nothing of the client's run
  (DEC-120); the README's list of models included on every plan, as guidance for templates;
  released as 0.2.7. Until it merges, no Agent can name an `account-home.v2` login.
- **The CLI's view** (C1) and the **dogfood amendment** (D1): the Team seat's login under
  `account-home.v2` with `billing: included`, `paidUsage: refuse` (the probe: extra usage on, no
  monthly limit of the seat's own), `whenUnknown: one-trial`, `staleAfterMinutes: 60`, `usageRead:
  when-stale` and `windows: {default: {warnAt: 80, refuseAt: 90}, 'claude/opus/*': {refuseAt: 85}}`;
  a Conduit from root's Interface from the `admission` template, none from an Agent (DEC-119);
  signed in once more at a sitting (DEC-124).
- **Still open, from order 321: the control stores nothing yet.** The first build stores no
  control's values (REV-007), so `set-admission.v1` reaches this implementation and changes
  nothing stored; tune by replacement until REV-007's storing at the levers place is built.
- **Still open: whether a Team seat's turns emit a `rate_limit_event` at `allowed`.** The probe ran
  no turn. If they do not, a quiet login under `one-trial` is held after each trial until a newer
  report; P4's first turns show which.
- **Still open: the read's time.** Under an S of 60, a `/usage` read is never current and serves
  refusals alone. A later probe that sees a last-known read could let a fresh one count at its own
  time. The probe's scoped row names a model it did not print; if it is neither Opus nor Sonnet,
  `windowsOmitted` and a `default` `refuseAt` make the seat answer `cannot-tell` until the table
  gains it.
- DEC-093, DEC-094, DEC-098, DEC-099 and DEC-124 stay not done until the guard's orders and the
  sitting are done.

## Record

Run on 2026-11-25 through Conduit itself, in Pacific time, on the usage guard's stack through order
321. Drafted and checked by the coordinator's Workflow; 323a built and read on the team seats
(DEC-179, DEC-180). 323b followed order 324 (the plain ask); its Record is below.

**Worker-3's turn**, on the Business seat, built 323a: the account home's `.v2`, its admission hook
and levers, prepared as agent-claude-code 0.2.6 and installed only in temporary test stores.

**Two blind reads.** The Codex verifier, `root-verifier-3.turn.v1`, asked for one must: the hook
rejected a lever value written as a whole number with a decimal point, which the lever's schema
allows. The Claude reader, `root-reader-a.turn.v1`, on the Team seat, read it as the owner of a
seat with extra usage on and asked for three shoulds (the README presented `refuse` and
`refuse-if-possible` as interchangeable for that seat; it did not say what a held or warned caller
gets; it did not say the guard decides only before a call) and four nits. One fix turn by
worker-3 answered those of 323a. The gate's run on the squash is the coordinator's, at the merge.

323b was run on 2026-11-30 through Conduit itself, in Pacific time, on `main` at `b90567eb`,
after order 324 and 323a merged.

**Worker-3's turn**, a Codex worker in a new conversation on `main`, 13:41 to 14:11, built the
`/usage` read and joined it to the admission hook: eight files, all in
`packages/agent-claude-code`, with the new `src/usage_read.rs`. Its choices: `.conduit-usage-read`
as the fixed working directory, and `admission_within` exposed so tests can shorten the deadline;
a validated client version is kept when a later read fails, and `source.client` is null when none
was read; IFC-053's expired-window rule applies when the read is joined locally, and the limits
member keeps the window as reported; an existing trial test that left `usageRead: when-stale` in
force was reset to `never` for its later hold assertions, and reads of held refusals were tested
apart; no changelog or expected-failure fragment, since no specification text or case changed.
It applied decision 10 by its nearest sound reading, reporting where each new test first failed.
The three registration cases decision 9's release touches pass.

**Two blind reads**, both at 14:12. The Codex verifier asked for two musts and one should: equal
observation times were decided differently before and after the engine kept the read (the local
join wanted a strictly newer time, the engine lets the later-kept member win a tie); an
interrupted read left its directory, which blocked every later read in that working directory;
and a README sentence from the first half said the hook never reports `read-failed` or
`read-timed-out`. The Claude reader asked for one must, that same README sentence, two shoulds
(a failed read's 60-second validity overrode whichever row decided, so a standing reached window
under a failing read was asked again every minute; the README did not say when `paidUsage` is
absent) and three nits (the admission call holds the session's lock for the whole read, so
retirement, sign-out and shutdown wait behind it; the read's directory is fixed per run, not per
login; the migration text still spoke of the order's halves).

**The fix turn**, worker-3, 14:24 to 14:46, addressed all nine findings, in the same eight files.
Its choices: the run directory itself is locked, with no extra run file; recovery removes the
reserved scratch and symlinks there without reading stale contents, and leaves an unrelated
ordinary file in place; observation times are compared exactly, not as floating-point numbers;
the failed-read validity applies only where row 6 decides, as the reader asked; the lock nit was
answered in the README, which now says retirement, sign-out and shutdown wait for the read's
20-second deadline, not by moving the read out of the lock. It regenerated the 49 metadata
archives, whose contents did not change, and rebuilt the package's archive.

**The first confined re-read**, the Codex verifier in a fresh conversation, 14:47 to 14:51, found
the timestamp must and the README must fixed, with regression tests. It left one must: an
ordinary file at the reserved scratch path still blocked every later read, since the fix turn
had chosen to preserve such a file. It left one should: which answers a failed read's 60 seconds
covers. The coordinator's brief for this re-read worded the earlier validity should ambiguously,
and the verifier read it opposite to the reader: it asked for the 60 seconds whichever row
decides, where the reader had asked for them on row 6 alone.

**The coordinator's fix under ruling 87**, made by a subagent acting for the coordinator outside
the Fleet: whatever stands at the reserved scratch name when a read prepares its scratch, under
the run directory's lock, is removed without following a link; a directory goes by a walk that
never passes through a nested link, and any other entry is unlinked by name. The recovery test
plants seven leftovers (symlinks to an outside directory, to an outside file and to nothing; an
ordinary file; a FIFO; an interrupted read's directory; a directory holding symlinks to outside)
and checks that a read then completes and that nothing outside changes. It failed before the fix
on the ordinary file, with `Kind(AlreadyExists)`, and passes after. The README says the same.
Removal, not a fresh unique directory, because decision 5 gives the read "one fixed path ... that
holds nothing else".

**The second confined re-read**, the Codex verifier in a fresh conversation, 15:00 to 15:03,
passed with no finding: the seven leftovers recover, outside sentinels stay, and an active read's
scratch survives a second read. It did not repeat a run from before the fix. The validity
question, put to the owner, was left out of it.

**The owner's decision**, DEC-214 (2026-11-30): asked which answers a failed usage read's 60
seconds covers, since decision 4's "after a read that failed, 60" names no row, the owner chose
"cannot tell" alone. The code and README already did this; nothing changed for it.

**The coordinator's rulings and choices**: the remaining must was fixed under ruling 87 rather
than in a second fix turn; the scratch name is reserved, so a leftover is removed, not worked
around; the validity should went to the owner rather than being ruled, and was kept out of the
second re-read.

**Leftover shoulds and nits**: the reader's lock nit was answered by documentation alone. The
admission call still holds the session's lock for the whole read, up to about 22 seconds with
its grace, so retirement, sign-out and shutdown wait behind it; moving the read out of the lock is
left for a later order. The other shoulds and nits were taken.

The gate's run on the squash is the coordinator's, at the merge.
