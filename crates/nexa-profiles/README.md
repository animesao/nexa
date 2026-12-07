# nexa-profiles

Where Nexa keeps its profiles, and how it keeps that knowledge honest.

- `layout` — XDG paths for user profiles (`$XDG_STATE_HOME/nexa/profiles/<name>`), the
  managed system location (`/nix/var/nix/profiles/nexa/system`), the config file and the
  cache directory. User and system paths are computed by different functions so a user
  operation can never accidentally target a system profile.
- `manager` — creates and inspects profiles, records generations in the state store, and
  **reconciles** the database with the backend (`reconcile`). The database is a convenience
  cache; when the two disagree the backend wins and the database is corrected, never the
  other way round.
- `drift` — reports installed packages the state store never recorded (manual `nix profile`
  use, restored backups) so `nexa doctor` can surface it.

Nothing here needs root. System profiles are only *described*; changing them belongs to the
NixOS integration, which requires explicit confirmation.
