# Security

The properties this milestone had to preserve, the ones it had to add, and the ones it explicitly
does **not** claim.

The existing model — TUF metadata, ed25519 signatures, a trust policy that refuses unfree and
restricted licences, store-path-safe archive inspection — is unchanged. See
`../security/threat-model.md` and `../architecture/security-model.md`. This file covers what
cross-distribution support adds to the threat surface.

## Two new things can go wrong

1. **Nexa now runs other people's binaries.** `apt-get`, `dnf`, `pacman` and friends are programs on
   the user's machine with their own privileges. The risk is not that they are untrustworthy; it is
   that *how Nexa invokes them* becomes an attack surface, and that *what Nexa tells the user* about
   them can be wrong.
2. **Nexa now reads manifests that describe someone else's package manager.** A variant saying
   "on Debian this is `firefox-esr`, backend apt" is a claim from a remote publisher. Trusting it
   blindly would let a repository redirect an install to a name it controls.

## Rule 1: no shell, ever

Every command is `Vec<String>` from the manifest-independent layer to `Command::spawn`. There is no
`sh -c` in `nexa-backend-native` or `nexa-backend-apps`, and a test in `manager.rs` fails if any
program name contains a space or a pipe, or any argument contains `|`, `&` or `;`.

This is the defence against the classic injection: a package name from a manifest or a command line
that contains `; rm -rf ~`. Because the name is passed as exactly one argv element, it is either a
package that exists or a package that does not; it is never a command.

A second test asserts that a `native` variant's `package` field may not look like a flag (`-y`) or a
path (`../x`): a package manager that treats a leading dash as an option would otherwise turn a
package name into an option.

## Rule 2: Nexa never removes or bypasses a lock

`Engine::lock_holder` checks the manager's documented lock files and `ensure_unlocked` refuses with
`Busy`, naming the file. There is no code path that deletes a lock, waits on it by spinning, or
passes a "force" flag. A test creates a lock, asserts `Busy`, and asserts the lock still exists.

This matters beyond politeness: deleting `/var/lib/dpkg/lock-frontend` while dpkg is running is how
a package database gets corrupted, and a corrupted dpkg database can leave a machine unbootable.

## Rule 3: nothing changes without an explicit, separate confirmation

`SystemRequest` carries `Confirmation`, and every adapter checks it. `PlanOnly` maps to the
manager's own dry-run flag; where the manager has none, the operation is refused rather than
approximated. A test asserts that a plan invokes no program at all for Flatpak.

Privilege is checked *before* running: a changing operation in an unprivileged process is
`PermissionDenied`, naming the command to run instead. Nexa never escalates on its own: it reports
that `sudo` or `doas` exists and leaves the decision, and the password prompt, to the user's shell.

## Rule 4: no repository is configured on the user's behalf

Flatpak installs from a remote the user already has. With no remote, the answer is `Unsupported`
with a message that says Nexa "will not add Flathub", and a test asserts both the error kind and
that no `remote-add` argv was ever constructed. The same principle covers apt/dnf/pacman sources:
`RepositoryManagement` is a capability Nexa can *report*, but no command in this milestone adds,
enables or refreshes a source.

## Rule 5: a journal records facts, not conclusions

`nexa-backend-native/src/journal.rs` writes what a change is about to run, and removes the note when
the manager exits. The security-relevant properties:

- the note is written **before** the manager starts, so a killed process leaves evidence;
- the entry records the program, the argv, the packages and a timestamp — never "installed";
- the file is written through a sibling temporary file and a rename, so a power cut cannot leave a
  half-written entry that is reported as corrupt forever;
- `nexa backend forget <id>` refuses an id that is not a plain `<id>.json` name, so the argument
  cannot become a path traversal, and it refuses an id that is not currently journalled, so a typo
  cannot delete something.
- the journal directory is `<state dir>/journal`, created with the user's own permissions.

Writing the journal can never fail a change: if the directory is unwritable, the change proceeds
without a note. That is a deliberate trade — refusing to install a package the user asked for
because a bookkeeping file could not be written would be worse than losing the note, and the note
is only an aid to diagnosis. It is documented, and tested.

## Rule 6: distrust native references from remote manifests

This is the rule the brief states most directly, and the code enforces it in two places:

1. **A `native` variant must name its backend**, and the backend must be one of the seven known
   ones. A manifest cannot say `backend = "firefox-updater"` and have Nexa look for it on `PATH`.
2. **The name is used as given, in that manager's vocabulary**, and never resolved through a second
   indirection. Nexa does not follow a "see also" or a URL from a native variant.

What remains a publisher's claim, stated honestly: a manifest that says "install `firefox-esr` from
apt" is trusting Debian's repository to serve what `firefox-esr` means. That trust is the same one
the user gives apt when they type the command themselves. Nexa does not add a verification step on
top, and does not pretend to.

## Rule 7: artifact integrity is unchanged and still mandatory

AppImage variants must carry an SRI digest and an HTTPS URL; a variant without either is refused at
validation time, not at download time. The download path reuses the existing `nexa-network` limits
and `nexa-security` hashing; the TUF model for Nexa's own artifacts is untouched.

## What Nexa claims control over — and what it does not

The brief is explicit that Nexa must never claim control it lacks. The code makes the distinction
visible rather than blurring it:

| Thing | Who controls it | What Nexa claims |
| --- | --- | --- |
| A package installed by apt/dnf/pacman/… | the distribution's manager | "installed by `<manager>`"; Nexa records that it asked, and reads the result back |
| A package Nexa built and published | Nexa + the repository's signatures | full: build record, store path, verification |
| A Nix profile generation | Nix | Nexa's generation bookkeeping is about its own profile, not NixOS's system generations |
| A Flatpak/Snap/AppImage | Flatpak, snapd, the app's own updater | Nexa can list, install from a configured source, and verify a digest; it does not override the app's own update channel |
| An interrupted change | unknown | that it was **started**; the outcome is for `nexa verify` to establish |

`nexa backend info` states capabilities as a *claim about this machine*, and a capability absent is
absent from the JSON rather than present with a caveat. `rollback` is claimed only by `nix`; a test
asserts that exact list, because it is the honest one — dnf and zypper have an undo, but nothing in
Nexa can ask them for it (D-043).

## Unverified areas, stated as such

- **Flatpak and Snap are tested against fakes**, not against a live Flatpak installation or a running
  snapd. Their argv is asserted; their real-world behaviour is not.
- **The container matrix never installs a package.** It runs read-only commands inside eight real
  distributions, which validates detection and discovery on real machines but says nothing about
  whether `dnf install -y` succeeds there.
- **No job runs as root** other than the containers' own default user, so the privileged paths are
  unit-tested (`ensure_privileged`) rather than exercised end to end.
