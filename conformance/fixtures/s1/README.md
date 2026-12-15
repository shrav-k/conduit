# S1 package fixtures

Not binding. These are preinstalled package snapshots and a submitted project's documents,
for [the context vector](../../language/packages/s1/case.yaml). That context vector does not install, register,
start or qualify an implementation. The [archive vector](../../language/archives/s1/case.yaml)
also uses these repository-authored archives as installation inputs, then resolves the same
project against the resulting installed catalog. The [maintained S1 example](../../../conduitd/examples/s1/)
is the live project for shell runs.

The filesystem package exports its three Operations, Capability and Resource Type. The history
Type reuses that package's implementation for a separate directory, with one file per post;
its description states the overwrite, ordering and authorship limits. The Agent Types of the
original snapshot and of agents 0.2.0 are registration-only, with no implementation or model work;
agents 0.2.1 is K3's replay fixture, whose v2 Types select a scripted implementation whose command a
test supplies. The project has nine templates and
six object documents. Its paths are supplied values, and no directory is created.

## Computed digests

Computed on 2026-12-13 from the retained bytes:

| File | SHA-256 |
| --- | --- |
| [filesystem.tar.gz](archives/filesystem.tar.gz) | `8abf71638fc0e0022f9eaa4c481cad98c6b785d239353647a7531684c065399c` |
| [history.tar.gz](archives/history.tar.gz) | `8b334480d4fde48a3defd9f2f84b5897ff1b8b09535cfc9fa47b6b1bfd525e06` |
| [agents.tar.gz](archives/agents.tar.gz) | `61fba9e383f37b83db55a7f67724b505faf28ce15cdf9228a4551dfbde531d78` |
| [agents-0.2.1.tar.gz](archives/agents-0.2.1.tar.gz) | `89c651dbffdd490f7031173bd92c61257eaf850c91386d0caed45485e04b8e1f`, computed on 2026-12-13. K3's v2 replay fixture selects a scripted Agent implementation whose executable the test supplies. It is hand-built from the two files of [packages/agents-0.2.1/](packages/agents-0.2.1/), byte for byte, with the archive form below; no generator or check ties them. |

The older Conduit archives in the table hold `conduit.yaml` and `contracts.yaml` at the archive
root. The agents 0.2.1 archive holds `conduit.json` and `contracts.json` there. The archives
use USTAR, sorted file names, mode 0644, zero uid/gid/mtime, empty owner names,
and gzip level 9 with mtime zero and no filename. The older archives' bytes are evidence for the supplied
snapshot identities. The snapshot runner reads the documents beside them and verifies their archive
hashes; it does not assert an archive installation.

The filesystem implementation's `fileSha256` is recorded data:
`65aba6b962efa7fdfdd51d70b48c06e7786c8bbc57292520dec21924836031df`. It is the SHA-256
of the published npm package `@modelcontextprotocol/server-filesystem` version `2.1.0`, the
`server-filesystem-2.1.0.tgz` archive that `npm pack @modelcontextprotocol/server-filesystem@2.1.0`
produces. The value was computed on 2026-11-09 from a locally cached copy of that published
archive, whose SHA-512 matched its cache content address and whose `package/package.json`
identified that exact package and version. No network was used for that computation.

Order 013 removed the retained npm tarball because it contains no licence text. The resolver
and registration fixtures compare the implementation pin with that recorded SHA-256, without
claiming to rehash bytes they no longer hold. The core never fetches it. As MAN-010 says, this
pins the artifact, not its dependency graph. Every archive used for installation contains only
material this repository makes; no provider is launched by these vectors.

The history manifest and project manifest pin the Conduit archive digests above. All of these
values are computed evidence, not illustrative placeholders. Fetching is supplied as a
completion input; it is never performed by the core or these fixtures.

## Installable filesystem 0.2.0

[filesystem-0.2.0](packages/filesystem-0.2.0/conduit.yaml) is installed explicitly by
`conduit install`; it is never added to the S1 preinstalled snapshots. Its contracts and
three-operation tools map equal 0.1.0's. History's manifest and archive keep their 0.1.0 pin.

Computed on 2026-11-10 from the fetched npm archive:

- `@modelcontextprotocol/server-filesystem` 2.2.0, fetched from
  `https://registry.npmjs.org/@modelcontextprotocol/server-filesystem/-/server-filesystem-2.2.0.tgz`:
  SHA-256 `a31b8e4e56fd436436290f68cfb1eebb4f7323f346a15d867f53ea0e3adc0889`.
  Its package.json identifies that name/version; its server module includes `append_file`
  and `copy_file`. Neither is in this package's tools map or any Conduit's operations.
- The repository-authored [filesystem-0.2.0.tar.gz](archives/filesystem-0.2.0.tar.gz),
  recomputed on 2026-12-13:
  SHA-256 `afecd6b9c2c59144853957fbd0acee63e3528d2ace080ed6d650e69271357f11`.
  Only this Conduit archive is retained here. Its registry implementation is recorded fixture
  data; the current runner refuses registry items under D-51.

The Conduit archive holds the package's documents byte for byte, as sorted USTAR members,
with zero uid/gid/mtime, mode 0644, empty owner names and gzip level 9, mtime zero,
no filename and OS byte 255. The portable `change-t5` case supplies its bytes to the
controller. No current test fetches or runs the npm archive.

## The mirror

The mirror contains the bytes of [archives/filesystem.tar.gz](archives/filesystem.tar.gz)
under the digest filename `8abf71638fc0e0022f9eaa4c481cad98c6b785d239353647a7531684c065399c`.
History’s CLI install uses this filesystem dependency in T2. The conformance and K3 cases
continue to use their original archives.
