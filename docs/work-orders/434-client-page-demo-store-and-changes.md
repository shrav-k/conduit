# Work order 434: a client's demo store, what changed since 2026-11-22, and a current client page

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; leave
`vectors` empty, since no case changes. This order changes no Rust and no promise. It needs no
network: build offline, and if a crate is missing, stop and report, and fetch nothing. Run one
cargo command at a time, and not `tools/gate.py` or the engine suite. Never print a whole large
file, diff or log: use `head`, `tail`, `grep`, `sed -n`, `cut -c` or a count. Never run `env`,
`printenv`, `set` or `export -p`, never print an environment variable's value, and never read or
print a key, a token or any credential. Run no `codex`, `claude` or `gh`, and sign in nowhere.
Unlike most orders, this one runs `conduit`, but only the binary you build in decision 2, only
against the demo store you make there, and only with `CONDUIT_CONFIG_DIR` set to that demo's own
directory in the same shell line or an `export` in the same shell. Never run `conduit` without
it: the engine you yourself run under keeps its context in the default place, and a demo
`serve` would overwrite it. Serve the demo on port 3917 (or another free port above 3000 the page
names), never on 3000, the live engine's port. Never touch another engine's store, pid file,
config directory or process: stop only the demo `serve` you started, by its own pid, before you
report. Never pass `--store` naming any store but the demo's. Prefix each
`python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no absolute local
path, user, machine or account name, or private repository name; write a demo path as `$DEMO`.

## What and why

**The owner's words**, 2026-12-02, to the coordinator: "He's finishing his client ui alpha by
tomorrow and we need to be ready to try to connect to it and plug in". "He" is the project's
second contributor, who builds the owner's app in his own repository
([DEC-086](../decisions/log.md#dec-086-2026-11-22-a-client-outside-the-repository-is-not-bound-by-the-rust-rule),
[DEC-087](../decisions/log.md#dec-087-2026-11-22-the-owners-app-is-its-builders-to-decide-within-the-client-contract)).
He built from what the coordinator gave him on 2026-11-22, which matches `docs/clients.md` as
order 301 wrote it: the app runs `conduit` and reads its JSON lines, and never opens root's token
file (DEC-090); a fresh store, then `inspect`, `pending`, `tools`, `records`, `call` and
`answer ACTION dismissed`; his first screen, "Waiting on you", shows setup actions raised by a
Resource whose setup hook is a program that does not exist (as
`pending_and_answer_list_and_dismiss_a_failed_setup` in `engine/crates/shell/tests/serve.rs`
does), and sign-in and notice cards drawn from `pending-action.v1` in `spec/core/results.yaml`;
a badge from `unanswered`; outcomes and reasons kept apart, with `ruleId`.

So tomorrow the owner must be able to point that alpha at an engine built from `main` and see
every screen he could build show real data, with no account or login. Three things stand in
the way:

- **No demo store.** Nothing on `main` makes a store with real variety without a login.
- **Nothing says what changed** since 2026-11-22 in what he was told to read.
- **`docs/clients.md` is stale** (verified on `main` at `ab0ed463`): its section "Not built yet,
  as of `main` at `d7e63ebd`" (:81 to :96) says the client token has no order, but orders 308
  (#641) and 309 (#642) wrote it into `spec/` (CLT-001 to CLT-003 in
  `spec/promises/clients.yaml`; `admit-client.v1` and `remove-client.v1`; codes and fingerprints
  only by the evidence read to an admitted client of root, PND-004 and PND-017), while
  `engine/STANDING.md` (:92 to :94, :423, :435) still marks CLT-001 to CLT-003, PND-004 and
  PND-017 expected failures; :41 to :46, :87, :88 and :96 send codes to "the engine's panel",
  which [DEC-103](../decisions/log.md#dec-103-2026-11-23-interfaces-show-what-only-a-person-may-see-the-engine-renders-nothing)
  dropped; :89 and :134 to :136 say `apply --expect` is not built, but order 292 (#575) built it
  (`engine/crates/shell/src/help.rs` :72, :99 to :102), while `plan --output json` is still not
  built; :175 cites DEC-031 for tracking, which
  [DEC-215](../decisions/log.md#dec-215-2026-12-01-all-tracking-moves-to-a-tracker-reached-through-conduit)
  supersedes ("no tracking has moved"); :222 to :229 say DEC-089 is not built, but order 300
  (#579) built it (`tools/gate.py` :777 to :811 read `CONTRIBUTORS`).
- **Three statuses are stale.** DEC-088 and DEC-089 read "accepted, not done (order 300)", and
  order 300 merged as #579, changing `HOW-WE-WORK.md` (:91 to :96), `CONTRIBUTORS` and
  `tools/gate.py`. DEC-092 reads "accepted, not done (order 301)", and order 301 merged as #580,
  writing `docs/clients.md`, which `CONTRIBUTING.md` (:24) links.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1):
serves 2 and 7 by showing a client the grants and records the engine serves; none at risk. No
promise, case, engine source, package or tool changes.

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes:
DEC-091 has the app built now against what exists, and DEC-092 put the client page in the
repository. Existing practice: a quickstart run against a local dev server with seeded data,
and a dated changelog for an API's consumers. Not taken: a tracked shell script (AGENTS.md:
code is Rust, with only `tools/`'s Python checkers and the Workflow tool's JavaScript excepted),
a Rust demo binary (more than one turn), and a generated tools file with a check that it is
current (a follow-up, below).

**Whose order and when it runs.** The owner's words are above; what the pages say, the demo's
contents and the files' places are the coordinator's, open to the owner's strike
([DEC-029](../decisions/log.md#dec-029-2026-11-20-who-decides-and-who-does)). On `main` at
`ab0ed463` or later. Through Conduit: one Codex worker turn, the blind Codex verifier and the
Claude reader at once, since it changes owner- and client-facing text (DEC-189), one fix turn,
the gate (DEC-030, DEC-033).

**The coordinator's rulings for this order**, open to the owner's strike (the owner has not ruled
on them); list each under `own_choices` as the coordinator's:

- (a) The client page does not say whether a client builder is one of the independent builders
  of `docs/implementation/INDEPENDENT_BUILDS.md`: that sentence would read as a new ruling, so it
  is a question for the owner under "What follows".
- (b) The operations snapshot is pretty-printed JSON with sorted keys at
  `docs/clients/tools-at-first-start.json` (decision 5).
- (c) DEC-092's stale status is fixed here with DEC-088's and DEC-089's (decision 7), as the
  decision log's rule allows: only the Status line, from "accepted, not done" to "done", naming
  the pull request.
- (d) The second contributor's line in `CONTRIBUTORS` is out of scope: it needs his name and the
  owner's approval (DEC-089).
- (e) The demo engine runs with `CONDUIT_CONFIG_DIR` inside `$DEMO` and on port 3917, never the
  default config directory or port 3000 (the opening paragraph).

**Stop rule.** Stop, change nothing further, and report only for a step needing a change outside
Scope (give its failing line). Where a step of decision 2 does not do what this order says,
do not invent another: record what it printed, write the page to say so, and go on.

## The decisions

1. **Where things go.** Three new files under a new directory `docs/clients/`, which the `docs`
   part holds: `demo-store.md` (decisions 2 and 3), `changes-since-2026-11-22.md` (decision 4)
   and `tools-at-first-start.json` (decision 5). `docs/clients.md` links each from a new short
   section "Trying a client today", placed before its section 3, and from its opening paragraph.
   Each page says it is a guide that binds nothing, as `docs/clients.md` does, and names the
   commit it was run or read on and the date.

2. **The demo store** (`demo-store.md`). A recipe of shell commands, in fenced blocks, from a
   fresh clone to a running engine with a full demo store, using only what is on `main`. Run it
   exactly as written, in a fresh directory outside the repository (`DEMO=$(mktemp -d)`; clone
   with `git clone -q --no-checkout . "$DEMO/conduit"`, then `git -C "$DEMO/conduit" checkout -q "$(git rev-parse HEAD)"`, from the repository root, so that the clone holds your commit even in a worktree; it needs no network), and
   under each command paste its real output, trimmed with `...` and with every path and ID
   shortened (`$DEMO`, `<id>`); never an expected output. Where a step prints otherwise than
   below, the page shows what it printed. The coordinator ran these steps on `ab0ed463` on
   2026-12-02, and they printed what is said here:
   1. Build: `cargo build --release -p conduit-shell` in `engine/` (rustup installs the pinned
      toolchain); `conduit --version` prints `conduit 0.1.0 (commit <sha>)`.
   2. `export CONDUIT_CONFIG_DIR="$DEMO/config"` (the page says why: otherwise `serve` replaces
      the context of any engine already on the machine), then
      `conduit init --store "$DEMO/store" --url http://127.0.0.1:3917/mcp` prints
      `{"started":true}`; the page says to pick another port if 3917 is taken.
   3. `conduit serve --store "$DEMO/store"` in a second terminal (in this order, in the
      background, its output to a file): it prints one `{"ready":{"store":...,"url":...}}` line;
      wait for it before the next step, or the next command fails for want of `context.json`.
   4. `conduit tools` prints one JSON object, `{"cacheScope":"private","tools":[...]}`, 26 tools
      under `management.`, `access.` and `system.`. `conduit inspect` prints one line per
      object; record the count.
   5. `conduit install ../conformance/fixtures/s1/archives/agents.tar.gz#3b73fe853164e58125d960da62795f748b88c06a6eefe86046bbef00bc08b44a`
      installs S1's registration-only Agent package (no implementation, no model work;
      `conformance/fixtures/s1/README.md`); it ends `pin none: no manifest in ...`.
   6. A demo project of two files the page shows in full, written into `$DEMO/project`:
      `conduit.json` with `apiVersion`, `address: example.org/demo/client`, a pin of
      `example.org/s1/agents` 0.1.0 at the digest above, and one implementation `missing`
      implementing the core `setup-hook.v1` with command `["/nonexistent/setup-program"]`;
      `documents.json` with a Type `empty.v1`, a Pool template `demo-pool` and Pool
      `workspace`, a Resource template `failing-template` selecting `#missing` for the setup
      hook, Resources `failing-a` and `failing-b` owned by `workspace`, an Agent template
      `demo-agent` of Type `example.org/s1/agents#claude-code.v1` with config
      `{"accountServices":false,"peerMessaging":false}`, a Fleet `demo` from the core `fleet`
      template, and Agent `agent-a` owned by `demo`, as the serve test above builds its project.
      `conduit submit "$DEMO/project"` exits 1: registration succeeded, Pool and Fleet set up,
      `setup Resource/failing-a` failed under OPS-022, and one action is unanswered.
   7. `conduit call workspace.set-up.v1 '{"instance":{"kind":"Resource","name":"failing-b"}}'`
      ends failed, with `unanswered` 2 in `_meta`;
      `conduit call demo.set-up.v1 '{"instance":{"kind":"Agent","name":"agent-a"}}'` succeeds.
   8. A value Resource through `call`: `management.register.v1` with one document, Resource
      `greeting` from `github.com/shrav-k/conduit/core#value`, owner `system`, arguments
      `{"value":"hello"}`, succeeds; `system.set-up.v1` on it succeeds.
   9. `conduit pending` prints two `setup` lines; `conduit answer <id of failing-b's> dismissed`
      succeeds with `unanswered` 1, so one action stays unanswered and one is answered.
   10. A reason of each kind: registering `greeting` again gives `conflict`;
       `access.close.v1` on root's management Conduit (its name, which ends in a random
       suffix, read from `conduit call management.list.v1 '{"kind":"Conduit"}'`) gives
       `refused` under ACC-024; `management.inspect.v1` on `Agent/nobody` gives `invalid`.
       Steps 6 and 7 gave outcome `failed`; the rest `succeeded`.
   11. `conduit records` prints JSON lines (265 in the coordinator's run); the page gives the
       count of each `type`, including `pending-action-answered`.
   12. Stop `serve` with Ctrl-C (SIGTERM in your run).

   **What the demo cannot show, said plainly:** a sign-in action and a device code (a login is
   needed); outcome `unknown` (nothing here produces one honestly); an Agent's turn (the scripted
   Agents of `agents-0.2.1` run `s1-scripted-agent`, a program only the test harness supplies,
   `engine/crates/shell/tests/plan_apply_support/mod.rs` :241 to :263); and a notice, unless
   you raise one: the engine raises one when a Resource's retirement closes Conduits of a
   Fleet's Agents (`engine/crates/core/src/pending.rs` :195 to :214) or a login lapses. Try the
   first for at most 20 minutes with what `main` holds and no network (the S1 filesystem
   Resources fetch an npm package: do not use them); if it works, add it as a step with its
   output; if not, the page says a notice cannot be raised without a running provider or a
   login, and the card stays drawn from `pending-action.v1`.

