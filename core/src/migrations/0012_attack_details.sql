-- Schema v12 (TODO 023, 024): what an attack tells besides its set, each
-- told or not, empty on the attacks saved before and on every other event.
-- Codes of the events, checked by the code that reads them (as the
-- technique, see 0001):
-- - `attack_start_zone`: the zone the attack starts from, 4, 3, 2 in the
--   front row, 7, 8, 9 behind (023 C);
-- - `setter_call`: the call of the setter, the code of the quick set of
--   the middle blocker called (`1`, `CC`...) or `E` for none (023 B);
-- - `attack_hit`: `H` hard, `P` soft spike, `T` tip (023 D).
-- From this version the technique of an attack also takes `PP` (the
-- setter's second touch), `P2` (another's second touch) and `PR` (the ball
-- coming back) (023 G): the versions before read this schema as newer and
-- ask to update, so they never meet them.
ALTER TABLE events ADD COLUMN attack_start_zone INTEGER;
ALTER TABLE events ADD COLUMN setter_call TEXT;
ALTER TABLE events ADD COLUMN attack_hit TEXT;
