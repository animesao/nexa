#!/usr/bin/env python3
"""
Generate channel index.json from all package.toml files in a Nexa package repository.

This script turns a directory of packages into a queryable "package database":

    packages/
      alice/
        my-app/
          package.toml
          flake.nix
      bob/
        web-server/
          package.toml
          flake.nix

becomes:

    stable/
      index.json          # signed index of all packages in 'stable' channel
    testing/
      index.json          # signed index of all packages in 'testing' channel

Run this script after every merged PR to keep the index up to date.

Usage:
    python3 scripts/generate-index.py --repo-root . --channel stable
    python3 scripts/generate-index.py --repo-root . --channel testing
"""

import hashlib
import json
import os
import sys
import tomllib  # Python 3.11+
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def sha256_file(path: Path) -> str:
    """Return 'sha256:...' digest of a file."""
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return "sha256:" + h.hexdigest()


def load_manifest(path: Path) -> dict[str, Any]:
    """Parse package.toml."""
    with path.open("rb") as f:
        return tomllib.load(f)


def canonical_json(obj: Any) -> str:
    """Deterministic JSON for signing."""
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def build_index(repo_root: Path, channel: str) -> dict[str, Any]:
    """Scan packages/<vendor>/<package>/package.toml and build index.json entries."""
    packages_dir = repo_root / "packages"
    if not packages_dir.is_dir():
        print(f"warning: {packages_dir} does not exist, empty index")
        packages_dir.mkdir(parents=True, exist_ok=True)

    now = datetime.now(tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    entries: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()

    # Walk packages/<vendor>/<package>/package.toml
    for manifest_path in sorted(packages_dir.glob("*/**/package.toml")):
        # Only accept packages/<vendor>/<package>/package.toml (depth 3)
        rel = manifest_path.relative_to(packages_dir)
        parts = rel.parts
        if len(parts) != 3 or parts[2] != "package.toml":
            print(f"skip: {manifest_path} (expected packages/<vendor>/<package>/package.toml)")
            continue

        vendor, package_name = parts[0], parts[1]

        try:
            manifest = load_manifest(manifest_path)
        except Exception as exc:
            print(f"error: cannot parse {manifest_path}: {exc}", file=sys.stderr)
            continue

        pkg = manifest.get("package", {})
        compat = manifest.get("compatibility", {})
        repository = manifest.get("repository", {})
        metadata = manifest.get("metadata", {})
        build = manifest.get("build", {})

        pkg_id = pkg.get("id")
        version = pkg.get("version")
        systems = compat.get("systems", [])
        pkg_channel = repository.get("channel", "stable")

        # Only include packages for the requested channel
        if pkg_channel != channel:
            continue

        if not pkg_id or not version:
            print(f"skip: {manifest_path} (missing package.id or package.version)")
            continue

        # Dedup: same (id, version) only once
        key = (pkg_id, version)
        if key in seen:
            print(f"warning: duplicate {pkg_id} {version} in {manifest_path}, skipping")
            continue
        seen.add(key)

        manifest_digest = sha256_file(manifest_path)

        entry: dict[str, Any] = {
            "id": pkg_id,
            "version": version,
            "systems": systems,
            "manifest_sha256": manifest_digest,
            "manifest_path": f"{channel}/{vendor}/{package_name}/{version}/package.toml",
            "summary": pkg.get("description", ""),
            "maintainer": metadata.get("maintainer", ""),
            "categories": metadata.get("categories", []),
            "keywords": metadata.get("keywords", []),
            "license": pkg.get("license", ""),
            "homepage": pkg.get("homepage", ""),
            "source_url": pkg.get("source_url", ""),
            "published_at": now,
            "backend": build.get("backend", "nix"),
            "flake": build.get("flake", ""),
            "attribute": build.get("attribute", ""),
            # artefact fields are optional; filled when a .nar is published
            "artefact_path": None,
            "artefact_sha256": None,
            "artefact_size": None,
            "extra": {},
        }

        entries.append(entry)

    # Sort by id then version for deterministic output
    entries.sort(key=lambda e: (e["id"], e["version"]))

    index = {
        "format": 1,
        "repository": "nexa-linux",
        "channel": channel,
        "generated_at": now,
        "packages": entries,
        # signature is added by the signing step (targets key)
        "signature": {"keyid": "", "signature": ""},
    }
    return index


def main() -> int:
    import argparse

    parser = argparse.ArgumentParser(description="Generate Nexa channel index.json")
    parser.add_argument("--repo-root", required=True, help="Path to repository root")
    parser.add_argument(
        "--channel",
        required=True,
        choices=["stable", "testing", "edge"],
        help="Channel to generate index for",
    )
    parser.add_argument(
        "--output",
        help="Output path (default: <channel>/index.json)",
    )
    args = parser.parse_args()

    repo_root = Path(args.repo_root).resolve()
    index = build_index(repo_root, args.channel)

    output = Path(args.output) if args.output else repo_root / args.channel / "index.json"
    output.parent.mkdir(parents=True, exist_ok=True)

    with output.open("w", encoding="utf-8") as f:
        json.dump(index, f, indent=2, ensure_ascii=False)
        f.write("\n")

    print(f"Wrote {output} with {len(index['packages'])} packages for channel '{args.channel}'")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
