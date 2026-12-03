# A demo store for a client

This is a guide and binds nothing; `spec/` alone binds. Run on 2026-12-02 at
`ab0ed463`; on 2026-12-03 step 4's first-start reads and the snapshot were taken again at
`83edc85c`, and the other outputs below are still the first run's. Start with the [client guide](../clients.md) and the
[changes since 2026-11-22](changes-since-2026-11-22.md).

This uses only the binary built below, a temporary clone and a new demo store. No login,
real model client or provider is needed. Building may need the network as explained below.
Run from the repository root, in one shell, keeping its variables for the session. Choose another free port **above 3000** if
3917 is taken, and use it consistently; never use the live engine's port or store.
The output blocks are this run's output, shortened with `...`, demo paths written as
`$DEMO`, and generated IDs (including random name suffixes) as `<id>`.
Commands that only create files or assign variables print nothing.

## 1. Clone and build

```sh
DEMO=$(mktemp -d) && DEMO=$(cd "$DEMO" && pwd -P)
git clone -q --no-checkout . "$DEMO/conduit"
git -C "$DEMO/conduit" checkout -q "$(git rev-parse HEAD)"
cd "$DEMO/conduit/engine"
cargo build --release -p conduit-shell
```

`pwd -P` gives the directory's real path: the engine reports its store by that path (on
macOS the temporary directory lies behind a symbolic link), so `$DEMO` must already be it for
the `using ...` and ready lines below to match. Clone, checkout and cd printed nothing.
Build output:

```text
Compiling proc-macro2 v1.0.107
...
    Finished `release` profile [optimized] target(s) in 2m 16s
```

The recorded run added `--offline`, with the pinned toolchain and crates already cached.
Rustup installs the pinned toolchain on first use if necessary; that needs the network.
If an offline build reports a missing crate, an owner with network access can run
`cargo fetch` once in `$DEMO/conduit/engine`, then build again.
Set the config **before any invocation**, including version. Otherwise `serve` can replace
another engine's current context. This function ensures `conduit` always means this build
and sets the demo config in the same invocation.

```sh
export CONDUIT_CONFIG_DIR="$DEMO/config"
conduit() { CONDUIT_CONFIG_DIR="$DEMO/config" "$DEMO/conduit/engine/target/release/conduit" "$@"; }
conduit --version
```

```text
conduit 0.1.0 (commit ab0ed4639dbd1dfae2fa8a7bdd526465d53c0796)
```

## 2. Initialize

Check that the chosen port is free before init. This only checks the port; do not connect
to or stop any process found there.

```sh
lsof -nP -iTCP:3917 -sTCP:LISTEN
```

The recorded check printed nothing (exit 1: no matching listener). If it lists a listener,
stop here and choose another checked, free port above 3000; replace 3917 throughout this
recipe. Never assume a particular port belongs to a particular engine.

Let init create the store directory: do not run `mkdir "$DEMO/store"` first. In a separate
demo-only check, ordinary mkdir made an empty directory whose permissions caused:

```text
conduit init: store directories must be real directories with mode 0700
```

After `chmod 700` on that empty probe directory, init succeeded with `{"started":true}`.
Thus an existing empty directory is not always rejected; the safe recipe avoids pre-creating
it. The config directory has no `context.json` yet; `serve` writes it before its ready line.
The URL is fixed by init, so changing the port later needs a fresh store and another init.

```sh
conduit init --store "$DEMO/store" --url http://127.0.0.1:3917/mcp
```

```text
{"started":true}
```

## 3. Serve and wait for ready

Keep using the **same shell**. Serve runs in its background, with output to files;
there is no second-terminal route in this recipe. The explicit binary and config below
avoid relying on a command from PATH. The filter only shortens public evidence; it reads
no config or credential.

```sh
clean() {
  PYTHONDONTWRITEBYTECODE=1 python3 -u -c 'import sys,os,re; d=os.environ["DEMO"]; [(sys.stdout.write(re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|(?<=\"trustDomain\":\")[0-9a-f]{64}","<id>",s.replace(os.path.realpath(d),"$DEMO").replace(d,"$DEMO"))),sys.stdout.flush()) for s in sys.stdin]'
}
export DEMO
CONDUIT_CONFIG_DIR="$DEMO/config" "$DEMO/conduit/engine/target/release/conduit" serve --store "$DEMO/store" > >(clean > "$DEMO/serve.out") 2> >(clean > "$DEMO/serve.err") &
DEMO_SERVE_PID=$!
for DEMO_WAIT in 1 2 3 4 5; do
  if grep -q '"ready"' "$DEMO/serve.out"; then break; fi
  if ! kill -0 "$DEMO_SERVE_PID" 2>/dev/null; then break; fi
  sleep 1
done
head -1 "$DEMO/serve.out"
tail -10 "$DEMO/serve.err"
```

