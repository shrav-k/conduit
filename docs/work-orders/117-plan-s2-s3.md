# Work order 117 (PLAN-A): the order-level plans of S2 and S3

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Your report must match the schema in `004-i2-01-vectors-and-first-start.schema.json`, the
schema the orders share. This is a paper order: it builds no Rust and writes no vector, so its
`vectors` list is empty. It has no network access. Never print a whole large file: use `head`,
`tail`, `grep`, `sed -n` or a count.

## What and why

An order of the scenarios lane under [ruling 71](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-71/README.md). The owner
accepted the pre-registrations of S2 to S10 under [ruling 75](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-75/README.md),
D. Each says what its scenario must show and, in its section "What it needs first", what must
exist before it runs. None says which work orders build that, in what order, or what can start
today. This order writes that plan for S2, one service login shared by two Agents, and for S3, S1
and S2 across two machines. Sister orders 118 (S4, S5, S6 and S9), 119 (S7, S8 and S10) and 120
(A63, the providers) write the others in the same form, at the same time.

A plan is for the lane coordinators and the admin. It binds nothing, and it changes nothing the
owner accepted. Every order it names that changes `engine/` or `spec/` is a proposal to the admin,
who is the merge authority for those directories and writes those orders. A fresh skeptic reviews
each plan's split before any order in it is dispatched.

Read:

