//! Read ZIP entries in memory. Bounds are applied before decompression.
use super::{Files, Result, check, path_name, text};
use flate2::{Decompress, FlushDecompress, Status};
use std::collections::HashSet;

fn word(data: &[u8], offset: usize) -> usize {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap()) as usize
}
fn dword(data: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize
}
pub(super) fn read(data: &[u8]) -> Result<Files> {
    let end = data
        .len()
        .checked_sub(22)
        .and_then(|last| {
            (data.len().saturating_sub(65557)..=last)
                .rev()
                .find(|&i| dword(data, i) == 0x06054b50)
        })
        .ok_or("huggingmath_bundle_invalid_zip")?;
    check(data.len() == end + 22 + word(data, end + 20), "invalid_zip")?;
    let entries = word(data, end + 10);
    let start = dword(data, end + 16);
    check(
        word(data, end + 4) == 0
            && word(data, end + 6) == 0
            && word(data, end + 8) == entries
            && entries <= 2048
            && start + dword(data, end + 12) == end,
        "invalid_zip_directory",
    )?;
    let mut cursor = start;
    let mut total = 0;
    let mut seen = HashSet::new();
    let mut files = Files::new();
    for _ in 0..entries {
        check(
            cursor + 46 <= end && dword(data, cursor) == 0x02014b50,
            "invalid_zip_entry",
        )?;
        let flags = word(data, cursor + 8);
        let method = word(data, cursor + 10);
        let crc = dword(data, cursor + 16);
        let packed = dword(data, cursor + 20);
        let size = dword(data, cursor + 24);
        let namesize = word(data, cursor + 28);
        let next = cursor + 46 + namesize + word(data, cursor + 30) + word(data, cursor + 32);
        let mode = dword(data, cursor + 38) >> 16;
        let local = dword(data, cursor + 42);
        check(next <= end, "invalid_zip_entry")?;
        let name = text(&data[cursor + 46..cursor + 46 + namesize])?;
        let directory = name.ends_with('/');
        path_name(name.strip_suffix('/').unwrap_or(name))?;
        check(seen.insert(name), "duplicate_zip_path")?;
        let kind = mode & 0o170000;
        check(
            flags & 1 == 0
                && matches!(method, 0 | 8)
                && (kind == 0 || kind == if directory { 0o040000 } else { 0o100000 }),
            "unsupported_zip_entry",
        )?;
        check(
            local + 30 <= start
                && dword(data, local) == 0x04034b50
                && word(data, local + 8) == method
                && word(data, local + 6) == flags,
            "invalid_zip_local_header",
        )?;
        let name_end = local + 30 + word(data, local + 26);
        let offset = name_end + word(data, local + 28);
        check(
            offset + packed <= start && &data[local + 30..name_end] == name.as_bytes(),
            "invalid_zip_local_header",
        )?;
        cursor = next;
        if directory {
            check(size == 0, "invalid_zip_directory")?;
            continue;
        }
        check(size <= super::limit(name), "file_too_large")?;
        total += size;
        check(
            total <= super::MAX_TOTAL && files.len() <= super::MAX_FILES,
            "bundle_too_large",
        )?;
        let compressed = &data[offset..offset + packed];
        let bytes = if method == 0 {
            check(packed == size, "zip_crc_or_size_mismatch")?;
            compressed.to_vec()
        } else {
            let mut decoded = vec![0; size + 1];
            let mut decoder = Decompress::new(false);
            let status = decoder
                .decompress(compressed, &mut decoded, FlushDecompress::Finish)
                .map_err(|e| e.to_string())?;
            check(
                status == Status::StreamEnd && decoder.total_out() == size as u64,
                "zip_crc_or_size_mismatch",
            )?;
            decoded.truncate(size);
            decoded
        };
        check(
            bytes.len() == size && crc32fast::hash(&bytes) as usize == crc,
            "zip_crc_or_size_mismatch",
        )?;
        files.insert(name.to_owned(), bytes);
    }
    check(cursor == end, "invalid_zip_directory")?;
    Ok(files)
}

/// Match the store-only export format, including MS-DOS timestamps and Unix file modes.
pub(super) fn write(files: &Files) -> Result<Vec<u8>> {
    let size = 22
        + files
            .iter()
            .map(|(name, data)| 76 + 2 * name.len() + data.len())
            .sum::<usize>();
    check(size <= super::MAX_ZIP, "zip_too_large")?;
    let files = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect::<Vec<_>>();
    Ok(crate::stored_zip::write(&files, 33, 0))
}
