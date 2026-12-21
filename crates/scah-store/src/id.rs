/// A row index. Stores hold at most `u32::MAX` rows.
#[derive(Copy, Clone, Debug, PartialEq, PartialOrd)]
pub struct ElementId(pub(crate) u32);

impl ElementId {
    #[inline(always)]
    pub fn index(&self) -> usize {
        self.0 as usize
    }
}

/// `u32::MAX`, which is never a row.
impl Default for ElementId {
    fn default() -> Self {
        Self(u32::MAX)
    }
}

impl From<usize> for ElementId {
    #[inline]
    fn from(value: usize) -> Self {
        Self(u32::try_from(value).expect("store rows fit in u32"))
    }
}

impl From<ElementId> for usize {
    #[inline]
    fn from(value: ElementId) -> Self {
        value.0 as usize
    }
}
