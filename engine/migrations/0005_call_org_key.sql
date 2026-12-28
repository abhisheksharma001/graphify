-- A call id belongs to its org (S-104).
--
-- `calls.id` was the primary key on its own, and `upsert_call` is `INSERT OR REPLACE`: two
-- orgs holding the same id would have silently moved the row from one to the other. A
-- provider that hands out UUIDs never showed it; an imported file's ids are whatever the
-- file says. The key becomes `(org_id, id)`, and the three tables keyed to a call carry the
-- org too, so every join and every purge can name the call it means and not merely an id
-- that some call somewhere has.
--
-- SQLite cannot change a primary key in place, so `calls` is rebuilt: same columns, same
-- order, same values. The copy cannot refuse a row — no column gains a NOT NULL, and an
-- id that was unique alone is unique with an org beside it — and it is still counted,
-- because "cannot" is a claim about this file and the count is a fact about the database
-- it ran against. A copy that came up short fails the CHECK below, which fails the
-- migration, which rolls back to the schema it started from with every row where it was.

CREATE TEMP TABLE migration_0005 (calls_before INTEGER);
INSERT INTO migration_0005 SELECT count(*) FROM calls;

CREATE TABLE calls_rekeyed (
  id                       TEXT,
  org_id                   INTEGER,
  assistant_id             TEXT,
  assistant_version        TEXT,
  phone_number_id          TEXT,
  call_type                TEXT,
  status                   TEXT,
  created_at               TEXT,
  started_at               TEXT,
  ended_at                 TEXT,
  duration_s               REAL,
  ended_reason             TEXT,
  ended_group              TEXT,
  cost                     REAL,
  cost_stt                 REAL,
  cost_llm                 REAL,
  cost_tts                 REAL,
  cost_vapi                REAL,
  cost_transport           REAL,
  cost_analysis            REAL,
  llm_prompt_tokens        INTEGER,
  llm_completion_tokens    INTEGER,
  llm_cached_tokens        INTEGER,
  tts_characters           INTEGER,
  transferred              INTEGER,
  transfer_destination     TEXT,
  tool_calls               INTEGER,
  tool_failures            INTEGER,
  turns                    INTEGER,
  lat_turn_avg_ms          REAL,
  lat_turn_p50_ms          REAL,
  lat_turn_p95_ms          REAL,
  lat_model_avg_ms         REAL,
  lat_voice_avg_ms         REAL,
  lat_transcriber_avg_ms   REAL,
  lat_endpointing_avg_ms   REAL,
  turn_latencies           JSON,
  success_eval             TEXT,
  summary                  TEXT,
  structured               JSON,
  transcript               TEXT,
  recording_url            TEXT,
  slim                     JSON,
  synced_at                TEXT,
  PRIMARY KEY (org_id, id)
);

INSERT INTO calls_rekeyed (
  id, org_id, assistant_id, assistant_version, phone_number_id, call_type,
  status, created_at, started_at, ended_at, duration_s, ended_reason,
  ended_group, cost, cost_stt, cost_llm, cost_tts, cost_vapi,
  cost_transport, cost_analysis, llm_prompt_tokens, llm_completion_tokens, llm_cached_tokens, tts_characters,
  transferred, transfer_destination, tool_calls, tool_failures, turns, lat_turn_avg_ms,
  lat_turn_p50_ms, lat_turn_p95_ms, lat_model_avg_ms, lat_voice_avg_ms, lat_transcriber_avg_ms, lat_endpointing_avg_ms,
  turn_latencies, success_eval, summary, structured, transcript, recording_url,
  slim, synced_at
)
SELECT
  id, org_id, assistant_id, assistant_version, phone_number_id, call_type,
  status, created_at, started_at, ended_at, duration_s, ended_reason,
  ended_group, cost, cost_stt, cost_llm, cost_tts, cost_vapi,
  cost_transport, cost_analysis, llm_prompt_tokens, llm_completion_tokens, llm_cached_tokens, tts_characters,
  transferred, transfer_destination, tool_calls, tool_failures, turns, lat_turn_avg_ms,
  lat_turn_p50_ms, lat_turn_p95_ms, lat_model_avg_ms, lat_voice_avg_ms, lat_transcriber_avg_ms, lat_endpointing_avg_ms,
  turn_latencies, success_eval, summary, structured, transcript, recording_url,
  slim, synced_at
