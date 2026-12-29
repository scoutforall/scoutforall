//! The SQL of the rows the tests write by hand in the tables of schema 14.

use crate::{ids, video::StoredProfile};
use serde_json::Value as Json;

/// The place the element `n` of a list was migrated to.
pub(crate) fn place(n: i64) -> String {
    format!("8{n:019}")
}

/// The file `n` of the video of a match with its path here; `values` are
/// its name, start, size and SHA-256, as SQL.
pub(crate) fn file_with(match_id: &str, n: i64, path: &str, values: [&str; 4]) -> String {
    let id = ids::video_file(match_id, n);
    let [name, start, size, sha256] = values;
    format!(
        "INSERT INTO match_video_files (id, match_id, position, name, start, size, sha256)
             VALUES ('{id}', '{match_id}', '{}', {name}, {start}, {size}, {sha256});
         INSERT INTO match_video_paths (file_id, path) VALUES ('{id}', '{path}');\n",
        place(n)
    )
}

pub(crate) fn file(match_id: &str, n: i64, path: &str) -> String {
    file_with(match_id, n, path, ["NULL"; 4])
}

/// A file of an archive of today as the schemas before 14 wrote it: a table
/// that 14 changed without its new columns.
pub(crate) fn before_v14(name: &str, json: &mut Json) {
    let added = match name {
        "persons.json" | "team_members.json" => "created_at",
        "match_roster.json" | "set_lineups.json" => "deleted",
        _ => return,
    };
    for (place, row) in json.as_array_mut().unwrap().iter_mut().enumerate() {
        let row = row.as_object_mut().unwrap();
        assert!(row.remove(added).is_some(), "{name}: {added}");
        if name == "team_members.json" {
            row.insert("position".into(), Json::from(place));
        }
    }
}

/// The profile as before it was saved: no ids of its files.
pub(crate) fn without_ids(mut stored: StoredProfile) -> StoredProfile {
    if let StoredProfile::Profile(profile) = &mut stored {
        profile.files.iter_mut().for_each(|f| {
            assert!(f.id.is_some(), "{}", f.path);
            f.id = None;
        });
    }
    stored
}
