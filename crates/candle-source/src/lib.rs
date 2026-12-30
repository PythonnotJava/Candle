//! Source files and byte spans used throughout the Candle compiler.

use std::sync::Arc;

/// Stable identifier assigned to a source file during one compiler session.
#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// Half-open UTF-8 byte range `[start, end)` inside a source file.
#[cfg_attr(feature = "native-cache", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(file: FileId, start: u32, end: u32) -> Self {
        Self { file, start, end }
    }

    pub const fn empty(file: FileId, offset: u32) -> Self {
        Self::new(file, offset, offset)
    }

    pub const fn len(self) -> u32 {
        self.end - self.start
    }

    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn join(self, other: Self) -> Option<Self> {
        (self.file == other.file).then(|| Self {
            file: self.file,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        })
    }
}

/// Immutable source file owned by the compiler session.
#[derive(Debug, Clone)]
pub struct SourceFile {
    id: FileId,
    name: Arc<str>,
    text: Arc<str>,
    line_starts: Arc<[u32]>,
}

impl SourceFile {
    pub fn new(id: FileId, name: impl Into<Arc<str>>, text: impl Into<Arc<str>>) -> Self {
        let text = text.into();
        let mut line_starts = vec![0];
        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push((index + 1) as u32);
            }
        }

        Self {
            id,
            name: name.into(),
            text,
            line_starts: line_starts.into(),
        }
    }

    pub const fn id(&self) -> FileId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn span(&self) -> Span {
        Span::new(self.id, 0, self.text.len() as u32)
    }

    pub fn slice(&self, span: Span) -> Option<&str> {
        if span.file != self.id {
            return None;
        }
        self.text.get(span.start as usize..span.end as usize)
    }

    /// Returns one-based `(line, column)` where column counts Unicode scalar values.
    pub fn line_column(&self, offset: u32) -> Option<(usize, usize)> {
        if offset as usize > self.text.len() || !self.text.is_char_boundary(offset as usize) {
            return None;
        }

        let line_index = self.line_starts.partition_point(|&start| start <= offset) - 1;
        let line_start = self.line_starts[line_index] as usize;
        let column = self.text[line_start..offset as usize].chars().count() + 1;
        Some((line_index + 1, column))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_unicode_line_and_column() {
        let file = SourceFile::new(FileId(0), "test.candle", "a\n烛光");
        assert_eq!(file.line_column(2), Some((2, 1)));
        assert_eq!(file.line_column(5), Some((2, 2)));
    }

    #[test]
    fn slices_only_matching_files() {
        let file = SourceFile::new(FileId(1), "test.candle", "alias value = 1;");
        assert_eq!(file.slice(Span::new(FileId(1), 0, 5)), Some("alias"));
        assert_eq!(file.slice(Span::new(FileId(2), 0, 5)), None);
    }
}
