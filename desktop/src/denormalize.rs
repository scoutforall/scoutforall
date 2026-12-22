//! `--denormalize`: the archives of the uploads into the tables of the
//! dataset (`scout4all_core::dataset`), with no window and without the
//! data of the user. A tool of ours, for the data pipeline
//! (`scoutforall-data`): its usage is all that documents it, on purpose.

use scout4all_core::dataset::{Dataset, Source, extract};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const COMMAND: &str = "--denormalize";

/// Written last: with it, the tables beside are complete.
const REPORT: &str = "report.json";

const USAGE: &str = include_str!("denormalize_usage.txt");

/// The exit status when it could not work, and with wrong arguments.
const FAILED: i32 = 1;
const WRONG_ARGUMENTS: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    Json,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Extract {
        archives: Vec<PathBuf>,
        output: PathBuf,
        format: Format,
    },
}

fn parse(args: &[OsString]) -> Result<Command, String> {
    if args.iter().any(|a| a == "--help") {
        return Ok(Command::Help);
    }
    let mut archives = vec![];
    let (mut output, mut format) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |set: bool| match (set, args.next()) {
            (true, _) => Err(format!("{} given twice", arg.display())),
            (false, Some(value)) => Ok(value),
            (false, None) => Err(format!("{} needs a value", arg.display())),
        };
        match arg.to_str() {
            Some("--output") => output = Some(PathBuf::from(value(output.is_some())?)),
            Some("--format") => {
                let value = value(format.is_some())?;
                format = Some(match value.to_str() {
                    Some("text/plain") => Format::Text,
                    Some("application/json") => Format::Json,
                    _ => return Err(format!("unknown format {}", value.display())),
                });
            }
            Some(option) if option.starts_with('-') => {
                return Err(format!("unknown option {option}"));
            }
            _ => archives.push(PathBuf::from(arg)),
        }
    }
    let mut names = BTreeSet::new();
    match archives
        .iter()
        .map(|a| name(a))
        .find(|n| !names.insert(n.clone()))
    {
        Some(twice) => Err(format!("two archives called {twice}")),
        None if archives.is_empty() => Err("no archives".to_string()),
        None => Ok(Command::Extract {
            archives,
            output: output.ok_or("missing --output")?,
            format: format.unwrap_or(Format::Text),
        }),
    }
}

/// What the tables call an archive: its file without `.zip`.
fn name(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    name.strip_suffix(".zip").unwrap_or(&name).to_string()
}

/// Runs the command with what follows it: the exit status.
pub fn run(args: &[OsString], out: &mut impl Write, err: &mut impl Write) -> i32 {
    let told = match parse(args) {
        Ok(Command::Help) => Ok(USAGE.to_string()),
        Ok(Command::Extract {
            archives,
            output,
            format,
        }) => work(&archives, &output, format).map_err(|e| (FAILED, e)),
        Err(e) => Err((
            WRONG_ARGUMENTS,
            format!("{e}\nTry: scout4all {COMMAND} --help"),
        )),
    };
    match told {
        // the reader of the output gone: nobody to tell
        Ok(text) => out.write_all(text.as_bytes()).map_or(FAILED, |()| 0),
        Err((status, e)) => {
            let _ = writeln!(err, "{e}");
            status
        }
    }
}

