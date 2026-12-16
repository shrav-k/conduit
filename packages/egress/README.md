# Egress

This replaceable first-party package is unpublished. Its `repository.v1` Resource runs
no program. Registration grants no access. An open git Conduit lists the operations
its consumer may request on this one repository. Only fetch is eligible for forwarding.
The gateway refuses pushes until it can check each ref update (PROTO-013).

For example, a Resource template can set this configuration.

```yaml
type: example.org/conduit/egress#repository.v1
config:
  repository: https://code.example.org/team/source.git
  credential: {kind: Resource, name: source-reader}
```

Use a lowercase DNS name over HTTPS on the default port. Each path segment uses ASCII
letters, digits, hyphens, underscores and interior dots. Keep the exact path, including
any `.git` suffix. User information, escapes, query strings and fragments are invalid.

For anonymous fetch, omit `credential` or set it to null. A reference requires the
repository Resource's own secret-read Conduit and delivery to the consumer's enforcer.
The consumer's Instance never receives the credential. The proxy and live delivery are pending.

Only an upload-pack POST may use a single `Content-Encoding: gzip` header. The gateway
forwards the encoded request unchanged and limits the request body to 16 MiB. It streams
unencoded replies. The machine role's defaults allow 256 MiB per reply, 30 seconds
without progress and 10 minutes for the exchange. An interruption ends the stream
without a retry.