This block uses bash or zsh process substitution. Continue only after the ready line
names **this** `$DEMO/store` and the URL with the port you checked. If ready has not
appeared after these few seconds, read `tail -10 "$DEMO/serve.err"` and stop the recipe;
do not keep waiting on an empty file. Check only the saved demo PID if needed.

A bind failure is reported as `conduit serve: cannot bind 127.0.0.1:3917: ...` in
`serve.err`, with no ready line. A separate probe using only this run's own listener
reproduced exit 1 and zero stdout:

```text
conduit serve: cannot bind 127.0.0.1:3917: Address already in use (os error 48)
```

The OS-specific suffix can differ. Do not stop the other listener. Stop this attempt's
process only if its saved PID is still running, then begin at step 1 with a fresh `DEMO`
and use another checked, free port in every command, including init's `--url`.
Reusing the initialized store with a different URL does not change its fixed address.
The successful run printed:
```text
{"ready":{"store":"$DEMO/store","url":"http://127.0.0.1:3917/mcp"}}
```

## 4. First-start reads and snapshot

```sh
conduit tools | PYTHONDONTWRITEBYTECODE=1 python3 -m json.tool --sort-keys > "$DEMO/tools-first.json"
conduit inspect
```

The redirected tools command printed no stdout to the terminal; its JSON has
`"cacheScope": "private"` and 28 tools under `management.`, `access.` and `system.` (26 at
`ab0ed463`; order 435 added `management.admit-client.v1` and `management.remove-client.v1`).
Inspection printed 8 JSON lines, at both commits, including root, management, access, system, the local
machine and root's three Conduits. Each serving command also identifies the demo context
on stderr, for example:

```text
conduit inspect: using "$DEMO/config/context.json" for store "$DEMO/store" at http://127.0.0.1:3917/mcp
```

First inspection line, shortened:

```text
{"consumedConduits":[],"inventory":{"administrators":[{"conduits":[{"id":"<id>","kind":"Conduit","name":"root-pool-<id>"}],"consumer":{"id":"<id>","kind":"Interface","name":"root"}}],"consumes":[],"targetOf":[{"capability":"github.com/shrav-k/conduit/core#pool-management.v1","conduit":{"id":"<id>","kind":"Conduit","name":"root-pool-<id>"},"consumer":{"id":"<id>","kind":"Interface","name":"root"},"localName":"system","operations":["github.com/shrav-k/conduit/core#register.v1","github.com/shrav-k/conduit/core#register-replacement.v1","github.com/shrav-k/conduit/core#inspect.v1","github.com/shrav-k/conduit/core#list.v1","github.com/shrav-k/conduit/core#set-up.v1","github.com/shrav-k/conduit/core#retire.v1","github.com/shrav-k/conduit/core#reconcile.v1","github.com/shrav-k/conduit/core#sign-in.v1","github.com/shrav-k/conduit/core#answer.v1"],...type":"access-decision"},{"data":{"attempt":1,"caller":"<id>","conduit":"<id>","consumer":"<id>","invocation":"<id>","operation":"github.com/shrav-k/conduit/core#inspect.v1","target":"<id>"},"id":"<id>","source":"urn:conduit:first-build","specversion":"1.0","time":"2026-12-02T23:11:06.078Z","type":"invocation-dispatched"}],"recordsComplete":true,"revision":"<id>","status":{"conditions":[],"state":"ready","trustDomain":"<id>","unreconciled":[]}}}}
```

[The snapshot](tools-at-first-start.json) was made at `83edc85c` on 2026-12-03, with this
recipe's isolation (a temporary store and `CONDUIT_CONFIG_DIR`, a checked free port, the engine
stopped by its own PID); two fresh stores produced byte-identical files.
Regenerate before installing anything: `conduit tools | PYTHONDONTWRITEBYTECODE=1 python3 -m json.tool --sort-keys > "$DEMO/tools-first.json"`.

