/// The rolling scanner and the density sampler both search for `<`. Let
/// memchr dispatch to the platform's vectorized search and count routines.
#[derive(Debug, Clone, Copy)]
pub struct BlockClassifier {
    accelerated: bool,
}

impl Default for BlockClassifier {
    fn default() -> Self {
        // Keep the indexer's existing backend selection on each platform.
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        let accelerated = std::arch::is_x86_feature_detected!("ssse3");
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        let accelerated = cfg!(target_arch = "aarch64");

        Self { accelerated }
    }
}

impl BlockClassifier {
    #[inline]
    pub fn is_accelerated(&self) -> bool {
        self.accelerated
    }

    #[inline]
    pub(crate) fn count_less_than(&self, source: &[u8]) -> usize {
        memchr::memchr_iter(b'<', source).count()
    }

    #[inline]
    pub fn find_less_than(&self, source: &[u8], from: usize) -> Option<usize> {
        // Adjacent tags need no search.
        if source.get(from) == Some(&b'<') {
            return Some(from);
        }
        crate::reader::find_byte(source, from, b'<')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_less_than_panics_past_the_end_instead_of_loading() {
        let classifier = BlockClassifier::default();
        let source = [b'<'; 16];
        assert_eq!(classifier.find_less_than(&source, 16), None);
        for from in [17, usize::MAX - 15, usize::MAX] {
            let result = std::panic::catch_unwind(|| classifier.find_less_than(&source, from));
            assert!(result.is_err(), "from={from}");
        }
    }

    #[test]
    fn count_less_than_matches_scalar_across_block_boundaries() {
        let bytes: Vec<_> = (0..=255u8).cycle().take(1024).collect();
        let classifier = BlockClassifier::default();
        for from in 0..=bytes.len() {
            let tail = &bytes[from..];
            let expected = tail.iter().filter(|&&b| b == b'<').count();
            assert_eq!(classifier.count_less_than(tail), expected);
        }
    }

    #[test]
    fn selected_backend_finds_less_than_from_every_offset() {
        let bytes = b"ordinary > '= text before <tag> and another <tag>";
        let classifier = BlockClassifier::default();
        for from in 0..=bytes.len() {
            let expected = bytes[from..]
                .iter()
                .position(|&byte| byte == b'<')
                .map(|offset| from + offset);
            assert_eq!(
                classifier.find_less_than(bytes, from),
                expected,
                "from={from}"
            );
        }
    }
}
