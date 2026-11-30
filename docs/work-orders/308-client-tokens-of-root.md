# Work order 308: an Interface's admitted clients and their tokens (DEC-074, DEC-125, the spec)

You are a Codex worker carrying out one work order in this repository. Read
[AGENTS.md](../../AGENTS.md), its section "If you were given a work order" above all, then this
order. Report in the shared schema, `004-i2-01-vectors-and-first-start.schema.json`; `vectors`
lists the two cases this order adds, each an expected failure. It needs no network and changes
no Rust source; if a crate is missing from the cache, fetch nothing and report it. Run one cargo
command at a time, and not `tools/gate.py`. Never print a whole large file, case, diff or list:
use `head`, `tail`, `grep`, `sed -n` or a count. Never run `env`, `printenv`, `set` or
`export -p`, never print an environment variable's value, and never read or print a key, a token
or any credential. Run no `conduit` outside a test, no `codex` or `claude`, and sign in nowhere.
Prefix each `python3` with `PYTHONDONTWRITEBYTECODE=1`. Every file you write is public: no
absolute local path, user, machine or account name, or private repository name.

## What and why

**The owner's words.** [DEC-074](../decisions/log.md#dec-074-2026-11-22-the-owners-app-is-roots-client-then-its-own-interface-by-steps):
"Client now, own Interface by steps (Recommended)": a token whose subject is root, a claim
naming the client, no scope; records name the client. DEC-108: "Client token, then the page".
DEC-112: "Record the export read". DEC-125: "Let's do one token for now, we can add expiry
later"; "Let's focus on expiry later, and document it". DEC-127: "Key file only in v0", the web
UI's as a secret Resource (DEC-109). DEC-128: "No mark; models get own Interface". DEC-129:
root's helper token, "Keep it for now", its risk documented. DEC-131: "Plain http on loopback
(Recommended)", the risk while the engine is down documented. DEC-075: a client adds no rule.

