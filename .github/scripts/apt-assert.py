#!/usr/bin/env python3
"""Assert what `nexa backend info apt` claims, against the real apt on this runner."""

import json
import sys

info = json.load(open("/tmp/apt.json", encoding="utf-8"))
names = {capability["name"] for capability in info["capabilities"]}

assert "package_install" in names, names
assert "package_remove" in names, names
# apt has no transaction history Nexa can drive an undo through, so claiming rollback would be a lie.
assert "rollback" not in names, "apt must not claim rollback"
assert info["status"] == "supported", info
assert info["available"] is True, info
print(f"ok: apt {info['version']} reports {len(names)} capabilities and no rollback")
sys.exit(0)
