# Codex Agents

The wrapper accepts stable Codex 0.177.x. Tests on macOS simulated patch
versions, installation layouts, updates during turns and limit reads, and
successful signature checks. The production check rejected an ad hoc
signature. No genuine signed vendor build ran end to end through this
wrapper. Linux tests use a scripted client.

`example.org/conduit/agent-codex` 0.1.0 supplies two Types. Install the
[Agent contracts](../agent/README.md) first. The package manifest pins their
version and archive digest.

| Type | Item | Job |
| --- | --- | --- |
| `codex.v1` | `worker` | Run turns, start new conversations and read the Agent's history |
| `codex-login.v1` | `login` | Keep one model account's login for Agents on the same Machine |

The worker runs `bin/agent-codex --shared-login --history`. The login runs
`bin/agent-codex --login-resource --guard`. Both speak MCP over standard input and output.
The wrapper refuses a bare invocation.

Both Types list `computer` and `container-host` for the existing
`darwin/arm64`, `linux/amd64` and `linux/arm64` pairs. Eligibility alone
cannot run the host archive on another platform. A container placement
still needs the Linux wrapper, the provider and a verified worker image.

## Which client runs

Install a stable Codex 0.177.x release on PATH.
Only absolute PATH entries are searched. The client check excludes prereleases
and build suffixes. Vendor updates stay on. If an update falls outside the
range, install a supported vendor release or test the new release and bump
the range. Use a trusted installation and operating-system user. This check
cannot protect against a hostile process running as that user.

The worker accepts a standalone native vendor executable, including a symlink
to it, or the npm layout below. It skips the npm launcher. Executable format,
the CLI label and protocol names are preliminary checks only. They cannot
establish which product is installed.

For npm, the entry is `@openai/codex/bin/codex.js`. The worker selects a
single `vendor/<target>/bin/codex` in the nested or adjacent platform
package `@openai/codex-<platform>-<architecture>` or the launcher package.
Package roots can be symlinks. Within the selected root the canonical path
must match the complete relative path for this platform. The worker sets
`CODEX_MANAGED_PACKAGE_ROOT` to the canonical launcher package root and
`CODEX_MANAGED_BY_NPM` to `1`. It preserves the inherited PATH and passes
the native executable name and arguments directly. Install a standalone
vendor build if the layout is ambiguous or requires different launcher logic.

Setup checks the payload before linking the login. Every turn, including a
resume, checks again. The worker holds the installed file open, checks its
provenance and runs that file with `--version` using the managed client home
for both `HOME` and `CODEX_HOME`. It publishes the history start before
launching the turn process. A failed publication starts no turn process.

At spawn the client can see the developer instructions, output schema path
and resume identifier when supplied. The worker withholds the `turn.v1`
message until it confirms the process connected to its pipe and records the
version and signature result. It does not follow children or credit helpers
separately. A failed check stops the process, restores prior history and
allows a retry on the same thread. The internal guard also confirms its
reader before sending any request.

### What the check guarantees

- **macOS arm64 — enforced.** The held file must satisfy Apple's Developer
  ID chain with OpenAI team `2DC432GLL2` and the CLI signing identifier
  `codex`. Another product signed by the same team fails. The worker also
  checks the running process against that requirement and the held file
  before sending the turn message or `app-server` requests or crediting
  usage. This requires file IDs under `/.vol`, `proc_pidpath` and access
  to the process's executable mapping. The version probe, sign-in and
  logout get only the held-file check and execution by file ID. Every
  client process can read the login in its home as soon as it starts.
- **Native Linux amd64 and arm64 — conditional.** The check rejects vendor
  updates outside the tested range, wrong or ambiguous layouts and links
  outside the selected payload location. Linux provides no vendor signature
  here. Anyone who can write the installation can substitute a crafted
  program that passes these checks. Every such turn records `unverified`
  provenance. The worker requires procfs, execution through `/proc/self/fd`
  and a matching device and inode at `/proc/<pid>/exe`. It refuses an IMA
  assertion it cannot validate or an inspection failure.
