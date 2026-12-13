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
| `unrun` | A new-format case cites it, but the runner cannot run that format | V-03 runs it |
| `not-observable` | No case can observe it as written | The promise is rewritten to be observable, or the owner accepts it at v0's gate |
| `ahead-of-build` | A case cites it, but the promise was rewritten past what that case checks | The owing order rechecks or rewrites the citing cases |

The conformance runner checks the entire register before running any selected case,
including when a prefix selects only part of the suite. A promise is cited when an
`index.yaml` entry lists it in `promises`; a case in V-03's new format is not indexed,
so its promise keeps an `unrun` row. Expected-failure cases count as citations.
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
It becomes `refused` at the switch, when new promises need cases. These checks validate
the policy's value; the change checks that enforce growth and order duties are V-03t's,
not yet built.
