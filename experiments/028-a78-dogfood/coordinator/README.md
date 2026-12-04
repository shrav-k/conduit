# The coordinator's Rust tooling

The coordinator's `wo queue`, `wo status` and `wo engine status` tooling lives here, inside
experiment 028
([DEC-174](../../../docs/decisions/log.md#dec-174-2026-11-23-the-coordinators-rust-tooling-lives-in-experiment-028)),
and is Rust (DEC-132). Work order 401 made it, and order 401b added the merges of a stopped
rebase's prose and changelog and the fragment step. The crate is `a78-coordinator`, edition 2024
and unpublished, with its own workspace, lockfile and the toolchain that experiment 033's probe
pins. Its one dependency is `serde_json = "=1.0.154"`, locked as that probe locks it. The binary
`wo` is a thin front over the library. The `queue-fixture` binary,
`tests/fixtures/queue_fixture.rs`, is for the tests alone: it plays GitHub's CLI on a bare
repository, the gate and the repository's Python tools.

```sh
cargo test --offline --locked
```

The tests make every repository they use in a temporary directory, with git's global and system
configuration off. They run no `gh`, no gate and no Python.

## `wo queue`

`wo queue` replaces the coordinator's private batch, lock and queue scripts: the kit's stopgap
outside the tree. It merges one work order's branch at a time. Each branch is rebased on the
commit `REMOTE/BASE` names when its entry starts, called PINNED below. Then the queue moves the
branch's new changelog items to their fragment, squashes it, gates it, pushes it and merges its
pull request, and it checks what landed. A merge is squashed, waits on the local gate and not on
CI, and carries the work-order identity (DEC-030, DEC-089). The queue merges only a tree the gate
ran on and only commits by the identity it checks. A merge that lands on a `main` moved since its
last fetch is reported by name and never undone.

### How the coordinator uses it

The coordinator writes the configuration outside the tree, with the gate's argv as the kit passes
it, `--base {base}` included. It queues each merge with `wo queue add NAME`, adding `--after` for
an order that needs another merged first and `--onto` for a branch stacked on another, then
starts one `wo queue run` in the background; `wo queue status` shows where each entry stands. A
conflict the queue cannot settle fails its entry at `rebase`, with HEAD back at the backup: the
coordinator settles it in that worktree and runs `wo queue retry NAME`, which the running pass, or
the next run, takes up. A failed gate is retried the same way once its cause is fixed. While the
kit's batch, lock and queue scripts still run, `legacy_lock` names the kit's lock directory, so
that the queue and the kit share the kit's lock; the scripts retire after the kit's last batch.

### Commands

Each command reads `--config FILE`.

- `wo queue add NAME [--onto COMMIT] [--after NAME]...` appends an entry to `queue.jsonl`. The
  entry holds the name, its worktree's branch, `onto`, `after` and the time it was added. It
  refuses, with exit 2 and the reason, in six cases: a name already added, an unknown
  `--after`, an `--onto` that is not a full commit ID in the clone, an `--onto` that is not an
  ancestor of the branch's head, an entry that fails `check`, and one that fails the Record rule.
- `wo queue run [--no-wait]` runs every pending entry; see the run below.
- `wo queue status` prints one line per entry, in the file's order:
  `NAME branch=B state=S attempt=N step=LAST pr=N commit=C gate_record=PATH`, with `-` for a value
  not yet known. The line ends with what git shows now, without a fetch. For a merged entry that
  is `REMOTE/BASE_holds_commit=yes|no`, for its commit. For any other entry it is
  `REMOTE/BASE_holds_head=yes|no`, for its branch's head in the clone. Status prints no file's
  contents.
- `wo queue retry NAME` appends a `retry` line, which opens the entry's next attempt. It refuses a
  name whose current attempt has no `end` line, and one that has merged.

### The files

`state` holds `queue.jsonl` and `ledger.jsonl`. Each is JSON lines, each line appended by one
write, and a reader skips a last line with no newline. A writer holds the file's lock (`flock(2)`)
while it appends, and first cuts such a torn last line, which no reader saw, saying so on
standard error; the line it appends then starts a line of its own. Neither stores a state.

- A step line or `end` line of the ledger has these fields: `name`, `attempt` (one more per
  retry), `step`, `outcome` (`ok` or `failed`; at the end `merged`, `failed` or `skipped`),
  `started` and `ended` (UTC, RFC 3339) and a one-line `why`. It also holds `pinned`, `head`,
  `backup` (the backup ref's name) and `gate_record`. `gate_record` is the copied record's path
  once the attempt's gate has run, and null before. A merged `end` line adds `pr` and `commit`.
- An entry's state is its current attempt's `end` outcome. An attempt with no `end` line is
  `pending` while it has no step line. With step lines, it is `running` while a run holds the
  lock, and `stopped` when none does.
- `state` also holds `queue.lock`, each gate's output as `gate-NAME-ATTEMPT.txt` and the copied
  records under `gate-records/`.

The order text is found by the branch's name. For a branch `wo/ID-...` whose ID, up to the first
`-`, begins with a digit, the order text is the one file `docs/work-orders/ID-*.md` at its head.
Another branch has none. The Record rule: that file exists, and its last `## Record` section is
not exactly `Not yet run.`. A text without a `## Record` section fails the rule. Texts written
ahead are not checked.

### The run

`wo queue run` takes an exclusive lock on `state/queue.lock` (`std::fs::File::lock`, which is
`flock(2)`) and holds it until it exits. Where `legacy_lock` is set, it then makes that directory
as the kit's lock script does. The directory gets an `owner` file,
`wo queue pid PID lock QUEUE_LOCK`, naming the queue's lock the run holds, and the run removes it
as it exits. A lock directory whose `owner` begins `wo queue` was left by a run that died, and is
removed, when the queue's lock it names is this run's own or can be taken, or when it names none.
While a run under another `state` holds the lock it names, the directory is held, as the kit's is.
While either lock is held elsewhere, the run waits and says so once. It names the lock's path and,
for the kit's lock, its `owner` line. Under `--no-wait` it exits 3 instead. The run tries the
queue's lock for 100 ms before it counts it held, since `status` and `retry` take it for an
instant to see whether a run holds it.

Before any entry, the run ends as `failed` each attempt that has step lines and no `end` line,
with the reason "the run that held it stopped", and counts it as failed. Then it runs the pending
entries in the file's order, one at a time. It reads both files again after each entry, so an
entry added or retried meanwhile runs in the same pass. It exits when none is pending. An entry
runs only once each of its `--after` entries has merged; otherwise its `end` line is `skipped`,
naming that entry.

### The steps

An entry runs step by step, to its first failure, and the ledger's `step` is the step's name. A
failed entry's worktree stays as its step left it.

| Step | What it does and checks |
| --- | --- |
| `check` | The message `NAME.txt` is well formed. It is read here, once, and later steps use that text. The worktree is a directory directly under `worktrees`. Its `.git` is a file whose `gitdir:` line names a directory under the clone's `.git/worktrees/`, and this is read before any git runs there. The worktree is clean, untracked files included, has no rebase, merge, cherry-pick or revert in progress, and is on the entry's branch. |
| `fetch` | `git fetch REMOTE`. The commit `REMOTE/BASE` names is PINNED, and the steps use PINNED, never the ref, until the entry ends. |
| `backup` | `refs/wo-backup/NAME/ATTEMPT` names HEAD. If that ref exists already, the step fails, and the ref is never written over. |
| `rebase` | For an `--onto` entry, ONTO here is the newest of the entry's ONTO, the PINNED of each of its earlier attempts whose rebase passed, and PINNED, that is an ancestor of HEAD: once an attempt has rebased the branch, the entry's ONTO is no longer one, and a retry replays from the base that attempt left. With none, the step fails, since the entry's own commits cannot be told from others. A merge commit in PINNED..HEAD (ONTO..HEAD) fails the step: such a branch is never rebased. Then `git -c merge.conflictstyle=diff3 rebase PINNED`, or `--onto PINNED ONTO`. Each stop is settled as the next section says, then `git rebase --continue`. A stop it cannot settle runs `git rebase --abort`. HEAD must then equal the backup, and the step fails naming each path and why. |
| `standing` | `PYTHON tools/promise_standing.py --write`. A changed `engine/STANDING.md` is committed alone, as "wip: STANDING regenerated on main". A change to any other path fails the step. |
| `fragment` | Only where PINNED holds `spec/changes/README.md`; elsewhere the step does nothing. The items that HEAD's `spec/CHANGES.md` holds under `## [Unreleased]` and PINNED's lacks, by their words and anywhere in it, move word for word and in order to the end of `spec/changes/FRAGMENT`, and `spec/CHANGES.md` loses only the moved lines. An item is a line that begins `- ` and its continuation lines, indented two spaces; a `#` or `##` heading begins a section, and a deeper one, such as `### Added`, stays within its section. FRAGMENT is the file name of the entry's order text, or for an entry with none, the branch's name with `-` for `/`, then `.md`. A name that is not a fragment's, as `spec/changes/README.md` names them, fails the step, as does a worktree that is not clean. The two files are committed alone, as "wip: changelog item moved to its fragment (DEC-177)". With no item to move, the step does nothing. |
| `decisions` | `PYTHON tools/check_decisions.py PINNED WORKTREE` must exit 0 and end `Errors: 0`. Otherwise the step fails with the tool's `error:` lines, at most 20, each cut to 200 characters. |
| `identity` | Each commit in PINNED..HEAD has the configured identity as author and committer. So does each of the branch's own commits as each of the entry's backups holds it, in BASE..BACKUP, BASE being what the rebase replays from: the rebase runs with the identity as committer, so it rewrites a foreign committer away, on this attempt or an earlier one. |
| `record` | The entry passes the Record rule at HEAD. |
| `squash` | No fetch. PINNED is an ancestor of HEAD, and HEAD's tree differs from PINNED's; otherwise the step fails with "nothing to merge". `git commit-tree` makes the squash commit, with HEAD's tree, PINNED as its only parent, the message `check` read and the identity. Only then does the branch move to it. If any part fails, HEAD stays the rebased head. The step prints the count of changed paths and at most 60 of their names. |
| `gate` | The configured gate runs in the worktree, and its output goes to `state/gate-NAME-ATTEMPT.txt`. The record that its last line names after `Record: ` is copied into `state/gate-records/` as `NAME-ATTEMPT-` followed by its own file name, never over an existing file. The step fails on a nonzero exit, on no record, or if HEAD moved during the gate. It then prints the output's lines that begin `FAIL`, cut to 200 characters, and its last line. |
| `push` | `git push --force-with-lease REMOTE HEAD:refs/heads/BRANCH`. |
| `pull-request` | The branch's open pull request, which `gh pr list --head BRANCH --state open --json number` finds. If there is none, `gh pr create --base BASE --head BRANCH --title TITLE --body BODY` opens one, numbered by the last path segment of the URL it prints. BODY is the message's body, without the blank line and the trailer lines that end it, followed by `pr_footer`. |
| `main-unmoved` | `git fetch REMOTE`, and `REMOTE/BASE` must still name PINNED. Otherwise the step fails with "main moved during the gate", and the pull request stays open. |
| `merge` | `gh pr merge N --squash --match-head-commit HEAD --subject "TITLE (#N)" --body REST`, where REST is the message after its blank line, trailers kept, then a fetch. `REMOTE/BASE` must name a commit whose only parent is PINNED, with HEAD's tree and that subject. Otherwise the step fails with "merged commit differs", and nothing is undone. |
| `tidy` | Removes each directory named `target` one to three levels under the worktree, never following a symbolic link or entering `.git`. A tidy that fails is recorded as failed, but the entry still ends `merged`, since its merge landed. |

Every git command runs with `-c core.hooksPath=/dev/null -c commit.gpgsign=false -c
rebase.updateRefs=false -c rerere.enabled=false -c rerere.autoUpdate=false`. Rerere is off
whatever the caller's configuration says, since a recorded resolution replays a person's pick of
a side. Every command the queue starts gets `PYTHONDONTWRITEBYTECODE=1`, and
`GIT_EDITOR=true`, so that no step opens an editor. It also gets the identity as `GIT_AUTHOR_*`
and `GIT_COMMITTER_*`. The rest of the queue's environment passes on, and the queue never prints
it.

### A stopped rebase

Ours is the side rebased onto; theirs is the replayed commit (`--theirs` in a rebase). The rebase
runs with `merge.conflictstyle=diff3`, so that each hunk shows ours, the base and theirs.

- A conflicted path without all three stages in `git ls-files -u` stops the rebase, naming the
  path and the kind. One example is one side's change to a file the other side deleted, which
  shows as "deleted by ours, changed by theirs".
- `spec/CHANGES.md` and the prose paths are settled hunk by hunk, as the next two lists say,
  before any other path stops. A hunk that cannot be settled stops the rebase, naming the path,
  the hunk's line and why, then the hunk's first line.
- `engine/STANDING.md` takes theirs. Once every other path is settled,
  `PYTHON tools/promise_standing.py --write` regenerates it, and it is added.
- Every other conflicted path stops the rebase, naming the path and its first hunk's line and
  first line. That includes `conformance/expected-failures.yaml`, the fragments under
  `spec/changes/`, every file under `spec/` that is not `.md` or `.yaml`, and every path outside
  `spec/`, `engine/CONFORMANCE.md` and the order texts.
- A stop while the rebase replays the queue's own fragment commit of an earlier attempt, "wip:
  changelog item moved to its fragment (DEC-177)" changing only `spec/CHANGES.md` and fragments,
  is not settled: `git rebase --skip` leaves that commit out, since the `fragment` step makes it
  again, and the step's line names it.
- A path is added only when no line of it begins `<<<<<<< `, `||||||| ` or `>>>>>>> `. Nothing
  else is added or committed while a rebase is stopped, and no hunk keeps one side over a changed
  other.

In `spec/CHANGES.md`, a hunk whose ours and theirs each begin with the base's lines becomes the
base's lines, then ours' added lines, then theirs', as the keep-both rule below says. There,
ours having added lines, theirs' first added line that is not blank must also begin an item,
`- `, so that it never joins ours' last item. Any other hunk there stops.

Keeping both sides' added lines, in the changelog or where a prose hunk's base is empty, keeps
once the lines that are not blank and that ours' and theirs' added lines both begin with; a
blank line is kept on each side. It stops where a line would then belong to another block than
on its own side:

- ours' added lines open or close a code fence, so that theirs' would fall on its other side;
- theirs' first added line that is not blank continues the block above the hunk while ours'
  added lines end that block, or nests under ours' item. It may follow ours' lines where it
  opens a block of its own (an ATX heading, a code fence, a block quote, a table row, or a list
  item that is no setext underline or thematic break), or follows a blank line of theirs, no
  more indented than any of ours' lines; or where each of ours' lines continues the block above
  too;
- the line after the hunk continues the block ours' last line ended, and would now continue
  theirs' last, or be parted from it by a blank line, by the same test against theirs' lines: a
  blank line before it counts only where ours' and theirs' added lines each end in one.

Within a code fence the hunk lies in, and ours' lines do not close, both sides are kept with no
such test.

The prose paths are each `.md` and `.yaml` file under `spec/` but `spec/CHANGES.md` and the
fragments (every file under `spec/changes/` but its `README.md`), `engine/CONFORMANCE.md`, and
`docs/work-orders/*.md`. In them:

- A hunk whose base is empty, both sides having added lines at one place, keeps ours' lines and
  then theirs', each whole, in a `.md` file, as the keep-both rule above says. In a `.yaml`
  file it stops.
- Any other hunk merges by words. The base, ours and theirs are each split at whitespace, the
  first line's indent and, in Markdown, its list marker aside. Each side's edits against the base
  are found by a longest common subsequence of words, and both sides' edits apply. Two edits of
  different sides must have an unchanged base word between them, but both may insert at the
  hunk's end, ours first, except in a table row. Where two edits meet, the stop names, in quotes,
  the base words they cover and up to five base words on each side.
- A hunk merges by words only where each of its three sides is one run of text lines: not empty,
  with no blank line, code fence, carriage return or tab in an indent, and no line after the
  first that begins a list item or a table row. In Markdown no line is a heading, a setext
  underline, a thematic break or a block quote, or ends in a hard line break. In YAML no line
  opens a key or a list item, is a comment or holds one after ` #`. Each line after the first is
  indented to the column where the first line's text begins. A table row on one side must be one
  on each side. Theirs may not change the first line's indent or list marker unless ours changes
  it alike, since the result keeps ours'. A Markdown hunk inside a code fence stops, and so does
  a YAML hunk inside a literal block scalar (`|`), or inside a folded one (`>`) more indented
  than the block's text or under an indentation indicator: their line breaks are their text. To
  find the block, each line above the hunk less indented than every line below it is read, up to
  column 0, its comment aside: a `|` ending any of them stops, and a `>` counts where it is a
  value's, after a key's `:`, a list item's `-` or a `?`.
- The result wraps at the widest line of ours' and theirs' sides; its first line keeps ours'
  indent and list marker, and each later line is indented to the column where that marker's
  text begins. A later line never begins with a word that would open a block there: in Markdown
  a list item, a table row, a heading, a setext underline, a thematic break, a block quote, an
  HTML tag or a code fence; in YAML a comment, a key, a list item or a document marker. Nor does
  a line other than the last end in a backslash, a Markdown hard line break. Such a word stays
  on the line above, past the width. A side that is one Markdown table row stays one line, its
  words joined by single spaces.

The kit's pick of the replayed order text, and its merge of the expected failures by case ID, are
not carried over: a conflict in `conformance/expected-failures.yaml` stops.

### Output and exit status

The run prints one line as each step starts, `NAME STEP`, and one line per outcome:
`MERGED NAME as COMMIT SUBJECT`, `FAILED NAME at STEP: WHY` (with indented lines naming each
thing) or `SKIPPED NAME: AFTER did not merge`. Its last line is
`queue done: merged [...] failed [...] skipped [...]`.

| Exit | When |
| --- | --- |
| 0 | Every entry run merged, or none was pending |
| 1 | An entry failed or was skipped |
| 2 | A configuration or usage error, or a refusal |
| 3 | A lock was held elsewhere under `--no-wait` |

### The configuration

The configuration is a JSON object kept outside the tree (HOW-WE-WORK rule 2). An unknown key is
refused, at any level, and so is a missing key that is not optional. Paths are absolute, and
nothing expands `~` or a variable.

| Key | Holds |
| --- | --- |
| `clone` | The main clone |
| `worktrees` | The trusted worktrees' directory; an entry is named by its worktree's directory name |
| `state` | The queue's own directory, made when missing |
| `messages` | The merge messages, `NAME.txt` |
| `remote`, `base` | Such as `origin` and `main` |
| `identity` | `name` and `email` |
| `python` | The argv prefix that runs the repository's Python tools |
| `gate` | `argv`, in which `{base}` becomes PINNED; `env`, names and values; an optional `cache`: an `address` (`host:port`) and an `env` added only when the address accepts a TCP connection within 2 s |
| `gh` | The argv prefix of GitHub's CLI |
| `pr_footer` | Text after each pull request's body |
| `trailers` | The trailer lines' prefixes, at least one |
| `legacy_lock` | Optional: the stopgap's lock directory |
| `engine` | Optional object: required absolute `pin` file path and optional absolute `backups` directory path; used only by `wo engine status` |
| `status` | Optional object: optional absolute `turns` and `drafts` directories, and optional `gate_caches` list of absolute target-cache directories; used only by `wo status` |

A message is well formed when it meets all of these:

- its first line, the title, is not empty;
- its second line is blank;
- a body follows, with at least one line that is not blank;
- it ends with a blank line and its trailer lines, at least one, each beginning with a `trailers`
  prefix.

An example, every value a placeholder:

```json
{
  "clone": "<absolute path of the main clone>",
  "worktrees": "<absolute path of the trusted worktrees' directory>",
  "state": "<absolute path of the queue's own directory>",
  "messages": "<absolute path of the merge messages' directory>",
  "remote": "<remote's name>",
  "base": "<base branch's name>",
  "identity": {"name": "<identity's name>", "email": "<identity's email>"},
  "python": ["<argv prefix that runs the repository's Python tools>"],
  "gate": {
    "argv": ["<the gate's argv, with {base} where the pinned commit goes>"],
    "env": {"<name>": "<value>"},
    "cache": {"address": "<host:port>", "env": {"<name>": "<value>"}}
  },
  "gh": ["<argv prefix of GitHub's CLI>"],
  "pr_footer": "<text after each pull request's body>",
  "trailers": ["<a trailer line's prefix>"],
  "legacy_lock": "<absolute path of the kit's lock directory>",
  "engine": {
    "pin": "<absolute path of the engine pin file>",
    "backups": "<absolute path of the backups directory>"
  },
  "status": {
    "turns": "<absolute path of the turn files' directory>",
    "drafts": "<absolute path of the drafts' directory>",
    "gate_caches": ["<absolute path of a gate target-cache directory>"]
  }
}
```

## `wo status`

`wo status --config FILE [--json]` computes the coordinator's live state on each call.
It reads the queue's configuration, with the same required keys and refusals, plus the optional
`status` object above. Unknown keys are refused at every level. A configuration without `status`
still loads, and `wo queue` ignores these additional sources.

Status writes nothing: no file, directory, index, ref or lock file is created or changed. It
opens `queue.lock` for reading and tries its nonblocking lock; a missing lock stays missing.
It starts only git and `ps`, never fetches, and uses the queue's fixed git options and environment
without adding the configured identity. Every git command has `--no-optional-locks`, including
`git status`, so reading a worktree does not refresh its index.

### Sources and output

The person's form prints these sources in this order, each line starting with its name and a
colon. An unavailable source says `SOURCE: could not read: WHY`, naming the configuration key or
failed git command and its error, limited to 200 characters. An omitted optional source says
`SOURCE: not configured`. Independent sources still print after a failure.

| Source | What it reads and prints |
| --- | --- |
| `main` | The full commit at the clone's last-fetched `REMOTE/BASE`, and `FETCH_HEAD`'s modification time in UTC RFC 3339; without that file, `could not read`. It never contacts the remote. |
| `merged` | Commits reachable from that ref whose subjects begin `Work order ID:` or `Work order ID,`, with ID beginning with a digit and ending at that delimiter. Prints the count, then the newest ten IDs, full commits and PR numbers from a final `(#N)`. |
| `queue` | Each entry line from the same formatter as `wo queue status`, or `empty`, then whether a run holds `queue.lock`. Both `state/queue.jsonl` and `state/ledger.jsonl` must be readable; a missing journal or state directory is an error. This does not change `wo queue` journal behavior. |
| `legacy-lock` | Where configured, `free` if the lock directory is absent, otherwise `held` and the first line of its `owner`, limited to 200 characters. A missing owner file gives `held, no owner line`; an owner file that exists but cannot be read is an error. |
| `gate-caches` | The collection name used when `status.gate_caches` is not configured or the collection cannot be read. Individual cache results use `gate-cache N`. |
| `gate-cache N` | In configured order, starting at 1 for both the line label and `status.gate_caches[N]`: `free` or the lock's `pid`, `head`, `started`, and `running` or `not running` from `ps -p PID -o pid=`. No other lock field is printed. A missing cache directory or malformed lock is an error. |
| `worktree NAME` | Only registered worktrees directly under `worktrees`, in name order: branch or `detached`, 12-character head, `clean` or changed-path count including untracked files, and rebase, merge, cherry-pick or revert operations. For `wo/ID-...` with digit-leading ID, reports `merged as COMMIT (#N)` or `no merge names ID`; other branches say `no order ID`. |
| `worktree NAME` (gate) | Among JSON records directly under its `target/gate/`, selects the newest by `started` matching its head, otherwise the newest by `started`; prints `result`, 12-character `head`, `started` and `finished`. Null `finished` means `incomplete`; no records means `no gate record`. Malformed records are errors. Equal start times use filename order. |
| `worktrees` | Counts all registered worktrees outside the configured parent as `N others`, without naming them. Unregistered directories are ignored. |
| `branches` | Counts local `wo/` branches and those whose IDs are named by `merged`; never lists branches. |
| `turn TURN` | Reads only `TURN-done.txt` files directly under `status.turns`, in the form below. Prints every running turn and the five most recently modified ended turns. |
| `turns` | Counts `TURN-args.json` names without a matching done file: `N without a done file`. No arguments file is opened; those names cannot establish whether a turn runs. |
| `draft ID` | Names only `*.md` files one directory below `status.drafts`, taking the digit-leading prefix before the first `-` as ID. Reports `not on main` unless the fetched ref holds `docs/work-orders/ID-*.md` or a merge subject names ID. Lists these in ID order and counts the rest as `drafts: N on main`. No draft content is read. |

### Literal text forms

Uppercase words below are placeholders. `C` is a full commit, `HEAD` is twelve characters,
`T`, `S` and `F` are UTC RFC 3339 times, and `WHY` is the bounded, path-redacted reason.
A merge's ` (#N)` suffix is omitted when there is no PR number. Each operation adds its own
`; OP in progress`, where OP is `rebase`, `merge`, `cherry-pick` or `revert`.

```text
main: C last fetched T
main: C last fetched: could not read: WHY
merged: N orders
merged: ID C (#N)
queue: NAME branch=B state=S attempt=N step=LAST pr=N commit=C gate_record=PATH REMOTE/BASE_holds_commit=yes|no|unknown
queue: NAME branch=B state=S attempt=N step=LAST pr=N commit=C gate_record=PATH REMOTE/BASE_holds_head=yes|no|unknown
queue: empty
queue: queue.lock held by a run
queue: queue.lock free
legacy-lock: free
legacy-lock: held OWNER
legacy-lock: held, no owner line
gate-cache N: free
gate-cache N: held pid=P head=H started=S running
gate-cache N: held pid=P head=H started=S not running
worktree NAME: BRANCH HEAD clean; MERGE
worktree NAME: BRANCH HEAD N changed paths; MERGE
worktree NAME: BRANCH HEAD clean; OP in progress; MERGE
worktree NAME: BRANCH HEAD N changed paths; OP in progress; MERGE
worktree NAME: gate RESULT head=HEAD started=S finished=F
worktree NAME: gate incomplete head=HEAD started=S finished=-
worktree NAME: gate could not read: WHY
worktree NAME: no gate record
worktrees: N others
branches: N wo/ branches, M merged
branches: N wo/ branches, merged could not read: WHY
turn TURN: running start HH:MM:SS modified T
turn TURN: ended exit N modified T
turns: N without a done file
draft ID: not on main
draft ID: could not read: WHY
drafts: N on main
```

`BRANCH` is the branch or `detached`. `MERGE` is `merged as C (#N)`, `no merge names ID`,
`no order ID`, or `merge could not read: WHY`. Queue placeholders use `-` when unknown,
as in `wo queue status`; PATH is redacted to a configuration key or `<path>` when absolute.
The drafts count includes only drafts known to be on main; unknown drafts have their own lines.

Whole-source failure and optional-source forms use exactly these names:

| Source | Unconfigured form | Failure form |
| --- | --- | --- |
| Main | Required | `main: could not read: WHY` |
| Merges | Required | `merged: could not read: WHY` |
| Queue | Required | `queue: could not read: WHY` |
| Legacy lock | `legacy-lock: not configured` | `legacy-lock: could not read: WHY` |
| Gate caches | `gate-caches: not configured` | `gate-caches: could not read: WHY` |
| One gate cache | Part of configured list | `gate-cache N: could not read: WHY` |
| Worktree list | Required | `worktrees: could not read: WHY` |
| One worktree | Part of registered list | `worktree NAME: could not read: WHY` |
| Branches | Required | `branches: could not read: WHY` |
| Turns | `turns: not configured` | `turns: could not read: WHY` |
| One turn | Part of configured directory | `turn TURN: could not read: WHY` |
| Drafts | `drafts: not configured` | `drafts: could not read: WHY` |

A configured collection retains readable entries and reports failures by entry. `worktrees` is
required, so it has no `not configured` form. A failed sub-read uses the partial forms above:
a bad gate record leaves the worktree's git line intact, and a missing fetch timestamp leaves
the main commit intact.

A dispatch's done file starts with `start HH:MM:SS`. When its call ends it appends `TURN exit N`,
where TURN is the filename less `-done.txt`. Without that line, status reports `running`, the
start time and the file's UTC modification time. With it, status reports `ended`, the exit number
and modification time. It opens no message, arguments, result or report file. A malformed done
file is unreadable. Modification-time ties use turn-name order.

A gate in progress may appear as a held lock with a running process or an incomplete record.
Status reports both facts without declaring any record stale; a held lock with no process says
`not running`.

No output contains absolute paths. Configured paths become their keys, and any other absolute
path in an allowed text field or diagnostic becomes `<path>`, including paths embedded after punctuation. Key replacement precedes redaction; a configured directory followed by a child path is written as `KEY.CHILD`. This applies to queue record paths
and owner lines too. Output contains no file contents beyond the fields described above, and
no private location is compiled in.

### JSON and exit status

`--json` emits exactly one object on standard output. Every source object has `source` (its
configuration key or git command), `read` (`true`, `false`, or `"not configured"`) and `why`
(null when read or not configured, otherwise the bounded reason). All lists are complete; the
person's ten-merge and five-ended-turn limits do not apply. The members are:

| Member | Facts |
| --- | --- |
| `main` | `commit`, `fetched` (timestamp or `"could not read"`); a failed timestamp has `errors.fetched` |
| `merged` | `entries`: objects with `id`, `commit`, `pr` (number or null) |
| `queue` | `lines`: shared entry strings; `held`: whether a run holds the queue lock |
| `legacy_lock` | `held`, `owner` (null when free or the held directory has no owner file) |
| `gate_caches` | `entries` in configuration order; each has its own source metadata and `held`; held entries add `pid`, `head`, `started`, `running` |
| `worktrees` | `others` and name-sorted `entries`; each has source metadata, `name`, `branch`, 12-character `head`, `changed`, `operations`, `id` (or null), `merge` (a merged entry or null), and `gate` |
| `branches` | `count`, `merged`: counts; unreadable merge history makes `merged` `"could not read"` and adds `errors.merged`, keeping `count` |
| `turns` | `without_done` and modification-time-ordered `entries`, each with source metadata, `name`, `state`, `start`, `exit` (null while running), `modified` |
| `drafts` | ID-sorted `entries`, each with `id`, `on_main` (boolean or `"could not read"`); an unknown result adds `errors.on_main` |

Each gate-cache entry's `source` is `status.gate_caches[N]`, with N starting at **1**, matching
`gate-cache N`. Each worktree entry's `source` is `worktrees`; each turn entry's is
`status.turns`. A worktree's gate object has source metadata with `source: "worktrees gate record"`.

A worktree's `gate` has `record: false` when none exists. Otherwise it has `record: true`,
`result`, 12-character `head`, `started`, and `finished` (null when incomplete). When the gate
read fails, it instead has `record: "could not read"`, `read: false` and `why`; the worktree's
branch, head, changed count and operations remain present. Unreadable merge history makes only
its `merge` field `"could not read"`, adding `errors.merge`, while keeping those git facts and
the gate result. A known merge remains a merged entry; a known absence remains null.

For scalar sub-facts, `errors` maps each failed field to an object with `source`, `read: false`
and `why`. The fetch timestamp uses source `clone.FETCH_HEAD`; merge-dependent facts use
`git log`. Fields successfully read retain their original types. A draft whose text is on main
still has `on_main: true` when merge history is unreadable; otherwise its result is unknown,
not false. Each error reason is limited to 200 characters after path protection.

An entirely failed entry keeps its source metadata and name where applicable. Every containing
source has `read: false` if any nested fact failed, retaining its known facts and other entries.

Exit 0 means every configured source was read; exit 1 means at least one could not be read;
exit 2 is a usage or configuration error. Handoff files remain in use: this command does not yet
read the engine's store. Their retirement still requires that follow-up and DEC-183's second
cold dry run from main alone.

## `wo engine status`

`wo engine status --config FILE [--json]` compares the engine's recorded pin with the clone's
last-fetched `REMOTE/BASE`. It reads the same configuration as `wo queue` and `wo status`, with
the same required keys and refusals. The optional `engine` object above requires `pin`, an
absolute file path, and accepts `backups`, an optional absolute directory path. Unknown keys
are refused. Without `engine`, this command exits 2 saying `engine is not configured`;
`wo queue` and `wo status` continue to work and ignore it. `wo engine` without `status`, or
with another word, is a usage error. `wo --help` lists the command. A malformed `engine` object
is refused by every `wo` command that reads configuration, as any configuration error is.

It creates, writes, truncates, renames or removes nothing, opens nothing for writing and takes
no lock. It starts only git, with the queue's fixed options and environment without adding the
configured identity, and `--no-optional-locks`. It never fetches: the comparison uses the remote
tracking ref as last fetched, even if the remote has since moved.

### The pin and the comparison

The pin is one JSON object. Every field below is required, and unknown fields are refused:

| Field | Holds |
| --- | --- |
| `format` | The number `1` |
| `commit` | The full 40-character hexadecimal commit the engine was built from |
| `serving_since` | When that build began serving, UTC RFC 3339: `YYYY-MM-DDTHH:MM:SS[.fraction]Z`, with a real calendar date and time; details below |
| `previous` | The full 40-character commit of the previous build, or null |
| `backup` | The name of the backup taken just before the switch to `commit`, under `engine.backups`; it would restore the store for `previous` and says nothing about a backup for a later update. One nonempty path component, with no `/`, neither `.` nor `..`, or null |

In `serving_since`, the separator may be uppercase `T` or lowercase `t`; the final `Z` must
be uppercase. Fractional seconds are optional and, when present, have a period followed by one
or more digits. The four-digit year and calendar date must be valid; hours are 00–23 and minutes
00–59. Seconds are 00–59, or 60 only at 23:59 on June 30 or December 31. The recorded spelling
is printed unchanged, unlike `main`'s timestamp, which uses uppercase `T` and whole seconds.
An impossible date or time reports `serving_since is not a real UTC date and time`; malformed
timestamp spelling reports `serving_since must be UTC RFC 3339 with Z`.

A missing or malformed pin is `could not read`, naming its rule. Invalid JSON reports only the
parser's line and column, without file excerpts. With a backup name and `engine.backups`, the backup state is `present` when the named child is a directory, otherwise
`missing`. Without the directory configuration it is `not checked`; a null backup is `none`.

`main` uses the same code and output as `wo status`: the fetched commit and `FETCH_HEAD`'s
modification time. The behind count is `git rev-list --first-parent PIN..REMOTE/BASE`, newest
first. A pin the clone does not hold, or that is not an ancestor of that fetched commit, makes
`behind` unreadable, saying which. A missing fetch timestamp still leaves the commit available
for comparison. Independent sources and readable merge flags remain in the output after an error.
`behind` cannot be read when the pin or `main`'s commit cannot be read, saying which; an ancestry
check that git cannot complete also makes it unreadable. Then neither `merge` nor `flags:` lines
print, and JSON `count` and `merges` are absent.

### An order's flag

The subject rule is shared with `wo status`: a work order's subject begins `Work order ID:` or
`Work order ID,`, with a digit-leading ID; a final `(#N)` gives its pull request number. For each
such commit, git reads the single `docs/work-orders/ID-*.md` held by that commit, never the current
head's copy. Within `## What follows`, ending at the next line beginning `## `, an author writes:

```text
- **Engine update:** none.
```

The prefix is exact, followed by one of these words and a period; text after the period is allowed:

- `none`: the merge changes nothing the engine in use runs.
- `needed`: it changes what the engine does, which the engine lacks until updated.
- `one-way`: a build before it cannot read the store a build after it writes, so an update across
  it cannot be undone without a backup taken before that update.

No such line gives `unflagged`. Two or more such lines, an unknown word or a missing period,
no single order text, and an unreadable commit subject give `could not read`, naming the cause.
A subject naming no order is `not an order`. Orders from 438 onward carry the line; older merged texts stay unchanged and
are `unflagged` when they have no line.

Each flag word is the order author's own statement, unchecked against the change. `unflagged`
and `not an order` say nothing either way about the engine; a person must inspect those commits,
and they get no `merge` line. Exit 100 means only that commits are behind, not that an update is
needed, even when every flag is `none`: read the `flags:` line. Backup state never changes the
exit status.

### Text and JSON output

Each line begins with its source's name and a colon, in this order. `C` is a full commit and `T`
is UTC RFC 3339. `C|none` and the backup alternatives below denote choices. The ` (#N)` suffix
is omitted without a pull request number. Merge lines appear only for `one-way`, `needed` and
unreadable flags, newest first; the flags summary counts every commit in a readable range.

```text
engine: running C since T; previous C|none; backup NAME present|missing|not checked|none
engine: could not read: WHY
main: C last fetched T
main: C last fetched: could not read: WHY
main: could not read: WHY
behind: up to date
behind: N commits since the running build
behind: could not read: WHY
merge ID C (#N): one-way|needed
merge ID C (#N): could not read: WHY
flags: A one-way, B needed, C none, D unflagged, E not an order, F could not read
```

A null backup prints `backup none`, without a name. An unknown merge ID prints `-`. Reasons are
limited to 200 characters after path protection. No output line holds an absolute path: the pin and backups directory are named
`engine.pin` and `engine.backups`, configured paths use their keys, and other absolute paths
become `<path>` through the shared `wo status` redaction. No file contents are printed beyond
the pin's fields and the flag's word; explanations following a flag stay out of output.

`--json` prints exactly one JSON object on standard output, with these members. Each has
`source`, `read` (true or false) and `why` (null when read):

| Member | `source` | Additional fields |
| --- | --- | --- |
| `engine` | `engine.pin` | The pin's five fields and `backup_state`: `present`, `missing`, `not checked` or `none` |
| `main` | `git rev-parse` | The same member as `wo status`, including its partial timestamp error form |
| `behind` | `git rev-list --first-parent` | `count` and `merges`, every commit in the range, newest first; each has `commit`, `id` (or null), `pr` (or null), `flag` and `why` |

A merge flag is `one-way`, `needed`, `none`, `unflagged`, `not an order` or `could not read`.
A failed flag makes `behind.read` false but retains the count and every merge; its reason is
`git rev-list --first-parent: one or more merge flags could not be read`. A failed range has no
count or merges. A wholly unreadable pin or main source retains only its source metadata.

| Exit | When |
| --- | --- |
| 0 | Every source and flag was read, and the pin is up to date |
| 1 | Any source or merge flag could not be read, even when behind |
| 2 | A usage or configuration error, including no configured engine |
| 100 | Every source and flag was read, and one or more commits are behind |

The pin is a record, not proof of which process serves. This command reads no process, store,
`context.json` or backup contents; it checks only whether a named backup directory exists.
It builds no release, rehearses no update, stops or starts no engine, and takes, restores or rolls
back no backup. It writes no pin and provides no pin-writing command. Until a later update order
writes it, the coordinator writes the pin by hand at each re-pin. `wo status` gains no engine
line, and handoff-file retirement still requires DEC-183's remaining work.
