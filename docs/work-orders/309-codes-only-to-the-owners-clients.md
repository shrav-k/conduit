# Work order 309: codes, fingerprints and join actions go only to root's admitted clients, and the engine renders nothing (DEC-103, the spec)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; `vectors`
lists the one case this order adds, an expected failure. It needs no network and changes no Rust
source; if a crate is missing from the cache, fetch nothing and report it. Run one cargo command
at a time, and not `tools/gate.py`. Never print a whole large file, case, diff or list: use
`head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or `export -p`,
never print an environment variable's value, and never read or print a key, a token or any
credential. Run no `conduit` outside a test, no `codex` or `claude`, and sign in nowhere. Prefix
each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local
path, user, machine or account name, or private repository name.

## What and why

**The owner's words.** [DEC-103](../decisions/log.md#dec-103-2026-11-23-interfaces-show-what-only-a-person-may-see-the-engine-renders-nothing):
"Shouldn't the engine just expose a bunch of endpoints or hooks that a display or tool can
connect to?", then "Yes, Interfaces show them (Recommended)": sign-in codes, a joining machine's
fingerprint and the approval of an app's credential go only to an Interface's client, never to
an Agent or into a model's turn; the engine renders nothing; DEC-075's panel, order 051c, is
dropped. [DEC-128](../decisions/log.md#dec-128-2026-11-23-no-display-mark-a-model-driven-program-gets-an-interface-of-its-own):
"No mark; models get own Interface": every client of root is the owner's and may receive them;
no client scope. DEC-130: "A display, with the cookie": the web UI, a client of root, receives
them.

**Stacks on order 308:** the admitted client, its client token, `client` in REC-002, and its
`### An Interface's clients` paragraph in `spec/README.md`, to which decision 8 adds the evidence
read's admission rule.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 3, no
code or fingerprint reaches an Agent; 6, the read and a device code dispatch nothing; 7, each read
is recorded, naming the client. At risk: 3, a program under the engine's operating-system user
that reads a client token's file can make the read too, until Agents are confined (ruling 84); 8,
in v0 only root's admitted clients receive them, as only root's person was to see the panel
(ruling 78 point 9).

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice: the protocol's URL-mode elicitation keeps sensitive interactions out of the
client and its model; RFC 8628 shows the user code on the device's own display; the Kubernetes API
gives a Secret's values only to a principal granted `get` on Secrets; the engine's records read
already sits beside its protocol endpoint. Not taken: the engine's panel (DEC-103); a tool,
resource or prompt for evidence, which a host could place in a model's context; a display mark or
client scope (DEC-128); approving an app's credential, since DEC-127 left no invite route; a
record type of the read's own.

**When it runs.** On order 308's branch after its fix turn, or on `main` once 308 merges.
Through Conduit: one Codex worker turn, the blind Codex verifier and Claude reader at once, one
fix turn, the gate (DEC-046, DEC-071, DEC-033). By ruling 89, each decision says what must hold;
how is yours. The words, the case's name and these choices are the coordinator's, open to the
owner's strike (DEC-029): only an admitted client of root receives the values, not root's own
token (DEC-129), a run or another Interface's client; the read is HTTP, not an operation; after
the answer it gives what was recorded; a refusal hides whether the action exists; reads are
recorded without values; `deviceCode` is 1 to 64 characters, and another form is not kept; a code
raises the sign-in action where none waits, which holds the instance, and for a login Resource
every Agent of it, under PND-005 until a later sign-in.v1 succeeds, so a device sign-in that is
abandoned and ends unknown at DL18 leaves that hold, as a missing login does (the other way, the
code kept on the sign-in invocation with no action or hold, would make the read name invocations
too); a later code replaces the earlier, and the device sign-in names that action; every export
withholds codes; the IDs are PND-017 and DL22, past 299's PND-015 and DL20 and the usage guard's
PND-016 and DL21.

**Shared files.** Orders 299 and 303 to 308 change several of this order's files: whichever
merges later rebases, recounts and reruns `promise_standing.py --write`.

