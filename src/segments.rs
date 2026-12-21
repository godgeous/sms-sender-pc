//! How many segments a message costs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentInfo {
    pub characters: usize,
    pub segments: usize,
    pub unicode: bool,
}

/// Anything above ASCII is sent as UCS-2. This never under-reports the cost.
pub fn requires_unicode(body: &str) -> bool {
    !body.is_ascii()
}

/// Counts in UTF-16 code units, which is what UCS-2 SMS counts.
pub fn measure(body: &str) -> SegmentInfo {
    let unicode = requires_unicode(body);
    let characters = body.encode_utf16().count();
    let (single, joined) = if unicode { (70, 67) } else { (160, 153) };
    let segments = match characters {
        0 => 0,
        n if n <= single => 1,
        n => n.div_ceil(joined),
    };
    SegmentInfo { characters, segments, unicode }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_depends_on_encoding() {
        assert_eq!(measure("").segments, 0);
        assert_eq!(measure(&"a".repeat(160)).segments, 1);
        assert_eq!(measure(&"a".repeat(161)).segments, 2);
        assert_eq!(measure(&"a".repeat(307)).segments, 3);
        assert_eq!(measure(&"é".repeat(70)).segments, 1);
        assert_eq!(measure(&"é".repeat(71)).segments, 2);
    }

    #[test]
    fn emoji_counts_two_units() {
        let info = measure("😀");
        assert_eq!((info.characters, info.unicode), (2, true));
    }
}
