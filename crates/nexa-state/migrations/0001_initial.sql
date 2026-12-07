-- Initial Nexa state schema.
-- History is append-only; nothing here is authoritative about the Nix store.

CREATE TABLE repositories (
    id              TEXT PRIMARY KEY,
    url             TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('official', 'community', 'local')),
    channels        TEXT NOT NULL,              -- JSON array
    trusted_keyids  TEXT NOT NULL DEFAULT '[]', -- JSON array
    enabled         INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    added_at        TEXT NOT NULL,
    last_synced_at  TEXT
);

CREATE TABLE package_cache (
    repository      TEXT NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    package_id      TEXT NOT NULL,
    version         TEXT NOT NULL,
    channel         TEXT NOT NULL,
    systems         TEXT NOT NULL,              -- JSON array
    summary         TEXT,
    manifest_sha256 TEXT NOT NULL,
    manifest_path   TEXT NOT NULL,
    refreshed_at    TEXT NOT NULL,
    PRIMARY KEY (repository, package_id, version, channel)
);

CREATE INDEX package_cache_search ON package_cache (package_id);
CREATE INDEX package_cache_channel ON package_cache (channel);

CREATE TABLE operations (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT NOT NULL CHECK (kind IN (
                        'install', 'remove', 'upgrade', 'rollback', 'sync',
                        'verify', 'clean', 'repo-add', 'repo-remove', 'build')),
    scope           TEXT NOT NULL CHECK (scope IN ('user', 'system')),
    status          TEXT NOT NULL CHECK (status IN (
                        'running', 'succeeded', 'failed', 'cancelled', 'recovered')),
    started_at      TEXT NOT NULL,
    finished_at     TEXT,
    profile         TEXT,
    generation_before INTEGER,
    generation_after  INTEGER,
    plan_json       TEXT NOT NULL,
    error           TEXT,
    dry_run         INTEGER NOT NULL DEFAULT 0 CHECK (dry_run IN (0, 1))
);

CREATE INDEX operations_started ON operations (started_at DESC);
CREATE INDEX operations_status ON operations (status);

CREATE TABLE operation_items (
    operation_id    INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    package_id      TEXT NOT NULL,
    version         TEXT,
    store_path      TEXT,
    action          TEXT NOT NULL CHECK (action IN ('install', 'remove', 'upgrade', 'keep')),
    status          TEXT NOT NULL CHECK (status IN (
                        'planned', 'built', 'verified', 'applied', 'failed', 'skipped')),
    detail          TEXT,
    PRIMARY KEY (operation_id, position)
);

CREATE TABLE profiles (
    path            TEXT PRIMARY KEY,
    scope           TEXT NOT NULL CHECK (scope IN ('user', 'system')),
    current_generation INTEGER,
    last_synced_at  TEXT
);

CREATE TABLE generations (
    profile         TEXT NOT NULL REFERENCES profiles(path) ON DELETE CASCADE,
    number          INTEGER NOT NULL,
    created_at      TEXT,
    store_path      TEXT,
    operation_id    INTEGER REFERENCES operations(id) ON DELETE SET NULL,
    PRIMARY KEY (profile, number)
);

CREATE TABLE trusted_metadata (
    repository      TEXT NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    role            TEXT NOT NULL,
    version         INTEGER NOT NULL,
    bytes           BLOB NOT NULL,
    fetched_at      TEXT NOT NULL,
    expires_at      TEXT,
    PRIMARY KEY (repository, role)
);

CREATE TABLE diagnostics (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    recorded_at     TEXT NOT NULL,
    level           TEXT NOT NULL,
    code            TEXT NOT NULL,
    message         TEXT NOT NULL,
    context         TEXT
);

CREATE INDEX diagnostics_recorded ON diagnostics (recorded_at DESC);
