//! When a file of the video starts (TODO/021): from its name when it tells
//! it, otherwise from what the file says of itself. A single rule for every
//! app; the apps only hand over the bytes (`ByteSource`).
//!
//! - The name wins: the camera writes it when it records, and it stays when
//!   a program converts or copies the file (HandBrake, YouTube write the
//!   time of their own work in the metadata).
//! - The time with its zone written (QuickTime
//!   `com.apple.quicktime.creationdate`, iPhone and Mac) is the start, when
//!   near the start of the match (`Window`).
//! - The time of `mvhd` (MP4, MOV) and `DateUTC` (MKV) only orders the
//!   files: UTC by the standard, the local time written as UTC by many
//!   cameras, the end of the recording on some phones. A file ordered by it
//!   is saved without a start, its events lined up by the user.

use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Utc};
use std::{
    cell::RefCell,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use crate::video::start_from_name;

/// The bytes of a file, read where asked: a file on the disk, a document of
/// Android.
pub trait ByteSource {
    /// Up to `len` bytes from `offset`: fewer at the end of the file, none
    /// when they can't be read.
    fn read_at(&self, offset: u64, len: u32) -> Option<Vec<u8>>;
}

impl ByteSource for &[u8] {
    fn read_at(&self, offset: u64, len: u32) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        let end = start.saturating_add(usize::try_from(len).ok()?);
        Some(self.get(start..end.min(self.len()))?.to_vec())
    }
}

/// A file on the disk.
pub struct FileSource(RefCell<File>);

impl FileSource {
    pub fn open(path: &Path) -> Option<FileSource> {
        File::open(path).ok().map(|f| FileSource(RefCell::new(f)))
    }
}

impl ByteSource for FileSource {
    fn read_at(&self, offset: u64, len: u32) -> Option<Vec<u8>> {
        let mut file = self.0.try_borrow_mut().ok()?;
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = Vec::new();
        (&mut *file)
            .take(u64::from(len))
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }
}

/// What a file says of when it was recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recorded {
    /// with its time zone written (QuickTime `creationdate`)
    pub zoned: Option<DateTime<FixedOffset>>,
    /// without a sure zone (`mvhd`, `DateUTC`): to order the files only
    pub stamp: Option<DateTime<Utc>>,
}

/// How far from the start of the match a file may start, for its time with
/// the zone to count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub before_minutes: u32,
    pub after_minutes: u32,
}

impl Default for Window {
    /// From 3 hours before the match (the warm-up, a camera started early)
    /// to 4 after (the later files of a long match).
    fn default() -> Self {
        Window {
            before_minutes: 3 * 60,
            after_minutes: 4 * 60,
        }
    }
}

impl Window {
    /// Whether `at` is in the window around `match_start`.
    pub fn holds(&self, match_start: DateTime<FixedOffset>, at: DateTime<FixedOffset>) -> bool {
        let minutes = |m: u32| TimeDelta::try_minutes(i64::from(m)).unwrap_or(TimeDelta::MAX);
        let from = match_start.checked_sub_signed(minutes(self.before_minutes));
        let to = match_start.checked_add_signed(minutes(self.after_minutes));
        from.is_none_or(|from| from <= at) && to.is_none_or(|to| at <= to)
    }
}

/// When a file starts, as far as known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// the start: lines up the events by itself
    Known(DateTime<FixedOffset>),
    /// a time that orders the file among the others, not a start
    OrderOnly(DateTime<Utc>),
    Unknown,
}

impl Start {
    /// What is saved as the start of the file.
    pub fn saved(&self) -> Option<DateTime<FixedOffset>> {
        match self {
            Start::Known(at) => Some(*at),
            Start::OrderOnly(_) | Start::Unknown => None,
        }
    }
}

/// When the file `name` starts: from the name, in the zone of `offset`
/// (the device's); otherwise from what `source` says, the time with the zone
/// when `window` around `match_start` holds it. The bytes are read only when
/// the name doesn't tell.
pub fn start_of(
    name: &Path,
    offset: FixedOffset,
    source: Option<&dyn ByteSource>,
    match_start: DateTime<FixedOffset>,
    window: &Window,
) -> Start {
    if let Some(at) = start_from_name(name, offset) {
        return Start::Known(at);
    }
    let recorded = source.map(recorded).unwrap_or_default();
    match (recorded.zoned, recorded.stamp) {
        (Some(at), _) if window.holds(match_start, at) => Start::Known(at),
        (Some(at), None) => Start::OrderOnly(at.to_utc()),
        (_, Some(stamp)) => Start::OrderOnly(stamp),
        (None, None) => Start::Unknown,
    }
}

