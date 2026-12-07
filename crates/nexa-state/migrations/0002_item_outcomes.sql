-- Item-level outcomes as the transaction engine reports them.
--
-- Migration 1 constrained `operation_items.status` to a build-pipeline vocabulary
-- (planned/built/verified/applied). The engine records the *user-visible* outcome of each
-- item instead (installed, upgraded, kept, removed, failed, ...), which is what `nexa history`
-- and `nexa doctor` show. SQLite cannot alter a CHECK constraint in place, so the table is
-- rebuilt with the wider vocabulary; every existing row maps onto a new status.

CREATE TABLE operation_items_v2 (
    operation_id    INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    package_id      TEXT NOT NULL,
    version         TEXT,
    store_path      TEXT,
    action          TEXT NOT NULL CHECK (action IN ('install', 'remove', 'upgrade', 'keep')),
    status          TEXT NOT NULL CHECK (status IN (
                        'pending', 'installed', 'upgraded', 'kept', 'removed',
                        'planned', 'failed')),
    detail          TEXT,
    PRIMARY KEY (operation_id, position)
);

INSERT INTO operation_items_v2
    (operation_id, position, package_id, version, store_path, action, status, detail)
SELECT
    operation_id,
    position,
    package_id,
    version,
    store_path,
    action,
    CASE status
        WHEN 'applied'   THEN 'installed'
        WHEN 'built'     THEN 'installed'
        WHEN 'verified'  THEN 'installed'
        WHEN 'planned'   THEN 'pending'
        WHEN 'skipped'   THEN 'kept'
        ELSE status
    END,
    detail
FROM operation_items;

DROP TABLE operation_items;
ALTER TABLE operation_items_v2 RENAME TO operation_items;

CREATE INDEX operation_items_status ON operation_items (status);
