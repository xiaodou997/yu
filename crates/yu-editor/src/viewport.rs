use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Weak};

use yu_core::{Affinity, ByteOffset, Document, Rect, Revision, TextAnchor, TextRange};
use yu_layout::{HeightIndex, HeightIndexError, LayoutConfig};
use yu_markdown::{BlockKind, MarkdownDocument};
use yu_markdown::html::HtmlIndex;
use yu_text::{AnchorMapError, ChangeSet, TextSnapshot};

use crate::LayoutBackend;

/// Configuration shared by block layout measurement and viewport estimation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportConfig {
    layout: LayoutConfig,
    estimated_block_height: f32,
    overscan: f32,
}

impl ViewportConfig {
    #[must_use]
    pub const fn new(layout: LayoutConfig, estimated_block_height: f32, overscan: f32) -> Self {
        Self {
            layout,
            estimated_block_height,
            overscan,
        }
    }

    #[must_use]
    pub const fn layout(self) -> LayoutConfig {
        self.layout
    }

    #[must_use]
    pub const fn estimated_block_height(self) -> f32 {
        self.estimated_block_height
    }

    #[must_use]
    pub const fn overscan(self) -> f32 {
        self.overscan
    }

    fn validate(self) -> Result<(), ViewportError> {
        if !self.layout.max_width().is_finite() || self.layout.max_width() <= 0.0 {
            return Err(ViewportError::InvalidConfig(
                "layout max_width must be finite and positive",
            ));
        }
        if !self.layout.line_height().is_finite() || self.layout.line_height() <= 0.0 {
            return Err(ViewportError::InvalidConfig(
                "layout line_height must be finite and positive",
            ));
        }
        if !self.layout.default_advance().is_finite() || self.layout.default_advance() <= 0.0 {
            return Err(ViewportError::InvalidConfig(
                "layout default_advance must be finite and positive",
            ));
        }
        if !self.estimated_block_height.is_finite() || self.estimated_block_height <= 0.0 {
            return Err(ViewportError::InvalidConfig(
                "estimated_block_height must be finite and positive",
            ));
        }
        if !self.overscan.is_finite() || self.overscan < 0.0 {
            return Err(ViewportError::InvalidConfig(
                "overscan must be finite and non-negative",
            ));
        }
        Ok(())
    }
}

impl Default for ViewportConfig {
    fn default() -> Self {
        Self::new(LayoutConfig::default(), 1.0, 2.0)
    }
}

/// 视口在文档 y 轴上占据的区间：滚动位置与高度。
///
/// 原来叫 `ViewportRect`，但它没有 x 也没有宽度——视口的水平范围由布局的
/// `max_width` 决定，不由它携带。名字里带 `Rect` 会让人以为可以拿它去和
/// [`yu_core::Rect`] 相交或比较。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportSpan {
    scroll_y: f32,
    height: f32,
}

impl ViewportSpan {
    #[must_use]
    pub const fn new(scroll_y: f32, height: f32) -> Self {
        Self { scroll_y, height }
    }

    #[must_use]
    pub const fn scroll_y(self) -> f32 {
        self.scroll_y
    }

    #[must_use]
    pub const fn height(self) -> f32 {
        self.height
    }

    pub(crate) fn validate(self) -> Result<(), ViewportError> {
        if !self.scroll_y.is_finite() || self.scroll_y < 0.0 {
            return Err(ViewportError::InvalidViewport(
                "scroll_y must be finite and non-negative",
            ));
        }
        if !self.height.is_finite() || self.height < 0.0 {
            return Err(ViewportError::InvalidViewport(
                "viewport height must be finite and non-negative",
            ));
        }
        Ok(())
    }
}

/// The document-space caret geometry used by the platform scroll protocol.
///
/// `y` is the top of the caret line relative to the document content, not the
/// current viewport. The source offset and revision make the geometry safe to
/// discard when a newer edit has already been published.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportCaret {
    source: ByteOffset,
    block: usize,
    /// 文档坐标系里的 caret 盒。原来这里散着四个 `f32`，既没有校验，也说不出
    /// 自己属于哪个坐标空间。
    bounds: Rect<Document>,
}

impl ViewportCaret {
    pub(crate) fn new(
        source: ByteOffset,
        block: usize,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Result<Self, ViewportError> {
        let bounds = Rect::new(x, y, width, height).map_err(|_| {
            ViewportError::InvalidViewport("caret bounds must be finite and non-negative")
        })?;
        Ok(Self {
            source,
            block,
            bounds,
        })
    }

    #[must_use]
    pub const fn source(self) -> ByteOffset {
        self.source
    }

    #[must_use]
    pub const fn block(self) -> usize {
        self.block
    }

    /// 文档坐标系里的 caret 盒。
    #[must_use]
    pub const fn bounds(self) -> Rect<Document> {
        self.bounds
    }

    #[must_use]
    pub fn x(self) -> f32 {
        self.bounds.x()
    }

    #[must_use]
    pub fn y(self) -> f32 {
        self.bounds.y()
    }

    #[must_use]
    pub fn width(self) -> f32 {
        self.bounds.width()
    }

    #[must_use]
    pub fn height(self) -> f32 {
        self.bounds.height()
    }
}

/// A revision-bound request for the platform viewport to reveal the focus
/// caret. The target is absolute document scroll, so the platform does not
/// need to reconstruct block heights or line geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretScrollRequest {
    revision: Revision,
    caret: ViewportCaret,
    current_scroll_y: f32,
    target_scroll_y: f32,
    margin: f32,
    needs_scroll: bool,
}