- the two pre-registrations, [S2's](../../experiments/013-s2-shared-login/README.md) and
  [S3's](../../experiments/014-s3-two-machines/README.md), all of each, with the owner's answers
  at the end of "Open for the owner";
- [ROADMAP.md](../../ROADMAP.md): [the order of the work](../../ROADMAP.md#the-order-of-the-work),
  [the scenarios](../../ROADMAP.md#scenarios), and the register's rows A6, A22, A73, A74 and A81;
  A63's row in [docs/AUDIT.md](../archive/AUDIT.md);
- [batch 1's plan](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/spec-batch-1/README.md), its section "The work orders", which
  ends with the critical path: the numbers, contents, sizes and dependencies of orders 042 to 053;
- the order files under `docs/work-orders/` for work that is written but not all merged: 042,
  049a1, 050a, 070 to 072, 075 to 082 and 038c. Order 049a1's section "What and why" and order
  080's describe the side branch `s3/m2`;
- [engine/README.md](../../engine/README.md) and [engine/CONFORMANCE.md](../../engine/CONFORMANCE.md):
  what the engine does now, and its sections on choices still required. The DL16 row "executor
  coverage" and the DL7 rows say what is unserved;
- [conformance/README.md](../../conformance/README.md), for the form of a vector;
- [the safety catalogue](../implementation/SAFETY_CATALOGUE.md) and
  [G5's account](../../experiments/012-model-checking/G5.md), for which promises are safety
  promises and which are static (to be shown by vectors);
- [IN_FORCE.md](../archive/IN_FORCE.md), topics 9 to 13 and 15; rulings
  [46](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-46/README.md), [47](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-47/README.md),
  [61](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-61/README.md) (batch 2), [68](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-68/README.md),
  [72](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-72/README.md), [75](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-75/README.md) and
  [76](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/ruling-76/README.md), with its later answers;
- `packages/agent-codex/`: the form of a package crate (`Cargo.toml`, `conduit.yaml`,
  `contracts.yaml`, `README.md`, `tests/`);
- the guides [1Password and Linear](../guides/1password-and-linear.md),
  [a second machine](../guides/second-machine.md), [accounts](../guides/accounts.md) and
  [Docker](../guides/docker.md).

## The state of the work, as the admin gave it on 2026-11-11

Not all of this is in the tree. Check what you can against it, and report any difference.

1. **What is merged.** Judge it from the tree at your base and `git log --oneline`. An order is
   merged when the tree holds its change, not when its order file is present: the files of
   orders 042, 049a1, 050a, 070 to 072, 075 to 082 and 038c reached `main` before their work did,
   or may have. Write at the top of each plan the commit you read and what you found.
   - Order 041b is merged: `retire-with-resources.v1` and `retire-with-agents.v1` run, DL1's
     ordering of container retirement is documented, and control reconciliation applies the held
     input values (REV-010). `declare-lost.v1` and control dispatch are still unfinished, and the
     engine fetches only `file` URLs (CONFORMANCE.md's DL7 row). The pre-registrations were
     written before 041b merged: plan only what CONFORMANCE.md still lists as unfinished, and say
     where a README's "What it needs first" is already met.
2. **The S1 rerun's pin.** Batch 1 runs to order 053; then the build is pinned to a tag and the
   rerun measures it. An order that changes the starting snapshot of the vectors, root's tools, or
   what S1's author does, waits for the pin unless the admin places it on a side branch. After
   the pin, the scenarios' core orders build on `main`, in two or three lanes at once.
   - **Batch 1's orders, as the coordinators split them** (sizes before the pipeline's fixes). Batch
     1's plan has only 046, 047, 048a, 048b, 050 and 052a; the splits are:
     - 070 (E1): the core stops copying the whole state per transition. M-L. 071 (S0a): the
       manifest in pieces, vectors in parallel. M-L. 072 (LST): `list.v1` in the shell. XS.
     - S0b: the core's seams: an operations registry, the coming State maps (tombstones, pending
       actions, machines) declared, the core's input-required output declared, and `step`'s arms
       in modules. M. After 070. S0c: the CLI's commands in a table. M. After 070.
     - 042: tombstones, lift, inventory, provenance. L+. 046a: refusal tiers, a diagnostic on
       every reason, the runner's assertions, the CLI's tier 2. L. 046b: closed Conduits from
       tombstones. M. After 042 and 046a. Order 046a, as written, moves tier 2 for callers other
       than root to 046b. It moves the outcomes the engine decides (FR-353's half of IFC-050, its
       former decision 6) to a new order 046c, after 046a and before 047. It moves F2's build and
       vectors, with F3's other vectors, to a separate admin order not yet numbered, because F2
       needs ruling 80's repeat exemption. Each is the coordinator's choice, for FR-264, open to
       the owner's strike.
     - 047: the pending-action core. L. After 046c. The coordinator cuts it into four, each after
       the one before (FR-264; the coordinator's, open to the owner's strike): 047, the setup
       action (PND-006), computed and raised at root's own inspection of its instance until it
       expires, S-M; 047b, where actions are raised: root and each Interface whose scope holds a
       subject, evidence disclosed only as inspection allows, `list.v1`'s `pending` output and
       the `unanswered` key; 047c, `answer.v1` in place of its stub, with stored answers; 047d,
       the notice kind (PND-007). 048a-1: CTR-013 in the loader, IFC-016's
       detection, the signIn fixture Type. M. 048a-2: sign-in as a kind of pending action,
       PND-005, SignInUndone. L. After 047, 047b, 047c and 048a-1 (the coordinator's, open to the
       owner's strike). Order 048a1, as written, moves IFC-016's
       detection from 048a-1 to 048a-2, which raises PND-005, its other half (the coordinator's
       decision, open to the owner's strike), and leaves CTR-013's comparisons across Types
       (client IDs across addresses, confirmClientIds, REC-002, the logins outputs of install.v1
       and inspect.v1) to a follow-up order the coordinator writes after it (the coordinator's
       decision, open to the owner's strike). 048a-1 comes after 046a. The coordinator cuts
       048a-2 into five, each after the one before (FR-264; the coordinator's, open to the
       owner's strike): 048a-2, order 048a2, a lapsed login raising the instance's sign-in action
       (F84's two halves, IFC-016's detection) and the conflict of a second `sign-in.v1` of one
       instance (PND-010), kept together because ruling 82 (point 6, o1 and o4) and the targeted
       review name 048a-2 as their carrier, with a sign-in action's expiry seven days under DL19;
       048a-3, the hold (PND-005's `then`); 048a-4, setup's account check (PND-011's setup half),
       the wrong-account undo and SignInUndone; 048a-5, `sign-in.v1` dispatched, with IFC-049's
       relay and polling; and 048a-6, the returns (PND-013, PND-014). The coordinator cuts 048a-5
       into seven, each after the one before (FR-264; the coordinator's, open to the owner's
       strike): 048a-5, order 048a5, the refusals before any part, with the shell forwarding
       `clientCapabilities` and `signInLogin`; 048a-5b, the account check first, the signed-in
       answer and the stub removed; 048a-5c, the fixed-port refusal; 048a-5d, order 048a5d, the
       `sign-in-hook.v1` part and its answer's form, after 048b-relay2 too and, since ruling 86,
       after orders 207 and 209; 048a-5d2, order 048a5d2, IFC-049's URL match, cut from 048a-5d
       when its order was refreshed; 048a-5ef, order 048a5ef, the engine's message and the
       input-required output that 048b-relay1 relays, and polling on the retry; and 048a-5gh,
       order 048a5gh, another account undone during polling, and DL18's end. The last two were
       four parts, 048a-5e, 048a-5f, 048a-5g and 048a-5h, until the owner joined them in pairs on
       2026-11-19, waiving FR-264's one behavior per order for them (ruling 88). It cuts 048a-6
       into three: 048a-6, order 048a6, a return where none is taken, with the shell forwarding
       `signInReturn`, after 048a-5 alone; 048a-7, an accepted return passed on, after 048a-5gh
       and 048a-6; and 048a-8, a redirect return checked and rebuilt, after 048a-7. Ruling 88
       moves 048a-7 and 048a-8 off 0.2.0's path and the dogfood path, to after the dogfood,
       beside the keyed release: nothing is keyed in 0.2.0 (ruling 86), so PND-013's first check
       fails for every 0.2.0 package. The shell issues, keeps and
       checks a sign-in's requestState (order 048b-relay1), and a retry reaches the core only as its
       `respond` input. MC9a's pre-registration is order 201, which merges before 048a-2 is
       dispatched.
     - 048b-relay: the shell relays `input_required` (`server.rs`, `runner.rs`). M. After S0b, which
       no order carries. The coordinator cuts it into two (FR-264; the coordinator's, open to the
       owner's strike): 048b-relay1, order 048b-relay1, the core's input-required output and retry
       input declared, and the server relaying the output with a requestState the shell issues,
       keeps in memory and checks, after nothing; and 048b-relay2, the runner declaring URL
       elicitation toward signIn Types (IFC-045) and sending a part again with its implementation's
       requestState, after 048a-2 merged and 048b-relay1. 048b-join: S-M. After 048a-5gh, the
       last part of 048a-2's entry on the dogfood path, and 048b-relay2; it joins the URL relay
       and polling only, its return leg moving after the dogfood with 048a-7 and 048a-8 (ruling
       88). 051a: shell commands (`list`, `fleet`,
       `retire --with-resources`). M. After 042 and S0c. 051b: the pending-action commands
       `pending`, `sign-in` and `answer`. M. After 047 and 048b-join. The coordinator cuts 051b into
       three (FR-264; the coordinator's, open to the owner's strike): 051b (order 051b),
       `conduit pending`, `conduit answer` and the unanswered hint, after 047c alone; 051b-2
       (order 051b2), `conduit sign-in` with URL elicitation, the client A5's live check uses,
       after 048b-join; and 051b-3 (order 051b3), the carried return from the command line (D53),
       after 051b-2 and 048a-8, and so after the dogfood, beside the keyed release (ruling 88). A
       dogfood slot on the Mac signs in after 051b-2 (ruling 85, point 5); a slot's sign-in that
       needs a carried return follows 051b-3.
     - 050: the Agent packages 0.2.0, with each Agent's home, the login flows and the sign-in hooks,
       built on orders 050a and 076 (the `.v2` Types and their clients' own tools), whose work is on
       their branches, not yet on `main`. M plus a run. After 048b-join in the merging (ruling 82,
       point 3), which binds 0.2.0, the packages that 050n merges. Its .v2 Types state the fixture's
       shape as order 202 realigns it under ruling 83: account required with no default, a string or
       null, with no apiKey and no oneOf. The coordinator cuts it into 050b to 050o (FR-264;
       the coordinator's, open to the owner's strike), continuing 050a's letters, each with what it
       comes after:
       - 050b, spec: the connection Conduit manages for a Claude sign-in, F95, the three stale
         route texts, and Codex's browser-opens limit. After ruling 82 and order 199.
       - 050c, each `.v2` Agent's own client home inside its state directory. After the stack's
         rebase onto `main` and order 045.
       - 050d, the `.v2` wrappers stop their client's whole process tree (the full review's
         order 16). After 050c.
       - 050e, failed turns as fields, with a network class, and a lapsed login in a turn (the
         full review's order 17). After 050d, and 048a-2 written.
       - 050f, the `.v2` inputs: account, toolsDirectory, and the description sentences (i) and
         (ii), with no apiKey, and the wrappers' `.env` refusal reworded without its apiKey reason
         (ruling 83). After 050e, and 048a-1 and order 202's work merged with the branch rebased
         onto them.
       - 050g, desk reads: what each client's logout revokes, and the scope of each. A paper
         order; after nothing.
       - 050h, the retire hook: each `.v2` Agent signs out at retirement (D53). After 050f, and 050g
         merged with its outcome recorded. Its tip is where the two lanes split.
       - 050i, claude-code.v2's account and sign-out hooks. After 050h, and 048a-4 written.
       - 050j, claude-code.v2 states signIn, with its redirect login and sign-in hook. After 050i,
         and 048a-1 merged with the branch rebased onto it.
       - 050k, claude-code.v2's code-page login, chosen by signInLogin. After 050j.
       - 050l, codex.v2's account hook asks Codex itself through account/read, and its sign-out
         hook. After 050h, the coordinator's reading that order 197 confirms the route (if not,
         the owner first, under ruling 82, point 1), and 048a-4 written.
       - 050m, codex.v2 states signIn: its browser login, its device login refused, and its keyed
         sign-in hook. After 050l, and 048a-1 merged with the lane rebased onto it.
       - 050n, the Agent packages 0.2.0, joined and merged, the last 050 order. After 048b-join
         merged, the live check (A5 stage 1, step 1) run and its results merged with A5's row,
         050b merged, and 050k and, on a pass, 050m.
       - 050o, the managed connection for a Claude sign-in, built in the Interface. After 051b-3
         merged (and so 048b-join and 048a-8, after the dogfood under ruling 88), and 050b merged.
       - 203, the full review's order 62: `new-conversation.v1` in each Agent package, not marked as
         model work, released as 0.2.1. After 050n merged, or from its verified branch by a dispatch
         note; no part of 0.2.0 (the coordinator's placement, open to the owner's strike).

       How they merge: 050c to 050h stack on one branch, built on 050a's, 076's and 078's work
       rebased onto `main`, and rebased again after 048a-1, after order 202's work and after
       048b-join. From 050h it splits into a Claude lane (050i to 050k) and a Codex lane (050l and
       050m), which run in parallel. None of them merges alone: each is a checkpoint with its Record
       in its own order file, and 050n carries them to `main` as one change, with the Codex lane
       only if the live check passed. No archive built from the Codex lane, or from any unmerged
       0.2.0, is ever installed as codex.v2; the dogfood store keeps its 076-branch archive until
       0.2.0 merges. 050b, 050g and 050o merge to `main` on their own: 050b and 050g at any time,
       050o after 051b-3. That 050b and 050g, which hold no package, may merge before 048b-join is
       the coordinator's reading of ruling 82, point 3, open to the owner's strike. The split's open
       points stay with the coordinator, and those it names for the owner with the owner: the live
       check's time, which the owner picks, told first; on a fail of it, Codex's route, with FR-118
       (ruling 82, point 1; ruling 83 leaves no API-key route in 0.2.0); order 197's route only if
       the coordinator does not read it as confirming; and each dogfood slot's one sign-in after
       0.2.0 and 051b-2, or 051b-3 where it needs a carried return (ruling 85, point 5).
     - 052a-1 and 052a-2: plan and apply. L each. After 069 (K3), 043b, 042 and 051a. The
       plan-and-apply golden cases and README keep agents-0.2.0's old digest (`479ef470...`)
       until 052a-1, or whichever of the two first builds plan against those cases, re-pins it,
       by order 048a1's decision 6. 052b: replacement and authoring commands. 053: the rerun's
       preparation, last.
3. **Batch 2** (ruling 61) is drafted on its own branch and merges to `main` only after the owner
   judges the rerun's bar. Name its orders `B2-S` (specification), `B2-C` (core) and `B2-H` (shell), and
   say which behavior you need from it; it holds, among others, the rule on secrets for an Agent
   that others can drive (S2's G1).
4. **The Windows computer as a node** (the side branch `s3/m2`, merged to `main` only after the
   pin, under ruling 76's later answers). Its orders:
   - **AGT** (order 078): the Codex Agent item found on that machine's PATH. XS.
   - **ADDR** (order 079): the engine's second, `https` address, which admits only tokens of runs
     placed on another node, never root's. M.
   - **DSP** (order 080): the shell calls runtime providers, asks `server/discover` first, issues
     each provider run a certificate, and reaches the run through a bridge that checks TLS before
     sending anything (PRV-007, PRV-028, IFC-017). It also forwards other provider operations,
     which serves enrollment's machine calls. L+.
   - **049a-1** (order 049a1): enrollment in the core. L.
   - **SSH-R**, lane 9: an SSH runtime provider in `packages/provider-ssh`. Runs are systemd user
     units on the other machine; a gate on the engine's machine admits only the engine's token,
     and a stop kills the run's whole process tree; owed stops are kept and carried out at the next
     contact (PRV-021). Tested only where a test host is configured. L+. Depends on `main` only.
   - **SSH-M**, lane 9: an SSH machine provider in the same package: enrollment with a fresh key
     per enrollment, evidence that is the host key's fingerprint, `list-machines.v1` and a minimal
     `place.v1`. M. After 049a-1. It is the admin's recommended answer to M2-1, below, which the
     owner holds; the other candidate is a Tailscale machine provider. Plan for "the machine
     provider M2-1 selects", and name SSH-M only as the candidate.
   - **051c**, revised: the panel, `conduit machine enroll`, `admit` and `refuse`, and a loop that
     reports the machines every DL5 interval. M. After 049a-1 and DSP.
   - **049b**, revised: the fixture machine provider and its vectors. M. After 049a-1.
   - **049a-2**: PND-008's pending actions for enrollment. M. After 047 and 048a-2.
   - Four choices are held for the owner: which machine provider enrolls the Windows computer
     (M2-1), which operating-system user runs execute as there (M2-2), how TLS is terminated at the
     engine's `https` address (M2-3), and whether that machine's Linux is locked down (M2-4). Name
     no answer to any of them.
   - Its owner's set-up (stage 0) also yields A74's machine observations. It proves no part of
     S3: not partitions, loss, owed stops under faults, the Docker profile or second accounts.
5. **A22 stays open** (the admin's decision, option (c)): v0's engine runs in the owner's
   logged-in session, where experiment 005 showed that keychain reads work. S2 claims no daemon
   session. The keychain store does not wait for A22.
6. **A6's traces** come from S2's and S4's runs on the engine (the admin's decision). Discovery,
   invocation and refresh come from S2; the lost response from S4.
7. **Safety vectors.** SV1 adds the field naming a vector's safety promise, after order 071 (the
   manifest in pieces) merges; SV2 tags existing vectors; SV3 writes S1's missing safety vectors;
   SV4 makes every later order tag its own.
   A scenario's safety vector is written with its field once SV1 is merged, and not before.
8. **Real clients.** Ruling 75, D4 reads: "Beyond S1 and S2, the only real-client run is S4's one
   lost-response replay on a second account". It answered the optional replays of S4, S5, S6 and
   S9. Ruling 72, point 2, and ruling 75, D2, give S3, S7, S8 and S10 second subscription
   accounts for their Agents. Where a plan's runs depend on how D4 is read, say so under "For the
   admin"; do not settle it.

## The decisions it applies

1. **Where the plans live.** S2's is `experiments/013-s2-shared-login/plan.md` and S3's is
   `experiments/014-s3-two-machines/plan.md`, both new. In each README, append to the section
   "Status" one sentence: "Its order-level plan is plan.md, written by work order 117; the plan changes nothing accepted
   here.", with "plan.md" a link to the new file beside the README. Change nothing else in either README.
2. **The form.** The plans of orders 117 to 120 have the same sections, so that the admin can
   read them together. Keep each under about 220 lines.
   1. A box, "In short", with one line for each order that changes `engine/` or `spec/`
      (proposed to the admin), one for each question for the admin, and one for each question for
      the owner.
   2. *Status*: "Written on DATE by work order 117, against `main` at COMMIT. A plan for the lane
      coordinators and the admin: it binds nothing, and changes nothing the owner accepted in
      [README.md](README.md). Orders that change `engine/` or `spec/` are proposals to the admin.
      No order named here has been dispatched."
   3. *What `main` has now*: for each need in the README's "What it needs first", and each gap in
      "What `spec/` does not yet decide", what the tree already does, with evidence (a file and
      line, a test or a vector), and what is missing.
   4. *The orders*: a table with the columns ID, Kind, What it does, Promises, Depends on, Size,
      Who and Starts. Then, for each order, a short scope of three to eight lines: the files or
      crates it changes, the hot files among them (decision 5), what it must not change, the
      vectors it adds by the README's names, and its checks.
   5. *Shared with other plans*: each shared ID (decision 4) that this plan uses and does not own,
      and what it needs from it.
   6. *The order of the work*: the dependency chain; the critical path from today to the
      scenario's last run; what can start now on `main`, in the order to dispatch it; what waits
      for the pin, for batch 2, or for the owner.
   7. *For the admin*: each question on a split, a placement or the order of merging, with its
      options and a recommendation, marked as a recommendation.
   8. *For the owner*: only a question that the split raises and that ruling 75's answers do not
      settle, in the same form. If there is none, say so.
   9. *Limits*: what the plan does not settle.

   Link only to files that exist in your tree. Name a sister plan, `docs/implementation/PROVIDERS.md`,
   `experiments/006-across-machines/` or any other file not yet written in backticks, not as a
   link.
3. **Kinds, owners and sizes.**
   - **Kind** is one of: *spec* (`spec/`), *core* (`engine/crates/core` or `loader`), *shell*
     (`engine/crates/shell`), *provider* (a provider package under `packages/`), *server* (a
     package or stub that a scenario's tasks use, which is not a provider), *harness* (code that
     drives a scenario or injects its faults), *vectors* (cases under `conformance/` and nothing
     else), *probe* (an experiment of the register), *run* (a counted author run, which the
     coordinator carries out with the owner, not a Codex order), and *owner* (a step of the
     owner's, not an order).
   - **Who** is one of: *admin* (any order that changes `engine/` or `spec/`: proposed to the
     admin, never dispatched by a lane); *lane 6* (safety vectors); *lane 8* (providers and
     scenario servers); *lane 9* (A74 and S3's machine work); *lane 10* (scenario vectors,
     scenario harnesses and runs); *owner*. A vectors order whose cases pass only after a core
     order is part of that core order, and so the admin's. The admin is also the merge authority
     for the conformance runner and manifest (ruling 71, point 1): a vectors order that edits
     `conformance/manifest.yaml`, a manifest piece shared with other cases, or the runner is the
     admin's too.
   - **Size** is the class before the pipeline's fixes: XS under 45 minutes, S 1 to 1.5 hours, M 2
     to 2.5 hours, L 2.5 to 3.5 hours, L+ more than L; a run is about an hour of the owner's
     presence. Give an estimate of lines where you can, and split any order larger than L.
   - **Starts** is "now", when everything it depends on is in the tree at your base and it waits
     for neither the pin nor the owner; otherwise "after" and what it waits for.
4. **Shared IDs.** The four plans name shared work by these IDs, so that they agree. A plan may
   split an order it owns into parts with a numeric suffix (`S2-L1`, `S2-L2`); other plans cite
   the unsuffixed ID. Cite any other order by the number `main` or batch 1's plan gives it (070,
   071, 072, 075, 038c, 043a, 043b and so on). Invent no other ID for shared work, and name this plan's own orders `S2-` and
   `S3-` followed by a short tag of your choice.
   - Batch 1, by its numbers and the splits the admin uses: 042, 046a, 046b, 047, 048a-1, 048a-2,
     048b-relay, 048b-join, 049a-1, 049a-2, 049b, 050 (the Agent packages 0.2.0, with order 050a),
     051a, 051b, 051c, 052a-1, 052a-2, 052b and 053; `PIN`, the rerun's pin.
   - The specification's fixes: 077 (fenced reconciliation), 081 (one run per instance), 082
     (storage loss and concurrent first installs). Each order file is on `main`; read its status
     from the tree. Batch 2: `B2-S`, `B2-C`, `B2-H`.
   - The Windows node: AGT, ADDR, DSP, SSH-R, SSH-M, as in point 4 above.
   - Safety vectors: SV1, SV2, SV3, SV4.
   - **Owned by S2's plan (this order):** `SEC-D`, the engine's reading and delivery of a secret
     (SEC-006 to SEC-016, among others), which S3 and S10 need too; `S2-F`, the restriction
     contract of O3 (explicit issue IDs with a deadline, refused outside that scope) as a package
     of contracts; `FLT-D`, the engine's delivery of onward identity and filters (ACC-017,
     IFC-019, IFC-020) and its check that a target supports a filter (CON-022), which S8 needs
     too; `S2-L`, Linear's implementations (an unchanged plain server, a small adapter
     and a Conduit-aware implementation) and the local Linear stub its vectors use.
   - **Owned by A63's plan (order 120):** `A63-H`, the harness for provider-contract vectors;
     `A63-RP`, `A63-MP` and `A63-PS`, the packaged local runtime, machine and package-source
     providers (a local process, the local machine, a local directory); `A63-FS`, the file secret
     store; `A63-KC`, the macOS keychain store (S2's store); `A63-DR`, the Docker runtime; `A63-GS`,
     the Git package source; `A63-1P`, the 1Password store, after A73; `PSD`, the engine's dispatch
     of package-source calls and its own `https` fetching (DL7), with the archive check (PRV-017,
     PKG-026) and scheme claims (PRV-013, PRV-016). `A63-DR`'s plan also says what an Agent
     package needs to run in a container (its home, its sign-in's browser callback). Order 120 decides each one's scope; this plan says what S2 and
     S3 need of each.
   - **Owned by order 118:** `SCR`, the scripted MCP client that the runs of S4, S5, S6 and S9 use
     in place of real clients (ruling 75, D3), and the `S4-`, `S5-`, `S6-` and `S9-` orders.
     S2's plan says whether S2's scripted protocol driver for E02 can be `SCR`.
   - **Owned by order 119:** the `S7-`, `S8-` and `S10-` orders.
5. **Hot files.** Name, for each core and shell order, which of these it edits, so that the admin
   can sequence them: `engine/crates/core/src/requests.rs`, `access.rs`, `registration.rs` and
   `lifecycle.rs`; `engine/crates/shell/src/server.rs`, `runner.rs`, `lib.rs` and
   `identity.rs`; the conformance runner's `lib.rs`; the manifest's pieces; the CLI's command
   tables.
6. **S2's plan.**
   - Its Agents need the Agent packages 0.2.0 (050, built on 050a and 076) and sign-in end to end
     (048a-1, 048a-2, 048b-relay, 048b-join, 051b), from batch 1. Say which of S2's tasks need
     which.
   - Its engine needs, from the README, beyond `SEC-D` and `FLT-D`: filtered repeat dispatch
     (OPS-024), replacement and repair, and real clients' tool changes. Say which are met at your
     base.
   - The Docker runtime (`A63-DR`) serves D20's isolated profile and S2's runs, as S2's "Runs"
     says. Say what S2 needs of it and whether the runtime's dispatch (DSP) must be on `main`
     first.
   - Every vector V1 to V6 of S2's README is placed in exactly one order. A vector that needs the
     Linear stub depends on `S2-L`.
   - Say whether E02's scripted protocol driver can be `SCR`. Order 118 plans `SCR` to speak MCP to
     the engine as an Agent with the Agent's own token, send keyed repeats, hold a call at a
     barrier, and record each request and reply. Say what more E02's keyed replay after the
     deadline and its forced stale calls need, so that order 118's plan can include it.
   - Name the preparation the README asks for (the Rust harness that fixes the deadline clock,
     changes authorization data, pauses a dependent call and fails restoration partway) as a
     *harness* order, and say where its crate lives: under `experiments/013-s2-shared-login/`.
7. **S3's plan.**
   - Build on the Windows node's orders in point 4; do not plan them again. Say what S3 needs
     beyond them: partitions and loss, `declare-lost.v1` and PLC-024's cause (G5 of S3's README),
     owed stops under faults, the Docker profile on the second machine, the second accounts, and
     S2's packages on two machines. Name each as an `S3-` order or as a shared ID. The Docker
     runtime itself is `A63-DR` (order 120): say what S3 needs of it on the second machine, and
     plan no second Docker provider.
   - A74 runs first. Plan it as a probe in `experiments/006-across-machines/`, the directory its
     register row names, in at most two orders. S3's README already maps its tasks to A74's
     hypotheses H1 to H10: say which of A74's orders each task waits for.
   - S3 exercises the second implementation of the machines contract: the machine provider that
     M2-1 selects, of which SSH-M is the admin's candidate. Say which machine contract vectors it
     must pass, without naming M2-1's answer.
   - Place every vector V1 to V7 of S3's README in exactly one order, and say which safety promise
     each names. Order 038b's enrollment promises now meet part of S3's G4: say what is left.
8. **No new language and no answers for the owner.** A behavior a scenario needs that `spec/`
   does not state is a finding of class gap in your report and a line of "What `main` has now",
   with the spec order it would need, proposed to the admin. Name no answer to M2-1 to M2-4 or to
   any question the owner holds.
9. **No secrets, no local paths.** The plans name no machine name, network name, user name or
   local path. Write `<lab>` for a lab directory.

## Scope

Change only:

- `experiments/013-s2-shared-login/plan.md` and `experiments/014-s3-two-machines/plan.md` (new);
- one sentence appended to the section "Status" of each of their READMEs (decision 1).

Do not change any other file: not `spec/`, `conformance/`, `engine/`, `packages/`, ROADMAP.md,
`experiments/README.md`, IN_FORCE.md, docs/AUDIT.md, any other experiment, or any record or
ruling. Report anything else that needs changing.

## Done when

From the repository root, these pass:

- `python3 tools/check_docs.py`
- `python3 tools/check_rulings.py`
- `python3 tools/set_names.py --check`
- `python3 tools/check_schemas.py`
- `python3 tools/check_roadmap.py`
- `python3 -m unittest discover -s tools/tests`, with the interpreter that has PyYAML
- `git diff --check`

Run these with `bash`. Each prints nothing when it passes:

```bash
grep -rn -E "/Users/[A-Za-z]|/privat[e]/tmp|/home/[a-z]" experiments/013-s2-shared-login experiments/014-s3-two-machines
grep -rn -E "[[:space:]]+$" experiments/013-s2-shared-login experiments/014-s3-two-machines
```

Report each gap as a finding, each order you propose and each estimate as one of your own
choices, and each difference from the state of the work above as a finding. Do not stage
anything.

## Record

Run on 2026-11-11 on the Mac, beside orders 118 to 120, from base 31acd73: the worker in 17
minutes (1049 s), then a fresh verifier in 8 minutes (454 s), which found nothing to change. The
verifier's sandbox could not run the unit suite; the lane coordinator ran every check of "Done
when" on the result, all clean, including the unit suite and both scans.

The result is two plans, `experiments/013-s2-shared-login/plan.md` (199 lines) and
`experiments/014-s3-two-machines/plan.md` (219 lines), and one sentence in each README's Status.

- **S2.** Lane 8 can start now: S2-F (the restriction contracts, S), then S2-L1 (the Linear stub
  and aware implementation, L) and S2-L2 (the plain server's qualification and the adapter, L).
  It proposes to the admin SEC-D1 to SEC-D3 (secret reads, delivery and secret-bearing remote
  connections), FLT-D1 and FLT-D2 (filters and onward calls), and S2-V (vectors V3 and V6), all
  after the pin. S2-H, the fault harness, extends `SCR`. The runs wait for batch 2 (G1), 050 with
  the sign-in chain, 052b, A63-KC, and A63-DR with DSP for the isolated profile.
- **S3.** S3-A741 (A74's engine-free stand-ins) can start now, on lane 9. It proposes to the admin
  S3-CS (PLC-024's portable loss cause), S3-L1 and S3-L2 (declare-lost, provider-gone,
  unreachable and the owed stop), S3-RET1 and S3-RET2 (the carried browser return, after 038c),
  and S3-V1 and S3-V2. It builds on the Windows node's orders and names no answer to M2-1 to M2-4.
- **Findings, for the admin:** G1 (driven-Agent secrets, batch 2), G2 (package contracts), G3
  (the safety field, SV1), G4 (enrollment, now partly written by 038b, so S3's V7 can name
  ENR-006), G5 (PLC-024's loss cause), G6 (the carried return, 038c), and A1, ruling 75 D4's
  reading against the second-account runs.

Merged once the verifier was clean, at the admin's word. Each plan's split goes to a fresh
skeptic before any order in it is dispatched.
