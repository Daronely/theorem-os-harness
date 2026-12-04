/// Most positions in Lean files are ASCII. Store only points where the UTF-8
/// and UTF-16 widths diverge, so a sequence of edits can share the same index.
pub struct Offsets {
    shifts: Vec<(usize, usize)>,
    units: usize,
}
impl Offsets {
    pub fn new(text: &str) -> Self {
        let mut units = 0;
        let mut shifts = vec![(0, 0)];
        for (byte, c) in text.char_indices() {
            units += c.len_utf16();
            if c.len_utf16() != c.len_utf8() {
                shifts.push((units, byte + c.len_utf8() - units));
            }
        }
        Self { shifts, units }
    }
    pub fn byte(&self, units: usize) -> Result<usize, String> {
        if units > self.units {
            return Err("math_task_source_offset_invalid".into());
        }
        let end = self.shifts.partition_point(|(i, _)| *i <= units);
        Ok(units + self.shifts[end - 1].1)
    }
    pub fn units(&self, byte: usize) -> usize {
        let end = self
            .shifts
            .partition_point(|(units, shift)| units + shift <= byte);
        byte - self.shifts[end - 1].1
    }
}