/// The files added together, in the order to play them: the ones with a
/// start by it, then the ones with a time to order them by it, then the
/// others in the order given.
pub fn in_order<T>(mut files: Vec<(T, Start)>) -> Vec<(T, Start)> {
    files.sort_by_key(|(_, start)| match start {
        Start::Known(at) => (0, Some(at.to_utc())),
        Start::OrderOnly(at) => (1, Some(*at)),
        Start::Unknown => (2, None),
    });
    files
}

/// What the file says of when it was recorded: MKV and WebM by their
/// header, MP4 and MOV by their boxes; nothing from the others.
pub fn recorded(source: &dyn ByteSource) -> Recorded {
    match source.read_at(0, 4).as_deref() {
        Some([0x1A, 0x45, 0xDF, 0xA3]) => Recorded {
            zoned: None,
            stamp: matroska::date_utc(source),
        },
        _ => mp4::recorded(source),
    }
}

// how many elements of a level are looked at, at most: the file read in a
// bounded time, whatever it holds
const MOST_ELEMENTS: usize = 256;

// the most bytes of a box (or an element) read whole: the metadata is small
const MOST_READ: u32 = 1 << 20;

// the times before are of a camera without a clock
fn sensible(at: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let since = NaiveDate::from_ymd_opt(2000, 1, 1)?
        .and_hms_opt(0, 0, 0)?
        .and_utc();
    (at >= since).then_some(at)
}

mod mp4 {
    //! The boxes of MP4 and MOV (ISO/IEC 14496-12, QuickTime File Format):
    //! `moov` → `mvhd`, and `moov` (or `moov/udta`) → `meta` → `keys`,
    //! `ilst`.

