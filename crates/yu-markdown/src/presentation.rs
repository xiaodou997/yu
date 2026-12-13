//! Hierarchical, source-backed document presentation. Containers come from
//! the syntax tree, never from guessed indentation in a rendering backend.

use yu_core::{ByteOffset, TextRange};
use yu_syntax::{NodeKind, Tree};
use yu_text::TextSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresentationKind {
    Document,
    Paragraph,
    /// An intentional empty paragraph between top-level blocks. Its source is
    /// one blank line; the surrounding separator lines remain unpresented.
    EmptyParagraph,
    Heading(u8),
    List {
        ordered: bool,
        tight: bool,
        start: u64,
    },
    ListItem,
    FootnoteDefinition,
    Quote,
    Code,
    Rule,
    Html,
    Reference,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationNode {
    pub kind: PresentationKind,
    pub source: TextRange,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub item_number: Option<u64>,
    context_key: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentationTree {
    nodes: Vec<PresentationNode>,
    leaves: Vec<usize>,
    footnotes: crate::FootnoteIndex,
}

impl PresentationTree {
    pub fn from_syntax(tree: Option<&Tree>, source: &TextSnapshot) -> Self {
        let mut result = Self::default();
        if let Some(tree) = tree {
            result.footnotes = crate::FootnoteIndex::from_syntax(tree, source);
            // Allocate for the document and its known top-level blocks in one
            // step. Nested containers and intentional blank paragraphs can grow it.
            if tree.kind() == NodeKind::Document {
                result.nodes.reserve_exact(tree.child_count() + 1);
                result.leaves.reserve_exact(tree.child_count());
            }
            result.append(tree, 0, None, source);
            result.append_empty_paragraphs(source);
        }
        result
    }

    /// Replace parser HTML leaves with source-backed flow leaves and list
    /// ancestry. This tree is paired with HtmlIndex's projected block sequence.
    pub(crate) fn with_html_regions(
        &self,
        regions: &[crate::html::HtmlRegion],
        source: &TextSnapshot,
    ) -> Self {
        use crate::html::{HtmlElementKind as H, HtmlFlowKind};
        use std::hash::{Hash, Hasher};
        let mut result = self.clone();
        let mut replaced = std::collections::HashSet::new();
        result.footnotes = self.footnotes.with_html_regions(regions, source);
        for region in regions {
            let Ok(model) = &region.model else { continue };
            let Some(old) = result.leaves.iter().copied().find(|&id| {
                result.nodes[id].kind == PresentationKind::Html
                    && result.nodes[id].source.start() >= region.source.start()
                    && result.nodes[id].source.end() <= region.source.end()
            }) else {
                continue;
            };
            let Some(parent) = result.nodes[old].parent else {
                continue;
            };
            let mut semantic_hash = std::collections::hash_map::DefaultHasher::new();
            for element in &model.resolution.elements {
                element
                    .as_ref()
                    .map(|e| format!("{:?}:{:?}", e.kind, e.attributes))
                    .hash(&mut semantic_hash);
            }
            let semantic_key = semantic_hash.finish();
            let mut roots = Vec::new();
            let mut containers = std::collections::HashMap::new();
            for part in &model.partitions {
                let mut ancestry = Vec::new();
                let mut owner = part.content.owner;
                while let Some(id) = owner {
                    ancestry.push(id);
                    owner = model.fragment.nodes[id].parent;
                }
                ancestry.reverse();
                let mut current = parent;
                for html_id in ancestry {
                    let Some(element) = &model.resolution.elements[html_id] else {
                        continue;
                    };
                    let tight = !model.fragment.nodes[html_id].children.iter().any(|&item| {
                        model.fragment.nodes[item].children.iter().any(|&child| {
                            model.resolution.elements[child]
                                .as_ref()
                                .is_some_and(|e| e.kind == H::Paragraph)
                        })
                    });
                    let kind = match element.kind {
                        H::UnorderedList => PresentationKind::List {
                            ordered: false,
                            tight,
                            start: 1,
                        },
                        H::OrderedList => PresentationKind::List {
                            ordered: true,
                            tight,
                            start: element.attributes.start.unwrap_or(1),
                        },
                        H::ListItem => PresentationKind::ListItem,
                        _ => continue,
                    };
                    if let Some(&existing) = containers.get(&html_id) {
                        current = existing;
                        continue;
                    }
                    let item_number = match (kind, result.nodes[current].kind) {
                        (
                            PresentationKind::ListItem,
                            PresentationKind::List {
                                ordered: true,
                                start,
                                ..
                            },
                        ) => {
                            Some(start.saturating_add(result.nodes[current].children.len() as u64))
                        }
                        _ => None,
                    };
                    let id = result.nodes.len();
                    let mut hash = std::collections::hash_map::DefaultHasher::new();
                    result.nodes[current].context_key.hash(&mut hash);
                    kind.hash(&mut hash);
                    item_number.hash(&mut hash);
                    result.nodes.push(PresentationNode {
                        kind,
                        source: model.fragment.nodes[html_id].source,
                        parent: Some(current),
                        children: Vec::new(),
                        item_number,
                        context_key: hash.finish(),
                    });
                    if current == parent {
                        roots.push(id);
                    } else {
                        result.nodes[current].children.push(id);
                    }
                    containers.insert(html_id, id);
                    current = id;
                }
                let kind = match part.content.kind {
                    HtmlFlowKind::Paragraph => PresentationKind::Paragraph,
                    HtmlFlowKind::Heading(level) => PresentationKind::Heading(level),
                    HtmlFlowKind::Table | HtmlFlowKind::Source => PresentationKind::Html,
                };
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                result.nodes[current].context_key.hash(&mut hash);
                kind.hash(&mut hash);
                if matches!(kind, PresentationKind::Heading(_)) {
                    (current == parent
                        && result.nodes[parent].kind == PresentationKind::Document
                        && roots.is_empty()
                        && result.nodes[parent].children.first() == Some(&old))
                    .hash(&mut hash);
                }
                // Include ancestor attributes and diagnostics: changing a tag
                // outside the leaf changes its projection even at the same text.
                semantic_key.hash(&mut hash);
                let id = result.nodes.len();
                result.nodes.push(PresentationNode {
                    kind,
                    source: part.source,
                    parent: Some(current),
                    children: Vec::new(),
                    item_number: None,
                    context_key: hash.finish(),
                });
                if current == parent {
                    roots.push(id);
                } else {
                    result.nodes[current].children.push(id);
                }
                result.leaves.push(id);
            }
            result.leaves.retain(|&id| id != old);
            replaced.insert(old);
            if let Some(position) = result.nodes[parent]
                .children
                .iter()
                .position(|&id| id == old)
            {
                result.nodes[parent]
                    .children
                    .splice(position..=position, roots);
            }
        }
        if !replaced.is_empty() {
            let mut mapping = vec![0; result.nodes.len()];
            let mut next = 0;
            for (id, mapped) in mapping.iter_mut().enumerate() {
                if !replaced.contains(&id) {
                    *mapped = next;
                    next += 1;
                }
            }
            result.nodes = result
                .nodes
                .into_iter()
                .enumerate()
                .filter_map(|(id, mut node)| {
                    if replaced.contains(&id) {
                        return None;
                    }
                    node.parent = node.parent.map(|parent| mapping[parent]);
                    for child in &mut node.children {
                        *child = mapping[*child];
                    }
                    Some(node)
                })
                .collect();
            for leaf in &mut result.leaves {
                *leaf = mapping[*leaf];
            }
        }
        result
            .leaves
            .sort_by_key(|&id| result.nodes[id].source.start());
        // An edit outside an HTML table can renumber its notes (and vice versa).
        // Invalidate reference/definition leaves, not the whole document root.
        for &id in &result.leaves {
            let node = &mut result.nodes[id];
            if result.footnotes.has_reference(node.source)
                || result.footnotes.definitions().iter().any(|definition| {
                    definition.source.start() < node.source.end()
                        && node.source.start() < definition.source.end()
                })
            {
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                node.context_key.hash(&mut hash);
                result.footnotes.fingerprint().hash(&mut hash);
                node.context_key = hash.finish();
            }
        }
        result
    }

    fn append_empty_paragraphs(&mut self, source: &TextSnapshot) {
        let Some(root) = self
            .nodes
            .iter()
            .position(|node| node.kind == PresentationKind::Document)
        else {
            return;
        };
        let original = std::mem::take(&mut self.nodes[root].children);
        let mut children = Vec::with_capacity(original.len());
        for (index, &id) in original.iter().enumerate() {
            children.push(id);
            let start = self.nodes[id].source.start().get() as usize;
            let end = original
                .get(index + 1)
                .map_or(source.len_bytes().get() as usize, |next| {
                    self.nodes[*next].source.start().get() as usize
                });
            if end as u64 <= self.nodes[id].source.end().get() {
                continue;
            }
            let newlines = trailing_newlines(source, start, end);
            // Two or three newlines only separate blocks. Each additional pair
            // represents an empty paragraph, not two independently tall rows.
            for line in (2..newlines.len().saturating_sub(1)).step_by(2) {
                let range = TextRange::new(
                    ByteOffset::new((newlines[line - 1] + 1) as u64),
                    ByteOffset::new((newlines[line] + 1) as u64),
                )
                .expect("ordered newline range");
                // Whitespace owned by a code/HTML/container node is not a
                // document-level separator, notably in an unfinished fence.
                if range.start() < self.nodes[id].source.end() {
                    continue;
                }
                let empty = self.nodes.len();
                self.nodes.push(PresentationNode {
                    kind: PresentationKind::EmptyParagraph,
                    source: range,
                    parent: Some(root),
                    children: Vec::new(),
                    item_number: None,
                    context_key: self.nodes[root].context_key ^ 0x656d707479706172,
                });
                self.leaves.push(empty);
                children.push(empty);
            }
        }
        self.nodes[root].children = children;
        self.leaves.sort_by_key(|id| self.nodes[*id].source.start());
    }

    pub fn footnotes(&self) -> &crate::FootnoteIndex {
        &self.footnotes
    }

    pub fn nodes(&self) -> &[PresentationNode] {
        &self.nodes
    }

    fn append(&mut self, tree: &Tree, start: u32, parent: Option<usize>, source: &TextSnapshot) {
        let kind = match tree.kind() {
            NodeKind::Document => PresentationKind::Document,
            NodeKind::Blockquote => PresentationKind::Quote,
            NodeKind::BulletList | NodeKind::OrderedList => PresentationKind::List {
                ordered: tree.kind() == NodeKind::OrderedList,
                tight: !has_separating_blank_line(tree, start, source),
                start: ordered_start(tree, start, source),
            },
            NodeKind::ListItem => PresentationKind::ListItem,
            NodeKind::FootnoteDefinition => PresentationKind::FootnoteDefinition,
            NodeKind::Paragraph | NodeKind::Task | NodeKind::MathBlock => {
                PresentationKind::Paragraph
            }
            NodeKind::CodeBlock | NodeKind::FencedCode | NodeKind::FrontMatter => {
                PresentationKind::Code
            }
            NodeKind::HorizontalRule => PresentationKind::Rule,
            NodeKind::LinkReference => PresentationKind::Reference,
            NodeKind::HtmlBlock | NodeKind::CommentBlock | NodeKind::ProcessingInstructionBlock => {
                PresentationKind::Html
            }
            node if node.atx_heading_level().is_some() => {
                PresentationKind::Heading(node.atx_heading_level().expect("heading"))
            }
            NodeKind::SetextHeading1 => PresentationKind::Heading(1),
            NodeKind::SetextHeading2 => PresentationKind::Heading(2),
            _ => return,
        };
        let Some(range) = TextRange::new(
            ByteOffset::new(start as u64),
            ByteOffset::new(start as u64 + tree.len_bytes() as u64),
        ) else {
            return;
        };
        let id = self.nodes.len();
        let item_number = parent.and_then(|parent| {
            if kind != PresentationKind::ListItem {
                return None;
            }
            let list = &self.nodes[parent];
            match list.kind {
                PresentationKind::List {
                    ordered: true,
                    start,
                    ..
                } => Some(start.saturating_add(list.children.len() as u64)),
                _ => None,
            }
        });
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        parent.map(|id| self.nodes[id].context_key).hash(&mut hash);
        kind.hash(&mut hash);
        item_number.hash(&mut hash);
        if tree.kind() == NodeKind::FootnoteDefinition
            || (!tree.kind().is_block_context() && self.footnotes.has_reference(range))
        {
            self.footnotes.fingerprint().hash(&mut hash);
        }
        // A top-level heading changes its leading box margin when another
        // semantic block is inserted ahead of it. Invalidate only that node.
        if matches!(kind, PresentationKind::Heading(_)) {
            parent
                .is_some_and(|id| {
                    self.nodes[id].kind == PresentationKind::Document
                        && self.nodes[id].children.is_empty()
                })
                .hash(&mut hash);
        }
        self.nodes.push(PresentationNode {
            context_key: hash.finish(),
            item_number,
            kind,
            source: range,
            parent,
            children: Vec::new(),
        });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(id);
        }
        if !tree.kind().is_block_context() {
            self.leaves.push(id);
        }
        if tree.kind().is_block_context() {
            for index in 0..tree.child_count() {
                if let Some((child, offset)) = tree.child(index) {
                    self.append(child, start + offset, Some(id), source);
                }
            }
        }
    }

    /// Match a lossless layout block (which includes line prefixes/newlines)
    /// to its semantic leaf. Leaves are ordered and do not overlap.
    pub fn leaf_for_range(&self, range: TextRange) -> Option<usize> {
        let position = self
            .leaves
            .partition_point(|id| self.nodes[*id].source.end() <= range.start());
        self.leaves
            .get(position)
            .copied()
            .filter(|id| self.nodes[*id].source.start() < range.end())
    }

    /// Trailing container markers can extend beyond the last content leaf.
    /// They do not extend the visible box or its external margin.
    pub fn content_end(&self, id: usize) -> ByteOffset {
        let range = self.nodes[id].source;
        let end = self
            .leaves
            .partition_point(|leaf| self.nodes[*leaf].source.start() < range.end());
        end.checked_sub(1)
            .and_then(|index| self.leaves.get(index))
            .map(|leaf| &self.nodes[*leaf])
            .filter(|leaf| leaf.source.end() > range.start())
            .map_or(range.end(), |leaf| leaf.source.end())
    }

    /// Root-to-leaf ancestry, including containers whose marker precedes the
    /// leaf's own source start. No guessed source indentation enters geometry.
    pub fn path_for_range(&self, range: TextRange) -> Vec<usize> {
        let Some(leaf) = self.leaf_for_range(range) else {
            return Vec::new();
        };
        let mut path = Vec::new();
        let mut current = Some(leaf);
        while let Some(id) = current {
            path.push(id);
            current = self.nodes[id].parent;
        }
        path.reverse();
        path
    }

    /// Structural layout dependencies, excluding byte positions and sibling
    /// text. Renumbering or moving a paragraph into another container must
    /// invalidate it; an unrelated prefix insertion must not.
    pub fn context_key(&self, range: TextRange) -> u64 {
        self.leaf_for_range(range)
            .map_or(0, |id| self.nodes[id].context_key)
    }

    /// Only direct paragraphs of a tight list item lose paragraph margins.
    /// Paragraphs inside a nested quote keep their own block spacing.
    pub fn is_tight_paragraph(&self, leaf: usize) -> bool {
        let node = &self.nodes[leaf];
        if node.kind != PresentationKind::Paragraph {
            return false;
        }
        let Some(item) = node
            .parent
            .filter(|id| self.nodes[*id].kind == PresentationKind::ListItem)
        else {
            return false;
        };
        self.nodes[item].parent.is_some_and(|id| {
            matches!(
                self.nodes[id].kind,
                PresentationKind::List { tight: true, .. }
            )
        })
    }
}

/// The old forward scan discarded every newline before the last nonblank
/// byte. Seek to the interval's end and visit only that surviving suffix.
/// Keep byte-level LF/CR/space/tab semantics, including split CRLF chunks.
fn trailing_newlines(source: &TextSnapshot, start: usize, end: usize) -> Vec<usize> {
    let mut newlines = Vec::new();
    let mut end = end.min(source.len_bytes().get() as usize);
    if start >= end {
        return newlines;
    }
    let Ok(mut cursor) = source.chunk_cursor(ByteOffset::new(start as u64)) else {
        return newlines;
    };
    let Some(first) = cursor.next() else {
        return newlines;
    };
    // Most short block boundaries lie in the same chunk; avoid a second seek.
    let mut chunk = if first.end().get() as usize >= end {
        Some(first)
    } else {
        let offset = ByteOffset::new(end as u64);
        let Ok(mut cursor) = source.chunk_cursor(offset) else {
            // If end is inside a UTF-8 scalar, its preceding byte is not ASCII
            // whitespace and the forward scan would have cleared the suffix.
            return newlines;
        };
        cursor
            .next()
            .filter(|chunk| chunk.start() < offset)
            .or_else(|| source.chunk_before(offset).ok().flatten())
    };
    while let Some(part) = chunk {
        let base = part.start().get() as usize;
        let lo = start.saturating_sub(base);
        let hi = end.min(part.end().get() as usize).saturating_sub(base);
        if lo >= hi {
            break;
        }
        for (index, &byte) in part.text().as_bytes()[lo..hi].iter().enumerate().rev() {
            match byte {
                b'\n' => newlines.push(base + lo + index),
                b'\r' | b' ' | b'\t' => {}
                _ => {
                    newlines.reverse();
                    return newlines;
                }
            }
        }
        if base <= start {
            break;
        }
        end = base;
        chunk = source.chunk_before(part.start()).ok().flatten();
    }
    newlines.reverse();
    newlines
}

fn ordered_start(tree: &Tree, start: u32, source: &TextSnapshot) -> u64 {
    if tree.kind() != NodeKind::OrderedList {
        return 1;
    }
    for index in 0..tree.child_count() {
        let Some((item, item_offset)) = tree.child(index) else {
            continue;
        };
        if item.kind() != NodeKind::ListItem {
            continue;
        }
        for mark_index in 0..item.child_count() {
            let Some((mark, mark_offset)) = item.child(mark_index) else {
                continue;
            };
            if mark.kind() == NodeKind::ListMark {
                let begin = (start + item_offset + mark_offset) as usize;
                let end = begin + mark.len_bytes().saturating_sub(1) as usize;
                return TextRange::new(ByteOffset::new(begin as u64), ByteOffset::new(end as u64))
                    .and_then(|range| crate::reference::read_range(source, range))
                    // Reject a truncated range just as str::get did.
                    .filter(|bytes| bytes.len() == end - begin)
                    .and_then(|bytes| std::str::from_utf8(&bytes).ok()?.parse().ok())
                    .unwrap_or(1);
            }
        }
    }
    1
}

fn has_separating_blank_line(tree: &Tree, start: u32, source: &TextSnapshot) -> bool {
    let mut previous_end = None;
    for index in 0..tree.child_count() {
        let Some((child, offset)) = tree.child(index) else {
            continue;
        };
        if !child.kind().is_block() {
            continue;
        }
        let begin = (start + offset) as usize;
        // LF prefix counts avoid reading the gap or flattening the source.
        // Invalid endpoints and reversed ranges still count as an empty gap.
        if let Some(end) = previous_end
            && let (Ok(from), Ok(to)) = (
                source.line_index(ByteOffset::new(end as u64)),
                source.line_index(ByteOffset::new(begin as u64)),
            )
            && to.get().saturating_sub(from.get()) > 1
        {
            return true;
        }
        if child.kind() == NodeKind::ListItem
            && has_separating_blank_line(child, start + offset, source)
        {
            return true;
        }
        previous_end = Some(begin + child.len_bytes() as usize);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use yu_text::TextBuffer;

    #[test]
    fn trailing_newlines_match_forward_scan_across_chunk_boundaries() {
        fn expected(text: &str, start: usize, end: usize) -> Vec<usize> {
            let end = end.min(text.len());
            let mut newlines = Vec::new();
            if start >= end || !text.is_char_boundary(start) {
                return newlines;
            }
            for (index, &byte) in text.as_bytes()[start..end].iter().enumerate() {
                match byte {
                    b'\n' => newlines.push(start + index),
                    b'\r' | b' ' | b'\t' => {}
                    _ => newlines.clear(),
                }
            }
            newlines
        }
        let small = "羽\r\n \t\r\n\n🙂\n\n \n\t";
        let snapshot = TextBuffer::new(small).snapshot();
        for start in 0..=small.len() + 1 {
            for end in 0..=small.len() + 1 {
                assert_eq!(
                    trailing_newlines(&snapshot, start, end),
                    expected(small, start, end),
                    "{start}..{end}"
                );
            }
        }

        let mut large = "羽🙂 body\r\n".repeat(2_000);
        let body_end = large.len();
        large.push_str(&" \t\r\n".repeat(2_000));
        let whitespace_end = large.len();
        large.push_str("后\n\n");
        let snapshot = TextBuffer::new(large.as_str()).snapshot();
        let chunks = snapshot.chunks().collect::<Vec<_>>();
        assert!(chunks.len() > 1);
        let mut probes = vec![0, body_end, whitespace_end, large.len(), whitespace_end + 1];
        for chunk in chunks {
            let at = chunk.start().get() as usize;
            if at >= body_end && at <= whitespace_end {
                probes.push(at);
                probes.push(at.saturating_add(1));
            }
        }
        for end in probes {
            for start in [0, body_end, body_end + 1, whitespace_end] {
                assert_eq!(
                    trailing_newlines(&snapshot, start, end),
                    expected(&large, start, end),
                    "{start}..{end}"
                );
            }
        }
        assert_eq!(
            yu_text::retained_snapshot_stats(std::slice::from_ref(&snapshot))
                .materialized_buffers(),
            0
        );
    }

    #[test]
    fn first_heading_context_changes_without_invalidating_later_headings() {
        fn heading_keys(text: &str) -> Vec<u64> {
            let source = TextBuffer::new(text).snapshot();
            let parsed = crate::parse(&source);
            parsed
                .presentation()
                .nodes()
                .iter()
                .filter(|node| matches!(node.kind, PresentationKind::Heading(_)))
                .map(|node| node.context_key)
                .collect()
        }
        let original = heading_keys("# first\n\nbody\n\n# later\n");
        let prefixed = heading_keys("prefix\n\n# first\n\nbody\n\n# later\n");
        let blank_prefixed = heading_keys("\n\n# first\n\nbody\n\n# later\n");
        assert_ne!(original[0], prefixed[0], "first-heading margin changed");
        assert_eq!(original[1], prefixed[1], "unrelated heading stays cached");
        assert_eq!(
            original, blank_prefixed,
            "source blank lines add no visible block"
        );
    }

    #[test]
    fn intentional_empty_paragraphs_preserve_separator_source_ranges() {
        for breaks in 2..=8 {
            let text = format!("before{}after\n", "\n".repeat(breaks));
            let source = TextBuffer::new(&text).snapshot();
            let parsed = crate::parse(&source);
            let tree = parsed.presentation();
            let empty: Vec<_> = tree
                .nodes()
                .iter()
                .filter(|node| node.kind == PresentationKind::EmptyParagraph)
                .collect();
            assert_eq!(empty.len(), breaks / 2 - 1, "{text:?}");
            for node in empty {
                assert_eq!(
                    &text[node.source.start().get() as usize..node.source.end().get() as usize],
                    "\n"
                );
                let leaf = tree.leaf_for_range(node.source).expect("source mapping");
                assert_eq!(tree.nodes()[leaf].kind, PresentationKind::EmptyParagraph);
            }
            assert_eq!(source.as_str(), text);
        }
        let source = TextBuffer::new("```\na\n\n\n\nb\n```\n").snapshot();
        assert!(
            !crate::parse(&source)
                .presentation()
                .nodes()
                .iter()
                .any(|node| node.kind == PresentationKind::EmptyParagraph)
        );
        for text in ["```\na\n\n\n\n", "~~~\na\n\n\n\n"] {
            let source = TextBuffer::new(text).snapshot();
            let parsed = crate::parse(&source);
            assert!(
                !parsed
                    .presentation()
                    .nodes()
                    .iter()
                    .any(|node| node.kind == PresentationKind::EmptyParagraph),
                "{text:?}"
            );
        }
    }

    #[test]
    fn containers_preserve_nested_parents_and_list_spacing_semantics() {
        let source = TextBuffer::new(
            "> - first\n>   - child\n> - last\n\n- loose\n\n  second paragraph\n\n- end\n",
        )
        .snapshot();
        let parsed = crate::parse(&source);
        let nodes = parsed.presentation().nodes();
        assert!(
            nodes
                .iter()
                .any(|node| node.kind == PresentationKind::Quote)
        );
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node.kind, PresentationKind::List { tight: true, .. }))
        );
        assert!(
            nodes
                .iter()
                .any(|node| matches!(node.kind, PresentationKind::List { tight: false, .. }))
        );
        for (id, node) in nodes.iter().enumerate().skip(1) {
            let parent = &nodes[node.parent.expect("parent")];
            assert!(parent.children.contains(&id));
            assert!(parent.source.start() <= node.source.start());
            assert!(node.source.end() <= parent.source.end());
        }
    }
}
