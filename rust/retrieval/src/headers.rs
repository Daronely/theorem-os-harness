pub(super) use theoremos_lean::declarations::{Text, named_headers as declarations, whitespace};
macro_rules! re {
    ($s:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*RE
    }};
}
pub(super) use re;