    use super::{ByteSource, MOST_ELEMENTS, MOST_READ, Recorded, sensible};
    use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Utc};

    const CREATION_DATE: &str = "com.apple.quicktime.creationdate";

    struct Atom {
        kind: [u8; 4],
        // where its content starts and ends
        body: u64,
        end: u64,
    }

    // the boxes from `at` to `end` (to the end of the file when unknown)
    fn boxes(source: &dyn ByteSource, mut at: u64, end: Option<u64>) -> Vec<Atom> {
        let mut found = Vec::new();
        while found.len() < MOST_ELEMENTS && end.is_none_or(|end| at < end) {
            let Some(next) = header(source, at, end) else {
                break;
            };
            at = next.end;
            found.push(next);
        }
        found
    }

    fn header(source: &dyn ByteSource, at: u64, within: Option<u64>) -> Option<Atom> {
        let bytes = source.read_at(at, 16)?;
        let size = u32::from_be_bytes(bytes.get(0..4)?.try_into().ok()?);
        let kind: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
        let (body, end) = match size {
            // to the end of the enclosing one (or of the file)
            0 => (at.checked_add(8)?, within.unwrap_or(u64::MAX)),
            1 => {
                let large = u64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?);
                (at.checked_add(16)?, at.checked_add(large)?)
            }
            size => (at.checked_add(8)?, at.checked_add(u64::from(size))?),
        };
        (body <= end && within.is_none_or(|within| end <= within)).then_some(Atom {
            kind,
            body,
            end,
        })
    }

    fn content(source: &dyn ByteSource, b: &Atom) -> Option<Vec<u8>> {
        let len = u32::try_from(b.end.checked_sub(b.body)?).ok()?;
        (len <= MOST_READ).then_some(())?;
        source.read_at(b.body, len)
    }

    pub(super) fn recorded(source: &dyn ByteSource) -> Recorded {
        let Some(moov) = boxes(source, 0, None)
            .into_iter()
            .find(|b| &b.kind == b"moov")
        else {
            return Recorded::default();
        };
        let inside = boxes(source, moov.body, Some(moov.end));
        let stamp = inside
            .iter()
            .find(|b| &b.kind == b"mvhd")
            .and_then(|b| content(source, b))
            .and_then(|c| mvhd_creation(&c));
        let metas = inside.iter().flat_map(|b| match &b.kind {
            b"meta" => vec![Atom { ..*b }],
            b"udta" => boxes(source, b.body, Some(b.end))
                .into_iter()
                .filter(|b| &b.kind == b"meta")
                .collect(),
            _ => vec![],
        });
        let zoned = metas
            .filter_map(|m| content(source, &m))
            .find_map(|m| creation_date(&m));
        Recorded { zoned, stamp }
    }

    // the creation time of `mvhd`: seconds from 1904-01-01 UTC, none when 0
    // or of a camera without a clock
    fn mvhd_creation(mvhd: &[u8]) -> Option<DateTime<Utc>> {
        let seconds = match mvhd.first()? {
            0 => u64::from(u32::from_be_bytes(mvhd.get(4..8)?.try_into().ok()?)),
            1 => u64::from_be_bytes(mvhd.get(4..12)?.try_into().ok()?),
            _ => return None,
        };
        let epoch = NaiveDate::from_ymd_opt(1904, 1, 1)?
            .and_hms_opt(0, 0, 0)?
            .and_utc();
        let at = epoch.checked_add_signed(TimeDelta::try_seconds(i64::try_from(seconds).ok()?)?)?;
        sensible(at)
    }

    // the boxes in bytes already read
    fn children(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
        let mut found = Vec::new();
        let mut rest = bytes;
        while found.len() < MOST_ELEMENTS {
            let Some(size) = rest.get(0..4).and_then(|s| s.try_into().ok()) else {
                break;
            };
            let size = usize::try_from(u32::from_be_bytes(size)).unwrap_or(usize::MAX);
            let (Some(kind), Some(body)) = (
                rest.get(4..8).and_then(|k| k.try_into().ok()),
                rest.get(8..size),
            ) else {
                break;
            };
            found.push((kind, body));
            rest = rest.get(size..).unwrap_or_default();
        }
        found
    }

    // `creationdate` in the content of a `meta`: the one of QuickTime starts
    // with its `hdlr`, the one of ISO with a version and flags first
    fn creation_date(meta: &[u8]) -> Option<DateTime<FixedOffset>> {
        let meta = match meta.get(4..8) {
            Some(b"hdlr") => meta,
            _ => meta.get(4..)?,
        };
        let inside = children(meta);
        let keys = inside.iter().find(|(k, _)| k == b"keys")?.1;
        let index = key_names(keys)
            .iter()
            .position(|k| k.as_slice() == CREATION_DATE.as_bytes())?;
        // the items of `ilst` are named by the index of their key, from 1
        let wanted = u32::try_from(index).ok()?.checked_add(1)?.to_be_bytes();
        let ilst = inside.iter().find(|(k, _)| k == b"ilst")?.1;
        let item = children(ilst).into_iter().find(|(k, _)| *k == wanted)?.1;
        let data = children(item).into_iter().find(|(k, _)| k == b"data")?.1;
        // the type (1: UTF-8) and the locale, then the value
        (data.get(0..4)? == [0, 0, 0, 1]).then_some(())?;
        parse_date(std::str::from_utf8(data.get(8..)?).ok()?)
    }

    fn key_names(keys: &[u8]) -> Vec<Vec<u8>> {
        // the version and flags, the count; then the keys, each with its
        // size and namespace (`mdta`)
        let Some(mut rest) = keys.get(8..) else {
            return vec![];
        };
        let mut names = Vec::new();
        while names.len() < MOST_ELEMENTS {
            let Some(size) = rest.get(0..4).and_then(|s| s.try_into().ok()) else {
                break;
            };
            let size = usize::try_from(u32::from_be_bytes(size)).unwrap_or(usize::MAX);
            let Some(name) = rest.get(8..size) else {
                break;
            };
            names.push(name.to_vec());
            rest = rest.get(size..).unwrap_or_default();
        }
        names
    }

    // ISO 8601 with the zone: `2026-12-17T12:03:55+0100`, `+01:00`, `Z`
    pub(crate) fn parse_date(text: &str) -> Option<DateTime<FixedOffset>> {
        let text = text.trim_end_matches('\0').trim();
        DateTime::parse_from_rfc3339(text)
            .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z"))
            .ok()
    }
}

