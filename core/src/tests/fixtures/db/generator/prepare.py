#!/usr/bin/env python3
"""Prepares the worktree of a released version to run its generator
(see ../README.md): copies `<version>.rs` in as `core/src/tests/gen_db_fixture.rs`
and adds it to the tests. From v1.1.0 to v1.5.0 it also opens the fuzz of
the rallies to it (the teams of a set scouted on both sides), as v1.6.0
does: only the scaffolding of the tests, never the code that saves.

    prepare.py <worktree> <version>
"""

import pathlib
import sys

worktree, version = pathlib.Path(sys.argv[1]), sys.argv[2]
here = pathlib.Path(__file__).parent
tests = worktree / "core/src/tests"
(tests / "gen_db_fixture.rs").write_text((here / f"{version}.rs").read_text())

mod = tests / "mod.rs"
text = mod.read_text()
if "mod gen_db_fixture;" not in text:
    text += "mod gen_db_fixture;\n"
text = text.replace("\nmod rally_fuzz_tests;", "\npub(crate) mod rally_fuzz_tests;")
mod.write_text(text)

fuzz = tests / "rally_fuzz_tests.rs"
if fuzz.exists():
    text = fuzz.read_text()
    if "fn play_set(seed: u64) -> Vec<(Side, EventEntry)>" in text:
        for old, new in [
            ("\nmod tests {", "\npub(crate) mod tests {"),
            ("    struct Team {", "    pub(crate) struct Team {"),
            ("        positions: [Uuid; 6],", "        pub(crate) positions: [Uuid; 6],"),
            ("        libero: Uuid,", "        pub(crate) libero: Uuid,"),
            ("        fallback_libero: Uuid,", "        pub(crate) fallback_libero: Uuid,"),
            ("        fn everyone(&self)", "        pub(crate) fn everyone(&self)"),
            ("    struct Match {", "    pub(crate) struct Match {"),
            ("        a: Team,", "        pub(crate) a: Team,"),
            ("        b: Team,", "        pub(crate) b: Team,"),
            ("        a_serves: bool,", "        pub(crate) a_serves: bool,"),
            (
                "    fn play_set(seed: u64) -> Vec<(Side, EventEntry)> {",
                "    pub(crate) fn play_set(seed: u64) -> (Match, Vec<(Side, EventEntry)>) {",
            ),
            ("                return touches;", "                return (game, touches);"),
        ]:
            assert old in text, f"{version}: {old!r} not in the fuzz"
            text = text.replace(old, new, 1)
        # the end of play_set: the touches after 20000 tries
        head, sep, tail = text.partition("pub(crate) fn play_set(")
        body_end = tail.index("\n        touches\n    }")
        tail = tail[:body_end] + "\n        (game, touches)\n    }" + tail[body_end + len("\n        touches\n    }"):]
        text = head + sep + tail
        # the callers of the fuzz itself take the touches
        text = text.replace("let touches = play_set(", "let (_, touches) = play_set(")
        text = text.replace(".map(play_set)", ".map(|seed| play_set(seed).1)")
        fuzz.write_text(text)
