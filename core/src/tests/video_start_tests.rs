//! When a file of the video starts (TODO/021): the name first, then the
//! time with its zone, the others only to order. The fixtures are real
//! files without their audio and video (and the cover of Android), the
//! names of the devices blanked:
//! - `android_xiaomi.mp4`: `VID_20261217_115617.mp4` of a Xiaomi, Android
//!   13; `mvhd` is the end of the recording (10:56:23 UTC);
//! - `mac_quicktime.mov`: QuickTime Player on a Mac, the recorder of the
//!   iPhone; `creationdate` 2026-12-17T12:03:55+0100, `mvhd` the end;
//! - `handbrake.mp4`: `20261101 175252.mp4` converted by HandBrake, `mvhd`
//!   the time of the conversion (2026-11-01 20:16:44 UTC);
//! - `ffmpeg.mkv`: written by ffmpeg, `DateUTC` 2026-11-01 16:52:52.

#[cfg(test)]
mod tests {
    use crate::video_start::{
        ByteSource, FileSource, Recorded, Start, Window, in_order, parse_date, recorded, start_of,
    };
    use chrono::{DateTime, FixedOffset, TimeZone, Utc};
    use std::path::Path;

    const ANDROID: &[u8] = include_bytes!("fixtures/video/android_xiaomi.mp4");
    const MAC: &[u8] = include_bytes!("fixtures/video/mac_quicktime.mov");
    const HANDBRAKE: &[u8] = include_bytes!("fixtures/video/handbrake.mp4");
    const MKV: &[u8] = include_bytes!("fixtures/video/ffmpeg.mkv");