mod matroska {
    //! The header of MKV and WebM (RFC 9559): `Segment` → `Info` →
    //! `DateUTC`, before the first `Cluster`.

    use super::{ByteSource, MOST_ELEMENTS, MOST_READ, sensible};
    use chrono::{DateTime, NaiveDate, TimeDelta, Utc};

    const EBML: u32 = 0x1A45_DFA3;
    const SEGMENT: u32 = 0x1853_8067;
    const INFO: u32 = 0x1549_A966;
    const CLUSTER: u32 = 0x1F43_B675;
    const DATE_UTC: u32 = 0x4461;

    struct Element {
        id: u32,
        body: u64,
        // none when the size is unknown (to the end of the enclosing one)
        end: Option<u64>,
    }

    // a variable size integer: its length from the first byte; the id keeps
    // the marker bit, the size doesn't (all ones: unknown)
    fn vint(bytes: &[u8], keep_marker: bool) -> Option<(u64, Option<u64>, usize)> {
        let first = *bytes.first()?;
        let zeros = first.leading_zeros();
        // a length of 8 leaves no bit of the value in the first byte
        let mask = 0xFFu8.checked_shr(zeros + 1).unwrap_or(0);
        let len = usize::try_from(zeros).ok()?.checked_add(1)?;
        (len <= 8).then_some(())?;
        let mut value = u64::from(if keep_marker { first } else { first & mask });
        for b in bytes.get(1..len)? {
            value = (value << 8) | u64::from(*b);
        }
        let ones = (1u64 << (7 * len)) - 1;
        let known = (keep_marker || value != ones).then_some(value);
        Some((value, known, len))
    }

    fn element(source: &dyn ByteSource, at: u64) -> Option<Element> {
        let bytes = source.read_at(at, 12)?;
        let (id, _, id_len) = vint(&bytes, true)?;
        let (_, size, size_len) = vint(bytes.get(id_len..)?, false)?;
        let body = at.checked_add(u64::try_from(id_len.checked_add(size_len)?).ok()?)?;
        let end = match size {
            Some(size) => Some(body.checked_add(size)?),
            None => None,
        };
        Some(Element {
            id: u32::try_from(id).ok()?,
            body,
            end,
        })
    }

    pub(super) fn date_utc(source: &dyn ByteSource) -> Option<DateTime<Utc>> {
        let ebml = element(source, 0).filter(|e| e.id == EBML)?;
        let segment = element(source, ebml.end?).filter(|e| e.id == SEGMENT)?;
        let mut at = segment.body;
        for _ in 0..MOST_ELEMENTS {
            if segment.end.is_some_and(|end| at >= end) {
                return None;
            }
            let child = element(source, at)?;
            match child.id {
                INFO => return info_date(source, &child),
                CLUSTER => return None,
                _ => at = child.end?,
            }
        }
        None
    }

    fn info_date(source: &dyn ByteSource, info: &Element) -> Option<DateTime<Utc>> {
        let len = u32::try_from(info.end?.checked_sub(info.body)?).ok()?;
        let bytes = source.read_at(info.body, len.min(MOST_READ))?;
        let mut at = 0usize;
        for _ in 0..MOST_ELEMENTS {
            let rest = bytes.get(at..)?;
            let (id, _, id_len) = vint(rest, true)?;
            let (_, size, size_len) = vint(rest.get(id_len..)?, false)?;
            let body = id_len.checked_add(size_len)?;
            let size = usize::try_from(size?).ok()?;
            if id == u64::from(DATE_UTC) {
                let value: [u8; 8] = rest.get(body..body.checked_add(size)?)?.try_into().ok()?;
                return nanoseconds_from_2001(i64::from_be_bytes(value));
            }
            at = at.checked_add(body)?.checked_add(size)?;
        }
        None
    }

    fn nanoseconds_from_2001(ns: i64) -> Option<DateTime<Utc>> {
        let epoch = NaiveDate::from_ymd_opt(2001, 1, 1)?
            .and_hms_opt(0, 0, 0)?
            .and_utc();
        sensible(epoch.checked_add_signed(TimeDelta::nanoseconds(ns))?)
    }
}

#[cfg(test)]
pub(crate) use mp4::parse_date;
