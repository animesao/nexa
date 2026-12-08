-- An outcome the backend did not confirm is not a success, and it is not a failure either.
--
-- A distribution manager exits zero and prints a paragraph. When the package it was asked about
-- still does not appear in its own listing afterwards, Nexa has no evidence that anything was
-- installed — and calling that "succeeded" would be the exact claim the brief forbids, while
-- calling it "failed" would be a different lie (the manager may well have installed it under a
-- name Nexa did not guess). The honest value is `ambiguous`, and it exists in both tables:
-- an operation that ended without a confirmed outcome, and the item it was about.
--
-- SQLite cannot widen a CHECK constraint in place, so both tables are rebuilt. Foreign keys are
-- disabled around the migration transaction by `apply_migrations`, so dropping `operation_items`
-- before `operations` cannot cascade away the rows being copied, and the ids are copied verbatim.

CREATE TABLE operations_v3 (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT NOT NULL CHECK (kind IN (
                        'install', 'remove', 'upgrade', 'rollback', 'sync',
                        'verify', 'clean', 'repo-add', 'repo-remove', 'build', 'publish')),
    scope           TEXT NOT NULL CHECK (scope IN ('user', 'system')),
    status          TEXT NOT NULL CHECK (status IN (
                        'running', 'succeeded', 'failed', 'cancelled', 'recovered', 'ambiguous')),
    started_at      TEXT NOT NULL,
    finished_at     TEXT,
    profile         TEXT,
    generation_before INTEGER,
    generation_after  INTEGER,
    plan_json       TEXT NOT NULL,
    error           TEXT,
    dry_run         INTEGER NOT NULL DEFAULT 0 CHECK (dry_run IN (0, 1))
);

INSERT INTO operations_v3
    (id, kind, scope, status, started_at, finished_at, profile,
     generation_before, generation_after, plan_json, error, dry_run)
SELECT
    id, kind, scope, status, started_at, finished_at, profile,
    generation_before, generation_after, plan_json, error, dry_run
FROM operations;

DROP TABLE operations;
ALTER TABLE operations_v3 RENAME TO operations;

CREATE INDEX operations_started ON operations (started_at DESC);
CREATE INDEX operations_status ON operations (status);
CREATE INDEX operations_kind ON operations (kind);

CREATE TABLE operation_items_v3 (
    operation_id    INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    package_id      TEXT NOT NULL,
    version         TEXT,
    store_path      TEXT,
    action          TEXT NOT NULL CHECK (action IN ('install', 'remove', 'upgrade', 'keep')),
    status          TEXT NOT NULL CHECK (status IN (
                        'pending', 'installed', 'upgraded', 'kept', 'removed',
                        'planned', 'failed', 'ambiguous')),
    detail          TEXT,
    backend         TEXT,
    source          TEXT,
    PRIMARY KEY (operation_id, position)
);

INSERT INTO operation_items_v3
    (operation_id, position, package_id, version, store_path, action, status, detail,
     backend, source)
SELECT
    operation_id, position, package_id, version, store_path, action, status, detail,
    backend, source
FROM operation_items;

DROP TABLE operation_items;
ALTER TABLE operation_items_v3 RENAME TO operation_items;

CREATE INDEX operation_items_status ON operation_items (status);
CREATE INDEX operation_items_backend ON operation_items (backend, package_id);