- **Linux containers — planned for V-20b.** The image digest will bind the
  binary for an enforced guarantee. This release provides no such binding.

The installed file keeps its metadata. The probe, turn and `app-server`
must work by file identity. Before probing, the worker rejects scripts and
unsupported loader layouts. On macOS it supports thin native Mach-O builds
with the system loader and system libraries. Sibling-relative libraries
and custom runtime search paths are unsupported. On Linux it expects a
native 64-bit ELF executable with no custom runtime search path and either
static linking or a supported system loader. A client that needs its original
pathname for sibling lookup may fail under `/.vol`. The worker never retries
with a replaceable pathname. Use a standalone build that runs by file ID.

The open file stays with the turn through any usage-limit read, including
cleanup after the deadline. If the original is unavailable, the limit stays
unknown and the failure explains why. An empty report, a report without an
exhausted window and a missing duration each have their own explanation.
The guard can retain a confirmed reader for the same managed home until
replacement, a failed check or retirement. Process exit releases handles
even after an abrupt stop. This release creates no temporary client images.

The private `client-versions.jsonl` in the Agent's client home links each
observation to the turn and, when available, its history index and invocation.
That includes turns that later fail or have no token counts. Retirement
empties that home. The controller's usage record carries the observed version
when the client reports usable token counts. Public history contains neither
the signature nor token counts. After abrupt termination an unfinished turn
can read as interrupted. A staged history or its previous copy can remain
until the next write or retirement.

## Where a turn runs

The wrapper reads `CONDUIT_ISOLATION` at startup. INST-006 and IFC-057
reserve this variable for the machine role, which must set it from the
Machine Type even if root names it in the pass-through list. Neither
package item maps it from object configuration. An absent value means
`none` and keeps the client's sandbox on. An unknown value causes a
configuration refusal before the client starts.

The current runner still needs to supply that binding. Until then, keep
`CONDUIT_ISOLATION` out of `runner.passEnvironment`. A value of `container`
turns off the client's sandbox without creating a container.

| Isolation | Codex sandbox | Outbound MCP |
| --- | --- | --- |
| `none` (native) | `workspace-write`, network always on | Controller required |
| `container` | `danger-full-access` inside the container | No server configured |
| `vm` | `workspace-write` with network for a named directory, otherwise `read-only` | Controller required |

**Native runs are unsupervised.** The network stays on even in a private work
folder. With a named directory the shell runs as the runner's operating-system
user. The sandbox limits its writes to that directory and temporary folders.
It leaves reads and network access unrestricted. The shell can read every
file and local socket that user can reach, among them the controller's store,
this run's identity files, the user's git and cloud credentials and the
user's own client logins, and send them anywhere. No Conduit grants, limits
or records that reach.

INST-011 requires the `native` label. Current inspection still reports Conduit
restrictions as `mediated` and does not supply that Instance label. The
person-only opt-in for native objects comes after the switch.

Only a container turns off the client's own sandbox. The container supplies the
boundary. Neither item needs the controller address or identity there. Elsewhere
both require `CONDUIT_URL` and `CONDUIT_IDENTITY_DIR`. The worker configures the
controller as a required MCP server. Container placement and its outbound route
need the provider, image and routing work still to come.

Every turn disables approval prompts, plugins, hooks and browser
tools. The worker ignores user configuration. A named `directory` enables shell,
code execution and image viewing. It must be an existing absolute directory.
Otherwise the client runs in a private work folder. `accountServices` enables apps
and, with a directory, hosted search. It cannot limit what the shell can reach.

Every managed turn and resume adds `-c analytics.enabled=false`, including
native and VM turns. This leaves vendor update checks and Conduit's usage
reporting unchanged. The [worker image](../images/README.md) also supplies
system settings. Each restriction has its own status under ACC-038.

