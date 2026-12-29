-- Schema v14 (TODO/000, phase 1): the tables ready to be synced. No row is
-- lost: every list keeps its order, every value its own.
--
-- - `created_at` of a person and of a member: empty for the rows of before
--   (not known, never guessed);
-- - the place of a member goes: a team is in the order of its numbers;
-- - the place of an activity and of a file of video is a text, between any
--   two of which there's always another (`places.rs`): an integer becomes
--   `8` and its 19 digits, in the same order;
-- - a file of video has an id, always the same for the same match and place
--   (`video_file_id`, given by the code: `ids::video_file`), and its path,
--   which is of this device, a table of its own: a file may have none here;
-- - `deleted` where the rows were removed for good; the numbers of a roster
--   are unique among its players not removed, which the code checks (two
--   players may swap theirs);
-- - the triggers of `match_roster` and `set_lineups` check only the rows not
--   removed: a removed one may tell of a team no more in the match.
--
-- `assets` can't be made again (`teams` and `persons` point to it).

-- D16: a deleted person keeps only its id and the flag
ALTER TABLE persons ADD COLUMN created_at TEXT
    CHECK (deleted = 0 OR created_at IS NULL);

CREATE TABLE team_members_new (
    team_id     TEXT NOT NULL REFERENCES teams (id),
    person_id   TEXT NOT NULL REFERENCES persons (id),
    number      INTEGER NOT NULL CHECK (number BETWEEN 0 AND 255),
    role        TEXT CHECK (role IN (
                    'libero', 'opposite_hitter', 'setter', 'outside_hitter', 'middle_blocker')),
    created_at  TEXT,
    deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    PRIMARY KEY (team_id, person_id)
) STRICT;
INSERT INTO team_members_new (team_id, person_id, number, role, deleted)
    SELECT team_id, person_id, number, role, deleted FROM team_members;
DROP TABLE team_members;
ALTER TABLE team_members_new RENAME TO team_members;
CREATE INDEX team_members_by_person ON team_members (person_id);

