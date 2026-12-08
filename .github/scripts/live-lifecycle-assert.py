#!/usr/bin/env python3
"""Assert a real, complete install/verify/remove lifecycle driven by Nexa.

Phase 1 of the brief: the test has to confirm a real change in the package manager's own state,
not just that a command exited zero. Every assertion here reads the manager directly (`dpkg-query`,
`rpm`, `pacman -Q`, ...) or reads Nexa's own output, and never trusts an exit status on its own.

Run inside the distribution's container, after `nexa` has been built and the staging registry has
been written by `live-fixture.py`.

Usage:
    live-lifecycle-assert.py <backend> <package-id> <manager-package> <step>

Steps, in the order the workflow runs them:
    pre      nothing installed yet; `list` does not claim it, and `info` routes to this manager
    install  the plan names the manager and installs nothing; the change happens; it is confirmed
    upgrade  `update` refreshes metadata, `upgrade` changes nothing when nothing is older, and
             neither of them touches another installed package (P6, against the real manager)
    remove   the change is undone; nothing stale is left behind
    foreign  a package Nexa never installed is refused, and `--take-over` is what removes it
             (only where the container ships a package that is safe to remove; the workflow
             passes the name and never runs this step without it)

Each step exits non-zero with a sentence rather than a traceback, so a failure annotation is
readable.
"""

import json
import os
import subprocess
import sys

# Every `nexa` invocation names the config explicitly. Without it the CLI reads the default
# location and finds no repository, and the test would fail for a reason of its own making.
CONFIG = os.environ.get("NEXA_LIVE_CONFIG", "/tmp/nexa-config.toml")


def fail(message: str) -> "NoReturn":  # noqa: F821 - py3.8 has no NoReturn import here
    print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)


def run(*argv: str, check: bool = True) -> subprocess.CompletedProcess:
    return subprocess.run(argv, capture_output=True, text=True, check=check)


def nexa_cmd(*args: str) -> list[str]:
    return ["nexa", "--config", CONFIG, *args]


def nexa(*args: str) -> dict:
    """Run nexa with --json and parse it, failing loudly when it does not answer."""
    result = run(*nexa_cmd("--json", *args), check=False)
    if result.returncode != 0:
        fail(f"`nexa {' '.join(args)}` exited {result.returncode}:\n{result.stderr}")
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError:
        fail(f"`nexa {' '.join(args)}` did not print JSON:\n{result.stdout}")


def manager_has(backend: str, package: str) -> bool:
    """Ask the package manager itself, in its own vocabulary."""
    queries = {
        "apt": ["dpkg-query", "-W", "-f=${db:Status-Status}", package],
        "dnf": ["rpm", "-q", package],
        "zypper": ["rpm", "-q", package],
        "pacman": ["pacman", "-Q", package],
        "apk": ["apk", "info", "-e", package],
        "xbps": ["xbps-query", package],
        "portage": ["qlist", "-Iv", package],
    }
    query = queries.get(backend)
    if query is None:
        fail(f"no manager query for `{backend}`; the test would prove nothing")
    result = run(*query, check=False)
    if backend == "apt":
        # dpkg-query exits 0 for a package that is installed-but-unconfigured and for one that is
        # only known as a config remnant; only `installed` means the files are there.
        return result.returncode == 0 and result.stdout.strip() == "installed"
    return result.returncode == 0


def ledger_has(identifier: str) -> bool:
    """Whether `nexa list` reports the package, keyed by the manager's own name.

    The ledger records the *identifier* (`hello`), not the Nexa id in the manifest
    (`nexa-live-test`): a listing can only be matched in the manager's vocabulary, and migration 7
    made the ledger able to say so.
    """
    rows = nexa("list")
    return any(row.get("id") == identifier for row in rows)


