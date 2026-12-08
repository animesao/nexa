#!/usr/bin/env python3
"""Build a staging registry for the live-backend lifecycle test.

The test this belongs to must exercise Nexa's routing and execution against a *real* package
manager without pointing at a real repository: Phase 1 of the brief forbids using production Nexa
repositories outside an explicitly allowed staging environment, and a published package named
`hello` would let the test pass without Nexa having decided anything.

So this script writes a one-package repository into a temporary directory and fills in the
platform-specific half from arguments: which backend the variant names, and which package the
manager actually carries.

Usage:
    live-fixture.py <registry-dir> <backend> <package> [<package-id>]

The package id defaults to `nexa-live-test`. Nothing here touches the network.
"""

import hashlib
import json
import sys
from datetime import datetime, timezone
from pathlib import Path

REPOSITORY_ID = "nexa-live-staging"

MANIFEST = """\
schema = 2

[package]
id = "{package_id}"
name = "Nexa live fixture"
version = "1.0.0"
description = "A staging package whose only variant is one the manager carries."
license = "MIT"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]

[repository]
channel = "stable"

[[variants]]
name = "native"
priority = 100

[variants.source]
kind = "native"
package = "{package}"
backend = "{backend}"

[metadata]
maintainer = "Nexa CI"
categories = ["system"]
"""


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4):
        print(__doc__, file=sys.stderr)
        return 2
    root = Path(argv[1])
    backend = argv[2]
    package = argv[3]
    # argv[0] is the script, so three arguments plus the name means five entries.
    package_id = argv[4] if len(argv) == 5 else "nexa-live-test"

    manifest = MANIFEST.format(backend=backend, package=package, package_id=package_id)
    relative = f"stable/{package_id}/1.0.0/package.toml"
    write(root / relative, manifest)

    digest = "sha256:" + hashlib.sha256(manifest.encode("utf-8")).hexdigest()
    now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")

    descriptor = {
        "format": 1,
        "id": REPOSITORY_ID,
        "name": "Nexa live staging",
        "kind": "local",
        "base_url": "file://" + str(root),
        "channels": ["stable"],
        "trusted_keyids": [],
        "generated_at": now,
    }
    write(root / "repository.json", json.dumps(descriptor, indent=2))

    index = {
        "format": 1,
        "repository": REPOSITORY_ID,
        "channel": "stable",
        "generated_at": now,
        "packages": [
            {
                "id": package_id,
                "version": "1.0.0",
                "systems": ["x86_64-linux", "aarch64-linux"],
                "manifest_sha256": digest,
                "manifest_path": relative,
                "summary": "Nexa live fixture",
                "published_at": now,
            }
        ],
    }
    write(root / "stable" / "index.json", json.dumps(index, indent=2))
    print(f"staging registry at {root}: {package_id} -> {backend}:{package}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
