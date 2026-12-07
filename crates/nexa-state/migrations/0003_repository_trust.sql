-- Repository trust state, as produced by `nexa sync`.
--
-- Everything here is *cached belief*, not authority: the root of trust is `trusted_root`, a
-- complete root metadata document accepted once (pinned by fingerprint, or on first use when the
-- user asked for it). The remaining columns let the next sync refuse a rollback, let an offline
-- command report how old its metadata is, and let the user see which root keys are pinned.

ALTER TABLE repositories ADD COLUMN trusted_root        BLOB;
ALTER TABLE repositories ADD COLUMN versions            TEXT;
ALTER TABLE repositories ADD COLUMN metadata_fetched_at TEXT;
ALTER TABLE repositories ADD COLUMN root_fingerprints   TEXT NOT NULL DEFAULT '[]';
ALTER TABLE repositories ADD COLUMN trust_on_first_use  INTEGER NOT NULL DEFAULT 0
    CHECK (trust_on_first_use IN (0, 1));
