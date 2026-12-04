const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub struct Decoder {
    partial: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, mut chunk: &[u8]) -> (Vec<Vec<u8>>, bool) {
        let mut frames = Vec::new();
        while !chunk.is_empty() {
            let newline = chunk.iter().position(|b| *b == b'\n');
            let end = newline.unwrap_or(chunk.len());
            if end > LIMIT - self.partial.len() {
                self.partial = Vec::new();
                return (frames, true);
            }
            self.partial.extend_from_slice(&chunk[..end]);
            if newline.is_none() {
                break;
            }
            frames.push(std::mem::take(&mut self.partial));
            chunk = &chunk[end + 1..];
        }
        (frames, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_limit_can_end_in_a_split_utf8_character() {
        let mut decoder = Decoder::default();
        let mut line = vec![b' '; LIMIT - 3];
        line.extend_from_slice("数".as_bytes());
        assert_eq!(decoder.push(&line[..LIMIT - 2]), (vec![], false));
        assert_eq!(decoder.push(&line[LIMIT - 2..]), (vec![], false));
        assert_eq!(
            decoder.push(b"\n\nx\r\n"),
            (vec![line, vec![], b"x\r".to_vec()], false)
        );
    }

    #[test]
    fn overflow_returns_preceding_frames_and_discards_incomplete_bytes() {
        let mut decoder = Decoder::default();
        let mut chunk = b"one\n\xff\n".to_vec();
        chunk.extend(vec![b'x'; LIMIT + 1]);
        chunk.extend_from_slice(b"\nlast\n");
        assert_eq!(
            decoder.push(&chunk),
            (vec![b"one".to_vec(), vec![0xff]], true)
        );
        assert!(decoder.partial.is_empty());
        assert_eq!(decoder.push(&chunk[6..LIMIT + 6]), (vec![], false));
        assert_eq!(decoder.push(b"x"), (vec![], true));
    }
}