3. **Plugging a client in** (a section of `demo-store.md`): a checklist for the owner's
   session: build; `init`; `serve`; load the demo store (steps 5 to 11); then one command per
   kind of data, with the line or field that shows it is present (first-start objects, the
   project's objects, the two setup actions and the answered one, the `unanswered` count in
   `_meta` and on standard error, each outcome and reason with its `ruleId`, records by type);
   and what to capture when the app shows something the engine did not serve: the command, its
   full output, `conduit --version`, and a screenshot, with no token or path in them.

4. **What changed since 2026-11-22** (`changes-since-2026-11-22.md`). For a client built from
   `docs/clients.md` as order 301 wrote it: every difference between `d7e63ebd` (2026-11-22
   22:10, the last commit of that day) and `HEAD`, in `spec/core/results.yaml`,
   `spec/core/operations.yaml`, `engine/CLI.md` and `engine/crates/shell/src/help.rs`, that
   changes a command, a JSON line, a field or a behaviour the client reads: `inspect`,
   `pending`, `tools`, `records`, `call`, `answer`, `pending-action.v1`, the `_meta` names
   (`unanswered`, `outcome`, `reason`), `list.v1` (order 302, #591), `inspect.v1`'s packages
   (order 273), `conduit value` (order 295), `apply --expect` (order 292, #575), `serve`'s stop
   (order 411). Find them with `git log --oneline d7e63ebd..HEAD -- FILES` (twenty commits on
   `ab0ed463`) and `git diff` on each. One table row per difference: what it was, what it is,
   the order and pull request. Also, from the decision log, in one line each: `plan --output
   json` is still not built (DEC-065, DEC-075); the engine's panel is dropped (DEC-103), and
   until the client token's engine order, nothing shows a device code to a client (PND-004,
   PND-017, expected failures); DEC-078's per-Agent sign-in trim, its state on `main`. An
   addition that changes nothing a client reads is left out; say how many.

5. **The tools snapshot** (`tools-at-first-start.json`): `conduit tools` on a fresh store at
   first start, before step 5, written with
   `conduit tools | python3 -m json.tool --sort-keys > ...`, each operation's name, description,
   annotations and input and output schemas, as root is presented them. Make it twice, on two
   fresh stores, and report whether the two are byte-identical; if they are not, report the
   first difference and keep the first. `demo-store.md` says, in two lines, the commit and date
   it was made on, and the command that makes it again; and that operations in `spec/core/` not
   in it (such as `admit-client.v1`, `get-secret.v1`) are not presented to root today.

6. **`docs/clients.md` made current.** Fix each stale passage listed above, and keep the rest.
   It must say plainly what a client can do today: the CLI only, as root, per DEC-090; MCP at
   the loopback address with root's helper token is not the client's to use; a browser
   `Origin` gets 403 (IFC-036), so a browser app needs its own backend that runs the CLI. And
   what is specified but not built, each with its decision and promise IDs: the client token
   (DEC-074, DEC-108, DEC-136; CLT-001 to CLT-003; orders 308 and 309, engine part not built),
   the evidence read for codes (PND-004, PND-017), the HTTP API
   ([DEC-154](../decisions/log.md#dec-154-2026-11-23-a-full-http-api-after-the-client-token),
   after the client token), `plan --output json`. Retitle the section "Not built yet" with the
   commit you read, and update order 301's statement that `engine/CLI.md` is stale only if it
   still is. Section 7: DEC-089 is built; a person's commits pass the identity row once the
   owner approves their line in `CONTRIBUTORS`, and until then the old procedure holds. Say
   nothing of whether a client builder is an independent builder (ruling (a)).

7. **Three statuses.** In `docs/decisions/log.md`, change only the Status lines of DEC-088 and
   DEC-089 to `Status: done (order 300, #579)`, and of DEC-092 to
   `Status: done (order 301, #580)`. Touch no other line of any entry (the log's append-only rule
   and `tools/check_decisions.py` allow a Status line to go from "accepted, not done" to "done"
   naming a pull request, and nothing else).

## Start check

From the repository root:

```sh
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
git merge-base --is-ancestor ab0ed463 HEAD; echo "base $?"  # base 0
git status --short | wc -l | tr -d ' '  # 0
k docs/clients.md 'as of `main` at `d7e63ebd`' 'Order 051c, not written yet' 'for now (DEC-031)'  # 1 1 1
grep -c '^Status: accepted, not done (order 300)$' docs/decisions/log.md  # 2
grep -c '^Status: accepted, not done (order 301)$' docs/decisions/log.md  # 1
ls docs/clients 2>/dev/null | wc -l | tr -d ' '  # 0
k engine/STANDING.md '| CLT-001 | convention | must | 2 | 2 | outside | none | expected failure |'  # 1
```

Where a line prints otherwise, stop, change nothing and report it. Where a line moved, work from
where it stands and list it under `own_choices`.

## Scope

Change only `docs/clients.md`, `docs/decisions/log.md` (three Status lines) and the three new
files under `docs/clients/`. Not `AGENTS.md`, `CONTRIBUTING.md`, `CONTRIBUTORS`, `engine/`,
`spec/`, `conformance/`, `packages/`, `tools/` or `ROADMAP.md`. Nothing of the demo stays in the
tree: the clone, store, project and config live under `$DEMO` only.

## Done when

```sh
export PYTHONDONTWRITEBYTECODE=1
ls docs/clients | paste -sd' ' -  # changes-since-2026-11-22.md demo-store.md tools-at-first-start.json
python3 -c "import json;print(len(json.load(open('docs/clients/tools-at-first-start.json'))['tools']))"  # the count of step 4
k() { f=$1; shift; for p in "$@"; do grep -cF -- "$p" "$f"; done | paste -sd' ' -; }
k docs/clients.md 'docs/clients/' 'DEC-103' 'DEC-215' 'CLT-001' 'PND-017' 'DEC-154'  # none 0
k docs/clients.md 'Order 051c, not written yet' 'for now (DEC-031)' 'INDEPENDENT_BUILDS'  # 0 0 0
grep -c '^Status: done (order 300, #579)$' docs/decisions/log.md  # 2
grep -c '^Status: done (order 301, #580)$' docs/decisions/log.md  # 1
grep -c 'CONDUIT_CONFIG_DIR' docs/clients/demo-store.md | grep -qv '^0$'; echo "config $?"  # config 0
python3 tools/check_decisions.py origin/main WORKTREE | tail -1  # Errors: 0
for t in check_docs check_private_paths check_roadmap check_parts; do python3 tools/$t.py | tail -1; done  # Errors: 0, four times
git diff --check  # prints nothing
git status --short -uall | sed 's/^...//' | grep -vE '^docs/(clients\.md|decisions/log\.md|clients/(demo-store\.md|changes-since-2026-11-22\.md|tools-at-first-start\.json))$' | wc -l | tr -d ' '  # 0
```

Your report gives, per decision, what changed and where; for decision 2, each step's command and
the first line it printed, and each step that printed otherwise than decision 2 says; whether a
notice was raised; whether the two snapshots were identical; the number of rows of decision 4
and of the differences left out; your own choices; and every check's last line. Stage nothing.

## What follows

- **The client token's engine order** (CLT-001 to CLT-003, PND-004, PND-017), then DEC-154's
  HTTP API and the evidence read; the demo store gains admitted clients then.
- **A generated tools file with a check** that it is current, as `tools/promise_standing.py
  --write` and `--check` keep `engine/STANDING.md`: a later order, once the snapshot's form has
  served a client.
- **His line in `CONTRIBUTORS`**: his name and the owner's approval (DEC-089); out of scope here
  (ruling (d)).
- **A question for the owner** (ruling (a)): should `docs/clients.md` say that a client builder
  works from `main` and that page, and is not one of the independent builders of
  `docs/implementation/INDEPENDENT_BUILDS.md` (two fresh sessions that each build an engine from
  the build base)? Recommended: yes, in one sentence, by a logged decision.
- **The web UI package** (DEC-108), after the client token.
- A scripted Agent a client can call without a login: the S1 scripted program lives only in the
  test harness; a small tracked Rust program would let the demo show turns and `unknown`.

## Record

Run on 2026-12-02 through Conduit itself, in Pacific time, on `main` at `ab0ed463`.

**The coordinator's rulings, open to the owner's strike.** Rulings (a) to (e) above are the
coordinator's; the owner has not ruled on them. (a) leaves out the sentence that a client builder
is not an independent builder and asks the owner under "What follows"; (b) the snapshot's form
and place; (c) DEC-092's Status fixed with DEC-088's and DEC-089's; (d) the second contributor's
`CONTRIBUTORS` line out of scope; (e) the demo's config directory and port. The text's statement
that 3000 is the live engine's port is not true of every machine; the pages name no live port.

**Worker-1's turn**, a Codex worker in a new conversation, 14:38 to 14:51, wrote the three files
under `docs/clients/`, made `docs/clients.md` current and changed the three Status lines. It ran
the recipe in a temporary clone, built offline, with its own config directory and port 3917, and
stopped its two demo engines by their own pids. The two snapshots were byte-identical (26
tools). No notice was raised: `raise_notices` returns none when root sends the retirement, and
the CLI acts only as root. The changes table has 31 rows; one difference (order 304, #593) is
left out. Its own choices: it also corrected the guide's statement that no Agent package reports
limits; it repaired the demo project's files after a terminal paste damaged them, and said so.

**Two blind reads**, 14:53 to 15:01 and 14:53 to 14:58. The Codex verifier,
`root-verifier-1.turn.v1`, re-ran the recipe as written in its own directory, and it reproduced:
outcomes, reasons, `ruleId`s, pending lines and `unanswered` counts, 19 objects and the same
record count; its snapshot matched byte for byte. It asked for one must: a store's 64-hex
`trustDomain` was not shortened. The Claude reader, `root-reader-a.turn.v1`, asked for two
musts: the serve step offered a second terminal with no literal commands, so a reader could run
`serve` against the default config directory; and the page did not say literally how the app's
backend gets the demo's config and binary. It added five shoulds (a taken port, the offline
build, the runner lines at stop, what a client must do per row, the `list.v1` row) and four nits.

**The coordinator's own findings**, C1 to C8, from its separate run of the recipe on the same
base, went into the fix turn: `init` and a pre-made store directory; `context.json` written only
by `serve`; `submit` stopping at the first failed setup; a restart retrying failed setups;
ACC-033 on `management.inspect.v1` for a Pool-owned Resource; no notice from the CLI; a taken
port; SUB-005 on a command implementation with a `tools` map; record counts growing with reads.

**The fix turn**, worker-1 in the same conversation, 15:02 to 15:21, answered all 21 and re-ran
the recipe from a fresh clone. Serve now runs only in the same shell, with the absolute binary
and the demo's config; the plugging section prints the two values, launches the backend with
them, and checks the backend's first read-only command's stderr line. The restart, shown on the
demo store: the dismissed action stays answered, the still-unanswered one is answered `retried`,
and both Resources get new setup actions, so the badge goes back up. C1 and C7 were narrowed to
what it saw: a directory made by `mkdir` fails `init` for its mode (0700 is required), and a
`tools` map is refused on a command implementation that is not plain.

**The confined re-reads.** The verifier, in a fresh conversation, 15:23 to 15:31, found the two
safety musts and the `trustDomain` must fixed, and C1 to C8 as the page states them; one must
left: the backend check's stderr line did not match when `mktemp -d` gives a path behind a
symbolic link, since the engine reports the store by its real path. The coordinator fixed it
(ruling 87): step 1 sets `DEMO` to its real path with `pwd -P`, and says why; it also removed
three workflow phrases from the page. A second confined re-read, 15:32 to 15:36, ran steps 1 to 4 and the backend check behind a
symbolic link: both lines matched the page; it found the must fixed and no other finding.

**Left to the owner.** The rulings (a) to (e); the question under "What follows" on independent
builders; the worker's correction of the limits row; the size of the snapshot (about 1 MB, 20,283
lines, as decision 5 prescribes). No promise or case changed, so no fragment under
`spec/changes/` or `conformance/expected-failures/`.

The gate's run on the squash is the coordinator's, at the merge.