This is what root is presented, including descriptions, annotations, input schemas and
output schemas where the held operation declares outputs. Operations specified in `spec/core/` but absent here, such as
`get-secret.v1`, are not presented to root today. A store first started before `266f3067`
(order 435) lacks the two client tools, and root's `admit-client.v1` there is refused under
ACC-001. Admitting a client writes its token file, but the engine does not accept that token
yet (order 435b): see the [client guide](../clients.md#built-and-not-built-as-of-main-at-83edc85c).

## 5. Install the registration-only Agent fixture

```sh
conduit install ../conformance/fixtures/s1/archives/agents.tar.gz#3b73fe853164e58125d960da62795f748b88c06a6eefe86046bbef00bc08b44a
```

```text
conduit install: using "$DEMO/config/context.json" for store "$DEMO/store" at http://127.0.0.1:3917/mcp
list Package/* as=root
install Package/example.org/s1/agents version=0.1.0 digest=sha256:3b73fe853164e58125d960da62795f748b88c06a6eefe86046bbef00bc08b44a from=argument needed-by=[]
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded"},"content":[],"isError":false,"structuredContent":{"diagnostics":[]}}
pin none: no manifest in "$DEMO/conduit/engine"
```

The [S1 README](../../conformance/fixtures/s1/README.md) says this release has no
implementation or model work. Installing it runs neither Claude nor Codex. The final
`pin none` is expected here: the engine build directory has no project manifest.

## 6. Load the project

Create these two files in full. The deliberately missing setup program produces real
failure actions without starting a provider.

```sh
mkdir "$DEMO/project"
cat > "$DEMO/project/conduit.json" <<'JSON'
{
  "apiVersion": "github.com/shrav-k/conduit/v0",
  "address": "example.org/demo/client",
  "packages": {
    "example.org/s1/agents": {
      "version": "0.1.0",
      "digest": "sha256:3b73fe853164e58125d960da62795f748b88c06a6eefe86046bbef00bc08b44a"
    }
  },
  "implementations": {
    "missing": {
      "implements": ["github.com/shrav-k/conduit/core#setup-hook.v1"],
      "command": ["/nonexistent/setup-program"]
    }
  }
}
JSON
cat > "$DEMO/project/documents.json" <<'JSON'
[
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Type",
    "metadata": {
      "name": "empty.v1"
    },
    "spec": {
      "family": "Resource",
      "schema": {
        "type": "object"
      },
      "offers": [],
      "requires": []
    }
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Pool",
    "metadata": {
      "name": "demo-pool"
    },
    "spec": {
      "type": "github.com/shrav-k/conduit/core#pool.v1"
    }
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Pool",
    "metadata": {
      "name": "workspace"
    },
    "from": "demo-pool"
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Resource",
    "metadata": {
      "name": "failing-template"
    },
    "spec": {
      "type": "#empty.v1",
      "config": {},
      "implementation": {
        "github.com/shrav-k/conduit/core#setup-hook.v1": "#missing"
      }
    }
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Resource",
    "metadata": {
      "name": "failing-a"
    },
    "from": "failing-template",
    "owner": "workspace"
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Resource",
    "metadata": {
      "name": "failing-b"
    },
    "from": "failing-template",
    "owner": "workspace"
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Agent",
    "metadata": {
      "name": "demo-agent"
    },
    "spec": {
      "type": "example.org/s1/agents#claude-code.v1",
      "config": {
        "accountServices": false,
        "peerMessaging": false
      }
    }
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Fleet",
    "metadata": {
      "name": "demo"
    },
    "from": "github.com/shrav-k/conduit/core#fleet"
  },
  {
    "apiVersion": "github.com/shrav-k/conduit/v0",
    "kind": "Agent",
    "metadata": {
      "name": "agent-a"
    },
    "from": "demo-agent",
    "owner": "demo"
  }
]
JSON
conduit submit "$DEMO/project"
```

Adding a `tools` map to this command implementation, which does not declare `plain: true`,
is rejected under SUB-005. Tools maps belong to plain implementations; keep that distinction
when extending the project (`spec/schemas/manifest.yaml`).

The write commands printed nothing. Submit exited 1: registration succeeded, Pool and Fleet
were set up, then `setup Resource/failing-a` failed under OPS-022; completed work remains.
Submit stops at that first failed setup. Resource/failing-b and Agent/agent-a, later in the
project, have not been set up by submit; step 7 sends their setups separately.
Its stdout began with registration, followed by setup results and step lines:

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded"},"content":[],"isError":false,"structuredContent":{"diagnostics":[],"objects":[{"id":"<id>","kind":"Agent","name":"demo-agent","revision":"<id>"},{"id":"<id>","kind":"Pool","name":"demo-pool","revision":"<id>"},{"id":"<id>","kind":"Resource","name":"failing-template","revision":"<id>"},{"id":"<id>","kind":"Agent","name":"agent-a","revision":"<id>"},{"id":"<id>","kind":"Fleet","name":"demo","revision":"<id>"},{"id":"<id>","kind":"Pool","name":"workspace","revision":"<id>"},{"id":"<id>","kind":"Resource","name":"failing-a","revision":"<id>"},{"id":"<id>","kind":"Resource","name":"failing-b","revision":"<id>"},{"id":"<id>","kind":"Conduit","name":"root-fleet-<id>","revision":"<id>"},{"id":"<id>","kind":"Conduit","name":"root-pool-<id>","revision":"<id>"}]}}
...
{"outcome":"succeeded","step":"registration"}
{"outcome":"succeeded","step":"setup Pool/workspace"}
{"outcome":"succeeded","step":"setup Fleet/demo"}
{"outcome":"failed","step":"setup Resource/failing-a"}
```

Its final stderr lines:

```text
conduit submit: setup Resource/failing-a did not succeed; see the printed result for outcome and diagnostics
conduit: 1 pending action(s) unanswered at root as of the last result; run conduit pending --store DIR to list them
```

## 7. Second failure and a ready Agent

```sh
conduit call workspace.set-up.v1 '{"instance":{"kind":"Resource","name":"failing-b"}}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"failed","io.github.shrav-k.conduit/unanswered":2},"content":[{"text":"failed: github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-b via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed.","type":"text"}],"isError":true,"structuredContent":{"diagnostics":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-b via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}]}}
```

This exits 1 with outcome `failed`, `ruleId` OPS-022 and `_meta` unanswered 2.

```sh
conduit call demo.set-up.v1 '{"instance":{"kind":"Agent","name":"agent-a"}}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/unanswered":2},"content":[],"isError":false,"structuredContent":{"objects":[]}}
```

The Agent is ready, with no model program or turn.

## 8. A public value Resource

```sh
conduit call management.register.v1 '{"documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Resource","metadata":{"name":"greeting"},"from":"github.com/shrav-k/conduit/core#value","owner":"system","arguments":{"value":"hello"}}]}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/unanswered":2},"content":[],"isError":false,"structuredContent":{"diagnostics":[],"objects":[{"id":"<id>","kind":"Resource","name":"greeting","revision":"<id>"}]}}
```

```sh
conduit call system.set-up.v1 '{"instance":{"kind":"Resource","name":"greeting"}}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/unanswered":2},"content":[],"isError":false,"structuredContent":{"objects":[]}}
```

## 9. Two setup cards, then one answered

```sh
conduit pending
```

Two lines, shortened:

```text
{"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-a via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:11:14.400Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-a"}]}
{"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-b via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:11:15.912Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-b"}]}
```

Choose failing-b's action ID from its `subject`, not its position. The following reads the
same list to select it, without reading any store file or credential:

```sh
ACTION_ID=$(conduit pending | PYTHONDONTWRITEBYTECODE=1 python3 -c 'import sys,json; print(next(a["id"] for a in map(json.loads,sys.stdin) if any(s.get("name")=="failing-b" for s in a["subject"])))')
conduit answer "$ACTION_ID" dismissed
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/unanswered":1},"content":[],"isError":false}
```

Now failing-a is unanswered; failing-b's answer is in records. This lasts only until a
restart: serve retries failed setups, answers still-unanswered old actions `retried`
and raises new setup actions on failure. An already dismissed action stays answered; the
new failure raises a different action for that same Resource. Both Resources become unanswered again; step 12 demonstrates it. `pending` does not return
answered actions. The answer result has `_meta` unanswered 1 and stderr says:

```text
conduit pending: using "$DEMO/config/context.json" for store "$DEMO/store" at http://127.0.0.1:3917/mcp
conduit answer: using "$DEMO/config/context.json" for store "$DEMO/store" at http://127.0.0.1:3917/mcp
conduit: 1 pending action(s) unanswered at root as of the last result; run conduit pending --store DIR to list them
```

## 10. Reasons are separate from outcomes

Register the same value again:

```sh
conduit call management.register.v1 '{"documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Resource","metadata":{"name":"greeting"},"from":"github.com/shrav-k/conduit/core#value","owner":"system","arguments":{"value":"hello"}}]}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/reason":"conflict","io.github.shrav-k.conduit/unanswered":1},"content":[{"text":"conflict: greeting: submitted object {\"apiVersion\":\"github.com/shrav-k/conduit/v0\",\"arguments\":{\"value\":\"hello\"},\"from\":\"github.com/shrav-k/conduit/core#value\",\"kind\":\"Resource\",\"metadata\":{\"name\":\"greeting\"},\"owner\":\"system\"} clashes with existing \"<id>\"","type":"text"}],"isError":true,"structuredContent":{"diagnostics":[{"level":"error","locations":[{"logicalLocations":[{"fullyQualifiedName":"/objects/greeting"}]}],"message":{"text":"greeting: submitted object {\"apiVersion\":\"github.com/shrav-k/conduit/v0\",\"arguments\":{\"value\":\"hello\"},\"from\":\"github.com/shrav-k/conduit/core#value\",\"kind\":\"Resource\",\"metadata\":{\"name\":\"greeting\"},\"owner\":\"system\"} clashes with existing \"<id>\""},"ruleId":"OBJ-002"}]}}
```

Read the actual generated name of root's management Conduit; never guess its suffix:

```sh
conduit call management.list.v1 '{"kind":"Conduit"}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/invocation":"<id>","io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/unanswered":1},"content":[],"isError":false,"structuredContent":{"objects":[{"id":"<id>","kind":"Conduit","name":"root-management-<id>","state":"ready","template":false},{"id":"<id>","kind":"Conduit","name":"root-access-<id>","state":"ready","template":false},{"id":"<id>","kind":"Conduit","name":"root-pool-<id>","state":"ready","template":false},{"id":"<id>","kind":"Conduit","name":"root-fleet-<id>","state":"ready","template":false},{"id":"<id>","kind":"Conduit","name":"root-pool-<id>","state":"ready","template":false}],"packages":[{"address":"example.org/s1/agents","digest":"sha256:3b73fe853164e58125d960da62795f748b88c06a6eefe86046bbef00bc08b44a","version":"0.1.0"}],"pending":[{"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-a via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:11:14.400Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-a"}]}],"tombstones":[]}}
```

```sh
ROOT_CONDUIT=$(conduit call management.list.v1 '{"kind":"Conduit"}' | PYTHONDONTWRITEBYTECODE=1 python3 -c 'import sys,json; v=json.load(sys.stdin); print(next(o["name"] for o in v["structuredContent"]["objects"] if o["name"].startswith("root-management-")))')
conduit call access.close.v1 "{\"conduit\":\"$ROOT_CONDUIT\"}"
```

```text
{"_meta":{"io.github.shrav-k.conduit/reason":"refused","io.github.shrav-k.conduit/unanswered":1},"content":[{"text":"refused: access.close.v1 is refused under ACC-024: Root may close its own Conduits except first-start and default Conduits.","type":"text"}],"isError":true,"structuredContent":{"diagnostics":[{"level":"error","message":{"text":"access.close.v1 is refused under ACC-024: Root may close its own Conduits except first-start and default Conduits."},"properties":{"refusal":{"cause":"Root may close its own Conduits except first-start and default Conduits.","conduits":[{"as":"access","name":"root-access-<id>","operations":["github.com/shrav-k/conduit/core#open.v1","github.com/shrav-k/conduit/core#close.v1","github.com/shrav-k/conduit/core#reconcile.v1","github.com/shrav-k/conduit/core#lift.v1"],"state":"open"}],"exists":true,"named":{"conduit":"access","objects":["root-management-<id>"],"tool":"access.close.v1"},"operation":"github.com/shrav-k/conduit/core#close.v1","target":{"id":"<id>","kind":"Resource","name":"access"},"tier":2}},"ruleId":"ACC-024"}]}}
```

```sh
conduit call management.inspect.v1 '{"object":{"kind":"Agent","name":"nobody"}}'
```

```text
{"_meta":{"io.github.shrav-k.conduit/reason":"invalid","io.github.shrav-k.conduit/unanswered":1},"content":[{"text":"invalid: Agent/nobody does not exist. A closed Conduit and a removed instance no longer exist.","type":"text"}],"isError":true,"structuredContent":{"diagnostics":[{"level":"error","message":{"text":"Agent/nobody does not exist. A closed Conduit and a removed instance no longer exist."},"ruleId":"OPS-029"}]}}
```

These three commands exit 1 with reasons conflict (OBJ-002), refused (ACC-024) and invalid
(OPS-029), respectively. They have no outcome. Steps 6 and 7 supplied outcome failed;
registration and successful setup supplied succeeded. Success need not have a diagnostic
or `ruleId`; do not invent one.

## 11. Records and final reads

```sh
conduit pending
conduit inspect
conduit records
```

The final pending read has one setup line for failing-a, and inspection has 19 object
lines. Records are ordered CloudEvents, one per line. First line:

```text
{"data":{"action":"registered","cause":"first-start","previous":null,"state":"registered","target":"<id>"},"id":"<id>","source":"urn:conduit:first-build","specversion":"1.0","time":"2026-12-02T23:10:29.593Z","type":"object-change"}
```

Example counts from this fresh run, before backend checks and restart (including the
dismissed action):

```text
records: 223
{
  "access-decision": 47,
  "invocation-dispatched": 44,
  "invocation-ended": 44,
  "object-change": 40,
  "pending-action-answered": 1,
  "request-ended": 47
}
```

These counts are examples, not expected totals. Operation reads such as `inspect`,
`list` and `pending` add records, so polling or additional inspection changes the totals.
Check that each type above is present, including `pending-action-answered`, not that the
numbers match. `conduit records` is an export rather than an operation request: in this
build exporting alone adds no records (as the client guide's `GET /records` description
also explains).

The first build-turn transcript had an extra records export and a malformed submit after
a terminal paste error. The malformed JSON was rejected locally under SUB-005 before a
registration request was sent; it added no records. The fresh recipe run above uses the
valid files as printed, with no paste repair. A separate validation restart confirmed this
by comparing consecutive exports: 348 records, 348 after another export, 348 after a
malformed submit, then 352 after `pending`. These validation counts are also observations,
not fixed expectations for the recipe.

## What cannot be shown without more machinery

No sign-in action or device code: that needs a login. No honest `unknown` outcome is produced
here. No Agent turn: S1's `agents-0.2.1` runs `s1-scripted-agent`, supplied only by the test
harness (`engine/crates/shell/tests/plan_apply_support/mod.rs`); do not substitute a real
model client or the network-fetching filesystem fixture.

No notice was raised. A source investigation of less than 20 minutes of the Resource-retirement route found that
PND-007 requires a sender **other than root**; `raise_notices` in
`engine/crates/core/src/pending.rs:130–143` explicitly returns no notices for root's retirement.
A notice cannot be raised from the CLI: it acts only as root. This demo therefore cannot
show a notice. With the available registration-only Agent and
no running provider or login, this route cannot raise a notice. The notice and sign-in
cards therefore stay drawn from `pending-action.v1` in `spec/core/results.yaml`;
label them as schema illustrations, not demo events. No retirement was sent just to pretend
it could satisfy that non-root precondition.

## Plugging a client in

For the owner's session, work through build, isolated init, serve/ready, then steps 5–11.
Leave serve running while the app connects; run step 12 when the session ends.
The shell function is not available to a separately launched backend. The backend must
run the absolute demo binary and set the demo config on **every** CLI subprocess (DEC-090).
Do not give the browser root's helper token: its own `Origin` receives HTTP 403.
The paths below are this recipe's, under `$DEMO`. If the app connects to a demo built some
other way, take that build's own absolute binary and config directory from whoever set it up;
never a path copied from another machine or from this page.

For the owner, in the same shell, print the two paths for the backend's settings:

```sh
echo "$DEMO/config" "$DEMO/conduit/engine/target/release/conduit"
```

Public transcripts shorten that output to:

```text
$DEMO/config $DEMO/conduit/engine/target/release/conduit
```

Set the backend's CLI executable setting to the printed **absolute binary path**, never
`conduit` from PATH. `CONDUIT_BIN` below is an example setting name, not a Conduit feature:
the backend must actually read it, or use its own equivalent executable setting. Replace
`your-backend-command` with the app's real launch command, then launch from this same shell:

```sh
CONDUIT_CONFIG_DIR="$DEMO/config" CONDUIT_BIN="$DEMO/conduit/engine/target/release/conduit" your-backend-command
```

No app backend ships in this repository, so the owner-specific launch command is not part
of the recorded engine run. Do not start the app's normal launcher with an unset config.
Before enabling `answer` or `call` in the app, have its backend's first CLI subprocess run
this read-only command with the same executable and environment it will use thereafter:

```sh
CONDUIT_CONFIG_DIR="$DEMO/config" "$DEMO/conduit/engine/target/release/conduit" inspect
```

Its first stderr line must be:

```text
conduit inspect: using "$DEMO/config/context.json" for store "$DEMO/store" at http://127.0.0.1:3917/mcp
```

Here `$DEMO` stands for the actual directory in your session; the port must be the one you
checked. If the backend names **any other context, store or port**, stop that backend at
once and correct its settings before sending another command. Never try a write to test
which engine it reached. This explicit invocation was checked in the recorded demo run.

- First-start objects: `conduit inspect` at step 4 has 8 lines; `conduit tools` has
  cacheScope private and 28 tools. Preserve that read separately from later inspection.
- Project objects: `conduit inspect` after loading names workspace, demo, agent-a,
  failing-a, failing-b, greeting and their templates, in 19 lines. Read each line's
  `object.kind`, `object.name` and, for an instance, `result.structuredContent.status.state`.
  A template's line has no lifecycle state (LIF-012): show it as a template, not as an
  unknown or missing state. The Agent and value are ready, while
  failing-a and failing-b remain registered after setup fails. To inspect those Resources
  individually, use their owning Pool's tools:

  ```sh
  conduit call workspace.inspect.v1 '{"object":{"kind":"Resource","name":"failing-a"}}'
  conduit call workspace.inspect.v1 '{"object":{"kind":"Resource","name":"failing-b"}}'
  ```

  Each successful result puts the object's state in `structuredContent.status.state`.
  `management.inspect.v1` for these live Pool-owned Resources is refused under ACC-033;
  management does not replace the owning Pool's inspection authority.

  The two Pool inspections returned `succeeded` and `status.state: registered`.
  The deliberately wrong management call returned this shortened result:

  ```text
  {"_meta":{"io.github.shrav-k.conduit/reason":"refused","io.github.shrav-k.conduit/unanswered":1},"content":[{"text":"refused: management.inspect.v1 is refused under ACC-033: The request needs an open Conduit listing the operation to the owning Pool of the named Resource.","type":"text"}],"isError":true,"structuredContent":{"diagnostics":[{"level":"error","message":{"text":"management.inspect.v1 is refused under ACC-033: The request needs an open Conduit listing the operation to the owning Pool o...ol":"management.inspect.v1"},"operation":"github.com/shrav-k/conduit/core#inspect.v1","target":{"id":"<id>","kind":"Resource","name":"management"},"tier":2}},"ruleId":"ACC-033"}]}}
  ```
- Setup cards: `conduit pending` before the answer has two setup subjects; after it,
  failing-a alone. `conduit records` has `type: pending-action-answered` and answer dismissed
  for failing-b. Do not merge that answered record into the unanswered badge. After a
  serve restart, refresh the list and badge: failed setups are retried and new actions
  replace the old ones, including the one previously dismissed.
- Badge: `conduit call management.inspect.v1 '{"object":{"kind":"Interface","name":"root"}}'`
  gives `io.github.shrav-k.conduit/unanswered: 1` in `_meta`; stderr also gives the pending
  action count. `pending` itself prints its lines without the redundant count reminder.
- Outcomes/reasons: the captured commands in steps 7–10 give succeeded, failed, conflict,
  refused and invalid. Read `/outcome` or `/reason` under the Conduit `_meta` prefix and
  diagnostics' `ruleId` (OPS-022, OBJ-002, ACC-024, OPS-029). Do not convert a reason into
  a failed outcome or fabricate unknown/unavailable examples.
- Records: `conduit records` supplies each `type`; check that the listed types are present,
  including the answered action. Exact totals grow with reads and are not assertions.

If the app shows something the engine did not serve, capture the exact command and its full
output (stdout and stderr), `conduit --version`, and a screenshot. Before sharing, redact
credentials, codes, secret-bearing URLs and private paths; write demo paths as `$DEMO`
and IDs as `<id>`. Keep outcomes, reasons, diagnostic rule IDs and field names intact.

## 12. Stop only this demo

Stop the background process started in this shell, using only its saved PID:

```sh
kill -TERM "$DEMO_SERVE_PID"
wait "$DEMO_SERVE_PID"
```

Wait returned 0. Its stderr ended:

```text
conduit serve: stopping (OPS-037); waiting up to 30 seconds for calls in progress; send SIGTERM or Ctrl-C again to cut them now.
conduit serve: stopped (OPS-037); cut 0 call(s).
runner: MCP initialize failed or deadline passed
runner: MCP initialize failed or deadline passed
```

The two runner lines in the first run came from the shell runner's MCP initialization
error path (`engine/crates/shell/src/runner.rs:848`). The Resources deliberately select a
missing setup program, so setup failure is expected. The unlabelled messages do not identify
which invocation printed them; their exact attribution and appearance at shutdown are
**not understood**. The observed stop returned 0 and cut no calls. They do not establish
that a demo server is still running; use its saved PID and wait result, not these messages,
to check shutdown. Do not change or stop any other engine in response.

### Restart changes the pending list

To see why dismissal is not permanent, restart only this same demo store and config:

```sh
CONDUIT_CONFIG_DIR="$DEMO/config" "$DEMO/conduit/engine/target/release/conduit" serve --store "$DEMO/store" > >(clean > "$DEMO/restart.out") 2> >(clean > "$DEMO/restart.err") &
DEMO_SERVE_PID=$!
for DEMO_WAIT in 1 2 3 4 5; do
  if grep -q '"ready"' "$DEMO/restart.out"; then break; fi
  if ! kill -0 "$DEMO_SERVE_PID" 2>/dev/null; then break; fi
  sleep 1
