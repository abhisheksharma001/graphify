-- `cost_vapi` becomes `cost_platform` (S-105).
--
-- The column has always meant "the platform's own fee" — what the voice platform charges
-- on top of the model, the voice and the transcriber it resells. It was named after the
-- first platform there was, and a provider's name in a column is a provider's name in
-- `queries.rs`, in the API and in a chart legend (D-13). The values do not change: this
-- is the same column under the name of what it holds.
ALTER TABLE calls RENAME COLUMN cost_vapi TO cost_platform;