    fn rome() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn in_rome(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<FixedOffset> {
        rome().with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn start(name: &str, bytes: &[u8], match_start: DateTime<FixedOffset>) -> Start {
        start_of(
            Path::new(name),
            rome(),
            Some(&bytes),
            match_start,
            &Window::default(),
        )
    }

    #[test]
    fn what_the_real_files_say() {
        assert_eq!(
            recorded(&ANDROID),
            Recorded {
                zoned: None,
                stamp: Some(utc(2026, 12, 17, 10, 56, 23)),
            }
        );
        assert_eq!(
            recorded(&MAC),
            Recorded {
                zoned: Some(in_rome(2026, 12, 17, 12, 3, 55)),
                stamp: Some(utc(2026, 12, 17, 11, 3, 59)),
            }
        );
        assert_eq!(
            recorded(&HANDBRAKE),
            Recorded {
                zoned: None,
                stamp: Some(utc(2026, 11, 1, 20, 16, 44)),
            }
        );
        assert_eq!(
            recorded(&MKV),
            Recorded {
                zoned: None,
                stamp: Some(utc(2026, 11, 1, 16, 52, 52)),
            }
        );
    }

    #[test]
    fn the_name_wins_over_what_the_file_says() {
        // the match of 2026-11-01 at 18:00, converted at 21:16 by HandBrake
        let match_start = in_rome(2026, 11, 1, 18, 0, 0);
        assert_eq!(
            start("20261101 175252.mp4", HANDBRAKE, match_start),
            Start::Known(in_rome(2026, 11, 1, 17, 52, 52))
        );
        // the start, where `mvhd` is the end
        assert_eq!(
            start(
                "VID_20261217_115617.mp4",
                ANDROID,
                in_rome(2026, 12, 17, 12, 0, 0)
            ),
            Start::Known(in_rome(2026, 12, 17, 11, 56, 17))
        );
    }

    #[test]
    fn the_time_with_its_zone_near_the_match_is_the_start() {
        let recorded_at = in_rome(2026, 12, 17, 12, 3, 55);
        let at = |h, m| start("Movie Recording.mov", MAC, in_rome(2026, 12, 17, h, m, 0));
        assert_eq!(at(12, 0), Start::Known(recorded_at));
        // 3 hours before the match, 4 after
        assert_eq!(at(15, 3), Start::Known(recorded_at));
        assert_eq!(at(8, 4), Start::Known(recorded_at));
        // farther: a time to order by only
        let stamp = Start::OrderOnly(utc(2026, 12, 17, 11, 3, 59));
        assert_eq!(at(15, 4), stamp);
        assert_eq!(at(8, 3), stamp);
    }

    #[test]
    fn mvhd_and_date_utc_only_order() {
        let match_start = in_rome(2026, 11, 1, 18, 0, 0);
        assert_eq!(
            start("GX010001.MP4", HANDBRAKE, match_start),
            Start::OrderOnly(utc(2026, 11, 1, 20, 16, 44))
        );
        assert_eq!(
            start("match.mkv", MKV, match_start),
            Start::OrderOnly(utc(2026, 11, 1, 16, 52, 52))
        );
        assert_eq!(Start::OrderOnly(utc(2026, 11, 1, 16, 52, 52)).saved(), None);
    }

    #[test]
    fn nothing_from_what_tells_nothing() {
        let match_start = in_rome(2026, 11, 1, 18, 0, 0);
        assert_eq!(
            start("clip.avi", b"RIFF....AVI ", match_start),
            Start::Unknown
        );
        assert_eq!(start("clip.mp4", b"", match_start), Start::Unknown);
        assert_eq!(
            start_of(
                Path::new("clip.mp4"),
                rome(),
                None,
                match_start,
                &Window::default()
            ),
            Start::Unknown
        );
    }

    #[test]
    fn the_bytes_read_only_when_the_name_doesnt_tell() {
        struct Unread;
        impl ByteSource for Unread {
            fn read_at(&self, _: u64, _: u32) -> Option<Vec<u8>> {
                panic!("read")
            }
        }
        let start = start_of(
            Path::new("20261101 175252.mp4"),
            rome(),
            Some(&Unread),
            in_rome(2026, 11, 1, 18, 0, 0),
            &Window::default(),
        );
        assert_eq!(start, Start::Known(in_rome(2026, 11, 1, 17, 52, 52)));
    }

    #[test]
    fn every_cut_of_the_files_read_without_failing() {
        for file in [ANDROID, MAC, HANDBRAKE, MKV] {
            for len in 0..file.len() {
                let _ = recorded(&&file[..len]);
            }
        }
    }

    #[test]
    fn a_file_on_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Movie Recording.mov");
        std::fs::write(&path, MAC).unwrap();
        let source = FileSource::open(&path).unwrap();
        assert_eq!(recorded(&source), recorded(&MAC));
    }

    #[test]
    fn the_files_by_start_then_by_time_then_as_given() {
        let known = |h, m| Start::Known(in_rome(2026, 11, 1, h, m, 0));
        let stamp = |h, m| Start::OrderOnly(utc(2026, 11, 1, h, m, 0));
        let files = vec![
            ("a", Start::Unknown),
            ("b", stamp(20, 0)),
            ("c", known(18, 54)),
            ("d", Start::Unknown),
            ("e", stamp(19, 0)),
            ("f", known(17, 52)),
        ];
        let order: Vec<_> = in_order(files).into_iter().map(|(n, _)| n).collect();
        assert_eq!(order, ["f", "c", "e", "b", "a", "d"]);
    }

    // boxes built by hand: what the real files above don't have
    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + body.len()).unwrap();
        [&size.to_be_bytes()[..], kind, body].concat()
    }

    fn mvhd(version: u8, seconds: u64) -> Vec<u8> {
        let time = match version {
            0 => u32::try_from(seconds).unwrap().to_be_bytes().to_vec(),
            _ => seconds.to_be_bytes().to_vec(),
        };
        atom(
            b"mvhd",
            &[&[version, 0, 0, 0][..], &time, &time, &[0; 80]].concat(),
        )
    }

    // seconds from 1904 to 2026-11-01 16:52:52 UTC
    const SECONDS_1904: u64 = 3_876_396_772;

    #[test]
    fn mvhd_of_both_versions_and_a_camera_without_a_clock() {
        let moov = |m: Vec<u8>| [atom(b"ftyp", b"isom"), atom(b"moov", &m)].concat();
        let stamp = |m: Vec<u8>| recorded(&moov(m).as_slice()).stamp;
        let at = Some(utc(2026, 11, 1, 16, 52, 52));
        assert_eq!(stamp(mvhd(0, SECONDS_1904)), at);
        assert_eq!(stamp(mvhd(1, SECONDS_1904)), at);
        assert_eq!(stamp(mvhd(0, 0)), None);
        // 1904-01-02: no clock set
        assert_eq!(stamp(mvhd(0, 86_400)), None);
    }

    #[test]
    fn a_box_of_64_bits_and_moov_at_the_end() {
        let mdat = [
            &1u32.to_be_bytes()[..],
            b"mdat",
            &24u64.to_be_bytes(),
            &[0; 8],
        ]
        .concat();
        let file = [
            atom(b"ftyp", b"isom"),
            mdat,
            atom(b"moov", &mvhd(0, SECONDS_1904)),
        ]
        .concat();
        assert_eq!(
            recorded(&file.as_slice()).stamp,
            Some(utc(2026, 11, 1, 16, 52, 52))
        );
    }

    fn quicktime_meta(full_box: bool, date: &str) -> Vec<u8> {
        let key = |name: &str| {
            let size = u32::try_from(8 + name.len()).unwrap();
            [&size.to_be_bytes()[..], b"mdta", name.as_bytes()].concat()
        };
        let keys = atom(
            b"keys",
            &[
                &[0, 0, 0, 0, 0, 0, 0, 2][..],
                &key("com.apple.quicktime.make"),
                &key("com.apple.quicktime.creationdate"),
            ]
            .concat(),
        );
        let data = |value: &str| {
            atom(
                b"data",
                &[&[0, 0, 0, 1, 0, 0, 0, 0][..], value.as_bytes()].concat(),
            )
        };
        let ilst = atom(
            b"ilst",
            &[
                atom(&1u32.to_be_bytes(), &data("Apple")),
                atom(&2u32.to_be_bytes(), &data(date)),
            ]
            .concat(),
        );
        let hdlr = atom(b"hdlr", &[&[0; 8][..], b"mdta", &[0; 13]].concat());
        let version: &[u8] = if full_box { &[0, 0, 0, 0] } else { &[] };
        atom(b"meta", &[version, &hdlr, &keys, &ilst].concat())
    }

    #[test]
    fn creationdate_in_udta_and_in_a_meta_of_iso() {
        let at = Some(in_rome(2026, 11, 1, 17, 52, 52));
        let zoned = |moov: Vec<u8>| recorded(&atom(b"moov", &moov).as_slice()).zoned;
        let meta = quicktime_meta(true, "2026-11-01T17:52:52+0100");
        assert_eq!(zoned(meta.clone()), at);
        assert_eq!(zoned(atom(b"udta", &meta)), at);
    }

    #[test]
    fn the_ways_of_writing_the_zone() {
        let at = Some(in_rome(2026, 11, 1, 17, 52, 52));
        assert_eq!(parse_date("2026-11-01T17:52:52+0100"), at);
        assert_eq!(parse_date("2026-11-01T17:52:52+01:00"), at);
        assert_eq!(
            parse_date("2026-11-01T17:52:52.250+0100").map(|d| d.timestamp()),
            at.map(|d| d.timestamp())
        );
        assert_eq!(
            parse_date("2026-11-01T16:52:52Z").map(|d| d.to_utc()),
            Some(utc(2026, 11, 1, 16, 52, 52))
        );
        assert_eq!(parse_date("2026-11-01T17:52:52+0100\0"), at);
        // without the zone: not a time with its zone
        assert_eq!(parse_date("2026-11-01T17:52:52"), None);
        assert_eq!(parse_date("2026-11-01"), None);
    }

    #[test]
    fn a_creationdate_of_another_type_is_not_read() {
        let mut meta = quicktime_meta(false, "2026-11-01T17:52:52+0100");
        // the type of the second `data` made 0 (binary)
        let at = meta
            .windows(8)
            .rposition(|w| w == [0, 0, 0, 1, 0, 0, 0, 0])
            .unwrap();
        meta[at + 3] = 0;
        assert_eq!(recorded(&atom(b"moov", &meta).as_slice()).zoned, None);
    }
}