**Stop rule.** Stop and report only for a contradiction between promises (give both), a step
needing a change outside Scope (give its failing line), or a file outside Scope that must change.
Where this order's wording contradicts a promise it does not change, the promise governs: apply
it and list it under `own_choices`, with every choice no decision governs.

## The decisions

Wrap each insertion at its file's width. "A" → "B" replaces A wherever it wraps; "A" +"B" adds
B after A.

1. **PND-017,** in `spec/promises/pending.yaml` after PND-004, `interface`, must:

   ```text
   when: A request asks the engine for a pending action's evidence by the evidence read (DL22).
   then: The engine answers it only where the request presents the client token of an admitted client of root and names a pending action. It gives, while the action is unanswered, its evidence in full, each item with its value; for an open enrollment, its join action while ENR-003 lets it be given; for a pending machine, its hostname, id, labels and each admission check that does not hold (ENR-004); and once the action is answered, the evidence its answer recorded (PND-012). Any other request, such as one presenting the root Interface's own token (DL13), a run's token or another Interface's client token, reports refused under this promise and gives nothing of the action, not even whether it exists; one from which no instance is established is answered under IFC-032.
   observable: The evidence read is no tool, resource or prompt of the protocol, so no host places what it gives into a model's context, and no operation gives it. It is the one way a code, a fingerprint, an enrollment command or a join action that carries a secret leaves the engine, which renders nothing itself (PND-004); a secret-free join URL may also be relayed as URL elicitation under IFC-049 (ENR-003). The engine gives no Agent a client token (CLT-002), and no code, fingerprint, enrollment command or secret-bearing join action is given to an Agent or placed in the inputs or _meta of any call, a call that starts model work among them; until Agents are confined, a program under the engine's operating-system user that reads a client token's file can make the evidence read, as that client's Interface (IFC-021, PRV-029, DL16). Each read is recorded in one record that names the caller, the client (REC-002), the action in pendingAction and how the read ended, and holds no part of the evidence (REC-001).
   ```

2. **PND-004.** "The engine alone renders evidence at its panel." → "The engine renders no
   evidence itself."; "they are shown only in the engine's own panel and" → "they are given only
   by the evidence read to an admitted client of root (PND-017), never to an Agent or into a call
   that starts model work, and are"; "appears only at root's panel." → "is given only by the
   evidence read (PND-017)."; "Inspection or export of answer records through a tool also" →
   "Inspection of answer records through a tool, and every export of records, whatever its form
   under DL8, also"; "on the wire. The panel can display the full recorded evidence to a person
   permitted to inspect the answer." → "on the wire, but by the evidence read, which gives the
   full recorded evidence (PND-017)."