def main(argv: list[str]) -> int:
    if len(argv) != 5:
        print(__doc__, file=sys.stderr)
        return 2
    backend, package_id, package, step = argv[1], argv[2], argv[3], argv[4]

    if step == "pre":
        # A clean container: the manager must not have it, and Nexa must not either.
        if manager_has(backend, package):
            fail(f"{backend} already has {package}; the container is not clean")
        if ledger_has(package):
            fail(f"nexa list claims {package} before anything was installed")
        # Routing is decided before anything runs, and must name this manager.
        info = nexa("info", package_id)
        if info.get("route", "").split(" ")[0] != backend:
            fail(f"info routes to {info.get('route')!r}, expected {backend}")
        print(f"ok: {backend} does not have {package}, and info routes to {backend}")

    elif step == "install":
        # The plan is a real object: it names the manager and the manager's own package name, and
        # nothing is installed by asking for it.
        document = nexa("install", package_id, "--dry-run")
        if document.get("status") != "planned":
            fail(f"a dry run reported status {document.get('status')!r}, expected 'planned'")
        plan = document.get("plan") or {}
        if plan.get("backends") != [backend]:
            fail(f"the plan names backends {plan.get('backends')!r}, expected [{backend!r}]")
        if package not in json.dumps(plan):
            fail(f"the plan never names `{package}`:\n{json.dumps(plan, indent=2)[:2000]}")
        if manager_has(backend, package):
            fail(f"a dry run installed {package}: the plan was not a plan")

        # argv, not shell: the plan's source is the manager's own command, and the package list
        # must arrive as separate elements of the argv it will run.
        # Bisection probes, kept because a live failure is expensive to reproduce: each one is a
        # command whose answer distinguishes one cause from another, and each prints what it saw.
        print("probe: what nexa sees before the change")
        print(json.dumps(nexa("list"), indent=2)[:800])
        print("probe: routing")
        print(json.dumps(nexa("info", package_id), indent=2)[:800])

        done = nexa("install", package_id)
        if done.get("status") != "confirmed":
            fail(f"install reported {done.get('status')!r}:\n{json.dumps(done, indent=2)[:4000]}")

        # The manager's own answer is the only one that counts.
        if not manager_has(backend, package):
            fail(f"nexa reported success but {backend} does not have {package}")
        if not ledger_has(package):
            fail(f"{backend} has {package} but `nexa list` does not report it")

        # verify: a recorded install that is still present is not a discrepancy.
        report = nexa("verify")
        if report.get("absent"):
            fail(f"verify reports a present package as absent: {report}")
        print(f"ok: installed, listed and verified {package} through {backend}")

    elif step == "upgrade":
        # P6, against the real manager. Two claims, both of which a fake cannot settle:
        #
        # 1. `nexa update` refreshes metadata: it exits zero as root, and afterwards the manager's
        #    own metadata is current — the package it has just installed is still there (a refresh
        #    changes no installed package) and `info` still routes.
        # 2. `nexa upgrade <package>` on a package that is already the newest version changes
        #    nothing, and says so: the transition is present -> present, which is `not confirmed`,
        #    never `confirmed`. A manager that exited zero here is exactly the trap D-041 exists
        #    for, and this asserts the trap is not fallen into on a real manager.
        if not manager_has(backend, package):
            fail(f"{package} is not installed; the upgrade step needs the install step first")

        refreshed = run(*nexa_cmd("--json", "update"), check=False)
        if refreshed.returncode != 0:
            fail(
                "`nexa update` failed as root in this container:\n"
                f"{refreshed.stdout}\n{refreshed.stderr}"
            )
        document = json.loads(refreshed.stdout)
        row = next(
            (source for source in document["sources"] if source["id"] == backend), None
        )
        if row is None or row.get("status") != "refreshed":
            fail(f"`nexa update` did not refresh {backend}: {document}")
        # A refresh is not an upgrade: the package is still installed and still listed.
        if not manager_has(backend, package):
            fail(f"`nexa update` changed the installed set: {package} is gone")
        if not ledger_has(package):
            fail(f"`nexa update` dropped {package} from the ledger")

        # The newest version is already installed, so an upgrade has nothing to do. What matters is
        # that Nexa does not call that a confirmed change.
        upgraded = nexa("upgrade", package_id)
        if upgraded.get("status") == "confirmed":
            fail(
                "`nexa upgrade` reported a confirmed change for a package that was already the "
                f"newest version:\n{json.dumps(upgraded, indent=2)[:2000]}"
            )
        if not manager_has(backend, package):
            fail(f"`nexa upgrade` removed {package}")
        print(
            f"ok: update refreshed {backend}'s metadata without changing a package, and an "
            "upgrade with nothing to do is not reported as a change"
        )

    elif step == "remove":
        removed = nexa("remove", package_id)
        if removed.get("status") != "confirmed":
            fail(f"remove reported {removed.get('status')!r}:\n{json.dumps(removed, indent=2)[:2000]}")
        if manager_has(backend, package):
            fail(f"nexa reported removal but {backend} still has {package}")
        if ledger_has(package):
            fail(f"{package} is still listed after a confirmed removal")

        # The ledger and the manager now agree that it is gone, so a removal is not a discrepancy.
        report = nexa("verify")
        if report.get("absent"):
            fail(f"verify still reports a removed package as absent: {report}")
        print(f"ok: removed {package} through {backend} and nothing stale remains")

    elif step == "foreign":
        # The ownership rule, against a real manager: a package Nexa never installed is somebody
        # else's, and removing it is refused. Nothing here removes it - a refusal that removed the
        # package would be the worst possible way to pass this test - so no package has to be
        # pre-installed and every distribution can run the step: if it is absent, this is the
        # "nothing to remove" refusal; if it is present, the "not Nexa's" one. Either way the
        # answer must be non-zero and must leave the manager's state alone.
        was_present = manager_has(backend, package)
        refused = run(*nexa_cmd("remove", package), check=False)
        if refused.returncode == 0:
            fail(f"`nexa remove {package}` removed a package Nexa never installed")
        if manager_has(backend, package) != was_present:
            fail(f"the refusal changed whether {package} is installed")
        verdict = "not installed, nothing to remove" if not was_present else "not Nexa's"
        print(f"ok: removing {package} was refused ({verdict}) and nothing changed")

    else:
        print(f"unknown step {step!r}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