impl CaretScrollRequest {
    pub(crate) const fn new(
        revision: Revision,
        caret: ViewportCaret,
        current_scroll_y: f32,
        target_scroll_y: f32,
        margin: f32,
        needs_scroll: bool,
    ) -> Self {
        Self {
            revision,
            caret,
            current_scroll_y,
            target_scroll_y,
            margin,
            needs_scroll,
        }
    }

    #[must_use]
    pub const fn revision(self) -> Revision {
        self.revision
    }

    #[must_use]
    pub const fn caret(self) -> ViewportCaret {
        self.caret
    }

    #[must_use]
    pub const fn current_scroll_y(self) -> f32 {
        self.current_scroll_y
    }

    #[must_use]
    pub const fn target_scroll_y(self) -> f32 {
        self.target_scroll_y
    }

    #[must_use]
    pub fn delta_y(self) -> f32 {
        self.target_scroll_y - self.current_scroll_y
    }

    #[must_use]
    pub const fn margin(self) -> f32 {
        self.margin
    }

    #[must_use]
    pub const fn needs_scroll(self) -> bool {
        self.needs_scroll
    }
}

/// A half-open range of block indices selected for measurement/painting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportRange {
    start: usize,
    end: usize,
}

impl ViewportRange {
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Option<Self> {
        if start <= end {
            Some(Self { start, end })
        } else {
            None
        }
    }

    #[must_use]
    pub const fn start(self) -> usize {
        self.start
    }

    #[must_use]
    pub const fn end(self) -> usize {
        self.end
    }

    #[must_use]
    pub const fn len(self) -> usize {
        self.end - self.start
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }
}

/// A block selected by a viewport query, with its current estimated/measured y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportBlock {
    index: usize,
    source: TextRange,
    kind: BlockKind,
    y: f32,
    height: f32,
    measured: bool,
}

impl ViewportBlock {
    #[must_use]
    pub const fn index(self) -> usize {
        self.index
    }

    #[must_use]
    pub const fn source(self) -> TextRange {
        self.source
    }

    #[must_use]
    pub const fn kind(self) -> BlockKind {
        self.kind
    }

    #[must_use]
    pub const fn y(self) -> f32 {
        self.y
    }

    #[must_use]
    pub const fn height(self) -> f32 {
        self.height
    }

    #[must_use]
    pub const fn is_measured(self) -> bool {
        self.measured
    }
}

/// The immutable result of one cross-block viewport query.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportSnapshot {
    revision: Revision,
    range: ViewportRange,
    content_height: f32,
    blocks: Vec<ViewportBlock>,
}

impl ViewportSnapshot {
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    #[must_use]
    pub const fn range(&self) -> ViewportRange {
        self.range
    }

    #[must_use]
    pub const fn content_height(&self) -> f32 {
        self.content_height
    }

    #[must_use]
    pub fn blocks(&self) -> &[ViewportBlock] {
        &self.blocks
    }
}

/// Cumulative lifecycle counters for a document's viewport state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewportStats {
    entries: usize,
    measured: usize,
    remapped: u64,
    invalidated: u64,
}

impl ViewportStats {
    #[must_use]
    pub const fn entries(self) -> usize {
        self.entries
    }

    #[must_use]
    pub const fn measured(self) -> usize {
        self.measured
    }

    #[must_use]
    pub const fn remapped(self) -> u64 {
        self.remapped
    }

    #[must_use]
    pub const fn invalidated(self) -> u64 {
        self.invalidated
    }
}