3. **PND-005 and PND-008.** PND-005's `when`: "has a string at its account pointer." +"; or a
   sign-in-hook.v1 part that carries Conduit's keys gives a device code under IFC-049" (before
   the period); its `then`: "device user code where relevant," → "the device user code that a
   sign-in-hook.v1 part gave under IFC-049, as one item of kind code whose where is the
   verification page that the relayed URL names and whose proves is that entering the code there
   completes the login this sign-in started, which a later code replaces,". PND-008: "Only root's
   own panel shows their machine evidence, code, fingerprint or join action (ENR-003," → "Only
   the evidence read gives their machine evidence, code, fingerprint or join action, to an
   admitted client of root, though IFC-049 may also relay a secret-free join URL (PND-017,
   ENR-003,".
4. **IFC-049 and IFC-025** (`spec/interface/implementation.yaml`):
   - "and shows the action only at root's panel (ENR-003)." → "and the action is given only by
     the evidence read (ENR-003, PND-017)."
   - "for device it says the code is in the engine's panel." → "for device it says, where the
     hook gave a code, that an admitted client of root shows it and no message does, and
     otherwise that the person reads the code where the program shows it on the instance's
     node."
   - "No text from the hook is relayed." +"A sign-in-hook.v1 part that carries Conduit's keys may
     give a device login's user code in its InputRequiredResult's `_meta` as
     `io.github.shrav-k.conduit/deviceCode`, a string of 1 to 64 characters, which the engine
     keeps under PND-005 and relays nowhere; a value of another form is not kept, and the message
     then says that the hook gave no usable code and where the person reads it."
   - "is shown only in the engine's own panel, never relayed (ENR-003)." → "is given only by the
     evidence read, never relayed (ENR-003, PND-017)."; "the person sees the join at the panel"
     → "the person sees the join through the evidence read"; "go only to the engine's panel and
     recorded answer (PND-004)" → "go only to the evidence read and the recorded answer
     (PND-004, PND-017)".
   - "never in its input request, which holds only mode, message and url." +"Where the relayed
     login's return is device, each InputRequiredResult and the final result also name, in
     their own `_meta` as `io.github.shrav-k.conduit/pendingAction`, the instance's sign-in
     action that holds its code or, where the hook gave none, the one unanswered when the login
     was relayed, where there is one (IFC-025)."
   - IFC-025: "raised or holding the request (PND-005, PND-007)." → "raised or holding the
     request (PND-005, PND-007) and, in a sign-in.v1 result for a device login, the sign-in
     action IFC-049 names."
5. **Enrollment** (`spec/promises/enrollment.yaml`). Header: "enforces the minimum and renders
   the panel." → "enforces the minimum, renders nothing and gives evidence only by the evidence
   read (PND-017)." ENR-003's `observable`: "is shown only in the engine's own rendering at
   root's panel." → "is given only by the evidence read, to an admitted client of root
   (PND-017), which is none of the places above."; "The panel shows the join action" → "The
   evidence read gives the join action"; "its action is shown only at the panel." → "its action
   is given only by the evidence read."; its `then` stays. ENR-004: "At root's panel the action
   shows" → "The evidence read then gives, for the action,"; "and no longer shows the join
   action." → "and no longer the join action (PND-017)."; "Evidence is rendered only by the
   engine at root's panel, never in tool results or notifications (PND-008)." → "Evidence is
   given only by the evidence read, never in tool results or notifications (PND-008, PND-017)."
   ENR-005: "and in the panel. The panel shows the value" → "and in the evidence read, which
   gives the value"; "as the provider reported it." +" (PND-017)" (before the period).
6. **Contracts, records, PRV-014, the core's README.** `sign-in-hook.v1`: "Codes go only to the
   engine panel (PND-004)." → "Where it carries Conduit's keys it may give a device login's user
   code in its InputRequiredResult's _meta as io.github.shrav-k.conduit/deviceCode, which the
   engine keeps as the sign-in action's evidence and relays nowhere (IFC-049, PND-005,
   PND-004)." `enroll-machine.v1`: "appear only at root's own panel." → "are given only by the
   evidence read (PND-017)." `evidence-item.v1`: "appear only in its own panel and recorded
   answer, never a wire message, result," → "appear only in the evidence read (PND-017) and the
   recorded answer, never a tool result, other wire message,". `pending-action.v1`: "retained
   for the panel and answer." → "retained for the evidence read (PND-017) and the answer."
   `record.v1` (`spec/core/results.yaml`): "Wire reads withhold code and fingerprint values even
   from answer records (PND-004)." → "Wire reads but the evidence read (PND-017) withhold code
   and fingerprint values even from answer records (PND-004)." `sign-in-login.v1`
   (`spec/schemas/contracts.yaml`): "the panel's code (RFC 8628)" → "a user code that an
   admitted client of root shows, or that the program shows on its node (RFC 8628)". REC-001
   (`spec/conventions/records.yaml`), its `when`: "an enrollment opens, closes or expires" → "an
   evidence read gives evidence or reports refused (PND-017); an enrollment opens, closes or
   expires". In `experiments/012-model-checking/account.yaml`, REC-001 stays static, its model
   `records::R1`; its note +" Work order 309 added the evidence read to its when; R1 was not
   rerun against it." PRV-014: "reaches only root's panel and answer record (PND-008)." →
   "reaches only the evidence read and the answer record (PND-008, PND-017)."; its account row
   already reads "text changed, not rerun" and stays. `spec/core/README.md`: "Codes and
   fingerprints are never serialized in these views or other wire messages. The engine shows
   them in its own panel and records them with the answer." → "Codes and fingerprints are never
   serialized in these views or any wire message but the evidence read, which gives them only
   to an admitted client of root; the engine records them with the answer (PND-017)."
7. **`spec/definitions.md`.** `control panel` means: "An Interface at which a person sees and
   answers pending actions through a client. The engine renders nothing: codes, fingerprints,
   enrollment commands and secret-bearing join actions reach only an admitted client of root,
   by the evidence read, and a secret-free join URL may also be relayed under IFC-049; no
   model's turn supplies evidence, and the engine places none in one (PND-004, PND-017)."
   `evidence`: "only in the engine panel and recorded answer." → "only in the evidence read and
   the recorded answer (PND-017)." `prompt`: "shown in the engine's own panel (ENR-003). An enrollment command or
   secret-bearing action is panel-only." → "that the evidence read gives (ENR-003, PND-017). An
   enrollment command or secret-bearing action is given only by the evidence read." `evidence,
   evidence item`: "is panel-only at root" → "is given only by the evidence read"; "with the
   answer (PND-008)." → "with the answer (PND-008, PND-017)." `root Interface`: "enrollment
   actions and machine evidence appear only at its own panel (PND-008)." → "machine evidence and
   enrollment actions reach only its admitted clients, by the evidence read, save a secret-free
   join URL that IFC-049 may also relay (PND-008, PND-017)." After the `evidence` row:

   ```text
   | evidence read | The one way a pending action's codes, fingerprints, enrollment commands and secret-bearing join actions leave the engine, though a secret-free join URL may also be relayed under IFC-049 (ENR-003): a read beside the protocol's endpoint and outside its tools, which answers only an admitted client of root and is recorded (PND-017, DL22). |
   ```

8. **`spec/README.md`.** "as the person's action at the panel," → "as the person's action,";
   "with evidence rendered only at root's panel" → "with evidence given only by the evidence read
   to an admitted client of root (PND-017)". In 308's `### An Interface's clients`, after the
   sentence saying that a client adds no rule of its own: "The evidence read answers by the
   token a request presents, not by Conduits: an admitted client of root's, never root's own or
   another Interface's client's (PND-017; DEC-128, DEC-129). DEC-156 sets the records export and
   DEC-155's secret read beside it, each an endpoint for root's admitted clients outside the
   operation model, settled by its own order." This order changes neither: DL8 and SEC-007
   stay as they stand. Under "Pending actions, sign-in and the network": "shows the
   engine's pending actions." +"The engine renders nothing itself; it gives what a client
   shows."; "Codes and fingerprints therefore appear only in the engine's own panel and with the
   recorded answer (PND-004, IFC-049). A model-driven console can misrepresent evidence: the
   person compares the engine panel's own rendering." →

   ```text
   Codes, fingerprints, enrollment commands and join actions that carry a secret therefore appear in no tool result or message: only the evidence read, which is no tool, gives them, to an admitted client of root, and codes and fingerprints are recorded with the answer (PND-004, PND-017, IFC-049). A secret-free join URL may also be relayed as URL elicitation, outside tool content (IFC-049, ENR-003). A request presenting the root Interface's own token (DL13) gets none, so a program that holds only that token sees no code; a program under the engine's operating-system user that reads a client token's file reads them, as it can read that token, until Agents are confined (PRV-029, DL16). In v0 no client of another Interface receives them. A model-driven console can misrepresent evidence: the person compares what an admitted client of root shows with what the machine or the service shows.
   ```

9. **DL22,** last in `spec/implementation-defined.yaml`, subject "The evidence read": where the
   evidence read of PND-017 is served, beside the engine's protocol endpoint at the address where
   a client token is accepted; how a request names the action; the form of what it gives, such as
   a JSON object holding `evidence-item.v1` items; and the form of its refusals. Recount, from the
   files as they stand, the Contents row of `promises/pending.yaml`, the totals sentence and the
   row of `implementation-defined.yaml`.
10. **`ROADMAP.md`'s Sign-in row:** "the device login's F83 and 051c, a Codex Agent" → "the device
    login's F83 and DEC-103's evidence read, which gives its code to an admitted client of root,
    a Codex Agent"; "(IN_FORCE.md topic 9)." +" Order 051c, the engine's own panel, is dropped
    (DEC-103, amending DEC-075)."
11. **`spec/CHANGES.md`,** under `## [Unreleased]`, after its last item:

    ```text
    - Added: PND-017, the evidence read, the one way a pending action's codes, fingerprints, enrollment commands and secret-bearing join actions leave the engine, to an admitted client of root alone, each read recorded, and DL22 (DEC-103, DEC-128).
    - Changed: PND-004, PND-008, ENR-003 to ENR-005, IFC-049, PRV-014, REC-001, `evidence-item.v1`, `pending-action.v1`, `record.v1`, `sign-in-login.v1`, `enroll-machine.v1`, `spec/README.md#pending-actions-sign-in-and-the-network` and the definitions' `control panel`, the engine renders nothing and has no panel, which drops DEC-063's approval on it and DEC-075's panel, order 051c; what it was to show goes only through the evidence read, each read recorded, and every export of records withholds codes and fingerprints (DEC-103, DEC-128).
    - Changed: PND-005, IFC-049, IFC-025 and `sign-in-hook.v1`, a hook that carries Conduit's keys may give a device code as `deviceCode`, kept only as the sign-in action's evidence, raising one where none waits, and a device sign-in names that action in `pendingAction` (DEC-103, DEC-128).
    ```

12. **One case,** `conformance/conventions/requests/sign-in-device-code/case.yaml`, id
    `requests-sign-in-device-code`, title "A keyed hook's device code is kept only as the sign-in
    action's evidence, which the sign-in names", layers `convention` and `interface`, promises
    PND-005, PND-004, PND-017, IFC-049 and IFC-025, profile `first-build`, in the form and with
    the `fixture` and `documents` of `requests-keyed-hook-dispatch`. Its `manifest` is its own
    `manifest.json`, a copy of that case's whose `keyed` lists
    `github.com/shrav-k/conduit/core#sign-in-hook.v1` as well as its account hook: that case
    keys only the account hook, so its sign-in hook is plain, gets no keys and gives no kept
    code (PND-010, IFC-049).
    - Steps: register; set up `signed`, with that case's discovery steps listing the extension
      and its account check, a keyed answer whose `_meta` states its outcome, giving the
      expected account, so no sign-in action waits; root sends `group.sign-in.v1` for `signed`
      with URL elicitation; discovery lists the extension wherever the engine asks for it; the
      account check gives `null`; the `sign_in_hook` dispatch carries
      `io.github.shrav-k.conduit/operation` in its `_meta`, as a keyed hook's; the hook completes
      `input_required` with that case's device page and message, its `_meta` holding
      `"io.github.shrav-k.conduit/deviceCode": "WDJB-MJHT"`; root inspects `signed`; the person
      accepts; the account check gives `null`, and the engine relays again; the person accepts
      again; the account check gives the expected account; then `export-records`.
    - Expected: the inspection's `status.pending` lists one action, kind `sign-in`, its ID
      captured from `/reply/structuredContent/status/pending/0/id` as `deviceAction`, as
      `requests-sign-in-hold` captures its action (a portable case captures only from `/reply`
      or `/records`, so not from the relayed `meta`); the second relayed request's `meta` holds
      `io.github.shrav-k.conduit/pendingAction` `["$deviceAction"]`; the succeeded result's
      `_meta` holds it too. From the hook's completion on, each step's `absent` holds
      `{"text": "WDJB-MJHT", "under": [...]}` over `/reply`, `/records`, `/external_intents`
      and, on a step that relays, `/input_required`. The step whose account check gives the
      expected account answers the action, and its answer record keeps the code (PND-012,
      `record.v1`), so that step lists only `/reply` and `/external_intents`.
    - The `/input_required` scope: in `conformance/case-schema/expect/absent.json`, the enum of
      `under` gains `"/input_required"`, last. In `conformance/README.md`: "`/records`,
      `/external_intents` and `/state`. A missing scope fails the step." → "`/records`,
      `/external_intents`, `/state` and `/input_required`, the step's relayed input requests. A
      missing scope fails the step."; "allows `/state` as a scope so a case can check that a
      value is absent from state." → "allows `/state` and `/input_required` as scopes so a case
      can check that a value is absent from state or from what a step relays." The runner
      resolves any scope as a pointer and the portable check skips text items, so no Rust
      changes.
    - Without the two `pendingAction` expectations, the `status.pending` entry and its capture,
      it passes on today's engine: run it so before its expected-failures entry, and report the
      last line.

    One entry each in `conformance/conventions/requests/index.yaml` and
    `conformance/expected-failures.yaml`, in `id` order, the latter's reason "PND-005, order 309:
    no keyed hook's device code is kept, raises a sign-in action or is named in pendingAction
    yet; DEC-103's engine order makes it pass and removes this entry". Not
    `conformance/internal-cases.yaml`: the case is portable. Declare it in
    `docs/work-orders/309-declared.yaml`, in [297's](297-declared.yaml) form, then run
    `python3 tools/promise_standing.py --write`.

## Start check

```sh
j() { tr -s ' \n' '  ' < "$1" | grep -oF -- "$2" | wc -l | tr -d ' '; }
k() { f=$1; shift; for s; do j "$f" "$s"; done | paste -sd' ' -; }
ls spec/promises | grep -c '^clients\.yaml$'  # 1
j spec/README.md 'adds no rule of its own'  # 1
j experiments/012-model-checking/account.yaml 'Work order 308 added the records export read to its when; R1 was not rerun against it.'  # 1
sed -n '/^## DEC-103, /,/^## DEC-104, /p' docs/decisions/log.md | grep -c '^Status: accepted, not done'  # 1
grep -rhoiE --exclude=CHANGES.md '(control )?panel' spec | grep -vic '^control panel$'  # 33
cat spec/promises/pending.yaml spec/implementation-defined.yaml | grep -cE '^- id: (PND-017|DL22)$'  # 0
k spec/promises/pending.yaml 'The engine alone renders evidence at its panel.' "Only root's own panel shows their" 'device user code where relevant,' 'has a string at its account pointer.'  # 1 1 1 1
k spec/interface/implementation.yaml "for device it says the code is in the engine's panel." 'never in its input request, which holds only mode, message and url.' 'No text from the hook is relayed.' 'raised or holding the request (PND-005, PND-007).'  # 1 1 1 1
k spec/promises/enrollment.yaml 'renders the panel.' 'The panel shows the join action' "At root's panel the action shows" 'and in the panel. The panel shows the value'  # 1 1 1 1
j spec/conventions/records.yaml 'an enrollment opens, closes or expires'  # 1
j spec/core/README.md 'never serialized in these views or other wire messages. The engine shows them in its own panel and records them with the answer.'  # 1
j spec/core/results.yaml 'Wire reads withhold code and fingerprint values even from answer records (PND-004).'  # 1
grep -cF "the device login's F83 and 051c" ROADMAP.md  # 1
grep -rl 'deviceCode' spec conformance engine/crates | wc -l | tr -d ' '  # 0
grep -cF '#sign-in-hook.v1"' conformance/conventions/requests/keyed-hook-dispatch/manifest.json  # 2
j conformance/case-schema/expect/absent.json '"/external_intents", "/state"]'  # 1
k conformance/README.md '`/records`, `/external_intents` and `/state`. A missing scope fails the step.' 'allows `/state` as a scope so a case can check that a value is absent from state.'  # 1 1
```

They print as shown on checkpoint f57732cd, `main` with order 308 built and fixed. The first
three lines are 308's clients file, README paragraph and REC-001 account note: where any prints
0, 308's part is missing, so stop. Where another line moved, work from where it stands and list
it under `own_choices`.

## Scope

Change, as the decisions say, in `spec/`: `promises/` `pending`, `enrollment` and `providers`,
`conventions/records`, `interface/implementation`, `core/` `operations` and `results`,
`schemas/contracts` and `implementation-defined` (each `.yaml`), both `README.md`,
`definitions.md` and `CHANGES.md`; `ROADMAP.md`'s Sign-in row;
`experiments/012-model-checking/account.yaml`'s REC-001 note alone; in `conformance/`,
`README.md` and `case-schema/expect/absent.json` for the `/input_required` scope, the case and
its manifest, its index entry and its expected-failures entry;
`docs/work-orders/309-declared.yaml`; `engine/STANDING.md` by the tool alone. Not the log
(DEC-103 stays not done), `IN_FORCE.md`, any other account row, DL8 or SEC-007 (the records
export and the secret read are other orders'), `conformance/internal-cases.yaml`, `engine/` sources or documents,
`docs/clients.md`, `packages/` or `tools/`. Where a test fails because the engine reads the
changed spec, report it and change no engine file.

## Done when

Each line prints otherwise before this order and passes after, with `j` and `k` as above:

```sh
grep -rhoiE --exclude=CHANGES.md '(control )?panel' spec | grep -vic '^control panel$'  # 0; 33 before
cat spec/promises/pending.yaml spec/implementation-defined.yaml | grep -cE '^- id: (PND-017|DL22)$'  # 2; 0 before
k spec/promises/pending.yaml 'The engine renders no evidence itself.' 'never to an Agent or into a call that starts model work' 'and every export of records, whatever its form under DL8,' 'gives a device code under IFC-049.' 'Only the evidence read gives their machine evidence' 'The engine gives no Agent a client token (CLT-002)'  # 1 1 1 1 1 1; 0s before
k spec/interface/implementation.yaml 'io.github.shrav-k.conduit/deviceCode' 'where the program shows it on the instance' 'the sign-in action IFC-049 names.' 'the person sees the join through the evidence read'  # 1 1 1 1; 0s before
j spec/promises/enrollment.yaml 'evidence read'  # 7; 0 before
j spec/conventions/records.yaml 'an evidence read gives evidence or reports refused (PND-017);'  # 1; 0 before
j experiments/012-model-checking/account.yaml 'Work order 309 added the evidence read to its when; R1 was not rerun against it.'  # 1; 0 before
k spec/core/README.md 'any wire message but the evidence read'  # 1; 0 before
k spec/core/results.yaml 'Wire reads but the evidence read (PND-017) withhold'  # 1; 0 before
grep -c '^| evidence read |' spec/definitions.md  # 1; 0 before
k spec/README.md 'The engine renders nothing itself;' "own token (DL13) gets none" 'The evidence read answers by the token a request presents' 'and codes and fingerprints are recorded with the answer'  # 1 1 1 1; 0s before
grep -cF "Order 051c, the engine's own panel, is dropped" ROADMAP.md  # 1; 0 before
git diff -U0 -- spec/CHANGES.md | grep -c '^+- .*(DEC-103, DEC-128)\.$'  # 3; 0 before
grep -c '"/input_required"' conformance/case-schema/expect/absent.json  # 1; 0 before
grep -cF '#sign-in-hook.v1"' conformance/conventions/requests/sign-in-device-code/manifest.json 2>/dev/null  # 3; nothing before
cat conformance/expected-failures.yaml conformance/conventions/requests/index.yaml | grep -c '"id": "requests-sign-in-device-code"'  # 2; 0 before
(cd engine && cargo run --offline --release -q -p conduit-conformance -- .. requests-sign-in-device-code 2>&1 | grep -c "^EXPECTED FAILURE requests-sign-in-device-code ")  # 1; 0 before
```

Guards, which pass before and must still pass; the first three keep codes out of results,
records and diagnostics. Run the whole vectors test once, last; never the whole engine suite:

```sh
export PYTHONDONTWRITEBYTECODE=1
n="conformance/conventions/requests/sign-in-device-code docs/work-orders/309-declared.yaml"
git add -N $n
k spec/promises/pending.yaml 'appear in no elicitation message, tool result, _meta, notification or record of a request' 'a request record holds no code or fingerprint value (PND-004)' "even from root's tool results." "evidence is an empty list in these kinds'"  # 1 1 1 1
k spec/promises/enrollment.yaml 'Any part of it appears in a record, result, inspection, observation, diagnostic or _meta' 'Diagnostics hold neither fingerprint value, code nor part of a join action.'  # 1 1
k spec/interface/implementation.yaml 'No message holds a code or fingerprint.' 'Neither key holds evidence values or prompts (PND-004).'  # 1 1
python3 tools/check_decisions.py HEAD WORKTREE | grep -E '^(No-case ratchet|Errors)'  # head one below base (PND-004 gains a case, PND-017 enters with one); Errors: 0
for t in check_docs check_schemas check_model_account check_private_paths check_roadmap; do python3 tools/$t.py | tail -1; done  # Errors: 0, five times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/309-declared.yaml; echo "exit $?"  # 0 undeclared; 0 errors; then exit 0
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^(spec/((promises/(pending|enrollment|providers)|conventions/records|interface/implementation|core/(operations|results)|schemas/contracts|implementation-defined)\.yaml|(core/)?README\.md|(definitions|CHANGES)\.md)|ROADMAP\.md|engine/STANDING\.md|experiments/012-model-checking/account\.yaml|conformance/(README\.md|case-schema/expect/absent\.json|expected-failures\.yaml|conventions/requests/(index\.yaml|sign-in-device-code/[^/]+))|docs/work-orders/309-declared\.yaml)$' | wc -l | tr -d ' '  # 0
(cd engine && cargo test --offline --release -p conduit-loader --test examples)  # reads spec/core
(cd engine && cargo test --offline --release -p conduit-conformance --test core_boundary)  # reads spec/core
(cd engine && cargo test --offline --release -p conduit-conformance --test pieces)  # reads case-schema
(cd engine && RUST_TEST_THREADS=4 cargo test --offline --release -p conduit-core)  # the core's tests
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release -p conduit-conformance --test vectors)  # the whole vectors test, once, last
git reset -q -- $n  # stage nothing
```

Report each changed sentence, the case's first failing step, the last line of its run without
the two `pendingAction` expectations, the `status.pending` entry and its capture, and every
check's last line.

## What follows

313, DEC-103's engine order: the evidence read, its records and refusals, the export's
withholding, the device code kept and its action, IFC-049's message and `pendingAction`, which
pass the case and remove its entry, with a fingerprint fixture while enrollment is unbuilt. It
also adds to the case the positive check that the answer record keeps the code: a record
expectation matches an array by its length, and 313 settles the evidence list's. DEC-103 is done
when it merges. Then 314, `conduit evidence ACTION --client FILE` and the device sign-in on the
controlling terminal only; 318, the web UI's sign-in pane; 325, the gaps, with the panel
sentences of `engine/CONFORMANCE.md` and `docs/clients.md`. Enrollment's own orders build ENR-003
to ENR-005 as written; `IN_FORCE.md`'s panel lines go with the rulings' consolidation.

## Record

Run on 2026-11-24 through Conduit itself, in Pacific time, stacked on order 308 (root's client
tokens), built and queued to merge.

**The draft.** Written on 2026-11-23 before 308's fix turn; verifier-1 checked it adversarially
against 308's final text (three musts and a should, among them a prerequisite check that wrongly
found 308 missing), and the drafter, `root-drafter.turn.v1`, on the Team seat, revised it.

**Worker-1's turn**, on the primary ChatGPT account, carried out the whole order; the new case
fails first at step 13, where the engine's keyed device-code sign-in action is still to be built.

**Two blind reads.** The Codex verifier, `root-verifier-1.turn.v1`, passed it with no finding. The
Claude reader, `root-reader-a.turn.v1`, on the Team seat, passed it with one should (what a plain
sign-in hook's `deviceCode` gets) and three nits. One fix turn by worker-1 answered the should and
two nits; the third, the case's coverage of the hook's own end record, waits for the engine order
that raises the keyed device-code action. The gate's run on the squash is the coordinator's, at
the merge.
