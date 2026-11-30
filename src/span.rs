// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub col: usize,
}

impl Span {
    pub fn new(start: usize, end: usize, line: usize, col: usize) -> Self {
        Self {
            start,
            end,
            line,
            col,
        }
    }

    pub fn dummy() -> Self {
        Self {
            start: 0,
            end: 0,
            line: 1,
            col: 1,
        }
    }

    pub fn merge(self, other: Span) -> Span {
        if self.start <= other.start {
            Span {
                start: self.start,
                end: self.end.max(other.end),
                line: self.line,
                col: self.col,
            }
        } else {
            Span {
                start: other.start,
                end: self.end.max(other.end),
                line: other.line,
                col: other.col,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceSegment {
    pub file: String,
    pub merged_start_line: usize,
    pub line_count: usize,
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub content: String,
    pub segments: Vec<SourceSegment>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            segments: Vec::new(),
        }
    }

    pub fn with_segments(
        name: impl Into<String>,
        content: impl Into<String>,
        segments: Vec<SourceSegment>,
    ) -> Self {
        Self {
            name: name.into(),
            content: content.into(),
            segments,
        }
    }

    pub fn locate_line(&self, merged_line: usize) -> (&str, usize) {
        if merged_line == 0 || self.segments.is_empty() {
            return (&self.name, merged_line);
        }
        for seg in &self.segments {
            if merged_line >= seg.merged_start_line
                && merged_line < seg.merged_start_line + seg.line_count
            {
                return (&seg.file, merged_line - seg.merged_start_line + 1);
            }
        }
        (&self.name, merged_line)
    }

    pub fn line_text(&self, line: usize) -> Option<&str> {
        if line == 0 {
            return None;
        }
        self.content
            .split('\n')
            .nth(line - 1)
            .map(|s| s.strip_suffix('\r').unwrap_or(s))
    }

    pub fn end_col_for_span(&self, span: Span) -> usize {
        if span.end <= span.start {
            return span.col + 1;
        }
        if let Some(line_str) = self.line_text(span.line) {
            let line_start_offset = self
                .content
                .split('\n')
                .take(span.line.saturating_sub(1))
                .map(|l| l.len() + 1)
                .sum::<usize>();
            let line_end_offset = line_start_offset + line_str.len();
            let clamped_end = span.end.min(line_end_offset);
            if clamped_end <= span.start {
                return span.col + 1;
            }
            let slice = self
                .content
                .get(span.start..clamped_end)
                .unwrap_or("");
            let chars = slice.chars().count().max(1);
            span.col + chars
        } else {
            span.col + (span.end - span.start).max(1)
        }
    }
}