/// Writes the tables, and tells what to print.
fn work(archives: &[PathBuf], output: &Path, format: Format) -> Result<String, String> {
    let sources = archives
        .iter()
        .map(|path| {
            fs::read(path)
                .map(|content| Source {
                    name: name(path),
                    content,
                })
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let dataset = extract(&sources).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(&dataset.report).map_err(|e| e.to_string())? + "\n";
    write(output, &dataset, &json).map_err(|e| format!("{}: {e}", output.display()))?;
    Ok(match format {
        Format::Json => json,
        Format::Text => {
            let files: Vec<&str> = dataset.tables.iter().map(|(name, _)| *name).collect();
            format!(
                "{}Written in {}: {}, {REPORT}\n",
                dataset.report.text(),
                output.display(),
                files.join(", ")
            )
        }
    })
}

/// Only the files of the command are touched in the folder. The report is
/// away until the tables are all there.
fn write(output: &Path, dataset: &Dataset, report: &str) -> std::io::Result<()> {
    fs::create_dir_all(output)?;
    match fs::remove_file(output.join(REPORT)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => (),
    }
    let tables = dataset.tables.iter().map(|(name, t)| (*name, t.as_slice()));
    for (name, content) in tables.chain([(REPORT, report.as_bytes())]) {
        let part = output.join(format!("{name}.part"));
        fs::write(&part, content)?;
        fs::rename(&part, output.join(name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scout4all_core::{
        analytics::archive::IssueKind,
        dataset::{
            ArchiveReport, IssueReport, Report, RowReport, Rows, RulesReport, Status, Summary,
        },
        shapes::enums::ScoutingRulesEnum,
    };
    use serde_json::Value;

    fn args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// The exit status, the standard output and the standard error.
    fn ran(given: &[&str]) -> (i32, String, String) {
        let (mut out, mut err) = (vec![], vec![]);
        let status = run(&args(given), &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (status, text(out), text(err))
    }

    /// The names of the fields of the value, at any depth.
    fn fields(value: &Value, into: &mut BTreeSet<String>) {
        match value {
            Value::Object(object) => object.iter().for_each(|(name, value)| {
                into.insert(name.clone());
                fields(value, into);
            }),
            Value::Array(values) => values.iter().for_each(|v| fields(v, into)),
            _ => (),
        }
    }

    #[test]
    fn wrong_arguments_are_told_on_the_standard_error() {
        for (given, reason) in [
            (&["--output", "x"][..], "no archives"),
            (&["a.zip"], "missing --output"),
            (&["a.zip", "--output"], "--output needs a value"),
            (
                &["a.zip", "--output", "x", "--output", "y"],
                "--output given twice",
            ),
            (
                &["a.zip", "--output", "x", "--format", "xml"],
                "unknown format xml",
            ),
            (&["a.zip", "--fast"], "unknown option --fast"),
            (
                &["a.zip", "b/a.zip", "--output", "x"],
                "two archives called a",
            ),
        ] {
            let (status, out, err) = ran(given);
            assert_eq!((status, out.as_str()), (WRONG_ARGUMENTS, ""), "{given:?}");
            assert!(err.starts_with(reason), "{err}");
        }
    }

    #[test]
    fn an_archive_discarded_is_told_and_only_our_files_are_touched() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().to_string();
        fs::write(path("bad.zip"), "not a zip").unwrap();
        fs::create_dir(path("out")).unwrap();
        fs::write(path("out/notes.txt"), "mine").unwrap();
        let (bad, output) = (path("bad.zip"), path("out"));
        let (status, out, err) = ran(&[&bad, "--output", &output, "--format", "application/json"]);
        assert_eq!((status, err.as_str()), (0, ""));
        assert_eq!(fs::read_to_string(path("out/report.json")).unwrap(), out);
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["summary"]["discarded"], 1);
        assert_eq!(report["archives"][0]["archive"], "bad");
        assert_eq!(report["archives"][0]["errors"][0]["kind"], "invalid_zip");
        let mut files: Vec<String> = fs::read_dir(path("out"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        files.sort();
        assert_eq!(
            files,
            [
                "lineups.csv",
                "notes.txt",
                "rallies.csv",
                "report.json",
                "touches.csv"
            ]
        );

        let (status, out, _) = ran(&[&bad, "--output", &output]);
        assert_eq!(status, 0);
        assert!(out.contains("DISCARDED  bad"), "{out}");
        assert!(out.contains("1 archive: 0 extracted, 1 discarded"), "{out}");

        let (status, out, err) = ran(&[&path("none.zip"), "--output", &output]);
        assert_eq!((status, out.as_str()), (FAILED, ""));
        assert!(err.contains("none.zip"), "{err}");
    }

    /// The usage describes the JSON: the same fields, no more and no less.
    #[test]
    fn the_usage_tells_every_field_of_the_json() {
        let (status, usage, _) = ran(&["--help"]);
        assert_eq!(status, 0);
        let (_, schema) = usage.split_once("\nJSON:\n").unwrap();
        let told: BTreeSet<String> = schema
            .split('"')
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| w[1].starts_with(": "))
            .map(|w| w[0].to_string())
            .collect();
        let row = RowReport {
            side: "a",
            set: 1,
            row: 1,
        };
        let rows = Rows {
            rallies: 1,
            touches: 1,
            lineups: 1,
        };
        let report = Report {
            schema_version: 1,
            app_version: "1",
            summary: Summary {
                archives: 1,
                extracted: 1,
                discarded: 0,
                rows,
            },
            archives: vec![ArchiveReport {
                archive: "a".into(),
                sha256: "0".into(),
                status: Status::Extracted,
                scouting_rules: Some(RulesReport {
                    version: ScoutingRulesEnum::CURRENT,
                    source: "ambiguous",
                    differing_rows: vec![row],
                }),
                left_out_rows: vec![row],
                unfinished_rows: vec![row],
                unpaired_sets: vec![1],
                rows: Some(rows),
                errors: vec![IssueReport {
                    kind: IssueKind::NotReplayed,
                    scouting_rules: None,
                    side: None,
                    set: None,
                    row: None,
                    event: None,
                    previous: None,
                    message: "".into(),
                }],
            }],
        };
        let mut written = BTreeSet::new();
        fields(&serde_json::to_value(&report).unwrap(), &mut written);
        assert_eq!(told, written);
    }
}
