# Data of the released versions with the database

What each released version since the database (v1.0.0) saved and
exported, for the migrations and the import of the archives (TODO/024).
Checked by `db_fixtures_tests.rs`: every database migrates to this version
keeping every row as it was but for what schema 14 changes (the places of
the lists, the paths of the videos in a table of their own: checked by their
order and their values), with the schema of a new database; every match
replays to the points its version read; every archive imports, alone and
into the database it came from (which it leaves as it was); the whole
archive imports as a new archive. `mobile` opens every data folder as on an
update (`the_data_of_every_released_version_opens_on_an_update`).

## Layout

```
<version>/data/scout4all.db   the database the version left
<version>/export/             the archives it exported: team_<id>.zip,
                              team_with_matches_<id>.zip, match_<id>.zip,
                              training_<id>.zip, whole.zip
<version>/expected.json       the points of each set of each match, A and
                              B, as the version read them back
generator/<version>.rs        the generator of each version, as it was run
generator/prepare.py          puts it in the worktree of the version
```

One version per schema, and v1.5.0 (the same schema as v1.4.1):

| version | schema | what it adds to the data |
|---|---|---|
| v1.0.0 | 1 | teams, persons, matches, sets, events, video, upload queue, competitions |
| v1.1.0 | 4 | scouting rules of each set; matches scouted on both sides |
| v1.2.0 | 6 | training (sessions, activities, attendance), gyms, the gym of a match |
| v1.3.0 | 7 | logos of the teams and photos of the persons |
| v1.4.1 | 9 | details and contacts of the persons; archives with the contacts |
| v1.5.0 | 9 | the same schema as v1.4.1 |
| v1.6.1 | 11 | names, sizes and digests of the files of the videos; the whole archive |
| v1.12.0 | 12 | start zone, call and hit of the attacks |
| v1.13.0 | 13 | sanctions |

## The data

Every version has the team `Fixture Volley` (13 players, number 13 removed,
details on some, from v1.3.0 a logo and a photo, from v1.4.1 contacts),
`Fixture Volley U19` with players 1–8 of it (the same persons) and a 14th,
and scouted by a random scout (seeded) that picks among the events the
version offers, through its own `Snapshot::add_event` and providers:

- `Rivali Pisa`: finished, at home, in a competition (from v1.2.0 in the
  gym), 8 substitutions, the second set with the inverted P1, in the
  upload queue;
- `Polisportiva Lucca`: in progress (one set, 40 events of the second);
- `Volley Siena`: friendly, no sets;
- `Pallavolo Prato`: scouted on its video, two files, an anchor and a
  correction;
- `Annullata`: removed;
- `Rivali Pisa U19` of the U19;
- the synthetic `three_sets.dvw` imported into a new team (the public
  files of `fixtures/dvw` are refused, as by the legacy versions);
- from v1.1.0, one set scouted on both sides between `Lato A` and
  `Lato B` (the fuzz of the rallies of the version, seed 5);
- from v1.2.0, the training of `Fixture Volley`: a session completed with
  activities and attendance, one planned, one removed.

## To make them again

The ids, and so the files, change every time.

```sh
git worktree add --detach /tmp/wt/v1.6.1 v1.6.1
core/src/tests/fixtures/db/generator/prepare.py /tmp/wt/v1.6.1 v1.6.1
cp .env /tmp/wt/v1.6.1/
cd /tmp/wt/v1.6.1
DB_FIXTURE_OUT=/tmp/out/v1.6.1 cargo test -p scout4all-core gen_db_fixture -- --ignored --nocapture
```

Then copy `/tmp/out/<version>` here. From v1.1.0 to v1.5.0 `prepare.py`
also opens the fuzz of the rallies to the generator (its teams), as v1.6.0
does; it never touches the code that saves.

A new release that changes the schema or what is saved adds its version
here (generator, fixture, `VERSIONS` in `db_fixtures_tests.rs`).

## The released versions facing the new data

Before a release that changes the schema, every released version must
refuse the data of the new one, never read them, and leave its database
as it was. `generator/refuse_newer.rs` checks it in the worktree of each
version (copied to `core/src/tests/refuse_v17.rs`, `mod refuse_v17;` in
`core/src/tests/mod.rs`): the database, the archives of a match, a team
with its matches, the training and the whole archive, made by the version
to release into a folder (`data/scout4all.db`, `match.zip`, `team.zip`,
`training.zip`, `whole.zip`):

```sh
V17=<folder> cargo test -p scout4all-core refuses_the_data_of_v17 -- --ignored --nocapture
```

Run on 2026-12-18 for v1.7 (schema 12, with a start zone, a call and a
hit), in v1.0.0 to v1.6.1: all refused as newer, the database the same
byte by byte, no WAL written; in v1.6.1 the whole archive refused by
`whole_archive::check` too.
