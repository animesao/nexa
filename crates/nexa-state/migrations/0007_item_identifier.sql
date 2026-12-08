-- The name the *manager* uses, which is not the name the user typed.
--
-- Migration 5 added `operation_items.backend`, so the ledger could say who performed a change.
-- It was not enough to ask "is it still there": `nexa install nexa-live-test` records the item as
-- `nexa-live-test`, the package is `hello` to apt, and every comparison against a manager's listing
-- then reported a successfully installed package as missing. The live apt job found it in `verify`.
--
-- `backend` answers "who", this answers "under what name", and a listing can only be matched
-- against the second. Nullable for the same reason as its neighbour: rows written before this
-- column existed fall back to `package_id`, which is right for every backend that uses one name
-- for both and a known limitation for the ones that do not.

ALTER TABLE operation_items ADD COLUMN identifier TEXT;