/// Incremental cross-block height state used by a future renderer viewport.
///
/// Unmeasured blocks use `estimated_block_height`. Visible blocks are measured
/// by `EditorDocument` on demand and update the Fenwick index without laying
/// out the rest of the document.
#[derive(Clone, Debug, Default)]
pub struct ViewportLayout {
    geometry_generation: u64,
    config: ViewportConfig,
    backend: LayoutBackend,
    // Captured viewports share immutable arrays until a measurement changes.
    entries: Arc<Vec<ViewportEntry>>,
    measured_count: usize,
    heights: Arc<HeightIndex>,
    revision: Option<Revision>,
    // Only set after verifying every entry against this immutable projection.
    // Weak identity prevents address reuse without retaining old document data.
    projected_structure: Option<Weak<HtmlIndex>>,
    remapped: u64,
    invalidated: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ViewportKey {
    context_key: u64,
    range: TextRange,
    kind: BlockKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ViewportEntry {
    key: ViewportKey,
    height: f32,
    measured: bool,
}

impl ViewportLayout {
    /// Merge independent measurements without replacing already measured owner
    /// paragraphs. Same revision, width and backend are required.
    pub(crate) fn merge_missing(&mut self, other: &Self) -> Result<(), ViewportError> {
        if self.revision != other.revision
            || self.config != other.config
            || self.backend != other.backend
            || Arc::ptr_eq(&self.entries, &other.entries)
            || self.measured_count == self.entries.len()
            || other.measured_count == 0
        {
            return Ok(());
        }
        let mut remaining = other.measured_count;
        for (index, entry) in other.entries.iter().take(self.entries.len()).enumerate() {
            if !entry.measured {
                continue;
            }
            remaining -= 1;
            if self
                .entries
                .get(index)
                .is_some_and(|own| own.key == entry.key && !own.measured)
            {
                self.set_block_height(index, entry.height)?;
            }
            if remaining == 0 || self.measured_count == self.entries.len() {
                break;
            }
        }
        Ok(())
    }

    /// Retain old geometry as estimates during a resize. The visible window is
    /// remeasured first; distant prefixes no longer collapse to one-line guesses.
    pub(crate) fn reconfigure(&mut self, config: ViewportConfig) -> Result<(), ViewportError> {
        config.validate()?;
        if self.config.layout() != config.layout() {
            if self.measured_count != 0 {
                for entry in Arc::make_mut(&mut self.entries) {
                    entry.measured = false;
                }
            }
            self.measured_count = 0;
            self.geometry_generation = self.geometry_generation.wrapping_add(1);
        }
        self.config = config;
        Ok(())
    }

    pub(crate) fn invalidate_block_measurement(&mut self, index: usize) {
        if let Some(entry) = self.entries.get(index) {
            if entry.measured {
                Arc::make_mut(&mut self.entries)[index].measured = false;
                self.measured_count -= 1;
            }
            self.geometry_generation = self.geometry_generation.wrapping_add(1);
        }
    }

    pub(crate) fn unmeasured_sources(&self, limit: usize) -> Vec<yu_core::ByteOffset> {
        if self.measured_count == self.entries.len() {
            return Vec::new();
        }
        self.entries
            .iter()
            .filter(|entry| !entry.measured)
            .take(limit)
            .map(|entry| entry.key.range.start())
            .collect()
    }

    pub fn geometry_generation(&self) -> u64 {
        self.geometry_generation
    }
    pub fn new(config: ViewportConfig) -> Result<Self, ViewportError> {
        config.validate()?;
        Ok(Self {
            geometry_generation: 0,
            config,
            backend: LayoutBackend::Metrics,
            entries: Arc::default(),
            measured_count: 0,
            heights: Arc::default(),
            revision: None,
            projected_structure: None,
            remapped: 0,
            invalidated: 0,
        })
    }

    #[must_use]
    pub const fn config(&self) -> ViewportConfig {
        self.config
    }

    pub(crate) fn set_overscan(&mut self, overscan: f32) -> Result<(), ViewportError> {
        let config = ViewportConfig::new(
            self.config.layout(),
            self.config.estimated_block_height(),
            overscan,
        );
        config.validate()?;
        self.config = config;
        Ok(())
    }

    #[must_use]
    pub const fn backend(&self) -> LayoutBackend {
        self.backend
    }

    /// Switches the measurement backend and resets measured heights to the
    /// configured estimate. Metrics and shaped glyph runs can have different
    /// line wrapping, so retaining old measured heights would make viewport
    /// range selection stale.
    pub(crate) fn set_backend(&mut self, backend: LayoutBackend) -> Result<(), ViewportError> {
        if self.backend == backend {
            return Ok(());
        }
        self.backend = backend;
        for entry in Arc::make_mut(&mut self.entries) {
            entry.height = self.config.estimated_block_height();
            entry.measured = false;
        }
        self.measured_count = 0;
        self.rebuild_index()
    }

    #[must_use]
    pub const fn revision(&self) -> Option<Revision> {
        self.revision
    }

    #[must_use]
    pub fn height_index(&self) -> &HeightIndex {
        &self.heights
    }

    #[must_use]
    pub fn stats(&self) -> ViewportStats {
        ViewportStats {
            entries: self.entries.len(),
            measured: self.measured_count,
            remapped: self.remapped,
            invalidated: self.invalidated,
        }
    }

    /// Synchronizes block keys while retaining measurements for unchanged keys.
    pub fn sync(&mut self, markdown: &MarkdownDocument) -> Result<(), ViewportError> {
        self.sync_entries(markdown, false)
    }

    // After mapping, entries have changed but the height index has not yet
    // been rebuilt. Reconcile the keys before paying for the final index.
    fn sync_entries(
        &mut self,
        markdown: &MarkdownDocument,
        mapped: bool,
    ) -> Result<(), ViewportError> {
        let identity = markdown.projected_structure_identity();
        if !mapped
            && self.revision == Some(markdown.revision())
            && self
                .projected_structure
                .as_ref()
                .zip(identity.as_ref())
                .is_some_and(|(previous, current)| previous.ptr_eq(current))
        {
            return Ok(());
        }
        // Source mode, a new document or an altered projection must use the
        // original key comparison. Never cache an incomplete synchronization.
        self.projected_structure = None;
        if self.revision == Some(markdown.revision())
            && self.entries.len() == markdown.blocks().len()
            && self
                .entries
                .iter()
                .zip(markdown.blocks())
                .all(|(entry, block)| {
                    entry.key.range == block.range()
                        && entry.key.kind == block.kind()
                        && entry.key.context_key
                            == markdown.presentation().context_key(block.range())
                })
        {
            if mapped {
                self.rebuild_index()?;
            }
            self.projected_structure = markdown.projected_structure_identity();
            return Ok(());
        }
        if mapped {
            // Preserve the previous mapping generation bump even though the
            // intermediate index is never observed. finish_sync rebuilds the
            // final index and performs the normal reconciliation bump.
            self.geometry_generation = self.geometry_generation.wrapping_add(1);
        }
        let old_entries = std::mem::take(&mut self.entries);
        let old_entry_count = old_entries.len();
        if old_entries
            .windows(2)
            .all(|entries| range_precedes_or_equal(entries[0].key.range, entries[1].key.range))
        {
            return self.sync_ordered(markdown, &old_entries, old_entry_count);
        }

        self.sync_hashed(markdown, &old_entries, old_entry_count)
    }

    fn sync_ordered(
        &mut self,
        markdown: &MarkdownDocument,
        old_entries: &[ViewportEntry],
        old_entry_count: usize,
    ) -> Result<(), ViewportError> {
        let mut old_index = 0_usize;
        let mut reused = 0_usize;
        let mut measured = 0_usize;
        let mut entries = Vec::with_capacity(markdown.blocks().len());
        for block in markdown.blocks() {
            let key = ViewportKey {
                context_key: markdown.presentation().context_key(block.range()),
                range: block.range(),
                kind: block.kind(),
            };

            let mut matched = None;
            while let Some(old_entry) = old_entries.get(old_index).copied() {
                if old_entry.key == key {
                    matched = Some(old_entry);
                    old_index = old_index.saturating_add(1);
                    break;
                }
                if old_entry.key.range == key.range
                    || range_precedes(old_entry.key.range, key.range)
                {
                    old_index = old_index.saturating_add(1);
                    continue;
                }
                break;
            }
            if let Some(entry) = matched {
                reused = reused.saturating_add(1);
                measured += usize::from(entry.measured);
                entries.push(entry);
            } else {
                entries.push(ViewportEntry {
                    key,
                    height: self.config.estimated_block_height(),
                    measured: false,
                });
            }
        }
        self.finish_sync(markdown, old_entry_count, reused, measured, entries)
    }

    fn sync_hashed(
        &mut self,
        markdown: &MarkdownDocument,
        old_entries: &[ViewportEntry],
        old_entry_count: usize,
    ) -> Result<(), ViewportError> {
        let mut old_by_key: HashMap<ViewportKey, Vec<ViewportEntry>> =
            HashMap::with_capacity(old_entries.len());
        for &entry in old_entries {
            old_by_key.entry(entry.key).or_default().push(entry);
        }
        let mut reused = 0_usize;
        let mut measured = 0_usize;
        let mut entries = Vec::with_capacity(markdown.blocks().len());
        for block in markdown.blocks() {
            let key = ViewportKey {
                context_key: markdown.presentation().context_key(block.range()),
                range: block.range(),
                kind: block.kind(),
            };
            if let Some(candidates) = old_by_key.get_mut(&key)
                && let Some(entry) = candidates.pop()
            {
                reused = reused.saturating_add(1);
                measured += usize::from(entry.measured);
                entries.push(entry);
            } else {
                entries.push(ViewportEntry {
                    key,
                    height: self.config.estimated_block_height(),
                    measured: false,
                });
            }
        }
        self.finish_sync(markdown, old_entry_count, reused, measured, entries)
    }

    fn finish_sync(
        &mut self,
        markdown: &MarkdownDocument,
        old_entry_count: usize,
        reused: usize,
        measured: usize,
        entries: Vec<ViewportEntry>,
    ) -> Result<(), ViewportError> {
        self.invalidated = self
            .invalidated
            .saturating_add(old_entry_count.saturating_sub(reused) as u64);
        self.entries = Arc::new(entries);
        self.measured_count = measured;
        self.revision = Some(markdown.revision());
        self.rebuild_index()?;
        self.projected_structure = markdown.projected_structure_identity();
        Ok(())
    }

    /// Maps measured entries through a successful source edit, then validates
    /// them against the new Markdown block sequence.
    pub fn map_through(
        &mut self,
        changes: &ChangeSet,
        snapshot: &TextSnapshot,
        markdown: &MarkdownDocument,
    ) -> Result<(), ViewportError> {
        // A revision by itself is not materialized viewport state.  Edits can
        // advance the document while no renderer has queried a visible range
        // yet; eagerly rebuilding every block here would turn a text-only
        // edit into an O(number-of-blocks) operation.  Keep the state lazy
        // until the first viewport query calls `sync`.
        let had_state = !self.entries.is_empty();
        if let Some(revision) = self.revision
            && revision != changes.before()
        {
            return Err(ViewportError::RevisionMismatch {
                expected: changes.before(),
                actual: revision,
            });
        }
        if snapshot.revision() != changes.after() || markdown.revision() != changes.after() {
            return Err(ViewportError::RevisionMismatch {
                expected: changes.after(),
                actual: snapshot.revision(),
            });
        }

        let mut mapped = Vec::with_capacity(self.entries.len());
        let mut measured = 0_usize;
        for entry in self.entries.iter() {
            if changes
                .changes()
                .iter()
                .any(|change| change_affects_range(*change, entry.key.range))
            {
                self.invalidated = self.invalidated.saturating_add(1);
                continue;
            }
            let range = map_range(entry.key.range, changes)?;
            mapped.push(ViewportEntry {
                key: ViewportKey {
                    context_key: entry.key.context_key,
                    range,
                    kind: entry.key.kind,
                },
                height: entry.height,
                measured: entry.measured,
            });
            measured += usize::from(entry.measured);
            self.remapped = self.remapped.saturating_add(1);
        }
        self.projected_structure = None;
        self.entries = Arc::new(mapped);
        self.measured_count = measured;
        self.revision = Some(changes.after());
        if !had_state {
            self.heights = Arc::default();
            return Ok(());
        }
        self.sync_entries(markdown, true)
    }

    /// Clears all block estimates and measured heights.
    pub fn clear(&mut self) {
        self.geometry_generation = self.geometry_generation.wrapping_add(1);
        self.invalidated = self.invalidated.saturating_add(self.entries.len() as u64);
        if let Some(entries) = Arc::get_mut(&mut self.entries) {
            entries.clear();
        } else {
            self.entries = Arc::default();
        }
        self.measured_count = 0;
        self.heights = Arc::default();
        self.revision = None;
        self.projected_structure = None;
    }

    /// Returns the current range selected by a scroll position, including
    /// configured overscan. Calling this also synchronizes block count/keys.
    pub fn visible_range(
        &mut self,
        markdown: &MarkdownDocument,
        viewport: ViewportSpan,
    ) -> Result<ViewportRange, ViewportError> {
        viewport.validate()?;
        self.sync(markdown)?;
        let count = self.entries.len();
        if count == 0 {
            return Ok(ViewportRange { start: 0, end: 0 });
        }
        let top = (viewport.scroll_y() - self.config.overscan()).max(0.0);
        let bottom_sum = viewport.scroll_y() + viewport.height() + self.config.overscan();
        let bottom = if bottom_sum.is_finite() {
            bottom_sum
        } else {
            f32::MAX
        };
        let start = self.heights.find_line(top).unwrap_or(0);
        let last = self.heights.find_line(bottom).unwrap_or(start);
        let end = last.saturating_add(1).min(count);
        Ok(ViewportRange { start, end })
    }

    /// Replaces an estimated height with the measured layout height.
    /// Returns whether either the height or measured state changed.
    pub fn set_block_height(&mut self, index: usize, height: f32) -> Result<bool, ViewportError> {
        if !height.is_finite() || height < 0.0 {
            return Err(ViewportError::HeightIndex(HeightIndexError::InvalidHeight(
                height.to_bits(),
            )));
        }
        let Some(entry) = self.entries.get(index).copied() else {
            return Err(ViewportError::HeightIndex(HeightIndexError::OutOfBounds {
                index,
                len: self.entries.len(),
            }));
        };
        let previous_height = self.heights.height(index).ok_or(HeightIndexError::OutOfBounds {
            index,
            len: self.heights.len(),
        })?;
        // Identical bits imply a zero Fenwick delta. Preserve signed-zero
        // changes, and validate both indexes even on the no-write path.
        if previous_height.to_bits() != height.to_bits() {
            Arc::make_mut(&mut self.heights).set(index, height)?;
        }
        if entry.measured && entry.height.to_bits() == height.to_bits() {
            return Ok(false);
        }
        let changed = entry.height != height || !entry.measured;
        if !entry.measured {
            self.measured_count += 1;
        }
        let entry = &mut Arc::make_mut(&mut self.entries)[index];
        entry.height = height;
        entry.measured = true;
        if changed {
            self.geometry_generation = self.geometry_generation.wrapping_add(1);
        }
        Ok(changed)
    }

    /// Materializes metadata for a previously selected block range.
    pub fn snapshot(
        &self,
        markdown: &MarkdownDocument,
        range: ViewportRange,
    ) -> Result<ViewportSnapshot, ViewportError> {
        if self.revision != Some(markdown.revision()) {
            return Err(ViewportError::RevisionMismatch {
                expected: markdown.revision(),
                actual: self.revision.unwrap_or(Revision::INITIAL),
            });
        }
        if range.end() > self.entries.len() || range.end() > markdown.blocks().len() {
            return Err(ViewportError::HeightIndex(HeightIndexError::OutOfBounds {
                index: range.end(),
                len: self.entries.len().min(markdown.blocks().len()),
            }));
        }
        let blocks = (range.start()..range.end())
            .map(|index| {
                let block = markdown
                    .blocks()
                    .get(index)
                    .ok_or(ViewportError::HeightIndex(HeightIndexError::OutOfBounds {
                        index,
                        len: markdown.blocks().len(),
                    }))?;
                let entry = self.entries[index];
                Ok(ViewportBlock {
                    index,
                    source: block.range(),
                    kind: block.kind(),
                    y: self.heights.prefix_height(index),
                    height: entry.height,
                    measured: entry.measured,
                })
            })
            .collect::<Result<Vec<_>, ViewportError>>()?;
        Ok(ViewportSnapshot {
            revision: markdown.revision(),
            range,
            content_height: self.heights.total_height(),
            blocks,
        })
    }

    fn rebuild_index(&mut self) -> Result<(), ViewportError> {
        self.geometry_generation = self.geometry_generation.wrapping_add(1);
        self.heights = Arc::new(HeightIndex::new(self.entries.iter().map(|entry| entry.height))?);
        Ok(())
    }
}

/// Errors raised by viewport estimation, mapping or block selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportError {
    AnchorMap(AnchorMapError),
    HeightIndex(HeightIndexError),
    InvalidConfig(&'static str),
    InvalidRange,
    InvalidMargin,
    InvalidViewport(&'static str),
    RevisionMismatch {
        expected: Revision,
        actual: Revision,
    },
}

impl fmt::Display for ViewportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnchorMap(error) => error.fmt(formatter),
            Self::HeightIndex(error) => error.fmt(formatter),
            Self::InvalidConfig(message) | Self::InvalidViewport(message) => {
                formatter.write_str(message)
            }
            Self::InvalidRange => formatter.write_str("viewport source range mapping overflowed"),
            Self::InvalidMargin => {
                formatter.write_str("caret reveal margin must be finite and non-negative")
            }
            Self::RevisionMismatch { expected, actual } => write!(
                formatter,
                "viewport revision mismatch: expected {expected:?}, got {actual:?}"
            ),
        }
    }
}

