# Reporting a security issue

Please do not open a public issue. Report privately to the maintainers with:

1. the affected crate and the commit or version,
2. what an attacker gains (code execution, package substitution, escape from an extraction
   root, denial of service, ...),
3. a minimal reproduction: a `package.toml`, a repository index, an archive, or a command line,
4. whether the issue is already public anywhere.

You will get an acknowledgement within 72 hours and a judgement on severity and fix timeline.
Coordinated disclosure is expected: we will credit you in the advisory unless you prefer
otherwise.

## What is in scope

- Every crate under `crates/`, the `nexa` CLI, the Nix adapter and its argument handling.
- Signature, TUF and archive-handling logic.
- Anything that lets a repository, a manifest or an archive influence the machine beyond
  installing its own files.

## What is out of scope

- Attacks that already require root or the user's own session.
- Defects inside Nix, the Rust toolchain, or a pinned dependency (report those upstream; tell us
  if Nexa's use of them makes the impact worse).
- Packages that behave maliciously while being correctly built and signed (that is a
  repository moderation matter, not a Nexa vulnerability).
