# Instructions for cold readers

For the owner's collaborators reading Conduit's specification or the whole repository.
Not binding: the [specification](../../spec/README.md) alone binds behavior. Record which text
you read and which claims you checked.

For a full review of the repository and of the progress so far, follow
[the full review's instructions](full-review.md) instead.

## What to read

Begin at [AGENTS.md](../../AGENTS.md#start-here), the one start point. Its index names the live
documents, [what holds](../../AGENTS.md#what-holds) and the
[rules of the work](../../HOW-WE-WORK.md). For a specification read, follow this order:

1. The top [README](../../README.md), for what Conduit is and what exists.
2. [spec/README.md](../../spec/README.md), then
   [spec/definitions.md](../../spec/definitions.md), for the layers and the terms in force.
3. The promises, in the specification's [contents order](../../spec/README.md#contents),
   checking the definitions, core contracts, schemas and examples they depend on.

Read the head of `main` and record its commit ID and your date. If the owner assigns a narrower
reading scope, state it in the report. For a whole-repository read, use the
[documentation map](../README.md) to follow the entry points and supporting documents too.
The [overview](../OVERVIEW.md) can help with the idea, but it cannot supply a rule missing from
the promises. Consult the [decision log](../decisions/log.md) when checking whether a finding
is already known; a decision does not override `spec/`.

Walk concrete situations where promises meet: access changing while work is in flight, a
repeat after a lost result, retirement, and a secret crossing a provider boundary. Apply the
[safety test below](#safety-and-readiness), including a procedure that conflicts with a safety
promise. A passing vector tests its stated slice; it does not prove that the whole promise
holds.

## Safety and readiness

Report every finding. Mark as unsafe any by which an engine that keeps every promise could
grant access it should not, leak a secret, lose or repeat an effect, or report a wrong result,
and any such conflict between a procedure and a safety promise (ruling 38, point 4).

The specification's [status](../../spec/README.md#status) states the readiness criterion:
agreement between the core, vectors and promises, and no unsafe finding in the latest round
of readers. State the evidence you checked; this guide does not claim that the criterion is
met.

## What is known to be open

Use the [roadmap](../../ROADMAP.md#the-order-of-the-work) for work still to do,
[STANDING.md](../../engine/STANDING.md) for each promise's standing, and
[CONFORMANCE.md](../../engine/CONFORMANCE.md) for the build's choices and limits. The
[coverage manifest](../../conformance/manifest.yaml) records cases and gaps. Distinguish a
missing implementation from an undecided language rule, and give a new concrete situation
when reporting an acknowledged limit again.

Check the [decision log](../decisions/log.md) and the
[specification's status](../../spec/README.md#status) for accepted decisions still to be
written. A ruling is not evidence that its specification or implementation changes have been
made. The [increment 4 log](../implementation/first-build/log-increment-4.md) is a historical
record of build findings and settlements; use the current standing and conformance documents
to check whether a limitation still applies.

The deliberate limits of this version remain in the
[specification's limits](../../spec/README.md#limits-of-this-version).

## The protocol

These are dated checks against MCP **2026-07-28**, not fresh claims about the protocol. Use the
claims and their sources when IFC-005's baseline moves. The watch list comes from the
[round 4 recheck](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/reaudit/round-4/mcp-recheck.md#what-to-watch-in-the-protocol);
the claims and sources come from
[round 5's protocol reader](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/reaudit/round-5/reader-6.md#checked-without-a-finding).
Below, `S` stands for `https://modelcontextprotocol.io/specification/2026-07-28`; references
to `5-6-01`, `5-6-02` and `5-6-10` name sections of the linked round 5 report.

### What to watch

Copied from the [round 4 protocol recheck](https://github.com/shrav-k/conduit/blob/f1cb473493fbb7b8667686d6fdf639ae96579ec3/docs/proposals/reaudit/round-4/mcp-recheck.md),
whose verdicts and numbered rows ("row 21", "row 19 of the earlier check") it refers to. These
are not claims of the specification; each could change one of that report's verdicts without any
change to `spec/`.

- **Pull request 2145 (SEP-2145), "Standardize `tools/call` failure reporting".** Open, labelled
  `in-review`, last updated 2026-11-02. It would report an unknown tool, and a missing or
  non-conforming `structuredContent`, as a tool result with `isError` true. If it is accepted
  into a later revision, the answer IFC-012 gives is the old rule: correct at the baseline
  2026-07-28, and to be looked at again when the baseline moves under IFC-005. Its description
  says the Python and TypeScript SDKs already behave as it proposes, which bears on IFC-010: a
  plain server built on one may answer an unknown tool with `isError` true. The table of IFC-010
  gives a safe outcome for that.
- **Issue 3003.** Open, last updated 2026-10-31. It asks what `structuredContent` and
  `outputSchema` mean for an error result, which is row 21.
- **The tasks extension.** Its stage is "Beta, to Core", in which breaking changes are allowed
  and are recorded in a changelog. Its specification was last changed on 2026-10-09.
- **A protocol error may not reach a model.** "Clients **MAY** provide protocol errors to language
  models, though these are less likely to result in successful recovery." An Agent whose client
  does not pass the error on does not learn that its call was refused. This follows from the
  decision on row 19 of the earlier check and is not a conflict with the protocol.

### Checked without a finding

- `_meta` names: the prefix `io.github.shrav-k.conduit/` (labels begin with a letter and end with
  a letter or digit; the second label is not `modelcontextprotocol` or `mcp`), every key name, and
  the extension identifier `io.github.shrav-k.conduit/implementation-interface` (S/basic, and the
  identifier rule in S/basic/versioning). Trace context in `traceparent`, `tracestate` and
  `baggage` only (IFC-039).
- Error codes: -32602 for an unknown tool and for a missing required `_meta` key with HTTP 400;
  -32020 with 400; -32021 with 400 and `data.requiredCapabilities`, whose schema does not close
  `data`, so Conduit's `reason` beside it is allowed; -32022 and the resend (IFC-003). Conduit
  emits no code of the reserved range that the revision does not define.
- Extension negotiation per request, the settings object, the `revision` string as the
  extensions overview advises, "disabled by default" (IFC-020), a server acting only on what the
  request declares (IFC-036), and the fallback rule "revert to core protocol behavior or reject
  the request" (S/basic/versioning), which IFC-036 and IFC-037 follow.
- Tools: names of 1 to 128 recommended characters, `inputSchema` `{type: object}` for no inputs,
  `outputSchema` of an empty map, `structuredContent` conforming, the stated reading on
  `isError` and `outputSchema` (issue 3003 still open), annotation defaults and the
  `idempotentHint` wording (CTR-002), `$ref` replaced before presenting (IFC-033).
- Lists: `tools` with `listChanged`, notifications on `subscriptions/listen`, `cacheScope:
  private`, and IFC-012's reading of "side effect of other requests on the connection".
- Cancellation by transport and by `tasks/cancel`, and no response after it (OPS-027); the
  tasks extension's stage ("Beta, to Core") and per-request declaration (IFC-016, IFC-036).
- Authorization: optional and for HTTP only, stdio credentials from the environment (secrets
  header), 401 for a missing or invalid token (IFC-032, IFC-042), audience binding, no token
  passed on (IFC-030), no session over Streamable HTTP (SEC-013).
- PRV-023's six variables and the `()` rule, against the stdio clients of the TypeScript SDK
  (`packages/client/src/client/stdio.ts`) and the Python SDK (`src/mcp/client/stdio.py`) on
  `main` of 2026-11-07.
- server.json 2025-12-11: Package fields, `fileSha256`, `transport` limited to `stdio` and
  `streamable-http`, `isSecret`, `valueHint`, `packageArguments`, and the Remote apart from
  5-6-02.

### What was opened

Fetched on 2026-11-07. Pages of the site were read as Markdown; the released specification was
also read from the repository at the tag `2026-07-28`, and every quotation above was matched
against that copy.

- Versioning and revisions: <https://modelcontextprotocol.io/specification/versioning>; S/changelog;
  <https://modelcontextprotocol.io/specification/draft/changelog>; releases,
  <https://github.com/modelcontextprotocol/modelcontextprotocol/releases>.
- S/basic, S/basic/versioning, S/basic/transports, S/basic/transports/stdio,
  S/basic/transports/streamable-http, S/basic/patterns/cancellation,
  S/basic/patterns/subscriptions, S/basic/authorization,
  S/basic/authorization/security-considerations,
  S/basic/authorization/authorization-server-discovery, S/server/tools,
  S/server/utilities/caching, S/deprecated.
- Schema: <https://github.com/modelcontextprotocol/modelcontextprotocol/blob/2026-07-28/schema/2026-07-28/schema.ts>,
  the generated `schema.json` on `main`, and the examples under `InvalidParamsError`; the
  2025-11-25 schema for what a legacy revision provides.
- Extensions overview: <https://modelcontextprotocol.io/extensions/overview>; OAuth Client
  Credentials page and its specification (URL in 5-6-10); tasks extension (URL in 5-6-01), with
  its draft, which differs only in two links.
- server.json: the schema 2025-12-11 and the registry's changelog (URLs in 5-6-02).
- RFC 9728 (<https://www.rfc-editor.org/rfc/rfc9728>), sections 2, 3.1, 3.3 and 5.
- Pull request 2145 and the SEP document on its branch; issue 3003.

## How to report a finding

Give the coordinator one dated report per reader and keep it outside the tree.
Use [round 6's reader report](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/reader-1.md) as
the example of the form. At the top, give your date, commit ID, scope and what you did and did
not check. For each finding give:

- A unique ID, severity and a short title. Distinguish wrong, undetermined and misleading;
  mark unsafe cases and safety-critical contradictions explicitly using the
  [safety test](#safety-and-readiness).
- The file and line, promise IDs where applicable, and short exact quotes of the text at issue.
- A concrete situation showing the problem and the strongest counterargument you found.
- The least change that fixes it, and any cost or choice it leaves for the owner.

Report unclear entry text as well as defects in promises. Separate observed results from
reasoning and proposed tests. Keep recommendations pending: the owner rules, or the
coordinator decides under
[the authority rules](../../HOW-WE-WORK.md#2-who-decides-and-who-does). Findings go to `spec/`
with fragments under `spec/changes/`, the decision log, ROADMAP.md or work orders. Round 6's
[decisions](https://github.com/shrav-k/conduit/blob/077fa47ecd4d2172d4f9204c6fcbf0f43a4e2b9d/docs/proposals/reaudit/round-6/DECISIONS.md) show that separate step.

## What not to do

Do not change `spec/` directly, read the sibling reference clones, or publish anything: no
commit, push, pull request or release. The task is to report what the text means to a new
reader, not to implement an engine or silently repair a rule. Follow [AGENTS.md](../../AGENTS.md)
for repository rules; do not read credentials or change the owner's configuration.

## How long it takes

This guide promises no fixed reading duration. State your coverage and any part left unread
when handing over the report.
