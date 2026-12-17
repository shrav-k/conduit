# One live Agent turn

[Contracts](contracts.yaml) supplement the current [Agent contracts](../../../packages/agent/contracts.yaml)
for this fixture only. [The recipe](project/fixture.yaml) supplies synthetic versions and
digests. Its keyed worker offers both operations on one Type. A second Type selects the
same worker for ordinary turns alone. No installed package or default grant changes.

## Runnable slices

Run the [indexed cases](index.yaml) with prefix `steering-`. The pins case resolves the
documents and checks the worker's selections and schemas. The unsupported case tries
to register a route to the ordinary Type. CON-017 defines the offer requirement and
CON-021 decides that diagnostic. The records case submits [inspection samples](records/inspection.yaml)
as defaults on a fixture Schema so that SCH-019 checks them against the actual
`record.v1`. Each bad sample changes one constraint. No operation has a default.
These cases exercise resolution, registration and schema admission only.

## Live trials

[Vectors 01–11](vectors.yaml) are inputs for V-18t. Run each on the file and SQLite
stores through the admitted HTTP test client and, for Agent calls, MCP. Use a scripted
keyed worker. [HTTP](http.yaml) gives decoded fields for root on dispatch's assigned
worker, plus a tier-1 refusal. [MCP](mcp.yaml) gives an independent Agent trial on an
ordinary direct turn. [Journal](journal.yaml) projects the final inspection events.
The projections select fields to compare. Supply the other REC-002 fields where they
apply. The signed approval and actual per-request proof stay in the test peer.
Use the [client binding](../../../conduitd/README.md#client-api) and IFC-065 encoding.
Never send proof placeholders. Use a fresh correlation and key for each deliberate app
submit. Preserve both for lookup after loss.

T is the original turn (inv-73), S the steer (inv-94), I the interrupt (inv-95) and U
a tool serving T. T/1 and T/2 share the invocation ID. Hold T until the second call is
observed. A worker serializing the entire session would time out here. For every race
release each side first in separate trials at discovery, durable dispatch, native write,
receipt, tool effect, terminal completion and record commit. Count access decisions,
invocations, calls, native frames, assignment debits, guard uses and proof spends.
An accepted S or I adds one dispatch and one native frame, no turn start and no debit.
Only dispatch of I spends its confirmation. Later evidence never rewrites a terminal
event. Assert one deciding rule, the permitted tier, a safe explanation and repair
(IFC-050), the corresponding records and zero downstream calls, writes, new invocations
or proof spends on denial. Apply REC-001 and REC-007 for unreadable and late records.

V-20s also runs 01, 04–09 and 11 through the actual wrapper with a scripted Codex
app-server. Check one `turn/start`, exact thread ID, `expectedTurnId` and fresh
`clientUserMessageId` on `turn/steer`, and the same thread and turn on `turn/interrupt`.
Correlate RPC IDs, the user item and the matching `turn/completed` in both orders.
Cross replies, substitute stale IDs, close after write, delay completion, decline a
prompt and keep a tool alive. No replacement thread or later start. Keep exec negative.

V-34i qualifies only streaming interruption for Claude Code. Require one isolated
response, one initial user frame, no queued work, no background or recovery start,
a correlated control receipt and separate terminal evidence. Try missing receipts,
empty and nonempty `still_queued`, surviving unread messages, unrelated errors, late
interrupts and lost replies. An empty list alone proves no stop. Never steer that queue.
Before either provider advertises a mode, require isolated no-spend evidence against
its pin on each platform, including identity, flags, sandbox, tools, deadlines, output,
usage, reset, login isolation and egress. Leave unproved modes unavailable.

V-36s proves the native steering draft and recovery trials in 11. V-36i proves the
signed action, also running 05. Withhold actions without a qualified installed offer,
current route, unambiguous live attempt and, for interruption, native signing.