| Restriction | Status | Who can bypass it |
| --- | --- | --- |
| Plugins off in the image | conditional on the unchanged, read-only image | Docker socket holders and anyone replacing the image |
| Feedback off | conditional on the unchanged, read-only image | Docker socket holders and anyone replacing the image |
| Metrics export off | conditional on the unchanged, read-only image | Docker socket holders and anyone replacing the image |
| ChatGPT subscription login only | conditional on the unchanged, read-only image | Docker socket holders and anyone replacing the image |
| Analytics off on turns | conditional on the wrapper argument | Anyone who can replace or bypass the wrapper or change its arguments |
| Analytics off for the bare CLI | advisory | A caller or project author with a higher-priority setting |

An enforcement failure is an error. Instance labels describe isolation separately.

## Login and retirement

Set the login Resource's `modelAccount` to the expected model account. The Agent Type
declares `login: model-login`. Give the Agent that filesystem Conduit with read and write.
The runner gives the worker the Resource's directory through
`AGENT_LOGIN_DIRECTORY`. Codex keeps the login in `codex-home` there. Each
Agent has its own `client-home` under `CONDUIT_HOME`. Setup links only
`auth.json` to the login's file. Workers sharing a login can overwrite it
for each other. **A missing or lapsed login stops model work. An API key
cannot substitute for the login.**

D-39 and LGN-013 require one login volume per model account per Machine.
That volume is the login Resource's home (INST-009). Only that login's
Instances and the Instances of Agents using it may mount the volume. The
controller checks the model account on registration. The native runner binds the
directory at launch. Provider volume mounting is pending.

Today only root can request sign-in for a login Resource. The current
non-root route addresses an Agent through its Fleet. LGN-004 requires
person-only sign-in through root or an Interface scoped to the login's Pool.
Each acts on its own behalf through the Pool, with confirmation signed by an
enrolled confirmer key. The scoped Pool route and signed confirmation are
pending.

The login's hooks handle sign-in, model account checks, sign-out and
retirement. The browser login is the default. LGN-014 calls for device sign-in
on the login's Machine for container, VM and remote placements. This release
still refuses the device login. V-20b supplies the container flow.

Retiring the Agent stops its client, removes history and empties its client home.
The Resource stays signed in. Retiring the login signs out and empties the
login's client home. Sign-out alone keeps that home. Vendor revocation is
unconfirmed.

## Usage guard

Give the login an explicit guard alongside its model account. These are the
trial settings. Omitting the guard or requesting paid usage fails validation.

```yaml
guard:
  billing: included
  paidUsage: refuse
  whenUnknown: hold
  staleAfterMinutes: 1
  windows:
    default:
      warnAt: 80
      refuseAt: 90
```

The controller calls the login's guard before model work. Only an authorized
Interface can use `set-guard.v1` to change the levers. A change ends the
permission and requires another check. It cannot authorize spending.

Codex 0.177.3 can confirm inclusion without reporting paid usage. It
does not report whether work beyond inclusion would be billed or whether
overage is being billed now. The guard leaves both facts and the paid reset
unknown. Credit availability, unlimited credits, a balance, plan, spending
control or depletion label establishes neither fact. Map each only when a
verified client version reports it directly.

The verified client serves `account/rateLimits/read` over stdio with
`excludeResetCreditDetails: true`. The guard maps top-level
`ordinaryUsageAllowed` to `usageAllowed`. False means inclusion is spent.
Null or missing means the guard cannot tell. The guard reads primary and
secondary windows from `rateLimitsByLimitId`, falling back to `rateLimits`
only when the map has no entries. It checks a mirror for conflicts.
It keeps `usedPercent`, converts Unix reset seconds to UTC and maps
`windowDurationMins` to `windowMinutes`. The recognized IDs are
`codex/codex/300m`, `codex/codex/10080m`, `codex/codex/15m` and
`codex/codex-other/60m`. Unknown, duplicate, incomplete or expired windows
cannot establish room. Only an exact true from a read less than one minute
old can allow a start. At 90% used in any window the guard holds. A warning
at 80% permits at most one start before a fresh read. Tighter settings apply
earlier. IMP-013 names the failed check and the live deciding window when known.

