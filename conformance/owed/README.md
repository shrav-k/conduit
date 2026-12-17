# Promises owed a case

Every defined promise has a citing case or a row here. An owing order deletes its file
before it merges: each row is cleared by a case that can fail, or moved to another
owing order with a reason. Never add a row to the file of an order that
[PLAN.md](../../PLAN.md) marks merged.

A fragment is a regular file directly in this folder. Its name is the owing order's `PLAN.md` row ID
in lowercase, using only lowercase letters, digits and hyphens, followed by `.yaml`.
`index.yaml` and `case.yaml` are reserved. `README.md` and dot-files are skipped.
An absent folder means no rows; it does not disable the checks.

Write JSON with `serde_json`'s pretty printer and a final newline. The root has only
`promises`, a nonempty list sorted by `id`. Each row has exactly `id`, `kind`, `reason`,
in that member order. The reason is a nonblank string explaining the missing case.
Cases come from index tags; the owing order comes from the filename. Store neither
in a row. Delete an empty fragment.

| Kind | Meaning | What clears it |
| --- | --- | --- |
| `uncased` | Built behavior lacks a case | Its case lands |
| `unbuilt` | Behavior is unbuilt, or nothing showed it built when V-03a seeded the register | Its case lands; or the owing order shows it built and moves the row to V-39 as `uncased`, with a reason |
| `no-input` | No permitted case input can drive it; the reason names the missing input | The input or case lands |
| `unrun` | A case written for the promise has yet to run | Its citing case is indexed and runs |
| `not-observable` | No case can observe it as written | The promise is rewritten to be observable, or the owner accepts it at v0's gate |
| `ahead-of-build` | A case cites it, but the promise was rewritten past what that case checks | The owing order rechecks or rewrites the citing cases |

The conformance runner checks the entire register before running any selected case,
including when a prefix selects only part of the suite. A promise is cited when an
`index.yaml` entry lists it in `promises`. Index new-format cases alongside the other
cases. Remove the `unrun` row when its citing case is indexed and runs.
Expected-failure cases count as citations.
Register checks refuse:

1. A defined promise with neither a case nor a row: add a case or an owing-order row.
2. A cited promise with any row except `ahead-of-build`: remove its row.
3. An `ahead-of-build` row with no citing case: give it another kind.
4. Undefined IDs, duplicate rows, empty or unsorted fragments, unknown or missing
   members, noncanonical bytes, unknown kinds, blank reasons, invalid filenames or
   nonregular files, and a missing or invalid `newPromisesOwed` policy.

A failure lists the faults with their files, IDs and repairs. Definitions come from
the top-level YAML files in `spec/promises`, `spec/conventions` and `spec/interface`.

From `conduitd/`, run `cargo run --release -p conduit-conformance -- --standing`
(optionally followed by a repository path). It runs the register checks without running
cases, lists each promise's citing cases and owing order and kind, marks expected
failures, and totals by family and by owing order and kind. An `ahead-of-build` promise
counts both as cited and owed, so those totals can sum to more than the defined total.

[manifest.yaml](../manifest.yaml) retains `status` and `newPromisesOwed`. The policy is
`allowed` until [the switch](../../PLAN.md#the-switch): a new promise may land with a named owing order's row.
It becomes `refused` at the switch, when new promises need cases. The runner validates
the policy's value; the names checks below enforce growth and order duties.

## Checks on a change

Run `python3 tools/set_names.py --check` from the repository root. It compares the working tree,
including untracked files that git does not ignore, with the merge base of `HEAD` and `origin/main`;
`--base REF` chooses another base. The clone must have its full history and the `pre-v0-reset` tag.

- **Retired IDs and removals:** an ID retired since the tag cannot return; take the next
  number never used under its prefix. Each removed ID needs an added `- Removed:` line in
  the change's changelog fragment; name the ID, its replacement (or that none replaces it),
  and the decision (CONTRIBUTING rules 2 and 3).
- **Added citations:** a promise-family ID in an added line under `spec/`, `conformance/` or
  `conduitd/` must be defined; correct or cut an undefined citation. Changelog fragments may
  name removed IDs. Only `conduitd/` may also cite the runner's deleted-promise list, whose
  entries must each remain a whole string literal in a `.rs` file under `conduitd/crates/`
  outside the conformance crate; a comment or an ID inside a longer string does not count.
  Remove an entry when its citing code goes. An unreadable list initializer must be written
  as an array reference of whole promise-ID string literals (CONTRIBUTING rules 6 and 7).
- **Order names:** owed filenames and orders named in expected-failure reasons must resolve
  in `PLAN.md` section 2. Changed changelog fragments start with their order ID. Clear or
  re-point an order's owed rows before writing its changelog or marking it merged; correct
  an unknown name (CONTRIBUTING rule 8; HOW-WE-WORK rule 42).
- **The ratchet:** a promise cased at the merge base may have only an `ahead-of-build` row;
  restore its case, or keep the case and list it as an expected failure, then delete any
  other row. New promises may be owed only under `allowed`; from the switch add their cases,
  and never change `refused` back to `allowed` (CONTRIBUTING rule 8).
- **Kept-ID rewrites:** changing a cased promise's `when`, `then` or `observable` requires a
  changed file in a citing case's folder, a citing case listed as an expected failure, or an
  `ahead-of-build` row. Re-folding whitespace alone passes. Plain scalar continuations and
  block headers with comments are read; an unsupported field form, including a multiline
  quoted scalar, must be written as a `>-` block (CONTRIBUTING rules 1 and 8).

Each order records rows added, removed or re-pointed, by kind, and the reader checks each
re-pointing reason. A spec order deletes the rows of promises it deletes and re-points rows
seeded for its family to the orders that build them. A code order clears or re-points its rows
with reasons. An order's branch writes its own `PLAN.md` State as `merged (#N)` before its gate;
its owed fragment must already be gone. Order names also covers orders that write no changelog.

A row uses this shape, with the owing order in its filename:

```json
{"promises": [{"id": "<id>", "kind": "<kind>", "reason": "<reason>"}]}
```

A removal is named in the change's changelog fragment:

```text
- Removed: <id> → <new id> (D-NN).
```

An untracked file identical to a deleted tracked file counts as a move and adds no lines.
A moved file that is also edited counts in full until staged; if git pairs it as a move after
staging, that staged run decides an unstaged citation refusal.
