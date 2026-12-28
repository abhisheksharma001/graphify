-- `cost_currency` beside `cost` (S-144).
--
-- `cost` and its six parts have always been a bare number, and the number has always
-- meant US dollars: that was the column's contract ("a cost in a unit that is not US
-- dollars does not go in `cost`"), and every row stored so far was written under it. A
-- source that bills in another currency, or in credits, therefore had nowhere to put
-- what it charged. This column is where the unit goes, so the amount can be stored as the
-- source gave it — and so nothing downstream can add a euro to a dollar, because it can
-- now see which is which.
--
-- An ISO 4217 code in capitals (`USD`, `EUR`) or the word `credits`. Never converted:
-- there is no rate in this database and no request that could fetch one.
ALTER TABLE calls ADD COLUMN cost_currency TEXT;

-- The rows already here. Each was written when `cost` could only mean dollars, so the
-- unit is written down beside it — the contract it was stored under, not a guess about
-- the amount. A row with no cost of any kind gets no unit: there is nothing to be the
-- unit of.
UPDATE calls
   SET cost_currency = 'USD'
 WHERE cost IS NOT NULL OR cost_stt IS NOT NULL OR cost_llm IS NOT NULL
    OR cost_tts IS NOT NULL OR cost_platform IS NOT NULL OR cost_transport IS NOT NULL
    OR cost_analysis IS NOT NULL;
