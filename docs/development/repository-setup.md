# Setting up a repository

Two halves: the tree a publisher writes (`nexa-publish-core`), and the trust a user establishes
(`nexa repo add` + `nexa sync`). This page covers both, plus how to serve the result without
weakening transport security.

## Server side

A repository is static files. Any HTTPS server works, with one requirement worth honouring:

1. `metadata/timestamp.json` carries freshness, so it should not be cached by an intermediary:
   `Cache-Control: no-cache` on `metadata/`.
2. Content under `packages/` is immutable and may be cached forever; the signed digests protect it.

```nginx
location /nexa/metadata/ { add_header Cache-Control "no-cache"; }
location /nexa/          { root /srv; }
# TLS: modern configuration only. Nexa refuses plaintext except for loopback.
```

Nexa will not fetch `http://` from a non-loopback host, regardless of configuration — there is no
"insecure" switch to flip (`nexa_network` transport policy, tested by
`plaintext_http_needs_the_loopback_opt_in`).

## Publisher side

Creating a repository tree is a library call, because the CLI front end for publication is not
written yet:

```rust
Repository::create(root, "nexa-official", "Nexa Official",
                   RepositoryKind::Community, "https://packages.example.org/nexa/",
                   &[Channel::Stable, Channel::Testing])?;
```

`create` refuses to write into a directory that already holds a `repository.json`, and refuses an
empty channel list. The descriptor it writes is itself a signed target, so its `base_url` cannot be
rewritten to bounce clients to another origin.

Then publish (see `docs/development/publishing.md`) and copy the tree to the server.

## Trust on the client

```console
$ nexa repo add nexa-official https://packages.example.org/nexa/ --root-key <fingerprint>
$ nexa sync nexa-official
```

`--root-key` takes the fingerprint printed by the repository's operators (or by
`nexa repo list --json` on a machine that already trusts it): 64 hex characters, SHA-256 over the
sorted root-role key ids and key material. The first sync compares it and refuses a mismatch, even
with `--trust-on-first-use`.

If you cannot obtain the fingerprint out of band:

```console
$ nexa sync nexa-official
error: … the server presented <fingerprint> …
note: confirm it out of band and pin it with `nexa repo add nexa-official <url> --root-key <fingerprint>`,
      or accept the risk explicitly with `--trust-on-first-use`
```

The refusal *prints the fingerprint the server presented* and says how to pin it. That is not a
recommendation — it is a way to reach a decision either way (D-019).

## Local mirror

```console
$ nexa repo add local-mirror file:///srv/nexa --kind local --root-key <fingerprint>
$ nexa sync local-mirror
```

`file://` reads are confined to the mirror root: a path that resolves outside it is refused, so a
crafted `repository.json` cannot read files elsewhere on the machine.

## Multi-repository machines

`nexa sync --all` syncs every enabled repository. Resolving across several repositories at once is
not implemented yet: if more than one has a verified copy, `nexa search` says so instead of picking
one by ordering. That limit is stated rather than silent — see `ROADMAP.md`.

## Updating a repository

Publish, then promote. Clients see the change on their next sync; the timestamp version advances,
so a client that has already synced accepts the new documents. A client that has not synced sees
the old ones until it does — and refuses them once they expire (D-026).
