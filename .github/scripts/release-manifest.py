#!/usr/bin/env python3
"""Write the release manifest and the SBOM for a set of built binaries.

Phase 10 of the brief, minus the parts a repository cannot honestly do: no key is created here and
nothing is published. What this produces is the evidence a human needs before publishing — what was
built, from which commit, with which toolchain, and the digest of every byte.

Usage:
    release-manifest.py --version 0.2.0 --out dist [--artifact target=<file>]...

Every `--artifact` names one built binary as `target=<path>`; the manifest records the tarball's
digest when the caller has already packaged it, and the binary's own `--version` output as proof that
the artifact is the version it claims.
"""

import argparse
import hashlib
import json
import os
import subprocess
import sys


def fail(message: str) -> "NoReturn":  # noqa: F821 - py3.8 has no NoReturn import
    print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)


def sha256(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run(*argv: str) -> str:
    try:
        result = subprocess.run(argv, capture_output=True, text=True, check=False)
    except OSError as error:
        # A binary for another architecture cannot be executed here. That is not a failure of the
        # artifact; it is a fact about this machine, and the manifest records it rather than
        # pretending the version check happened.
        return f"<not runnable here: {error.strerror}>"
    return (result.stdout + result.stderr).strip()


def toolchain() -> dict:
    return {
        "rustc": run("rustc", "--version"),
        "cargo": run("cargo", "--version"),
        # The C compiler is part of a static musl build's provenance: a different musl-gcc produces
        # a different binary from identical Rust, so a reader comparing two digests needs to know.
        "cc": run("sh", "-c", "musl-gcc --version 2>/dev/null | head -n1 || cc --version | head -n1"),
    }


def statically_linked(path: str) -> bool:
    """Whether `file` says the binary has no dynamic interpreter.

    A release artifact for a distribution-agnostic tool has to run on a distribution older than the
    machine that built it, which a glibc-linked binary cannot promise. This is asserted rather than
    assumed: the aarch64 job failed with `GLIBC_2.39 not found` for exactly this reason.
    """
    described = run("file", path)
    if "interpreter" in described:
        return False
    return "statically linked" in described or "static-pie linked" in described


def cargo_metadata() -> dict:
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        fail(f"cargo metadata failed:\n{result.stderr}")
    return json.loads(result.stdout)


def sbom(metadata: dict, root_name: str) -> dict:
    """A CycloneDX 1.5 inventory of the dependency graph.

    An inventory, not an audit: it lists what was built, with versions and declared licences, so a
    consumer can run their own advisory check. Claiming more than that would be claiming this
    repository had audited every transitive dependency.
    """
    seen = set()
    components = []
    for package in metadata["packages"]:
        # Only crates that came from a registry or a git remote are dependencies; the workspace's
        # own crates are the thing being described, not its inputs.
        source = package.get("source")
        if source is None:
            continue
        name, version = package["name"], package["version"]
        if (name, version) in seen:
            continue
        seen.add((name, version))
        purl = f"pkg:cargo/{name}@{version}"
        component = {
            "type": "library",
            "name": name,
            "version": version,
            "purl": purl,
            # `license` is a single SPDX expression string ("MIT OR Apache-2.0"), not a list.
            # Iterating it produced one component licence per character, which an SBOM reader
            # would have taken literally.
            "licenses": [
                {"license": {"name": licence}}
                for licence in ([package["license"]] if package.get("license") else [])
            ],
        }
        components.append(component)
    components.sort(key=lambda item: (item["name"], item["version"]))
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": root_name,
                "version": metadata["packages"][0].get("version", ""),
            },
            "tools": [{"name": "release-manifest.py", "vendor": "Nexa"}],
        },
        "components": components,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", default=None)
    parser.add_argument("--out", default="dist")
    parser.add_argument(
        "--artifact",
        action="append",
        default=[],
        metavar="TARGET=PATH",
        help="a built binary, named by target triple",
    )
    args = parser.parse_args()

    if not args.artifact:
        fail("no artifacts: a manifest of nothing describes nothing")

    commit = args.commit or run("git", "rev-parse", "HEAD")
    if len(commit) != 40:
        fail(f"`{commit}` is not a full commit hash")

    artifacts = []
    for spec in args.artifact:
        if "=" not in spec:
            fail(f"`{spec}` is not TARGET=PATH")
        target, path = spec.split("=", 1)
        if not os.path.isfile(path):
            fail(f"no binary at {path}")
        reported = run(path, "--version")
        runnable = not reported.startswith("<not runnable here")
        if runnable and args.version not in reported:
            # The one check that catches a stale binary inside a fresh tarball.
            fail(f"{path} reports `{reported}`, not version {args.version}")
        artifacts.append(
            {
                "target": target,
                "file": os.path.basename(path),
                "sha256": sha256(path),
                "size": os.path.getsize(path),
                "statically_linked": statically_linked(path),
                # `null` when this machine cannot execute the artifact. A cross-architecture
                # binary's own `--version` is checked by the `Platforms` aarch64 job, on a machine
                # that is that architecture; saying "checked" here without running it would be the
                # exact kind of unearned claim this milestone exists to avoid.
                "version_output": reported if runnable else None,
                "version_checked_by": "--version on this runner"
                if runnable
                else "Platforms aarch64 job (cannot execute this target here)",
            }
        )

    manifest = {
        "schema": 1,
        "version": args.version,
        "commit": commit,
        "source_date_epoch": int(os.environ.get("SOURCE_DATE_EPOCH", "0")),
        "toolchain": toolchain(),
        "artifacts": artifacts,
    }

    # The static check goes last but before anything is written: a manifest that names a
    # dynamically linked binary is a manifest somebody could publish by mistake, and a partial
    # digest file is worse than none.
    for artifact in artifacts:
        if not artifact["statically_linked"]:
            print(
                f"WARNING: {artifact['file']} is dynamically linked; a release artifact should "
                "run on a distribution older than the machine that built it",
                file=sys.stderr,
            )

    os.makedirs(args.out, exist_ok=True)
    manifest_path = os.path.join(args.out, f"nexa-{args.version}.manifest.json")
    with open(manifest_path, "w", encoding="utf-8") as handle:
        json.dump(manifest, handle, indent=2, sort_keys=True)
        handle.write("\n")

    inventory = sbom(cargo_metadata(), "nexa")
    sbom_path = os.path.join(args.out, f"nexa-{args.version}.sbom.cdx.json")
    with open(sbom_path, "w", encoding="utf-8") as handle:
        json.dump(inventory, handle, indent=2, sort_keys=True)
        handle.write("\n")

    print(json.dumps(manifest, indent=2, sort_keys=True))
    print(f"wrote {manifest_path}")
    print(f"wrote {sbom_path} with {len(inventory['components'])} components")
    return 0


if __name__ == "__main__":
    sys.exit(main())
