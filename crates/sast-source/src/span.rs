use std::ops::Range;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct FileId(pub u32);

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ExpansionId(pub u32);

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TextRange {
    pub start: u32,
    pub end: u32,
}

impl TextRange {
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    pub const fn empty(offset: u32) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    pub const fn len(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub const fn contains(&self, offset: u32) -> bool {
        self.start <= offset && offset < self.end
    }

    pub fn cover(&self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub fn to_usize_range(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    pub fn slice<'a>(&self, source: &'a str) -> &'a str {
        &source[self.to_usize_range()]
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TextSpan {
    pub file_id: FileId,
    pub range: TextRange,
    pub expansion: Option<ExpansionId>,
}

impl TextSpan {
    pub const fn raw(file_id: FileId, range: TextRange) -> Self {
        Self {
            file_id,
            range,
            expansion: None,
        }
    }

    pub const fn expanded(file_id: FileId, range: TextRange, expansion: ExpansionId) -> Self {
        Self {
            file_id,
            range,
            expansion: Some(expansion),
        }
    }

    pub fn cover(&self, other: Self) -> Self {
        debug_assert_eq!(self.file_id, other.file_id);
        Self {
            file_id: self.file_id,
            range: self.range.cover(other.range),
            expansion: if self.expansion == other.expansion {
                self.expansion
            } else {
                None
            },
        }
    }
}
