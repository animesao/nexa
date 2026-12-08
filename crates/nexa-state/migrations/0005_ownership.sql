-- Who owns a package: Nexa, somebody else, or nobody any more.
--
-- `nexa remove` must never take away a package the user installed with `apt install` before Nexa
-- existed, and must be able to tell that apart from one Nexa put there. That question cannot be
-- answered from the package manager: the manager has no idea who asked. So the ledger records,
-- per touched item, which backend did it and in whose vocabulary, and `nexa remove` classifies a
-- package by looking for a *successful* operation that installed it through that backend.
--
-- The columns are nullable so every existing row keeps its meaning: an item written before this
-- migration was recorded by a Nexa that only knew Nix, and `backend` is filled in for it rather
-- than guessed. `nexa state` reports the migration, and `nexa history` prints the backend when it
-- is known and omits it when it is not.

ALTER TABLE operation_items ADD COLUMN backend TEXT;
ALTER TABLE operation_items ADD COLUMN source TEXT;

-- The classification query is "find a successful install of this identifier through this backend",
-- so the index matches it: backend first, because that is the equality that narrows the most.
CREATE INDEX operation_items_backend ON operation_items (backend, package_id);

-- Items written before this migration belong to the Nix backend: it was the only one that could
-- write one. Doing this in the migration rather than in code means a query cannot forget it.
UPDATE operation_items SET backend = 'nix' WHERE backend IS NULL;
UPDATE operation_items SET source = 'nexa' WHERE source IS NULL;
