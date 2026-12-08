-- Record publication as an operation.
--
-- `nexa publish` writes into a repository and re-signs its metadata, which is exactly the kind of
-- change `nexa history` exists to explain. Migration 1 constrained `operations.kind` to the
-- profile vocabulary; SQLite cannot widen a CHECK constraint in place, so the table is rebuilt
-- with `publish` added and every existing row preserved.
--
-- The rebuild runs inside the transaction `apply_migrations` opens around every migration, so
-- this file must not open its own. Foreign keys are disabled before that transaction starts (see
-- `apply_migrations`): `operation_items` and `generations` reference `operations(id)`, and
-- dropping the table while enforcement is on would cascade-delete the rows being kept. The ids
-- are copied verbatim, so no reference dangles.

CREATE TABLE operations_v2 (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    kind            TEXT NOT NULL CHECK (kind IN (
                        'install', 'remove', 'upgrade', 'rollback', 'sync',
                        'verify', 'clean', 'repo-add', 'repo-remove', 'build', 'publish')),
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

INSERT INTO operations_v2
    (id, kind, scope, status, started_at, finished_at, profile,
     generation_before, generation_after, plan_json, error, dry_run)
SELECT
    id, kind, scope, status, started_at, finished_at, profile,
    generation_before, generation_after, plan_json, error, dry_run
FROM operations;

DROP TABLE operations;
ALTER TABLE operations_v2 RENAME TO operations;

CREATE INDEX operations_started ON operations (started_at DESC);
CREATE INDEX operations_status ON operations (status);
CREATE INDEX operations_kind ON operations (kind);