CREATE TABLE training_activities_new (
    id          TEXT PRIMARY KEY CHECK (length(id) = 36),
    session_id  TEXT NOT NULL REFERENCES training_sessions (id),
    -- migrated (`8` and 19 digits) or made by `places.rs`: ending with the id
    -- of its row and an `8`; no NUL, where the functions of the texts stop
    position    TEXT NOT NULL CHECK (position NOT GLOB '*[^0-9a-f]*'
                    AND length(CAST(position AS BLOB)) = length(position) AND (
                    (length(position) = 20 AND position GLOB '8*'
                     AND position NOT GLOB '*[^0-9]*')
                    OR (length(position) >= 34
                        AND substr(position, -33) = lower(replace(id, '-', '')) || '8'))),
    name        TEXT NOT NULL CHECK (name <> ''),
    description TEXT NOT NULL DEFAULT '',
    planned_min INTEGER CHECK (planned_min IS NULL OR planned_min BETWEEN 1 AND 65535),
    actual_min  INTEGER CHECK (actual_min IS NULL OR actual_min BETWEEN 1 AND 65535),
    notes       TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'planned'
                CHECK (status IN ('planned', 'completed', 'skipped')),
    deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;
INSERT INTO training_activities_new (id, session_id, position, name, description,
        planned_min, actual_min, notes, status, deleted)
    SELECT id, session_id, printf('8%019d', position), name, description,
           planned_min, actual_min, notes, status, deleted FROM training_activities;
DROP TABLE training_activities;
ALTER TABLE training_activities_new RENAME TO training_activities;
CREATE INDEX training_activities_by_name ON training_activities (name);
CREATE INDEX training_activities_by_session ON training_activities (session_id, position);

CREATE TABLE match_roster_new (
    match_id    TEXT NOT NULL REFERENCES matches (id),
    team_id     TEXT NOT NULL REFERENCES teams (id),
    person_id   TEXT NOT NULL REFERENCES persons (id),
    number      INTEGER NOT NULL CHECK (number BETWEEN 0 AND 255),
    role        TEXT CHECK (role IN (
                    'libero', 'opposite_hitter', 'setter', 'outside_hitter', 'middle_blocker')),
    deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    PRIMARY KEY (match_id, team_id, person_id)
) STRICT;
INSERT INTO match_roster_new (match_id, team_id, person_id, number, role)
    SELECT match_id, team_id, person_id, number, role FROM match_roster;
DROP TABLE match_roster;
ALTER TABLE match_roster_new RENAME TO match_roster;
CREATE INDEX match_roster_by_person ON match_roster (person_id);

CREATE TRIGGER match_roster_team_insert BEFORE INSERT ON match_roster
WHEN NEW.deleted = 0
     AND NOT EXISTS (SELECT 1 FROM matches m WHERE m.id = NEW.match_id
                     AND NEW.team_id IN (m.team_a, m.team_b))
BEGIN
    SELECT RAISE(ABORT, 'match_roster: the team does not play the match');
END;
CREATE TRIGGER match_roster_team_update
BEFORE UPDATE OF match_id, team_id, deleted ON match_roster
WHEN NEW.deleted = 0
     AND NOT EXISTS (SELECT 1 FROM matches m WHERE m.id = NEW.match_id
                     AND NEW.team_id IN (m.team_a, m.team_b))
BEGIN
    SELECT RAISE(ABORT, 'match_roster: the team does not play the match');
END;

ALTER TABLE set_lineups ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0
    CHECK (deleted IN (0, 1));
DROP TRIGGER set_lineups_side_b_insert;
DROP TRIGGER set_lineups_side_b_update;
CREATE TRIGGER set_lineups_side_b_insert BEFORE INSERT ON set_lineups
WHEN NEW.deleted = 0 AND NEW.side = 'b'
     AND NOT EXISTS (SELECT 1 FROM matches m
                     WHERE m.id = NEW.match_id AND m.scouting = 'both')
BEGIN
    SELECT RAISE(ABORT, 'set_lineups: side b of a match not scouted on both sides');
END;
CREATE TRIGGER set_lineups_side_b_update
BEFORE UPDATE OF match_id, side, deleted ON set_lineups
WHEN NEW.deleted = 0 AND NEW.side = 'b'
     AND NOT EXISTS (SELECT 1 FROM matches m
                     WHERE m.id = NEW.match_id AND m.scouting = 'both')
BEGIN
    SELECT RAISE(ABORT, 'set_lineups: side b of a match not scouted on both sides');
END;

ALTER TABLE match_videos ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0
    CHECK (deleted IN (0, 1));
ALTER TABLE match_video_corrections ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0
    CHECK (deleted IN (0, 1));

CREATE TABLE match_video_files_new (
    id          TEXT PRIMARY KEY CHECK (length(id) = 36),
    match_id    TEXT NOT NULL REFERENCES match_videos (match_id),
    -- as that of an activity
    position    TEXT NOT NULL CHECK (position NOT GLOB '*[^0-9a-f]*'
                    AND length(CAST(position AS BLOB)) = length(position) AND (
                    (length(position) = 20 AND position GLOB '8*'
                     AND position NOT GLOB '*[^0-9]*')
                    OR (length(position) >= 34
                        AND substr(position, -33) = lower(replace(id, '-', '')) || '8'))),
    name        TEXT,
    start       TEXT,
    size        INTEGER,
    sha256      TEXT,
    deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1))
) STRICT;
INSERT INTO match_video_files_new (id, match_id, position, name, start, size, sha256)
    SELECT video_file_id(match_id, position), match_id, printf('8%019d', position),
           name, start, size, sha256 FROM match_video_files;
-- of this device: where each file is, never synced
CREATE TABLE match_video_paths (
    file_id     TEXT PRIMARY KEY REFERENCES match_video_files_new (id),
    path        TEXT NOT NULL CHECK (path <> '')
) STRICT;
INSERT INTO match_video_paths (file_id, path)
    SELECT video_file_id(match_id, position), path FROM match_video_files WHERE path <> '';
DROP TABLE match_video_files;
ALTER TABLE match_video_files_new RENAME TO match_video_files;
CREATE INDEX match_video_files_by_match ON match_video_files (match_id, position);
CREATE INDEX match_video_paths_by_path ON match_video_paths (path);

-- a deleted image keeps its row, never its content
ALTER TABLE assets ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0
    CHECK (deleted IN (0, 1) AND (deleted = 0 OR data = x''));

-- of this device, never synced nor exported: the matches scouted, or
-- imported from DataVolley, here; only these are sent to the statistics.
-- Where those of before come from isn't known: all of them, as until now.
CREATE TABLE matches_born_here (
    match_id    TEXT PRIMARY KEY REFERENCES matches (id)
) STRICT;
INSERT INTO matches_born_here (match_id) SELECT id FROM matches;
