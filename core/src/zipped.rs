//! The zip archives in memory, written and read: the backups, the exports
//! of the database, the uploads of the statistics.

use crate::errors::{AppError, IOError};
use std::io::{Cursor, Read, Write};
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::FileOptions};

fn zip_error(e: ZipError) -> AppError {
    AppError::IO(IOError::from(e))
}

fn io_error(e: std::io::Error) -> AppError {
    AppError::IO(IOError::from(e))
}

/// The files zipped, in their order.
pub(crate) fn zip_files(
    files: &[(String, Vec<u8>)],
    compression: CompressionMethod,
) -> Result<Vec<u8>, AppError> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file::<_, ()>(
            name.as_str(),
            FileOptions::default()
                .compression_method(compression)
                .large_file(data.len() >= u32::MAX as usize),
        )
        .map_err(zip_error)?;
        zip.write_all(data).map_err(io_error)?;
    }
    zip.finish().map(Cursor::into_inner).map_err(zip_error)
}

/// The files of a zip from who knows where, by name: not one with two
/// files of the same name (`unzip` reads the last), or whose headers don't
/// agree.
pub(crate) fn unzip_checked(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>, AppError> {
    ZipArchive::new(Cursor::new(zip))
        .and_then(|mut archive| archive.validate_header_consistency())
        .map_err(zip_error)?;
    unzip(zip)
}

/// The files of a zip, by name.
pub(crate) fn unzip(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>, AppError> {
    let mut archive = ZipArchive::new(Cursor::new(zip)).map_err(zip_error)?;
    let mut files = Vec::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(zip_error)?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(io_error)?;
        let name = file.name().map_err(zip_error)?.to_string();
        files.push((name, data));
    }
    files.sort();
    Ok(files)
}