impl Error for ViewportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::AnchorMap(error) => Some(error),
            Self::HeightIndex(error) => Some(error),
            Self::InvalidConfig(_)
            | Self::InvalidRange
            | Self::InvalidMargin
            | Self::InvalidViewport(_)
            | Self::RevisionMismatch { .. } => None,
        }
    }
}

impl From<AnchorMapError> for ViewportError {
    fn from(error: AnchorMapError) -> Self {
        Self::AnchorMap(error)
    }
}

impl From<HeightIndexError> for ViewportError {
    fn from(error: HeightIndexError) -> Self {
        Self::HeightIndex(error)
    }
}

fn change_affects_range(change: yu_text::TextChange, range: TextRange) -> bool {
    let old = change.old_range();
    old.start() <= range.end() && old.end() >= range.start()
}

fn range_precedes(left: TextRange, right: TextRange) -> bool {
    left.start() < right.start() || (left.start() == right.start() && left.end() < right.end())
}

fn range_precedes_or_equal(left: TextRange, right: TextRange) -> bool {
    range_precedes(left, right) || left == right
}

fn map_range(range: TextRange, changes: &ChangeSet) -> Result<TextRange, ViewportError> {
    let start = changes
        .map_anchor(TextAnchor::new(
            changes.before(),
            range.start(),
            Affinity::Before,
        ))?
        .offset();
    let end = changes
        .map_anchor(TextAnchor::new(
            changes.before(),
            range.end(),
            Affinity::After,
        ))?
        .offset();
    TextRange::new(start, end).ok_or(ViewportError::InvalidRange)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yu_text::{Edit, TextBuffer, Transaction};

    fn parse(source: &str) -> MarkdownDocument {
        yu_markdown::parse(&TextBuffer::new(source).snapshot())
    }

    fn assert_keys_match(viewport: &ViewportLayout, markdown: &MarkdownDocument) {
        assert_eq!(viewport.entries.len(), markdown.blocks().len());
        assert_eq!(
            viewport.stats().measured(),
            viewport.entries.iter().filter(|entry| entry.measured).count()
        );
        for (entry, block) in viewport.entries.iter().zip(markdown.blocks()) {
            assert_eq!(entry.key.range, block.range());
            assert_eq!(entry.key.kind, block.kind());
            assert_eq!(
                entry.key.context_key,
                markdown.presentation().context_key(block.range())
            );
        }
    }

    #[test]
    fn repeated_projection_and_clone_preserve_measurements_without_retaining_document() {
        let document = parse("# heading\n\nparagraph\n");
        let mut viewport = ViewportLayout::default();
        viewport.sync(&document).expect("sync");
        viewport.set_block_height(0, 42.0).expect("measure");
        let generation = viewport.geometry_generation();
        let cloned = document.clone();
        viewport.sync(&cloned).expect("same projection");
        assert_eq!(viewport.geometry_generation(), generation);
        assert_eq!(viewport.heights.height(0), Some(42.0));
        assert_keys_match(&viewport, &cloned);
        let identity = viewport.projected_structure.as_ref().expect("identity");
        assert!(identity.ptr_eq(&cloned.projected_structure_identity().expect("clone")));
        drop(cloned);
        drop(document);
        assert!(identity.upgrade().is_none());
    }

    #[test]
    fn different_documents_at_same_revision_recheck_keys() {
        let first = parse("paragraph\n");
        let second = parse("# heading\n");
        let mut viewport = ViewportLayout::default();
        assert_eq!(first.revision(), second.revision());
        viewport.sync(&first).expect("first");
        viewport.set_block_height(0, 42.0).expect("measure");
        viewport.sync(&second).expect("different structure");
        assert_keys_match(&viewport, &second);
        assert!(!viewport.entries[0].measured);
    }

    #[test]
    fn source_mode_and_clear_do_not_reuse_projection_identity() {
        let mut document = parse("# heading\n\nparagraph\n");
        let mut viewport = ViewportLayout::default();
        viewport.sync(&document).expect("presentation");
        document.set_source_mode(true);
        viewport.sync(&document).expect("source mode");
        assert!(viewport.projected_structure.is_none());
        assert_keys_match(&viewport, &document);
        document.set_source_mode(false);
        viewport.sync(&document).expect("presentation again");
        assert_keys_match(&viewport, &document);
        assert!(viewport.projected_structure.is_some());
        viewport.clear();
        assert!(viewport.projected_structure.is_none());
        viewport.sync(&document).expect("after clear");
        assert_keys_match(&viewport, &document);
    }

    #[test]
    fn html_reveal_at_same_revision_rechecks_keys() {
        let source = "<details><summary>Title</summary><p>Target</p></details>";
        let mut document = parse(source);
        let mut viewport = ViewportLayout::default();
        viewport.sync(&document).expect("closed");
        let previous = viewport.projected_structure.clone().expect("identity");
        let revision = document.revision();
        let at = ByteOffset::new(source.find("Target").expect("target") as u64);
        assert!(document.reveal_html_range(TextRange::empty(at)));
        assert_eq!(document.revision(), revision);
        viewport.sync(&document).expect("revealed");
        assert_keys_match(&viewport, &document);
        assert!(!previous.ptr_eq(viewport.projected_structure.as_ref().expect("new identity")));
    }

    #[test]
    fn edits_remap_keys_and_replace_projection_identity() {
        let mut buffer = TextBuffer::new("one\n\ntwo\n");
        let first = yu_markdown::parse(&buffer.snapshot());
        let mut viewport = ViewportLayout::default();
        viewport.sync(&first).expect("initial");
        let last = viewport.entries.len() - 1;
        viewport.set_block_height(last, 42.0).expect("measure suffix");
        let generation = viewport.geometry_generation();
        let previous = viewport.projected_structure.clone().expect("identity");
        let applied = buffer
            .apply(&Transaction::new(
                first.revision(),
                [Edit::new(TextRange::empty(ByteOffset::ZERO), "prefix ")],
            ))
            .expect("edit");
        let incremental =
            yu_markdown::parse_incremental(&first, applied.result_snapshot(), applied.change_set())
                .expect("parse");
        let next = incremental.document();
        viewport
            .map_through(applied.change_set(), applied.result_snapshot(), next)
            .expect("remap");
        assert_keys_match(&viewport, next);
        assert!(!previous.ptr_eq(viewport.projected_structure.as_ref().expect("new identity")));
        assert_eq!(viewport.geometry_generation(), generation.wrapping_add(2));
        let suffix = viewport.entries.last().expect("suffix");
        assert!(suffix.measured);
        assert_eq!(suffix.height, 42.0);
        assert_eq!(
            *viewport.heights,
            HeightIndex::new(viewport.entries.iter().map(|entry| entry.height)).expect("final index")
        );
    }

    #[test]
    fn mapped_matching_keys_rebuild_index_and_keep_cold_viewports_lazy() {
        let mut buffer = TextBuffer::new("one\n\ntwo\n");
        let first = yu_markdown::parse(&buffer.snapshot());
        let mut viewport = ViewportLayout::default();
        viewport.sync(&first).expect("initial");
        viewport.set_block_height(0, 0.0).expect("zero height");
        let generation = viewport.geometry_generation();
        let entries = viewport.entries.clone();
        let applied = buffer
            .apply(&Transaction::new(first.revision(), std::iter::empty::<Edit>()))
            .expect("empty transaction");
        let incremental =
            yu_markdown::parse_incremental(&first, applied.result_snapshot(), applied.change_set())
                .expect("parse");
        let next = incremental.document();
        viewport
            .map_through(applied.change_set(), applied.result_snapshot(), next)
            .expect("remap");
        assert_keys_match(&viewport, next);
        assert_eq!(viewport.entries, entries);
        assert_eq!(viewport.geometry_generation(), generation.wrapping_add(1));
        assert_eq!(
            *viewport.heights,
            HeightIndex::new(entries.iter().map(|entry| entry.height)).expect("mapped index")
        );

        let mut cold = ViewportLayout::default();
        cold.map_through(applied.change_set(), applied.result_snapshot(), next)
            .expect("cold remap");
        assert!(cold.entries.is_empty());
        assert!(cold.heights.is_empty());
        assert!(cold.projected_structure.is_none());
        assert_eq!(cold.geometry_generation(), 0);
        cold.sync(next).expect("first materialization");
        assert_keys_match(&cold, next);
    }

    #[test]
    fn viewport_clone_shares_arrays_until_measurements_change() {
        let document = parse("one\n\ntwo\n\nthree\n");
        let mut viewport = ViewportLayout::default();
        viewport.sync(&document).expect("sync");
        viewport.set_block_height(0, 42.0).expect("first");
        let snapshot = viewport.clone();
        let generation = viewport.geometry_generation();
        assert!(Arc::ptr_eq(&viewport.entries, &snapshot.entries));
        assert!(Arc::ptr_eq(&viewport.heights, &snapshot.heights));

        viewport.merge_missing(&snapshot).expect("identical merge");
        assert!(!viewport.set_block_height(0, 42.0).expect("unchanged"));
        assert!(viewport.set_block_height(0, f32::NAN).is_err());
        assert!(viewport.set_block_height(viewport.entries.len(), 1.0).is_err());
        assert_eq!(viewport.geometry_generation(), generation);
        assert!(Arc::ptr_eq(&viewport.entries, &snapshot.entries));
        assert!(Arc::ptr_eq(&viewport.heights, &snapshot.heights));

        let last = viewport.entries.len() - 1;
        let estimate = viewport.entries[last].height;
        assert!(viewport.set_block_height(last, estimate).expect("confirm estimate"));
        assert!(!Arc::ptr_eq(&viewport.entries, &snapshot.entries));
        assert!(Arc::ptr_eq(&viewport.heights, &snapshot.heights));
        assert_eq!(snapshot.stats().measured(), 1);
        assert_eq!(viewport.stats().measured(), 2);
        assert!(!snapshot.entries[last].measured);

        assert!(viewport.set_block_height(last, 31.0).expect("new height"));
        assert!(!Arc::ptr_eq(&viewport.heights, &snapshot.heights));
        assert_eq!(snapshot.heights.height(last), Some(estimate));
        assert_eq!(viewport.heights.height(last), Some(31.0));
        assert_keys_match(&viewport, &document);

        let measured = viewport.clone();
        viewport.invalidate_block_measurement(last);
        assert!(Arc::ptr_eq(&viewport.heights, &measured.heights));
        assert!(measured.entries[last].measured);
        assert!(!viewport.entries[last].measured);
        viewport.clear();
        assert!(viewport.entries.is_empty());
        assert_eq!(measured.stats().measured(), 2);
        assert_eq!(measured.heights.height(last), Some(31.0));
    }

    #[test]
    fn identical_heights_preserve_generation_and_signed_zero_updates() {
        let document = parse("one\n\ntwo\n");
        let mut viewport = ViewportLayout::default();
        viewport.sync(&document).expect("sync");
        viewport.set_block_height(0, -0.0).expect("negative zero");
        let snapshot = viewport.clone();
        let generation = viewport.geometry_generation();
        assert!(!viewport.set_block_height(0, -0.0).expect("same bits"));
        assert!(Arc::ptr_eq(&viewport.entries, &snapshot.entries));
        assert!(Arc::ptr_eq(&viewport.heights, &snapshot.heights));
        assert!(!viewport.set_block_height(0, 0.0).expect("positive zero"));
        assert_eq!(viewport.geometry_generation(), generation);
        assert_eq!(viewport.entries[0].height.to_bits(), 0.0_f32.to_bits());
        assert_eq!(viewport.heights.height(0).unwrap().to_bits(), 0.0_f32.to_bits());
        assert_eq!(snapshot.entries[0].height.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(snapshot.heights.height(0).unwrap().to_bits(), (-0.0_f32).to_bits());
        let mut expected = snapshot.height_index().clone();
        expected.set(0, 0.0).expect("direct index update");
        assert_eq!(viewport.height_index(), &expected);
    }

    #[test]
    fn measurement_count_and_merge_follow_existing_entry_flags() {
        let document = parse("one\n\ntwo\n\nthree\n");
        let mut owner = ViewportLayout::default();
        owner.sync(&document).expect("initial");
        let mut worker = owner.clone();
        let last = owner.entries.len() - 1;
        assert!(last > 0);
        owner.set_block_height(0, 12.0).expect("owner");
        owner.set_block_height(0, 13.0).expect("remeasure");
        worker.set_block_height(0, 80.0).expect("worker overlap");
        worker.set_block_height(last, 21.0).expect("worker suffix");
        assert_eq!(owner.stats().measured(), 1);
        owner.merge_missing(&worker).expect("merge");
        assert_eq!(owner.stats().measured(), 2);
        assert_eq!(owner.heights.height(0), Some(13.0));
        assert_eq!(owner.heights.height(last), Some(21.0));
        assert_keys_match(&owner, &document);
        owner.invalidate_block_measurement(0);
        owner.invalidate_block_measurement(0);
        assert_eq!(owner.stats().measured(), 1);
        assert!(owner.set_block_height(0, f32::NAN).is_err());
        assert_eq!(owner.stats().measured(), 1);
        for index in 0..owner.entries.len() {
            owner.set_block_height(index, 1.0).expect("complete");
        }
        assert!(owner.unmeasured_sources(10).is_empty());
        let generation = owner.geometry_generation();
        owner.merge_missing(&worker).expect("complete merge");
        assert_eq!(owner.geometry_generation(), generation);
        assert_keys_match(&owner, &document);
        owner.reconfigure(ViewportConfig::new(LayoutConfig::new(90.0, 12.0), 1.0, 0.0))
            .expect("resize");
        assert_eq!(owner.stats().measured(), 0);
        owner.set_block_height(0, 10.0).expect("measure after resize");
        owner.set_backend(LayoutBackend::Shaped).expect("backend");
        assert_eq!(owner.stats().measured(), 0);
        assert_keys_match(&owner, &document);
        owner.clear();
        assert_eq!(owner.stats().measured(), 0);
    }
}