**Preservation tests** ([the tests](../../HOW-WE-WORK.md#preservation-tests); HOW-WE-WORK rule 1): 2,
removing a client revokes its token; 7, records name the client; 8, its Interface holds the
grants. At risk: 2, a client's token never expires (DEC-125) and root's own ends only with the
store (DEC-129), both stated as gaps; 5, two more management actions reserved to root
(ACC-032), as enrollment's are, none yet open to a scoped Interface (DEC-074).

**Should this exist** ([HOW-WE-WORK rule 3](../../HOW-WE-WORK.md#1-the-rules-of-the-work)). Yes,
by existing practice: an OAuth 2.0 client is state its server deletes to revoke (RFC 7592),
named in a token's `client_id` (RFC 9068); a Kubernetes service account's token Secret lasts
until deleted. Not taken: a token endpoint (DEC-125), an invite (DEC-127), a client scope
(DEC-128), expiry's ends (DEC-126).

**When it runs.** On the decision log's branch (DEC-125 to DEC-131), or on `main` once it
merges. Through Conduit: one Codex worker turn, the blind Codex verifier and Claude reader at
once, one fix turn, the gate (DEC-046, DEC-071, DEC-033). By ruling 89, each decision says what
must hold; how is yours. The words, the case names and these choices are the coordinator's, open
to the owner's strike (DEC-029): CLT; two root-only operations, unbound until 310 as
enrollment's were; `client_id`; a repeated name's conflict; the file's path in the result; the
export read under REC-001; no Agent's run given a client's token (from DEC-103 and DEC-128);
`requestState` bound to the client.

**Shared files.** Order 298 has merged; this order extends its ACC-058. Orders 299, 302, 303,
305 and 307 change several of this order's files (305 REC-002 and `record.v1` too): whichever
merges later rebases, recounts and reruns `promise_standing.py --write`.

**Stop rule.** Stop and report only for a contradiction between promises (give both), a step
needing a change outside Scope (give its failing line), or a file outside Scope that must change.
Where this order's wording contradicts a promise it does not change, the promise governs: apply
it and list it under `own_choices`, with every choice no decision governs.

## The decisions

Quoted text below names some links as `[text] (link to target)`, so the docs guard does not read them from this file; write each as a real Markdown link to that target where you insert it.

Wrap each insertion at its file's width. `core#x` is `github.com/shrav-k/conduit/core#x`; "A" →
"B" replaces A; "A" +"B" adds B after A.

1. **`spec/promises/clients.yaml`,** new, in `pending.yaml`'s form, its head comment citing RFC
   7591, RFC 9068 and RFC 8693. Promises, each `convention`:
   - **CLT-001,** must. `when`: "The root Interface, on its own behalf, requests
     admit-client.v1 naming an Interface and a name." `then`: "The engine admits one client of
     that Interface under that name: it gives the client an ID, keeps it as state of that
     Interface, makes its one token (IFC-042) and writes the token into a new file that only
     the engine's operating-system user can read, at the place DL13 states. The result gives
     the client's ID, its name, its Interface and the file's path, never its content."
     `observable`: a client is no object, and first start admits none; its requests are its
     Interface's, with no scope (IFC-022); a name admitted there reports conflict, a template
     or a retired Interface invalid, and an engine that gives no `http` URL on loopback (DL13,
     DL17) unavailable, each under CLT-001; a removed name may return under a new ID; the file
     is made new, through no link, or nothing is admitted and the outcome is failed; the
     Interface's inspection lists its clients in `status.clients`, ID and name, empty where
     none; records keep the client (REC-002).
   - **CLT-002,** must not. `when`: "The engine makes an admitted client's token (CLT-001), or
     reads one for an Agent's run: a JWT-SVID it signed whose `client_id` names a client."
     `then`: "It puts any part of the token in a result, a record, a diagnostic, an
     inspection or a log, in any file but the one CLT-001 writes, or in an Agent's run."
     `observable`: a secret Resource whose store holds that file is read for a Resource's run
     as any secret is (SEC-010), as the web UI's is; a read for an Agent's run counts as one
     that does not succeed, naming CLT-002 (SEC-012); a repeat writes no file (OPS-009); a
     client whose file is lost is removed and admitted again.
   - **CLT-003,** must. `when`: "The root Interface, on its own behalf, requests
     remove-client.v1 naming an Interface and the name of one of its admitted clients, or that
     Interface is removed." `then`: "The client is no longer admitted, and the engine deletes
     its token's file where it still holds it. From then on the client's token establishes no
     instance (IFC-022): a request presenting it is answered with the HTTP status 401
     (IFC-032)." `observable`: the token's one revocation, as it has no expiry of its own in
     this version (DL13); the result gives `client` as CLT-001's; a name no admitted client
     there holds reports invalid under CLT-003; a dispatched invocation runs to its end, as
     under ACC-034; root's clients end by remove-client.v1 alone (LIF-034).
2. **The contracts,** last in `spec/core/operations.yaml`, each `deduplicates: true` and
   `reservedToRoot: true`: inputs `interface` (`core#interface-reference.v1`) and `name`
   (`core#name.v1`), required; output `client`, required: `id` (`core#id.v1`), `name` and
   `interface` (`core#object.v1`), all required, nothing else. `admit-client.v1` (CLT-001,
   CLT-002), effect "Admits a client and writes its token's file.", also outputs `file`, a
   string, required; `remove-client.v1` (CLT-003), effect "Removes a client and deletes its
   token's file."; each "Reserved to the root Interface, and authorized against
   `management`." `spec/core/conduit.yaml` exports both after `remove-machine.v1`, its header
   +"Client Operation exports encode CLT-001 to CLT-003."; no `implements`, capability, Type
   or template lists either.
3. **`inspect.v1`:** "system status holds trustDomain (FST-007)." +"An Interface's status holds
   `clients`, its admitted clients, each with its `id` and `name` and never a token
   (CLT-001)."; `status` gains `clients`, an array of `id` and `name`, both required, nothing
   else.
4. **`spec/core/README.md`:** 40 → 42 Operation contracts, 158 → 160 documents; "enrollment
   Operation contracts are live." +"So are `admit-client.v1` and `remove-client.v1`, whose
   binding order 310 adds."; "holds `trustDomain` (FST-007)." +"An Interface's status holds
   `clients` (CLT-001)."; a row for each in the verb table, "binding staged for 310", and the
   export table. `spec/core/types.yaml`'s header: "confirmed client IDs" +" and the `client`
   output of admit-client.v1 and remove-client.v1".
5. **Reserved to root.** ACC-032: "The five are" → "The seven are", its list ending
   "refuse-machine.v1, admit-client.v1 and remove-client.v1 (ENR-001, ENR-006, ENR-008,
   CLT-001, CLT-003)." ACC-058's table: "refuse-machine |" → "refuse-machine, admit-client,
   remove-client |". CTR-009: "admit-machine.v1 and refuse-machine.v1." → "admit-machine.v1,
   refuse-machine.v1, admit-client.v1 and remove-client.v1."
6. **The wire** (`spec/interface/implementation.yaml`):
   - IFC-022's `then`: "since taken its name." +"An admitted client's token establishes the
     Interface its `sub` names only while that Interface exists and the client its `client_id`
     names is admitted under it, none once either is removed (CLT-003), and neither where only
     that admission cannot be read. A token naming no client, as root's own (DL13),
     establishes its instance as this rule states."; "the run runs as can." → "the run runs as
     can, or the file of an admitted client's token (CLT-001), as root and every program of
     the engine's operating-system user can."
   - IFC-042's `then`: "the run was given in `token`." +" It accepts there an admitted client's
     token too (CLT-001)."; `observable` +"An admitted client's token is a JWT-SVID: `sub` its
     Interface's SPIFFE ID (FST-007), audience that `http` address, `client_id` the client's ID
     (RFC 9068 section 2.2, RFC 8693 section 4.3), no scope. No authorization server issues
     one, and the `https` address answers it with the HTTP status 401 (IFC-032)."
   - IFC-021's `observable` +"A request presenting an admitted client's token is its
     Interface's, whatever program sent it, a Resource's run among them (IFC-022)."
   - IFC-049: "under IFC-022 and to the originating invocation" → "under IFC-022, to the
     admitted client whose token it presented, or none (CLT-001), and to the originating
     invocation"; "only from the Interface that received" → "only from the Interface and the
     client, or none, that received".
7. **Records.** REC-002's `then`: "the caller, the Conduit used" → "the caller, the admitted
   client whose token the request presented where it presented one (CLT-001), the Conduit
   used"; `observable` +"Each record of such a request names that client in `client`, its ID
   and name, not `usage.client` (IFC-051); a token naming no client, as root's own (DL13),
   gives none. Exception to management's keeping no outputs: the record of admit-client.v1 or
   remove-client.v1 keeps data.outputs.client alone." REC-001's `when`: "an object's revision
   changes;" +"a read of the records export of DL8 presents an admitted client's token;";
   `observable` +"Its record holds the client's Interface as caller, the client and none of
   the records read; a read with no client's token need not be." `record.v1`'s `data`, after
   `caller`: `client`, `id` (`core#id.v1`) and `name`, required, nothing else; its description
   gains a sentence citing REC-002.
8. **`spec/implementation-defined.yaml`.** DL8 +"Also which callers may read an export; a read
   that presents an admitted client's token is recorded under REC-001." DL13 "is the only
   revocation." +:

   ```text
   An admitted client's token (CLT-001, IFC-042) lasts as long as its admission in the same way, its only revocation the check that the client is still admitted (CLT-003): it has no expiry of its own in this version. It is accepted at the `http` address on loopback alone, and no token endpoint issues one; a client that sends it there while the engine does not hold that address gives it to whatever program has taken it. Where the file of CLT-001 is made. Root's own token names no client and lasts as long as the store: a copy is root until the store is replaced. A program of the engine's operating-system user, an Agent's run on its own runner among them (DL16), can read either, though no Agent's run is given a client's token (CLT-002).
   ```

9. **`spec/README.md`.** After the `promises/secrets.yaml` Contents row, "| [promises/clients.yaml] (link to `promises/clients.yaml`) | Admitted clients: admission, a token only a file holds, removal | Draft; 3 promises; no vectors yet |";
   the totals recounted (525 in all, 249 `convention`, on this base); 158 → 160 documents and
   40 → 42 contracts in the `core/` rows. Before `### What access does not narrow`:

   ```text
   ### An Interface's clients

   A client speaks for its Interface with an admitted client's token (CLT-001) and adds no rule of its own: the Interface's open Conduits decide, and it shows what the engine served (IFC-022; DEC-075). Root admits one with admit-client.v1 and hands over the file its result names (DEC-127). The token never expires in this version: a copy works until root removes the client (CLT-003; DEC-125, DEC-126). It goes over plain http on loopback: sent while the engine is down, it goes to whatever program holds that address (DL13; DEC-131). Root's own token is unchanged: a copy is root until the store is replaced (DL13; DEC-129). A program of the engine's operating-system user can read either. No Agent's run is given a client's token (CLT-002): a program a model drives acts through an Interface of its own, never as root's client (DEC-128).
   ```

10. **`spec/definitions.md`.** "The five contracts are" → "The seven contracts are", its list
    ending "refuse-machine.v1, admit-client.v1 and remove-client.v1."; "purging records and the
    three enrollment verbs" → "purging records, the three enrollment verbs and admitting and
    removing a client"; after the `credential` row:

    ```text
    | admitted client | A client of one Interface that root admitted: a name and an ID, its Interface's state, never an object, with one client token and no scope (CLT-001, CLT-003). Client alone keeps its other senses, as a protocol's or an Agent's client. |
    | client token | An admitted client's JWT-SVID, naming its Interface in `sub` and the client in `client_id`, accepted at loopback alone until the client is removed (IFC-042, DL13). |
    ```

11. **`spec/CHANGES.md`,** under `## [Unreleased]`, after its last item:

    ```text
    - Added: CLT-001 to CLT-003, `admit-client.v1` and `remove-client.v1`, unbound: root admits a client, whose one token a file holds and no Agent's run gets, until it removes it (DEC-074, DEC-103, DEC-108, DEC-125, DEC-127, DEC-128).
    - Changed: ACC-032, ACC-058 and CTR-009, `admit-client.v1` and `remove-client.v1` are reserved to root (DEC-074, DEC-127).
    - Changed: IFC-021, IFC-022, IFC-042, IFC-049 and DL13, a client's token is its Interface's at loopback while admitted (DEC-074, DEC-125, DEC-129, DEC-131).
    - Changed: REC-001, REC-002, DL8, `record.v1` and `inspect.v1`, records and an Interface's status name its clients (DEC-074, DEC-112).
    - Added: `spec/README.md#an-interfaces-clients`, `admitted client`, `client token` (DEC-075, DEC-125, DEC-128, DEC-129, DEC-131).
    ```

12. **Account rows** (`experiments/012-model-checking/account.yaml`): CLT-001 to CLT-003, each
    `class: uncatalogued` alone. REC-001, REC-002 and ACC-032 stay static; REC-001's note
    +" Work order 308 added the records export read to its when; R1 was not rerun against it."
13. **Two cases** in `conformance/conventions/access/` and its `index.yaml`, profile
    `first-build`, starting as `access-current-tools` does, root acting through `management`:
    - `access-client-admitted` (`client-admitted/`; CLT-001, CLT-002, ACC-032, REC-002): root
      admits `owner-cli` of root; `structuredContent` is exactly `client` and `file`;
      `status.clients` is exactly its ID and name; the records keep `data.outputs.client`
      alone; a second admission reports conflict, ruleId CLT-001.
    - `access-client-removed` (`client-removed/`; CLT-003, CLT-001, ACC-032, REC-002): root
      admits and removes `web-ui`; `status.clients` is empty; a second removal reports
      invalid, ruleId CLT-003; admitting `web-ui` again gives a new ID.

    List both in `conformance/expected-failures.yaml`, in `id` order, reason "<its first
    promise>: no admitted clients yet; order 310 removes this entry". Declare them in
    `docs/work-orders/308-declared.yaml`, in [297's](297-declared.yaml) form, then run
    `python3 tools/promise_standing.py --write`.

## Start check

```sh
j() { tr -s ' \n' '  ' < "$1" | grep -oF -- "$2" | wc -l | tr -d ' '; }
k() { f=$1; shift; for s; do j "$f" "$s"; done | tr '\n' ' '; echo; }
grep -cE '^## DEC-(074|075|103|108|109|112|125|127|128|129|131), ' docs/decisions/log.md  # 11
echo "$(ls spec/promises | grep -c '^clients\.yaml$') $(cat spec/promises/*.yaml spec/conventions/*.yaml spec/interface/*.yaml | grep -c '^- id: CLT-') $(grep -cE '^  name: (admit|remove)-client\.v1$' spec/core/operations.yaml) $(grep -c '^- id: PND-015$' spec/promises/pending.yaml)"  # 0 0 0 0
k spec/interface/implementation.yaml 'since taken its name.' 'the run was given in `token`.' 'under IFC-022 and to the originating invocation' 'only from the Interface that received' 'the run runs as can.'  # 1 1 1 1 1
k spec/conventions/records.yaml 'It holds the caller, the Conduit used' "an object's revision changes;"  # 1 1
k spec/README.md '522 in all: 226' '158 documents exported' 'Draft; 40 contracts'  # 1 1 1
k spec/core/README.md 'The 40 Operation contracts' 'exports 158 documents' 'enrollment Operation contracts are live.' 'holds `trustDomain` (FST-007).'  # 1 1 1 1
echo "$(k spec/conventions/access.yaml 'The five are' 'refuse-machine |')$(k spec/promises/contracts.yaml 'admit-machine.v1 and refuse-machine.v1.')$(k spec/core/types.yaml 'confirmed client IDs')"  # 1 1 1 1
```

Where 299 merged first (the second line ends in 1), work from where each line now stands,
recount, and list it under `own_choices`.

## Scope

Change, as the decisions say, in `spec/`: `promises/clients.yaml`, new; `promises/contracts`,
`conventions/` `access` and `records`, `interface/implementation`, `core/` `operations`,
`results` and `conduit`, `core/types`'s header, and `implementation-defined` (each `.yaml`);
both `README.md`, `definitions.md` and `CHANGES.md`. Also the account's rows; the cases, with
their entries in the access `index.yaml` and `conformance/expected-failures.yaml`;
`docs/work-orders/308-declared.yaml`; `engine/STANDING.md` by the tool alone. Not the log (each
decision stays not done), other `core/` files, `engine/` sources, `packages/`, other `docs/`
files or `tools/`. Where a test fails because the engine reads the changed spec, report it and
change no engine file.

## Done when

Each line prints otherwise before this order and passes after, with `j` and `k` as above:

```sh
o=spec/core/operations.yaml; echo "$(cat spec/promises/*.yaml | grep -cE '^- id: CLT-00[1-3]$') $(grep -cE '^  name: (admit|remove)-client\.v1$' $o) $(grep -cE '^  - (admit|remove)-client\.v1$' spec/core/conduit.yaml) $(grep -c '^  reservedToRoot: true$' $o)"  # 3 2 2 7; 0 0 0 5 before
echo "$(sed -n '/^  name: inspect.v1$/,/^---$/p' $o | grep -c '^          clients:') $(sed -n '/^  name: record.v1$/,/^---$/p' spec/core/results.yaml | grep -c '^        client:') $(sed -n '/^  name: admit-client.v1$/,/^---$/p' $o | grep -c '^      file:')"  # 1 1 1; 0 0 0 before
k spec/interface/implementation.yaml "client's token too (CLT-001)." '`client_id` the client' 'presented, or none (CLT-001)' "A request presenting an admitted client" "or the file of an admitted client's token"  # 1 1 1 1 1; 0s before
k spec/conventions/records.yaml 'the caller, the admitted client whose token' 'data.outputs.client alone' "export of DL8 presents an admitted client"  # 1 1 1; 0s before
echo "$(k spec/conventions/access.yaml 'The seven are' 'refuse-machine, admit-client, remove-client |')$(k spec/promises/contracts.yaml 'admit-client.v1 and remove-client.v1.')$(grep -o 'CLT-00[0-9]' spec/implementation-defined.yaml | sort -u | wc -l | tr -d ' ') $(grep -cE '^\| (admitted client|client token) \|' spec/definitions.md)"  # 1 1 1 3 2; 0s before
k spec/README.md "### An Interface's clients" '[promises/clients.yaml](promises/clients.yaml)' '160 documents exported'  # 1 1 1; 0s before
k spec/core/README.md 'The 42 Operation contracts' 'So are `admit-client.v1` and `remove-client.v1`' 'holds `clients` (CLT-001).'  # 1 1 1; 0s before
m=experiments/012-model-checking/account.yaml; echo "$(grep -c 'remove-client\.v1' spec/core/types.yaml) $(grep -c '^# Client Operation exports' spec/core/conduit.yaml) $(j $m 'Work order 308 added') $(grep -cE '^- id: CLT-00[1-3]$' $m) $(grep -cE '"id": "access-client-(admitted|removed)"' conformance/expected-failures.yaml)"  # 1 1 1 3 2; 0s before
git diff -U0 -- spec/CHANGES.md | grep -cE '^\+- (Added|Changed): .*\(DEC-[0-9, DEC-]+\)\.$'  # 5; 0 before
for c in access-client-admitted access-client-removed; do (cd engine && cargo run --offline --release -q -p conduit-conformance -- .. "$c" 2>&1 | grep -c "^EXPECTED FAILURE $c "); done  # 1 twice; 0 before
```

Guards, which pass before and must still pass. Run the whole vectors test once, last; never the
whole engine suite:

```sh
export PYTHONDONTWRITEBYTECODE=1
a=conformance/conventions/access; n="spec/promises/clients.yaml $a/client-admitted $a/client-removed docs/work-orders/308-declared.yaml"
git add -N $n
python3 tools/check_decisions.py HEAD WORKTREE | grep -E '^(No-case ratchet|Errors)'  # head equals base; Errors: 0
for t in check_docs check_schemas check_model_account check_private_paths; do python3 tools/$t.py | tail -1; done  # Errors: 0, four times
python3 tools/promise_standing.py --check | tail -1  # Errors: 0
/usr/bin/python3 tools/vector_delta.py HEAD WORKTREE --declared docs/work-orders/308-declared.yaml; echo "exit $?"  # 0 undeclared; 0 errors; then exit 0
git diff --check  # prints nothing
(cd engine && cargo test --offline --release -p conduit-loader --test examples)  # reads spec/core
(cd engine && cargo test --offline --release -p conduit-conformance --test core_boundary)  # reads spec/core
(cd engine && cargo test --offline --release -p conduit-shell --lib every_engine_operation)  # MAN-012, the engine's list
(cd engine && RUST_TEST_THREADS=4 cargo test --offline --release -p conduit-core)  # the core's tests
(cd engine && RUST_TEST_THREADS=4 CONDUIT_VECTOR_THREADS=4 cargo test --offline --release -p conduit-conformance --test vectors)  # the whole vectors test, once, last
git reset -q -- $n  # stage nothing
```

Report each changed sentence, each case's first failing step and every check's last line.

## What follows

310: the binding (`object-management.v1`, `management.v1`, `root-management`, `implements`),
admission, removal, `conduit client add|remove|list`, passing both cases. 311: acceptance,
`client` in records, the export read, CLT-002's refusal for an Agent's run, `--client FILE`.
312: `requestState`. 309: DEC-103. 325: the gaps in `engine/CONFORMANCE.md` and
`docs/clients.md`.

## Record

Run on 2026-11-24 through Conduit itself, in Pacific time, on `main` at its start.

**Worker-1's turn**, on the primary ChatGPT account, wrote the client token's promises, refusals,
definitions and the two cases, which stay expected failures until the engine admits clients.

**Two blind reads.** The Codex verifier, `root-verifier-1.turn.v1`, asked for two musts and a
should: the admission case did not enforce the exact output shapes or that records keep the
complete client alone; readmission did not require a new client ID; and a rewrap had flattened
ACC-058's refusal-message table. The Claude reader, `root-reader-a.turn.v1`, on the Team seat,
found the same table must, four shoulds and three nits. One fix turn by worker-1 answered all
eleven, each must with a check that failed first. The gate's run on the squash is the
coordinator's, at the merge.
