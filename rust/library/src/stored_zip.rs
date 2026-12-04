//! Store-only ZIP exports with UTF-8 paths and regular Unix file modes.
/// Write the entries in the supplied order, with the same DOS timestamp for every member.
pub fn write(files: &[(&str, &[u8])], day: u16, time: u16) -> Vec<u8> {
    let mut zip = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in files {
        let crc = crc32fast::hash(data);
        let offset = zip.len() as u32;
        let u16_at = |v: &mut [u8], index: usize, n: u16| {
            v[index..index + 2].copy_from_slice(&n.to_le_bytes())
        };
        let u32_at = |v: &mut [u8], index: usize, n: u32| {
            v[index..index + 4].copy_from_slice(&n.to_le_bytes())
        };
        let mut header = [0u8; 30];
        let mut record = [0u8; 46];
        u32_at(&mut header, 0, 0x04034b50);
        u16_at(&mut header, 4, 20);
        u16_at(&mut header, 6, 0x800);
        u16_at(&mut header, 10, time);
        u16_at(&mut header, 12, day);
        u32_at(&mut header, 14, crc);
        u32_at(&mut header, 18, data.len() as u32);
        u32_at(&mut header, 22, data.len() as u32);
        u16_at(&mut header, 26, name.len() as u16);
        u32_at(&mut record, 0, 0x02014b50);
        u16_at(&mut record, 4, 0x0314);
        u16_at(&mut record, 6, 20);
        u16_at(&mut record, 8, 0x0800);
        u16_at(&mut record, 12, time);
        u16_at(&mut record, 14, day);
        u32_at(&mut record, 16, crc);
        u32_at(&mut record, 20, data.len() as u32);
        u32_at(&mut record, 24, data.len() as u32);
        u16_at(&mut record, 28, name.len() as u16);
        u32_at(&mut record, 38, 0o100644 << 16);
        u32_at(&mut record, 42, offset);
        zip.extend_from_slice(&header);
        zip.extend_from_slice(name.as_bytes());
        zip.extend_from_slice(data);
        central.extend_from_slice(&record);
        central.extend_from_slice(name.as_bytes());
    }
    let count = (files.len() as u16).to_le_bytes();
    let mut end = [0u8; 22];
    end[..4].copy_from_slice(&0x06054b50u32.to_le_bytes());
    end[8..10].copy_from_slice(&count);
    end[10..12].copy_from_slice(&count);
    end[12..16].copy_from_slice(&(central.len() as u32).to_le_bytes());
    end[16..20].copy_from_slice(&(zip.len() as u32).to_le_bytes());
    zip.extend(central);
    zip.extend(end);
    zip
}
