//! Shared structural retention only; each cache owns its other invalidation rules.
use yu_core::TextRange;
use yu_markdown::{BlockKind, MarkdownDocument};

/// Preserve entry order and match the exact projected block, including the
/// revision-sensitive TOC context. Revision and payload checks stay at callers.
pub(crate) fn retain_blocks<T>(
    entries: &mut Vec<T>,
    markdown: &MarkdownDocument,
    key: impl Fn(&T) -> (TextRange, BlockKind, u64),
) -> u64 {
    let before = entries.len();
    let blocks = markdown.blocks();
    entries.retain(|entry| {
        let (range, kind, context_key) = key(entry);
        blocks
            .block_index_for_offset(range.start())
            .and_then(|index| blocks.get(index))
            .is_some_and(|block| {
                block.range() == range
                    && block.kind() == kind
                    && context_key == markdown.presentation_context_key(block.range())
            })
    });
    before.saturating_sub(entries.len()) as u64
}
