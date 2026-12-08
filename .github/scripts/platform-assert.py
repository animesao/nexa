#!/usr/bin/env python3
"""Assert that a distribution's container reported the backend it should have.

Run inside the container after `nexa platform --json`, `nexa backend list --json` and
`nexa backend info <backend> --json` have written their output. Every assertion is about what
`nexa` actually printed, so a regression in detection, discovery or the capability table fails
here rather than in a human reading a log.

Usage: platform-assert.py <distro> <backend>
"""

import json
import sys

MINIMUM_CAPABILITIES = {"package_install", "package_remove", "package_search"}


def load(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: platform-assert.py <distro> <backend>", file=sys.stderr)
        return 2
    distro, backend = sys.argv[1], sys.argv[2]

    platform = load("/tmp/platform.json")["platform"]
    assert platform["managers"], "no backend was reported at all"
    assert platform["architecture"]["machine"], "architecture was not detected"
    assert platform["has_os_release"] is True, f"{distro} should have /etc/os-release"

    backends = load("/tmp/backends.json")
    assert len(backends) == 11, f"expected every backend once, got {len(backends)}"
    row = next(item for item in backends if item["backend"] == backend)
    assert row["available"] is True, f"{backend} is not available: {row}"
    assert row["version"], f"{backend} did not report a version: {row}"

    info = load("/tmp/info.json")
    assert info["backend"] == backend, info
    names = {capability["name"] for capability in info["capabilities"]}
    missing = MINIMUM_CAPABILITIES - names
    assert not missing, f"{backend} claims to be usable but lacks {sorted(missing)}"
    # No distribution manager claims rollback: dnf and zypper have an undo of their own, but
    # `SystemBackend` has no way to ask for one, so the capability is withheld everywhere (D-043).
    assert "rollback" not in names, f"{backend} must not claim rollback"

    print(f"ok: {distro} reports {backend} {row['version']} with {len(names)} capabilities")
    return 0


if __name__ == "__main__":
    sys.exit(main())