FROM calls;

DROP TABLE calls;
ALTER TABLE calls_rekeyed RENAME TO calls;

CREATE INDEX idx_calls_org_created ON calls (org_id, created_at);
CREATE INDEX idx_calls_assistant   ON calls (assistant_id);
CREATE INDEX idx_calls_ended_group ON calls (ended_group);

CREATE TEMP TABLE migration_0005_check (
  same INTEGER CHECK (same = 1)   -- a failure here means the copy lost or gained a call
);
INSERT INTO migration_0005_check
SELECT (SELECT count(*) FROM calls) = (SELECT calls_before FROM migration_0005);

DROP TABLE migration_0005_check;
DROP TABLE migration_0005;

-- The children. Added in place, so no child row is copied and none can be lost.
--
-- A tool call's org is its call's: ids were unique until this migration, so the lookup
-- has exactly one answer or none. A label or a match belongs to a pattern, and a pattern
-- has always had an org, so that is where theirs comes from — the call is only asked when
-- the pattern row is gone. A child whose call and pattern are both gone keeps a NULL org:
-- it was an orphan before this ran and the next purge takes it, as it always would have.
ALTER TABLE tool_calls ADD COLUMN org_id INTEGER;
UPDATE tool_calls
   SET org_id = (SELECT c.org_id FROM calls c WHERE c.id = tool_calls.call_id);

ALTER TABLE pattern_labels ADD COLUMN org_id INTEGER;
UPDATE pattern_labels
   SET org_id = coalesce(
         (SELECT p.org_id FROM patterns p WHERE p.id = pattern_labels.pattern_id),
         (SELECT c.org_id FROM calls c WHERE c.id = pattern_labels.call_id));

ALTER TABLE pattern_matches ADD COLUMN org_id INTEGER;
UPDATE pattern_matches
   SET org_id = coalesce(
         (SELECT p.org_id FROM patterns p WHERE p.id = pattern_matches.pattern_id),
         (SELECT c.org_id FROM calls c WHERE c.id = pattern_matches.call_id));

DROP INDEX idx_tool_calls_call;
CREATE INDEX idx_tool_calls_call      ON tool_calls (org_id, call_id);
CREATE INDEX idx_pattern_labels_call  ON pattern_labels (org_id, call_id);
CREATE INDEX idx_pattern_matches_call ON pattern_matches (org_id, call_id);

-- From here on a child row says whose call it is about, or it is not written. The column
-- cannot be NOT NULL — `ADD COLUMN` would need a default, and a default org is the bug —
-- so the refusal is a trigger. Two processes write these tables, the engine and the brain,
-- and a writer that forgot the org would otherwise store a row the next purge mistakes
-- for an orphan and deletes: a label that was paid for, gone without a word.
CREATE TRIGGER tool_calls_need_an_org BEFORE INSERT ON tool_calls
WHEN NEW.org_id IS NULL
BEGIN SELECT RAISE(ABORT, 'tool_calls.org_id is required: a call id belongs to its org'); END;

CREATE TRIGGER pattern_labels_need_an_org BEFORE INSERT ON pattern_labels
WHEN NEW.org_id IS NULL
BEGIN SELECT RAISE(ABORT, 'pattern_labels.org_id is required: a call id belongs to its org'); END;

CREATE TRIGGER pattern_matches_need_an_org BEFORE INSERT ON pattern_matches
WHEN NEW.org_id IS NULL
BEGIN SELECT RAISE(ABORT, 'pattern_matches.org_id is required: a call id belongs to its org'); END;