done
head -1 "$DEMO/restart.out"
tail -10 "$DEMO/restart.err"
```

Apply the same ready-path and error checks as step 3 before continuing.

```sh
conduit pending
conduit records
```

The restart printed the same demo ready path, then startup setup diagnostics under OPS-022.
The engine remained serving for repair. `pending` returned two setup actions, for failing-b
and failing-a; the count returned to 2. In `records`, `data.answer.answer.value` counted
`dismissed: 1` and `retried: 1`. The dismissed action stayed answered; only the previously
unanswered action was answered retried. Both fresh failures raised new actions, so dismissal
does not suppress a later failure. A store with more failed setups shows one `retried`
answer per action still unanswered at the restart. Old and new action IDs differ even for the same subject.

Shortened actual pending lines and answered records:

```text
{"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-b via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:12:42.165Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-b"}]}
{"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-a via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:12:41.039Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-a"}]}
{"data":{"answer":{"answer":{"actor":"<id>","at":"2026-12-02T23:11:22.220Z","invocation":"<id>","value":"dismissed"},"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-b via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:11:15.912Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-b"}]},"invocation":"<id>","pendingAction":["<id>"]},"id":"<id>","source":"urn:conduit:first-build","specversion":"1.0","subject":"<id>","time":"2026-12-02T23:11:22.220Z","type":"pending-action-answered"}
{"data":{"answer":{"answer":{"actor":"<id>","at":"2026-12-02T23:12:40.152Z","invocation":"<id>","value":"retried"},"evidence":[{"kind":"fact","proves":"the set-up.v1 invocation that did not succeed","value":"<id>","where":"records"},{"kind":"fact","proves":"the outcome that setup ended with","value":"failed","where":"records"},{"kind":"fact","proves":"the diagnostics that setup ended with","value":[{"level":"error","message":{"text":"github.com/shrav-k/conduit/core#set-up.v1 for Resource/failing-a via tool workspace.set-up.v1 ended failed under OPS-022: Required part run ended failed."},"ruleId":"OPS-022"}],"where":"records"},{"kind":"fact","proves":"the parts of that setup that did not succeed","value":[{"name":"run","outcome":"failed"}],"where":"status.setup"}],"expiry":"2026-12-09T23:11:14.400Z","id":"<id>","kind":"setup","subject":[{"id":"<id>","kind":"Resource","name":"failing-a"}]},"invocation":"<id>","pendingAction":["<id>"]},"id":"<id>","source":"urn:conduit:first-build","specversion":"1.0","subject":"<id>","time":"2026-12-02T23:12:40.152Z","type":"pending-action-answered"}
```

```sh
kill -TERM "$DEMO_SERVE_PID"
wait "$DEMO_SERVE_PID"
```

The second wait returned 0 and the restarted demo reported cut 0 calls.
The restarted demo was stopped by its own saved PID; no other engine was signalled.

For snapshot reproducibility, after that stop the same binary initialized a second fresh
store at `$DEMO/store-second`, using `$DEMO/config-second` and port 3917, served it, captured
`tools` before any installs and compared the sorted JSON bytes with the first snapshot.
The comparison exited 0 (identical). That second demo serve was also stopped by its own PID.