The adapter and controller apply the same decision to the login's evidence.
The controller keeps observations in harness order, including readings without
a reset. A late response cannot bypass an intervening reading. A missing reset
or sequence holds the start. Recovery checks the current profile and requires
a fresh ask before reusing the login.

The controller matches the approved Agent ID and revision, configured model,
client version, invocation, attempt, window and reset. Set the model explicitly
to measure a role. Missing or late readings, overlaps, reversals and mismatched
pairs leave gaps. A gap never replaces a good pair. A new revision starts at
the conservative threshold. The shared guard ask receives only bounded pairs
by position in `roleMargins`. The package returns the hold for each position
outside the public guard report. Once a window has three good pairs, require
room for its largest increase in the last eight plus two percentage points.
At 88% used, a worker with an 11-point peak needs 13 points and holds. A
verifier with a 6-point peak needs 8 and may start if every check passes.

If a later reading denies ordinary usage or reports paid usage in use, the
controller records the observation and holds further starts for that login.
A pending write blocks starts through record correction. An expired window
cannot identify the reset of a later denial. A restart or elapsed time cannot
clear this hold. After the reported reset,
a new request can prompt an online check. Only confirmation of inclusion in a
later reset epoch for every affected window clears the crossing. If the reset
was unknown when the crossing was observed, any new request can prompt an
online check. The hold then lasts until a reading of that window made after
the crossing reports its reset, and until that reset passes. A window's length
never ends it. A crossing that names no window has no reset to observe: it
holds without an online check, and the refusal says so. A crossing that
meets an earlier one never replaces or weakens it. A conflicting
mirror scope holds even at low usage. Incomplete windows cannot hide a direct
denial. A late answer cannot replace newer evidence. No spending approval is
available here.

The scripted client supplies independent possible, current and reset fields
for tests. The released wrapper accepts no such extension. The guard report
always includes all three paid fields. A limits observation omits the paid
block when the client supplied none of them. The wrapper also attempts a
closing read on a completed turn within the turn's deadline. A missing
reading leaves a gap. Limits travel in result metadata for the controller
to keep, outside the conversation and its history. This start check cannot
cap a running turn or reserve room against other use.

## Conversations and history

A turn sends one message. A later turn resumes the conversation until a
`new-conversation.v1` call ends it. After a failed turn, start a new conversation.
Set `model` and `effort` to select the model and reasoning effort. The wrapper
passes `instructions` as developer instructions. For a structured answer, supply
`outputSchema` as JSON text describing an object schema. The parsed answer
appears in `structured`. A turn that exceeds `turnDeadlineSeconds` fails.
The default is 180 seconds. Set `runner.callTimeoutSeconds` in `conduitd.yaml`
above the turn deadline.

`history.v1` returns recorded turns in index order without running Codex. History
keeps the message and final text as written, including anything quoted in them,
with the invocation, caller, times and state. It discards separate tool calls,
tool results, file reads, reasoning and usage limits even when the client stream
carries them. Configuration refusals, including the home and login-directory checks,
and turns after the retire hook leave no entry.

For a history-only operator, use this section in a project that pins both
packages and declares the login and Fleet.

```yaml
agents:
  codex-worker:
    type: example.org/conduit/agent-codex#codex.v1
    consumes:
      model-login:
        to: {kind: Resource, name: login}
        protocol: filesystem
        operations: [read, write]
    operator: {from: example.org/conduit/agent#history}
```

To give root a separate history Conduit to an existing Agent, use this section.

```yaml
conduits:
  codex-worker-history:
    from: example.org/conduit/agent#history
    consumer: {kind: Interface, name: root}
    target: {kind: Agent, name: codex-worker}
    as: codex-worker-history
```

## Build and pack

Run these commands in this directory. Tests use a scripted client in temporary
folders. The host archive contains the wrapper, manifest and Types.

```sh
cargo build --release --locked --bin agent-codex
cargo test --release --locked
cargo run --release --locked --bin package
```

The packer writes `dist/agent-codex.tar.gz` and its `.sha256` file. Its last line
gives the archive path and digest joined by `#`.
