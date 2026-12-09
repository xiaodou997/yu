import AppKit
import Darwin
import Foundation
import UniformTypeIdentifiers
import YuStorageFFI

private let sandboxExportReplacement: YuStorageExportReplaceCallback = { stagedBytes, stagedLength, targetBytes, targetLength, overwrite in
    guard let stagedBytes, let targetBytes, overwrite <= 1 else { return EINVAL }
    return autoreleasepool {
        let staged = URL(fileURLWithPath: String(decoding: UnsafeBufferPointer(start: stagedBytes, count: stagedLength), as: UTF8.self))
        let target = URL(fileURLWithPath: String(decoding: UnsafeBufferPointer(start: targetBytes, count: targetLength), as: UTF8.self))
        do {
            if overwrite == 1 {
                var coordinationError: NSError?
                var result: Result<Void, Error>?
                NSFileCoordinator(filePresenter: nil).coordinate(writingItemAt: target,
                    options: .forReplacing, error: &coordinationError) { coordinated in
                    result = Result { _ = try FileManager.default.replaceItemAt(coordinated, withItemAt: staged) }
                }
                if let coordinationError { throw coordinationError }
                guard let result else { throw CocoaError(.fileWriteUnknown) }
                try result.get()
            } else {
                // moveItem refuses a destination that appeared after Rust's last check.
                try FileManager.default.moveItem(at: staged, to: target)
            }
            return 0
        } catch {
            NSLog("Yu sandbox export publication failed: %@", String(describing: error))
            return EIO
        }
    }
}

private let sandboxReplacement: YuStorageReplaceCallback = { stagedBytes, stagedLength, targetBytes, targetLength in
    guard let stagedBytes, let targetBytes else { return EINVAL }
    let stagedPath = String(decoding: UnsafeBufferPointer(start: stagedBytes, count: stagedLength), as: UTF8.self)
    let targetPath = String(decoding: UnsafeBufferPointer(start: targetBytes, count: targetLength), as: UTF8.self)
    do {
        let staged = URL(fileURLWithPath: stagedPath)
        let target = URL(fileURLWithPath: targetPath)
        if FileManager.default.fileExists(atPath: targetPath) {
            _ = try FileManager.default.replaceItemAt(target, withItemAt: staged)
        } else {
            try FileManager.default.moveItem(at: staged, to: target)
        }
        return 0
    } catch {
        NSLog("Yu sandbox replacement failed: %@", error.localizedDescription)
        return EIO
    }
}

// Rust `yu-storage-ffi` 的 Swift 封装：C ABI 调用、错误码映射，以及
// 跨边界结构的 Swift 镜像。这里不做任何决策，只做搬运与类型转换。

extension NSPasteboard.PasteboardType {
    /// The de-facto Markdown pasteboard UTI used by macOS Markdown editors.
    /// The payload is always the canonical source selected in Rust, never the
    /// TextKit projection (which may contain a transient IME overlay).
    static let yuFragments = NSPasteboard.PasteboardType("app.yu.source-fragments.v1")
    static let yuMarkdown = NSPasteboard.PasteboardType("net.daringfireball.markdown")
    /// Semantic HTML generated from the same Rust-owned source selection.
    static let yuHTML = NSPasteboard.PasteboardType(UTType.html.identifier)
}
enum StorageStatus {
    static let editorError: Int32 = 7;
    static let ok: Int32 = 0
    static let staleRevision: Int32 = 13
    static let externalChange: Int32 = 4
    static let unsavedChanges: Int32 = 5
    static let htmlImportRejected: Int32 = 18
    static let invalidSelection: Int32 = 14
    static let invalidViewport: Int32 = 20
    static let tableResizeNotActive: Int32 = 22
}
enum DiskState: UInt8 {
    case unchanged = 0
    case changed = 1
    case missing = 2

    var label: String {
        switch self {
        case .unchanged: return L10n.tr("Disk matches")
        case .changed: return L10n.tr("Modified externally")
        case .missing: return L10n.tr("File missing")
        }
    }
}
struct NativeStorageState {
    let revision: UInt64
    let savedRevision: UInt64
    let dirty: Bool
    let disk: DiskState
    let bom: Bool
    let closeState: UInt8

    init(_ value: YuStorageState) {
        revision = value.revision
        savedRevision = value.saved_revision
        dirty = value.dirty != 0
        disk = DiskState(rawValue: value.disk_state) ?? .changed
        bom = value.bom != 0
        closeState = value.close_state
    }

    /// A deliberately conservative state used only when the native host is
    /// losing access to an already-open Rust session.  Treating the document
    /// as dirty/changed disables destructive menu actions and keeps the
    /// source TextKit fallback alive; it is safer than aborting the process
    /// from an FFI status query.
    init(unavailable: Void) {
        revision = 0
        savedRevision = 0
        dirty = true
        disk = .changed
        bom = false
        closeState = 0
    }
}
struct NativeSelection {
    let revision: UInt64
    let range: NSRange
    let affinity: UInt8

    init(_ endpoints: NativeSelectionEndpoints) {
        revision = endpoints.revision
        let start = min(endpoints.anchorUTF16, endpoints.focusUTF16)
        let end = max(endpoints.anchorUTF16, endpoints.focusUTF16)
        range = NSRange(location: Int(start), length: Int(end - start))
        affinity = endpoints.affinity
    }
}
struct NativeSelectionEndpoints {
    let revision: UInt64
    let anchorUTF16: UInt64
    let focusUTF16: UInt64
    let affinity: UInt8

    init(_ value: YuStorageSelectionEndpoints) {
        revision = value.revision
        anchorUTF16 = value.anchor_utf16
        focusUTF16 = value.focus_utf16
        affinity = value.affinity
    }
}
struct NativeProjectionCaret {
    let revision: UInt64
    let sourceUTF16: UInt64
    let visualUTF16: UInt64
    let roundTripSourceUTF16: UInt64
    let affinity: UInt8

    init(_ value: YuStorageProjectionCaret) {
        revision = value.revision
        sourceUTF16 = value.source_utf16
        visualUTF16 = value.visual_utf16
        roundTripSourceUTF16 = value.round_trip_source_utf16
        affinity = value.affinity
    }
}
struct NativeProjectionSourceSelection {
    let revision: UInt64
    let visualRange: NSRange
    let sourceRange: NSRange
    let roundTripVisualRange: NSRange
    let affinity: UInt8

    init(_ value: YuStorageProjectionSourceSelection) {
        revision = value.revision
        visualRange = NSRange(
            location: Int(value.visual_start_utf16),
            length: Int(value.visual_end_utf16 - value.visual_start_utf16)
        )
        sourceRange = NSRange(
            location: Int(value.source_start_utf16),
            length: Int(value.source_end_utf16 - value.source_start_utf16)
        )
        roundTripVisualRange = NSRange(
            location: Int(value.round_trip_visual_start_utf16),
            length: Int(value.round_trip_visual_end_utf16 - value.round_trip_visual_start_utf16)
        )
        affinity = value.affinity
    }
}
struct NativeProjectionHit {
    let revision: UInt64
    let sourceUTF16: UInt64
    let visualUTF16: UInt64
    let roundTripSourceUTF16: UInt64
    let imageSourceRange: NSRange?
    let imageBounds: CGRect?
    let contentSourceRange: NSRange?
    let navigationTarget: NSRange?
    let line: UInt64
    let point: CGPoint
    let affinity: UInt8

    init(_ value: YuStorageProjectionHit) {
        revision = value.revision
        sourceUTF16 = value.source_utf16
        visualUTF16 = value.visual_utf16
        roundTripSourceUTF16 = value.round_trip_source_utf16
        if value.image_source_start_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE
            || value.image_source_end_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE {
            imageSourceRange = nil
            imageBounds = nil
        } else {
            imageSourceRange = NSRange(
                location: Int(value.image_source_start_utf16),
                length: Int(value.image_source_end_utf16 - value.image_source_start_utf16)
            )
            let bounds = CGRect(x: CGFloat(value.image_x), y: CGFloat(value.image_y),
                width: CGFloat(value.image_width), height: CGFloat(value.image_height))
            imageBounds = bounds.origin.x.isFinite && bounds.origin.y.isFinite
                && bounds.width.isFinite && bounds.height.isFinite
                && bounds.width > 0 && bounds.height > 0 ? bounds : nil
        }
        if value.content_source_start_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE
            || value.content_source_end_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE {
            contentSourceRange = nil
        } else {
            contentSourceRange = NSRange(location: Int(value.content_source_start_utf16),
                length: Int(value.content_source_end_utf16 - value.content_source_start_utf16))
        }
        if value.navigation_target_start_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE
            || value.navigation_target_end_utf16 == YU_STORAGE_IMAGE_DESTINATION_NONE {
            navigationTarget = nil
        } else {
            navigationTarget = NSRange(location: Int(value.navigation_target_start_utf16),
                length: Int(value.navigation_target_end_utf16 - value.navigation_target_start_utf16))
        }
        line = value.line
        point = CGPoint(x: CGFloat(value.x), y: CGFloat(value.y))
        affinity = value.affinity
    }
}
struct NativeTaskCheckboxHit: Equatable {
    let revision: UInt64
    let blockIndex: UInt64
    let markerRange: NSRange
    let bounds: CGRect

    init(_ value: YuStorageTaskCheckboxHit) {
        revision = value.revision
        blockIndex = value.block_index
        markerRange = NSRange(
            location: Int(value.marker_start_utf16),
            length: Int(value.marker_end_utf16 - value.marker_start_utf16)
        )
        bounds = CGRect(
            x: CGFloat(value.x),
            y: CGFloat(value.y),
            width: CGFloat(value.width),
            height: CGFloat(value.height)
        )
    }
}

struct NativeCodeBlockControl: Equatable {
    let revision: UInt64
    let blockIndex: UInt64
    let infoRange: NSRange
    let contentRange: NSRange
    let bounds: CGRect
    let copyBounds: CGRect

    init(_ value: YuStorageCodeBlockControl) {
        revision = value.revision
        blockIndex = value.block_index
        infoRange = NSRange(
            location: Int(value.info_start_utf16),
            length: Int(value.info_end_utf16 - value.info_start_utf16)
        )
        contentRange = NSRange(
            location: Int(value.content_start_utf16),
            length: Int(value.content_end_utf16 - value.content_start_utf16)
        )
        bounds = CGRect(
            x: CGFloat(value.x), y: CGFloat(value.y),
            width: CGFloat(value.width), height: CGFloat(value.height)
        )
        copyBounds = CGRect(
            x: CGFloat(value.copy_x), y: CGFloat(value.copy_y),
            width: CGFloat(value.copy_width), height: CGFloat(value.copy_height)
        )
    }
}
struct NativeTableResizeCommit: Equatable {
    let revision: UInt64
    let blockIndex: UInt64
    let kind: UInt8
    let index: UInt64
    let initialPosition: Float
    let finalPosition: Float
    let delta: Float

    init(_ value: YuStorageTableResizeCommit) {
        revision = value.revision
        blockIndex = value.block_index
        kind = value.kind
        index = value.index
        initialPosition = value.initial_position
        finalPosition = value.final_position
        delta = value.delta
    }
}
/// Read-only, Revision-bound metadata for one visible table column divider.
/// The descriptor is suitable for an ephemeral native Accessibility element,
/// but it does not own a resize session or any Markdown source.
struct NativeTableResizeAccessibilityDivider: Equatable {
    let revision: UInt64
    let blockIndex: UInt64
    let kind: UInt8
    let index: UInt64
    let columnCount: UInt64
    let rect: CGRect
    let tableSourceRange: NSRange
    /// VoiceOver 每次增减的列宽步长，由 Rust 按表格行高给出。
    let adjustStep: CGFloat

    init(
        revision: UInt64,
        blockIndex: UInt64,
        kind: UInt8,
        index: UInt64,
        columnCount: UInt64,
        rect: CGRect,
        tableSourceRange: NSRange,
        adjustStep: CGFloat = 8.0
    ) {
        self.revision = revision
        self.blockIndex = blockIndex
        self.kind = kind
        self.index = index
        self.columnCount = columnCount
        self.rect = rect
        self.tableSourceRange = tableSourceRange
        self.adjustStep = adjustStep
    }

    init(_ value: YuStorageTableResizeAccessibilityDivider) {
        revision = value.revision
        blockIndex = value.block_index
        kind = value.kind
        index = value.index
        columnCount = value.column_count
        rect = CGRect(
            // FFI x is the divider line, not the left edge of its hit rectangle.
            x: CGFloat(value.x - value.width / 2),
            y: CGFloat(value.y),
            width: CGFloat(value.width),
            height: CGFloat(value.height)
        )
        tableSourceRange = NSRange(
            location: Int(value.table_source_start_utf16),
            length: Int(value.table_source_end_utf16 - value.table_source_start_utf16)
        )
        adjustStep = CGFloat(value.adjust_step)
    }
}
struct NativeBlockCaret {
    let revision: UInt64
    let sourceUTF16: UInt64
    let blockIndex: UInt64
    let visualUTF16: UInt64
    let roundTripSourceUTF16: UInt64
    let lineIndex: UInt64
    let point: CGPoint
    let height: CGFloat
    let affinity: UInt8
    let shaped: Bool

    init(_ value: YuStorageBlockCaret) {
        revision = value.revision
        sourceUTF16 = value.source_utf16
        blockIndex = value.block_index
        visualUTF16 = value.visual_utf16
        roundTripSourceUTF16 = value.round_trip_source_utf16
        lineIndex = value.line_index
        point = CGPoint(x: CGFloat(value.caret_x), y: CGFloat(value.caret_y))
        height = CGFloat(value.caret_height)
        affinity = value.affinity
        shaped = value.shaped != 0
    }
}
struct NativeMacosRenderHostSnapshot {
    let revision: UInt64
    let compositionGeneration: UInt64
    let frameRevision: UInt64
    let surfaceGeneration: UInt64
    let frameSerial: UInt64
    let commandCount: Int
    let uploadCount: Int
    let damageCount: Int
    let atlasPageCount: Int
    let atlasGlyphCount: Int
    let atlasBytes: Int
    let contentHeight: CGFloat
    let scrollY: CGFloat
    let viewportHeight: CGFloat
    let maxScrollY: CGFloat
    let viewportWidth: CGFloat
    let published: Bool
    let selectionDecorationCount: Int
    let caretDecorationCount: Int
    /// 这一帧画了几处搜索命中底色。它是「改了查询画面真的跟着变了」在真实
    /// 窗口里唯一能被证伪的量，而它来自场景，不来自搜索自己那条路。
    let searchDecorationCount: Int
    /// 这一帧有几个字形带着代码高亮的颜色。见 C 头文件里的说明。
    let highlightedGlyphCount: Int
    let resourceRefreshPending: Bool
    let resourceRetryPending: Bool
    let layoutPending: Bool

    init(_ value: YuStorageMacosRenderHostSnapshot) {
        revision = value.revision
        compositionGeneration = value.composition_generation
        frameRevision = value.frame_revision
        surfaceGeneration = value.surface_generation
        frameSerial = value.frame_serial
        commandCount = Int(value.command_count)
        uploadCount = Int(value.upload_count)
        damageCount = Int(value.damage_count)
        atlasPageCount = Int(value.atlas_page_count)
        atlasGlyphCount = Int(value.atlas_glyph_count)
        atlasBytes = Int(value.atlas_bytes)
        contentHeight = CGFloat(value.content_height)
        scrollY = CGFloat(value.scroll_y)
        viewportHeight = CGFloat(value.viewport_height)
        maxScrollY = CGFloat(value.max_scroll_y)
        viewportWidth = CGFloat(value.viewport_width)
        published = value.published != 0
        selectionDecorationCount = Int(value.selection_decoration_count)
        caretDecorationCount = Int(value.caret_decoration_count)
        searchDecorationCount = Int(value.search_decoration_count)
        highlightedGlyphCount = Int(value.highlighted_glyph_count)
        resourceRefreshPending = value.resource_refresh_pending != 0
        resourceRetryPending = value.resource_retry_pending != 0
        layoutPending = value.layout_pending != 0
    }
}
struct NativeMacosRenderHostSurfaceSnapshot {
    let revision: UInt64
    let compositionGeneration: UInt64
    let surfaceGeneration: UInt64
    let frameSerial: UInt64
    let uploadedPages: Int
    let uploadedImages: Int
    let commandCount: Int
    let damageCount: Int
    let atlasPageCount: Int
    let imageResourceCount: Int
    let imageRequestCount: Int
    let imageFailureCount: Int
    let imageEvictionCount: Int
    let imageAtlasEvictionCount: Int
    let imageCandidateCount: Int
    let imageDuplicateCount: Int
    let imageVisibleCandidateCount: Int
    let imageOverscanCandidateCount: Int
    let imageRetryCount: Int
    let submitted: Bool
    let presentationReused: Bool
    let selectionDecorationCount: Int
    let caretDecorationCount: Int
    /// 这一帧画了几处搜索命中底色。它是「改了查询画面真的跟着变了」在真实
    /// 窗口里唯一能被证伪的量，而它来自场景，不来自搜索自己那条路。
    let searchDecorationCount: Int
    /// 这一帧有几个字形带着代码高亮的颜色。见 C 头文件里的说明。
    let highlightedGlyphCount: Int
    /// Rust 在提交这一帧时给出的结论：可见范围内还有资源没落定。
    /// 平台据此安排一次有界轮询，不自己判断资源状态。
    let resourceRefreshPending: Bool
    let resourceRetryPending: Bool
    let layoutPending: Bool
    /// 这一帧渲染出来的文档总高度，可滚动范围的唯一依据。
    let contentHeight: CGFloat

    init(_ value: YuStorageMacosRenderHostSurfaceSnapshot) {
        revision = value.revision
        compositionGeneration = value.composition_generation
        surfaceGeneration = value.surface_generation
        frameSerial = value.frame_serial
        uploadedPages = Int(value.uploaded_pages)
        uploadedImages = Int(value.uploaded_images)
        commandCount = Int(value.command_count)
        damageCount = Int(value.damage_count)
        atlasPageCount = Int(value.atlas_page_count)
        imageResourceCount = Int(value.image_resource_count)
        imageRequestCount = Int(value.image_request_count)
        imageFailureCount = Int(value.image_failure_count)
        imageEvictionCount = Int(value.image_eviction_count)
        imageAtlasEvictionCount = Int(value.image_atlas_eviction_count)
        imageCandidateCount = Int(value.image_candidate_count)
        imageDuplicateCount = Int(value.image_duplicate_count)
        imageVisibleCandidateCount = Int(value.image_visible_candidate_count)
        imageOverscanCandidateCount = Int(value.image_overscan_candidate_count)
        imageRetryCount = Int(value.image_retry_count)
        submitted = value.submitted != 0
        presentationReused = value.presentation_reused != 0
        selectionDecorationCount = Int(value.selection_decoration_count)
        caretDecorationCount = Int(value.caret_decoration_count)
        searchDecorationCount = Int(value.search_decoration_count)
        highlightedGlyphCount = Int(value.highlighted_glyph_count)
        resourceRefreshPending = value.resource_refresh_pending != 0
        resourceRetryPending = value.resource_retry_pending != 0
        layoutPending = value.layout_pending != 0
        contentHeight = CGFloat(value.content_height)
    }
}
struct NativeCaretScrollRequest {
    let revision: UInt64
    let sourceUTF16: UInt64
    let blockIndex: UInt64
    let caretPoint: NSPoint
    let caretWidth: CGFloat
    let caretHeight: CGFloat
    let currentScrollY: CGFloat
    let targetScrollY: CGFloat
    let margin: CGFloat
    let needsScroll: Bool

    init(_ value: YuStorageCaretScrollRequest) {
        revision = value.revision
        sourceUTF16 = value.source_utf16
        blockIndex = value.block_index
        caretPoint = NSPoint(x: CGFloat(value.caret_x), y: CGFloat(value.caret_y))
        caretWidth = CGFloat(value.caret_width)
        caretHeight = CGFloat(value.caret_height)
        currentScrollY = CGFloat(value.current_scroll_y)
        targetScrollY = CGFloat(value.target_scroll_y)
        margin = CGFloat(value.margin)
        needsScroll = value.needs_scroll != 0
    }
}
struct NativeAccessibilitySnapshot {
    let revision: UInt64
    let numberOfCharacters: Int
    let selectedRange: NSRange
    let lineCount: Int
    let affinity: UInt8

    init(_ value: YuStorageAccessibilitySnapshot) {
        revision = value.revision
        numberOfCharacters = Int(value.number_of_characters_utf16)
        selectedRange = NSRange(
            location: Int(value.selection_start_utf16),
            length: Int(value.selection_end_utf16 - value.selection_start_utf16)
        )
        lineCount = Int(value.line_count)
        affinity = value.selection_affinity
    }
}
struct NativeAccessibilityRange {
    let revision: UInt64
    let range: NSRange

    init(_ value: YuStorageAccessibilityRange) {
        revision = value.revision
        range = NSRange(
            location: Int(value.start_utf16),
            length: Int(value.end_utf16 - value.start_utf16)
        )
    }
}
/// Owned semantic metadata returned by Rust for one Accessibility revision.
/// The host keeps ranges and scalar roles only; node text is fetched through
/// the revision-bound source query when a native Accessibility element needs
/// to speak it.
struct NativeAccessibilitySemanticNode {
    let revision: UInt64
    let index: UInt32
    let parent: UInt32
    let kind: UInt8
    let flags: UInt8
    let level: UInt8
    let sourceRange: NSRange
    let labelRange: NSRange
    let destinationRange: NSRange?
    let actionBlock: UInt64?

    init(_ value: YuStorageAccessibilityNodeV2) {
        revision = value.revision
        index = value.index
        parent = value.parent
        kind = value.kind
        flags = value.flags
        level = value.level
        sourceRange = NSRange(
            location: Int(value.source_start_utf16),
            length: Int(value.source_end_utf16 - value.source_start_utf16)
        )
        labelRange = NSRange(
            location: Int(value.label_start_utf16),
            length: Int(value.label_end_utf16 - value.label_start_utf16)
        )
        if value.destination_start_utf16 == UInt64.max
            || value.destination_end_utf16 < value.destination_start_utf16 {
            destinationRange = nil
        } else {
            destinationRange = NSRange(
                location: Int(value.destination_start_utf16),
                length: Int(value.destination_end_utf16 - value.destination_start_utf16)
            )
        }
        actionBlock = value.action_block == UInt64.max ? nil : value.action_block
    }
}

/// 大纲里的一条标题。与 `NativeAccessibilitySemanticNode` 是并列的两份派生
/// 视图，不是一份套着另一份：语义树是扁平的（每个块都挂在 Document 下），
/// 大纲的全部内容恰恰是标题之间的层级。
///
/// `parent` 指向同一份快照里的 `index`，不是块下标；`UInt32.max` 表示这是
/// 一条根级标题。导航要用的是 `block` 与 `labelRange`。
///
/// **`label`、`identity`、`childCount` 都是 Rust 算好的**（`OutlineTree`）：
/// 剥语法标记、折行、身份链、树的形状，没有一样需要 AppKit。壳里照写第二遍
/// 的表现是同一条标题在两端显示得不一样、展开状态在一端活得下来在另一端活
/// 不下来——都不报错。
struct NativeOutlineStyleRun {
    let range: NSRange
    let traits: UInt8
}

struct NativeOutlineItem {
    let revision: UInt64
    let index: UInt32
    let parent: UInt32
    let level: UInt8
    let block: UInt64
    let sourceRange: NSRange
    let labelRange: NSRange
    /// 面板上显示的那一行文字。
    let label: String
    /// 跨刷新的身份：展开状态与选中行按它记。
    let identity: String
    /// 直接孩子的条数。这份表是前序，两者合起来还原整棵树。
    let childCount: Int

    let styleRuns: [NativeOutlineStyleRun]

    init(_ value: YuStorageOutlineItem, text: [UInt8], styles: [YuStorageOutlineStyleRun]) {
        let offset = Int(value.style_offset)
        let end = offset + Int(value.style_count)
        styleRuns = styles[offset..<end].map {
            NativeOutlineStyleRun(range: NSRange(location: Int($0.start_utf16),
                                                 length: Int($0.end_utf16 - $0.start_utf16)),
                                  traits: $0.traits)
        }
        revision = value.revision
        index = value.index
        parent = value.parent
        level = value.level
        block = value.block
        sourceRange = NSRange(
            location: Int(value.source_start_utf16),
            length: Int(value.source_end_utf16 - value.source_start_utf16)
        )
        labelRange = NSRange(
            location: Int(value.label_start_utf16),
            length: Int(value.label_end_utf16 - value.label_start_utf16)
        )
        label = decodePanelText(
            text,
            offset: value.display_utf8_offset,
            length: value.display_utf8_length
        )
        identity = decodePanelText(
            text,
            offset: value.identity_utf8_offset,
            length: value.identity_utf8_length
        )
        childCount = Int(value.child_count)
    }
}

/// 结果面板上的一行：一处命中，加上它显示成的那行字。
///
/// **上下文裁剪与剥标记都在 Rust**（`SearchResults`）。原来这里还有 `block`
/// 与 `blockRange`，它们唯一的用处是让壳把「命中所在的那一行」裁进块里——
/// 那一步挪走之后它们没有了消费者，跟着从 ABI 上退休。
struct NativeSearchMatch: Equatable {
    let revision: UInt64
    let range: NSRange
    /// 面板上显示的那一行文字。
    let label: String

    init(_ value: YuStorageSearchMatch, text: [UInt8]) {
        revision = value.revision
        range = NSRange(
            location: Int(value.start_utf16),
            length: Int(value.end_utf16 - value.start_utf16)
        )
        label = decodePanelText(
            text,
            offset: value.display_utf8_offset,
            length: value.display_utf8_length
        )
    }
}

/// 从一次调用拷出的那段 UTF-8 里取一片。
///
/// 越界或不是合法 UTF-8 时给空串：那是「这一版拿不到」，面板上少一行字，
/// 而不是一个谁也说不清的字符串。两样都不该发生——同一次调用给的偏移与文本
/// 必然对得上，这里守的是别人日后把它们拆成两个入口。
private func decodePanelText(_ text: [UInt8], offset: UInt64, length: UInt64) -> String {
    let start = Int(offset)
    let end = start + Int(length)
    guard start >= 0, end >= start, end <= text.count else { return "" }
    return String(decoding: text[start..<end], as: UTF8.self)
}

struct NativeComposition {
    let revision: UInt64
    let generation: UInt64
    let replacementRange: NSRange
    let selection: NSRange
    let preeditUTF8Length: Int
    let active: Bool

    init(_ value: YuStorageCompositionState) {
        revision = value.revision
        generation = value.generation
        replacementRange = NSRange(
            location: Int(value.replacement_start_utf16),
            length: Int(value.replacement_end_utf16 - value.replacement_start_utf16)
        )
        selection = NSRange(
            location: Int(value.selection_start_utf16),
            length: Int(value.selection_end_utf16 - value.selection_start_utf16)
        )
        preeditUTF8Length = Int(value.preedit_utf8_length)
        active = value.active != 0
    }
}
struct NativeCompositionProjection {
    let revision: UInt64
    let generation: UInt64
    let replacementRange: NSRange
    let preeditSelection: NSRange
    let visualSelection: NSRange
    let visualReplacementRange: NSRange
    let projectedUTF16Length: Int
    let projectedUTF8Length: Int

    init(_ value: YuStorageCompositionProjection) {
        revision = value.revision
        generation = value.generation
        replacementRange = NSRange(
            location: Int(value.replacement_start_utf16),
            length: Int(value.replacement_end_utf16 - value.replacement_start_utf16)
        )
        preeditSelection = NSRange(
            location: Int(value.preedit_selection_start_utf16),
            length: Int(value.preedit_selection_end_utf16 - value.preedit_selection_start_utf16)
        )
        visualSelection = NSRange(
            location: Int(value.visual_selection_start_utf16),
            length: Int(value.visual_selection_end_utf16 - value.visual_selection_start_utf16)
        )
        visualReplacementRange = NSRange(
            location: Int(value.visual_replacement_start_utf16),
            length: Int(value.visual_replacement_end_utf16 - value.visual_replacement_start_utf16)
        )
        projectedUTF16Length = Int(value.projected_utf16_length)
        projectedUTF8Length = Int(value.projected_utf8_length)
    }
}
struct NativeCompositionShapedCaret {
    let revision: UInt64
    let generation: UInt64
    let sourceUTF16: UInt64
    let blockIndex: UInt64
    let visualUTF16: UInt64
    let roundTripSourceUTF16: UInt64
    let lineIndex: UInt64
    let point: CGPoint
    let size: CGSize
    let visualSelection: NSRange
    let visualReplacement: NSRange
    let affinity: UInt8

    init(_ value: YuStorageCompositionShapedCaret) {
        revision = value.revision
        generation = value.generation
        sourceUTF16 = value.source_utf16
        blockIndex = value.block_index
        visualUTF16 = value.visual_utf16
        roundTripSourceUTF16 = value.round_trip_source_utf16
        lineIndex = value.line_index
        point = CGPoint(x: CGFloat(value.caret_x), y: CGFloat(value.caret_y))
        size = CGSize(width: CGFloat(value.caret_width), height: CGFloat(value.caret_height))
        visualSelection = NSRange(
            location: Int(value.visual_selection_start_utf16),
            length: Int(value.visual_selection_end_utf16 - value.visual_selection_start_utf16)
        )
        visualReplacement = NSRange(
            location: Int(value.visual_replacement_start_utf16),
            length: Int(value.visual_replacement_end_utf16 - value.visual_replacement_start_utf16)
        )
        affinity = value.affinity
    }
}
struct NativeCommandResult {
    let revision: UInt64
    let selection: NSRange
    let affinity: UInt8
    let changed: Bool
    let sourceSync: UInt8
    let oldSourceRange: NSRange?
    let newSourceRange: NSRange?

    init(_ value: YuStorageCommandResult) {
        revision = value.revision
        selection = NSRange(
            location: Int(value.selection_start_utf16),
            length: Int(value.selection_end_utf16 - value.selection_start_utf16)
        )
        affinity = value.affinity
        changed = value.changed != 0
        sourceSync = value.source_sync
        oldSourceRange = sourceSync == 1
            ? NSRange(
                location: Int(value.source_start_utf16),
                length: Int(value.source_old_end_utf16 - value.source_start_utf16)
            )
            : nil
        newSourceRange = sourceSync == 1
            ? NSRange(
                location: Int(value.source_new_start_utf16),
                length: Int(value.source_new_end_utf16 - value.source_new_start_utf16)
            )
            : nil
    }
}
final class StorageBridge {
    private var renderCalendar = RenderCalendarContext()
    var nextRenderCalendarBoundary: Date? { renderCalendar.nextBoundary }
    func invalidateRenderCalendar() { renderCalendar.invalidate() }
    private var handle: OpaquePointer
    private var openedPath: String
    private var cachedSource: String
    private var cachedSourceRevision: UInt64? = nil
    private var accessibilityNodeCapacity = 1
    private var cachedState: NativeStorageState
    private(set) var presentationStorageError: Error?

    enum OpenMode { case existing, untitled, recovery }

    init(path: String, mode: OpenMode = .existing) throws {
        var created: OpaquePointer?
        let bytes = Array(path.utf8)
        let status = bytes.withUnsafeBufferPointer { buffer in
            switch mode {
            case .existing: return yu_storage_session_open(buffer.baseAddress, buffer.count, &created)
            case .untitled: return yu_storage_session_create(buffer.baseAddress, buffer.count, &created)
            case .recovery: return yu_storage_session_open_recovery(buffer.baseAddress, buffer.count, &created)
            }
        }
        guard status == StorageStatus.ok, let created else {
            throw BridgeError.open(status)
        }
        handle = created
        openedPath = path
        cachedSource = ""
        cachedState = NativeStorageState(unavailable: ())

        // Validate the two snapshots needed to construct the native source
        // mirror before returning from init.  A malformed path/file or an ABI
        // mismatch now becomes a normal launch error instead of a later
        // `precondition` abort while AppKit is laying out the first window.
        // All stored properties are initialized: deinit owns handle even if a
        // validation below throws. Manually destroying it here would free twice.
        do {
            guard let library = Bundle.main.url(forResource: "yu_shaders", withExtension: "metallib") else {
                throw NSError(domain: "Yu.Renderer", code: 1,
                userInfo: [NSLocalizedDescriptionKey: L10n.tr("The app is missing yu_shaders.metallib. Rebuild the complete application bundle.")])
            }
            let libraryPath = Array(library.path.utf8)
            let libraryStatus = libraryPath.withUnsafeBufferPointer {
                yu_storage_session_set_shader_library(created, $0.baseAddress, $0.count)
            }
            guard libraryStatus == StorageStatus.ok else {
                throw NSError(domain: "Yu.Renderer", code: Int(libraryStatus),
                userInfo: [NSLocalizedDescriptionKey: L10n.tr("Could not load the app’s Metal shader library.")])
            }
            cachedSource = try copyBytesThrowing { output, capacity, written in
                yu_storage_session_copy_source(
                    created,
                    output,
                    capacity,
                    written
                )
            }
            cachedState = try readState()
            openedPath = try copyBytesThrowing { output, capacity, written in
                yu_storage_session_copy_path(created, output, capacity, written)
            }
        }
        do {
            try configureTableWidthStore()
        } catch {
            // Presentation-cache I/O must not prevent opening the Markdown file.
            presentationStorageError = PresentationStorageError(underlying: error)
        }
    }

    private struct PresentationStorageError: LocalizedError {
        let underlying: Error
        var errorDescription: String? { L10n.format("Could not save or restore table column widths: %@", underlying.localizedDescription) }
    }

    private func configureTableWidthStore() throws {
        let root: URL
        if let override = ProcessInfo.processInfo.environment["YU_PRESENTATION_STATE_DIR"], !override.isEmpty {
            root = URL(fileURLWithPath: override, isDirectory: true)
        } else if CommandLine.arguments.contains(where: { $0.hasSuffix("-self-check") }) {
            root = FileManager.default.temporaryDirectory.appendingPathComponent(
                "yu-presentation-self-check-\(ProcessInfo.processInfo.processIdentifier)", isDirectory: true
            )
        } else {
            guard let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else {
                throw CocoaError(.fileNoSuchFile)
            }
            root = support.appendingPathComponent("Yu/TableWidths", isDirectory: true)
        }
        let bytes = Array(root.path.utf8)
        let status = bytes.withUnsafeBufferPointer {
            yu_storage_session_set_table_width_store(handle, $0.baseAddress, $0.count)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func persistTableWidths() throws {
        let status = yu_storage_session_persist_table_widths(handle)
        guard status == StorageStatus.ok else {
            throw PresentationStorageError(underlying: BridgeError.operation(status))
        }
    }

    struct LocalImageAccess: Decodable {
        let paths: [String]
        let relative: Bool
    }

    func localImageAccess() throws -> LocalImageAccess {
        let json = try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_local_image_access(handle, output, capacity, written)
        }
        return try JSONDecoder().decode(LocalImageAccess.self, from: Data(json.utf8))
    }

    /// Capture on the owner thread. Rust rejects preedit rather than changing it.
    func beginHTMLExport(to url: URL, config: [String: Any]) throws -> NativeHTMLExportTask {
        let options = try JSONSerialization.data(withJSONObject: config, options: [.sortedKeys])
        let destination = Array(url.path.utf8)
        var task: OpaquePointer?
        let status = destination.withUnsafeBufferPointer { target in
            options.withUnsafeBytes { bytes in
                yu_storage_session_html_export_start(handle, target.baseAddress, target.count,
                    bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, &task)
            }
        }
        guard status == StorageStatus.ok, let task else {
            let message = status == YU_STORAGE_INVALID_STATE
            ? L10n.tr("Finish or cancel input method composition before exporting. Export does not change the composition text.")
            : status == YU_STORAGE_RENDER_BUSY
                ? L10n.tr("Two export tasks are already active. Finish or cancel one first.")
                : L10n.format("Could not start HTML export (%d).", status)
            throw NSError(domain: "Yu.Export", code: Int(status), userInfo: [NSLocalizedDescriptionKey: message])
        }
        if SandboxDocumentAccess.shared.enabled {
            do {
                let staging = NativeDocumentLocations.current.root.appendingPathComponent("ExportStaging", isDirectory: true)
                try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true,
                    attributes: [.posixPermissions: 0o700])
                let bytes = Array(staging.path.utf8)
                let configured = bytes.withUnsafeBufferPointer {
                    yu_storage_html_export_set_publisher(task, $0.baseAddress, $0.count, sandboxExportReplacement)
                }
                guard configured == StorageStatus.ok else { throw BridgeError.operation(configured) }
            } catch {
                yu_storage_html_export_cancel(task)
                yu_storage_html_export_destroy(task)
                throw error
            }
        }
        return NativeHTMLExportTask(handle: task)
    }

    deinit {
        yu_storage_session_destroy(handle)
    }

    var path: String {
        copyBytesIfAvailable { output, capacity, written in
            yu_storage_session_copy_path(
                handle,
                output,
                capacity,
                written
            )
        } ?? openedPath
    }

    var source: String {
        let before = sourceRevisionIfAvailable
        if let current = copySourceIfAvailable {
            cachedSource = current
            cachedSourceRevision = before == sourceRevisionIfAvailable ? before : nil
        }
        return cachedSource
    }

    private var sourceRevisionIfAvailable: UInt64? {
        var value: UInt64 = 0
        guard yu_storage_session_revision(handle, &value) == StorageStatus.ok else { return nil }
        return value
    }

    /// Keep the fallback and the input host on the same canonical source after
    /// a command. Session access remains synchronous on the owner thread.
    func sourceAfterCommand(_ result: NativeCommandResult, previousRevision: UInt64) -> String {
        guard sourceRevisionIfAvailable == result.revision else { return source }
        if cachedSourceRevision == result.revision { return cachedSource }

        // A range delta is usable only from a known, immediately preceding
        // revision. Grouped history, missing bases and full syncs read Rust.
        guard result.sourceSync == 1,
              cachedSourceRevision == previousRevision,
              previousRevision < UInt64.max, result.revision == previousRevision + 1,
              let oldRange = result.oldSourceRange, let newRange = result.newSourceRange,
              oldRange.location >= 0, oldRange.length >= 0,
              newRange.location >= 0, newRange.length >= 0,
              newRange.location <= Int.max - newRange.length else { return source }
        let mutable = NSMutableString(string: cachedSource)
        guard oldRange.location <= mutable.length,
              oldRange.length <= mutable.length - oldRange.location,
              let inserted = copySourceRangeIfAvailable(newRange, revision: result.revision),
              inserted.utf16.count == newRange.length,
              sourceRevisionIfAvailable == result.revision else { return source }
        mutable.replaceCharacters(in: oldRange, with: inserted)
        cachedSource = mutable as String
        cachedSourceRevision = result.revision
        return cachedSource
    }

    /// Count canonical UTF-16 units without copying source already synchronized
    /// above. Unknown/stale caches retain the existing full-read fallback.
    var sourceUTF16Length: Int {
        if let snapshot = accessibilitySnapshotIfAvailable,
           cachedSourceRevision == snapshot.revision {
            return snapshot.numberOfCharacters
        }
        return (source as NSString).length
    }

    var copySourceIfAvailable: String? {
        copyBytesIfAvailable { output, capacity, written in
            yu_storage_session_copy_source(
                handle,
                output,
                capacity,
                written
            )
        }
    }

    func projectionCaret(
        revision: UInt64,
        sourceUTF16: UInt64,
        affinity: UInt8
    ) throws -> NativeProjectionCaret {
        var value = YuStorageProjectionCaret()
        let status = yu_storage_session_projection_caret(
            handle,
            revision,
            sourceUTF16,
            affinity,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeProjectionCaret(value)
    }

    func projectionSourceSelection(
        revision: UInt64,
        visualRange: NSRange,
        affinity: UInt8
    ) throws -> NativeProjectionSourceSelection {
        var value = YuStorageProjectionSourceSelection()
        let status = yu_storage_session_projection_source_selection(
            handle,
            revision,
            UInt64(visualRange.location),
            UInt64(visualRange.location + visualRange.length),
            affinity,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeProjectionSourceSelection(value)
    }

    func projectionHitTest(
        revision: UInt64,
        point: CGPoint,
        size: Float,
        maxWidth: Float
    ) throws -> NativeProjectionHit {
        var value = YuStorageProjectionHit()
        let status = yu_storage_session_projection_hit_test(
            handle,
            revision,
            Float(point.x),
            Float(point.y),
            size,
            maxWidth,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeProjectionHit(value)
    }

    /// 用一个文档坐标点探测或开始一次分隔线拖动。
    /// `pointerPosition` 只对 `.begin` 有意义。
    func tableResizeAtDocumentPoint(
        revision: UInt64,
        action: UInt8,
        size: Float,
        maxWidth: Float,
        point: CGPoint,
        tolerance: Float,
        pointerPosition: Float = 0.0
    ) throws -> YuStorageTableResizeHit {
        var value = YuStorageTableResizeHit()
        let status = yu_storage_session_table_resize_at_point(
            handle,
            revision,
            action,
            size,
            maxWidth,
            Float(point.x),
            Float(point.y),
            tolerance,
            pointerPosition,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return value
    }

    func tableResizeHover(
        revision: UInt64, size: Float, maxWidth: Float,
        scrollY: Float, viewportHeight: Float, point: CGPoint, tolerance: Float
    ) throws -> Bool {
        var hit: UInt8 = 0
        let status = yu_storage_session_table_resize_hover(
            handle, revision, size, maxWidth, scrollY, viewportHeight,
            Float(point.x), Float(point.y), tolerance, &hit
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return hit != 0
    }

    func taskCheckboxHitTest(
        revision: UInt64,
        point: CGPoint
    ) throws -> NativeTaskCheckboxHit {
        var value = YuStorageTaskCheckboxHit()
        let status = yu_storage_session_task_checkbox_hit_test(
            handle,
            revision,
            Float(point.x),
            Float(point.y),
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeTaskCheckboxHit(value)
    }

    func codeBlockControls(revision: UInt64) throws -> [NativeCodeBlockControl] {
        var required = 0
        let sizeStatus = yu_storage_session_code_block_controls(
            handle, revision, nil, 0, &required
        )
        guard sizeStatus == StorageStatus.ok else {
            throw BridgeError.operation(sizeStatus)
        }
        if required == 0 { return [] }
        var values = Array(repeating: YuStorageCodeBlockControl(), count: required)
        var written = required
        let fillStatus = values.withUnsafeMutableBufferPointer { buffer in
            yu_storage_session_code_block_controls(
                handle, revision, buffer.baseAddress, buffer.count, &written
            )
        }
        guard fillStatus == StorageStatus.ok, written == required else {
            throw BridgeError.operation(fillStatus)
        }
        return values.map(NativeCodeBlockControl.init)
    }

    /// 推进一次分隔线拖动。`pointerPosition` 只对 `.update` 有意义。
    @discardableResult
    func tableResizeAction(
        revision: UInt64,
        action: UInt8,
        pointerPosition: Float = 0.0
    ) throws -> NativeTableResizeCommit {
        var value = YuStorageTableResizeCommit()
        let status = yu_storage_session_table_resize_action(
            handle,
            revision,
            action,
            pointerPosition,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeTableResizeCommit(value)
    }

    /// 不需要调用方指定 block 的 caret 几何查询。平台不解析 Markdown，
    /// 无法知道某个 source offset 属于哪个 block（不变量 I1）。
    func sourceCaret(
        revision: UInt64,
        sourceUTF16: UInt64,
        affinity: UInt8,
        size: Float,
        maxWidth: Float
    ) throws -> NativeBlockCaret {
        var value = YuStorageBlockCaret()
        let status = yu_storage_session_source_caret(
            handle,
            revision,
            sourceUTF16,
            affinity,
            size,
            maxWidth,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeBlockCaret(value)
    }

    /// One Rust geometry query covers every shaped line and table cell in the
    /// requested source range. AX must not infer a multi-line frame from its
    /// two endpoint carets.
    func sourceRangeBounds(
        revision: UInt64,
        startUTF16: UInt64,
        endUTF16: UInt64,
        size: Float,
        maxWidth: Float
    ) throws -> NSRect {
        var value = YuStorageSourceBounds()
        let status = yu_storage_session_source_range_bounds(
            handle,
            revision,
            startUTF16,
            endUTF16,
            size,
            maxWidth,
            &value
        )
        guard status == StorageStatus.ok, value.revision == revision else {
            throw BridgeError.operation(status)
        }
        return NSRect(
            x: CGFloat(value.x),
            y: CGFloat(value.y),
            width: CGFloat(value.width),
            height: CGFloat(value.height)
        )
    }

    func tableResizeAccessibilityDividers(
        revision: UInt64,
        size: Float,
        maxWidth: Float,
        scrollY: Float,
        viewportHeight: Float
    ) throws -> [NativeTableResizeAccessibilityDivider] {
        var required = 0
        let sizeStatus = yu_storage_session_table_resize_accessibility_dividers(
            handle,
            revision,
            size,
            maxWidth,
            scrollY,
            viewportHeight,
            nil,
            0,
            &required
        )
        guard sizeStatus == StorageStatus.ok else {
            throw BridgeError.operation(sizeStatus)
        }
        if required == 0 { return [] }
        var values = Array(
            repeating: YuStorageTableResizeAccessibilityDivider(),
            count: required
        )
        var written = required
        let fillStatus = values.withUnsafeMutableBufferPointer { buffer in
            yu_storage_session_table_resize_accessibility_dividers(
                handle,
                revision,
                size,
                maxWidth,
                scrollY,
                viewportHeight,
                buffer.baseAddress,
                buffer.count,
                &written
            )
        }
        guard fillStatus == StorageStatus.ok, written == required else {
            throw BridgeError.operation(fillStatus)
        }
        return values.map(NativeTableResizeAccessibilityDivider.init)
    }




    static func referenceDay(at date: Date, timeZone: TimeZone) -> Int32? {
        RenderCalendarContext.referenceDay(at: date, timeZone: timeZone)
    }

    @discardableResult
    func updateRenderCalendar(at now: Date = Date(), timeZone zone: TimeZone = .current) throws -> Bool {
        let session = handle
        return try renderCalendar.update(at: now, timeZone: zone) { day in
            let status = yu_storage_session_macos_set_reference_day(session, day)
            guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        }
    }

    func macosRenderHostFrame(
        revision: UInt64,
        size: Float,
        maxWidth: Float,
        scrollY: Float,
        viewportHeight: Float,
        surfaceGeneration: UInt64,
        appearance: UInt8
    ) throws -> NativeMacosRenderHostSnapshot {
        try updateRenderCalendar()
        var value = YuStorageMacosRenderHostSnapshot()
        let status = yu_storage_session_macos_render_host_frame(
            handle,
            revision,
            size,
            maxWidth,
            scrollY,
            viewportHeight,
            surfaceGeneration,
            appearance,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeMacosRenderHostSnapshot(value)
    }

    func macosRenderHostSurfaceSubmit(
        revision: UInt64,
        size: Float,
        maxWidth: Float,
        scrollY: Float,
        viewportHeight: Float,
        surfaceWidth: Double,
        surfaceHeight: Double,
        scale: Double,
        appearance: UInt8,
        view: UnsafeMutableRawPointer
    ) throws -> NativeMacosRenderHostSurfaceSnapshot {
        try updateRenderCalendar()
        var value = YuStorageMacosRenderHostSurfaceSnapshot()
        let status = yu_storage_session_macos_render_host_surface_submit(
            handle,
            revision,
            size,
            maxWidth,
            scrollY,
            viewportHeight,
            surfaceWidth,
            surfaceHeight,
            scale,
            appearance,
            view,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeMacosRenderHostSurfaceSnapshot(value)
    }

    /// 询问 Rust：按这个几何提交下一帧，是否与已经在屏幕上的那一帧等价。
    ///
    /// 平台只提供 AppKit 才知道的东西——view bounds、clip view 滚动位置、
    /// backing scale。Revision、composition generation、selection 与表格
    /// resize 覆盖全部由 Rust 自己读取，平台不再为了做决策而反复查询状态
    /// （不变量 I3）。
    ///
    /// 查询失败一律按「不是当前帧」处理：多提交一帧只是浪费一次绘制，
    /// 少提交一帧则是画面停在旧内容上，而且没有任何报错。
    func frameIsCurrent(
        size: Float,
        maxWidth: Float,
        scrollY: Float,
        viewportHeight: Float,
        surfaceWidth: Double,
        surfaceHeight: Double,
        scale: Double,
        appearance: UInt8,
        requirePresented: Bool = false
    ) -> Bool {
        if requirePresented {
            return framePresentationTime(size: size, maxWidth: maxWidth, scrollY: scrollY,
                viewportHeight: viewportHeight, surfaceWidth: surfaceWidth,
                surfaceHeight: surfaceHeight, scale: scale, appearance: appearance) != nil
        }
        var geometry = YuStorageFrameGeometry(
            size: size,
            max_width: maxWidth,
            scroll_y: scrollY,
            viewport_height: viewportHeight,
            surface_width: surfaceWidth,
            surface_height: surfaceHeight,
            scale: scale
        )
        var current: UInt8 = 0
        let status = yu_storage_session_frame_is_current(handle, &geometry, appearance, &current)
        guard status == StorageStatus.ok else { return false }
        return current != 0
    }

    func framePresentationTime(size: Float, maxWidth: Float, scrollY: Float,
        viewportHeight: Float, surfaceWidth: Double, surfaceHeight: Double,
        scale: Double, appearance: UInt8) -> Double? {
        var geometry = YuStorageFrameGeometry(size: size, max_width: maxWidth,
            scroll_y: scrollY, viewport_height: viewportHeight, surface_width: surfaceWidth,
            surface_height: surfaceHeight, scale: scale)
        var time = 0.0
        let status = yu_storage_session_frame_presentation_time(handle, &geometry, appearance, &time)
        return status == StorageStatus.ok && time.isFinite && time > 0 ? time : nil
    }

    func trimRenderCaches() throws {
        let status = yu_storage_session_trim_render_caches(handle)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func setFocusMode(_ enabled: Bool) throws {
        let status = yu_storage_session_set_focus_mode(handle, enabled ? 1 : 0)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    private(set) var sourceMode = false

    func setSourceMode(_ enabled: Bool) throws {
        let status = yu_storage_session_set_source_mode(handle, enabled ? 1 : 0)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        sourceMode = enabled
    }

    func macosRenderHostSurfaceDetach() throws {
        let status = yu_storage_session_macos_render_host_surface_detach(handle)
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
    }

    func shapedCaretScrollRequest(
        revision: UInt64,
        size: Float,
        maxWidth: Float,
        scrollY: Float,
        viewportHeight: Float
    ) throws -> NativeCaretScrollRequest {
        var value = YuStorageCaretScrollRequest()
        let status = yu_storage_session_shaped_caret_scroll_request(
            handle,
            revision,
            size,
            maxWidth,
            scrollY,
            viewportHeight,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeCaretScrollRequest(value)
    }

    var state: NativeStorageState {
        if let current = try? readState() {
            cachedState = current
        }
        return cachedState
    }

    /// Rust owns the unsaved-change predicate. A failed query must not allow
    /// callers to discard local content as if the session were clean.
    var isDirty: Bool {
        var value: UInt8 = 1
        guard yu_storage_session_is_dirty(handle, &value) == StorageStatus.ok else { return true }
        return value != 0
    }

    /// The live canonical Revision, without the full state's disk inspection.
    var revision: UInt64 {
        var value: UInt64 = 0
        let status = yu_storage_session_revision(handle, &value)
        precondition(status == StorageStatus.ok, "Rust revision query failed: \(status)")
        return value
    }

    private func readState() throws -> NativeStorageState {
        var value = YuStorageState()
        let status = yu_storage_session_state(handle, &value)
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeStorageState(value)
    }

    /// 有序选区。anchor/focus 是完整形式，有序区间由它推导——两者不需要各占
    /// 一个 FFI 入口。
    var selection: NativeSelection {
        NativeSelection(selectionEndpoints)
    }

    /// 全部选区，按文档顺序，外加主选区的下标。
    ///
    /// `selection` 给的是 primary，两条路各自回答自己的问题：AX 的单数属性、
    /// 滚动、「当前命中」按定义只说得出一个位置，走 `selection`；要画几根光标、
    /// 要知道是不是多光标，走这里。
    var selectionsIfAvailable: (ranges: [NativeSelection], primary: Int)? {
        let revision = self.revision
        var count = 0
        var primary = 0
        let countStatus = yu_storage_session_selections(
            handle,
            revision,
            nil,
            0,
            &count,
            &primary
        )
        guard countStatus == StorageStatus.ok, count > 0 else { return nil }

        var values = Array(repeating: YuStorageSelectionEndpoints(), count: count)
        var written = 0
        let status = values.withUnsafeMutableBufferPointer { buffer in
            yu_storage_session_selections(
                handle,
                revision,
                buffer.baseAddress,
                buffer.count,
                &written,
                &primary
            )
        }
        guard status == StorageStatus.ok, written == count, primary < count else { return nil }
        return (values.map { NativeSelection(NativeSelectionEndpoints($0)) }, primary)
    }

    var selectionEndpoints: NativeSelectionEndpoints {
        var value = YuStorageSelectionEndpoints()
        let status = yu_storage_session_selection_endpoints(handle, &value)
        precondition(
            status == StorageStatus.ok,
            "Rust selection endpoint query failed: \(status)"
        )
        return NativeSelectionEndpoints(value)
    }

    var accessibilitySnapshot: NativeAccessibilitySnapshot {
        var value = YuStorageAccessibilitySnapshot()
        let status = yu_storage_session_accessibility_snapshot(handle, &value)
        precondition(status == StorageStatus.ok, "Rust accessibility snapshot failed: \(status)")
        return NativeAccessibilitySnapshot(value)
    }

    /// Accessibility callbacks can arrive while a document is being closed,
    /// reloaded, or replaced by an external edit. Those callbacks must not
    /// turn a transient Revision-bound error into a process abort.
    var accessibilitySnapshotIfAvailable: NativeAccessibilitySnapshot? {
        var value = YuStorageAccessibilitySnapshot()
        let status = yu_storage_session_accessibility_snapshot(handle, &value)
        guard status == StorageStatus.ok else { return nil }
        return NativeAccessibilitySnapshot(value)
    }

    /// Revision-bound semantic metadata. Reuse only the last required capacity,
    /// not a second tree: the normal fill call constructs the Rust snapshot once.
    /// Growth reports the required count before writing and permits one retry.
    var accessibilitySemanticNodesIfAvailable: [NativeAccessibilitySemanticNode]? {
        let revision = self.revision
        var values = Array(repeating: YuStorageAccessibilityNodeV2(), count: accessibilityNodeCapacity)
        var written = 0
        func fill() -> Int32 {
            values.withUnsafeMutableBufferPointer { buffer in
                yu_storage_session_accessibility_semantic_nodes_v2(
                    handle, revision, buffer.baseAddress, buffer.count, &written
                )
            }
        }
        var status = fill()
        if status == Int32(YU_STORAGE_BUFFER_TOO_SMALL), written > values.count {
            values = Array(repeating: YuStorageAccessibilityNodeV2(), count: written)
            status = fill()
        }
        guard status == StorageStatus.ok, written >= 0, written <= values.count else { return nil }
        accessibilityNodeCapacity = max(written, 1)
        return values.prefix(written).map(NativeAccessibilitySemanticNode.init)
    }

    /// 这一版的大纲：文档里全部标题，按文档顺序（也就是前序），带层级、
    /// 面板上那一行文字、跨刷新的身份。
    ///
    /// 两遍协议，**两个缓冲区一起**：条目里的偏移指进同一次调用拷出的那段
    /// UTF-8，分成两个入口就有了两个可以对不上的答案。刷新可能与关闭、重载
    /// 或外部改动撞在一起，所以 Revision 失配返回 nil 而不是中止进程——面板
    /// 保留上一版，比让一次刷新杀掉进程好。
    var outlineItemsIfAvailable: [NativeOutlineItem]? {
        let revision = self.revision
        var count = 0
        var textLength = 0
        var styleCount = 0
        let countStatus = yu_storage_session_outline_items(
            handle,
            revision,
            nil,
            0,
            &count,
            nil,
            0,
            &textLength, nil, 0, &styleCount
        )
        guard countStatus == StorageStatus.ok else { return nil }
        guard count > 0 else { return [] }

        var values = Array(repeating: YuStorageOutlineItem(), count: count)
        var text = [UInt8](repeating: 0, count: textLength)
        var written = 0
        var textWritten = 0
        var styles = Array(repeating: YuStorageOutlineStyleRun(), count: styleCount)
        var stylesWritten = 0
        let status = values.withUnsafeMutableBufferPointer { buffer in
            text.withUnsafeMutableBufferPointer { textBuffer in
                styles.withUnsafeMutableBufferPointer { styleBuffer in
                    yu_storage_session_outline_items(
                        handle,
                        revision,
                        buffer.baseAddress,
                        buffer.count,
                        &written,
                        textBuffer.baseAddress,
                        textBuffer.count,
                        &textWritten,
                        styleBuffer.baseAddress, styleBuffer.count, &stylesWritten
                    )
                }
            }
        }
        guard status == StorageStatus.ok, written == count, textWritten == textLength, stylesWritten == styleCount else {
            return nil
        }
        return values.map { NativeOutlineItem($0, text: text, styles: styles) }
    }

    /// 换一份查询。空串留下一份 0 个匹配的状态；`nil` 收掉搜索与高亮。
    ///
    /// 不带 Revision：查询与源码正交，一次外部重载不该把用户刚敲的字丢掉。
    @discardableResult
    func setSearchQuery(_ query: String?, matchCase: Bool = true, wholeWords: Bool = false) -> Bool {
        let flags: UInt8 = (matchCase ? 1 : 0) | (wholeWords ? 2 : 0)
        guard let query else {
            return yu_storage_session_set_search_query_options(handle, nil, 0, flags) == StorageStatus.ok
        }
        // A non-null sentinel distinguishes an empty query from clearing search.
        let bytes = Array(query.utf8) + [0]
        return bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_set_search_query_options(handle, buffer.baseAddress, buffer.count - 1, flags)
        } == StorageStatus.ok
    }

    func nextSearchRange(forward: Bool) throws -> NSRange? {
        var output = YuStorageAccessibilityRange()
        var found: UInt8 = 0
        let status = yu_storage_session_next_search_match(handle, revision, forward ? 1 : 0, &output, &found)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        guard found != 0 else { return nil }
        guard let start = Int(exactly: output.start_utf16), let end = Int(exactly: output.end_utf16), end >= start else {
            throw BridgeError.operation(StorageStatus.invalidSelection)
        }
        return NSRange(location: start, length: end - start)
    }

    func searchQueryFromSelection() throws -> String? {
        let expectedRevision = revision
        var length = 0
        let status = yu_storage_session_copy_search_selection(handle, expectedRevision, nil, 0, &length)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        guard length > 0 else { return nil }
        guard length <= 4096 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var bytes = [UInt8](repeating: 0, count: length)
        let copied = bytes.withUnsafeMutableBufferPointer {
            yu_storage_session_copy_search_selection(handle, expectedRevision, $0.baseAddress, $0.count, &length)
        }
        guard copied == StorageStatus.ok, length == bytes.count else { throw BridgeError.operation(copied) }
        return String(decoding: bytes, as: UTF8.self)
    }

    func replaceSearch(with text: String, all: Bool) throws -> NativeCommandResult {
        let expectedRevision = revision
        let bytes = Array(text.utf8)
        var result = YuStorageCommandResult()
        let status = bytes.withUnsafeBufferPointer {
            yu_storage_session_replace_search(handle, expectedRevision, $0.baseAddress, $0.count, all ? 1 : 0, &result)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    /// 当前查询的全部结果行，按文档顺序。与大纲同一个两遍协议。
    var searchMatchesIfAvailable: [NativeSearchMatch]? {
        let revision = self.revision
        var count = 0
        var textLength = 0
        let countStatus = yu_storage_session_search_matches(
            handle,
            revision,
            nil,
            0,
            &count,
            nil,
            0,
            &textLength
        )
        guard countStatus == StorageStatus.ok else { return nil }
        guard count > 0 else { return [] }

        var values = Array(repeating: YuStorageSearchMatch(), count: count)
        var text = [UInt8](repeating: 0, count: textLength)
        var written = 0
        var textWritten = 0
        let status = values.withUnsafeMutableBufferPointer { buffer in
            text.withUnsafeMutableBufferPointer { textBuffer in
                yu_storage_session_search_matches(
                    handle,
                    revision,
                    buffer.baseAddress,
                    buffer.count,
                    &written,
                    textBuffer.baseAddress,
                    textBuffer.count,
                    &textWritten
                )
            }
        }
        guard status == StorageStatus.ok, written == count, textWritten == textLength else {
            return nil
        }
        return values.map { NativeSearchMatch($0, text: text) }
    }

    func accessibilityLineRange(
        _ line: Int,
        revision: UInt64
    ) -> NativeAccessibilityRange? {
        guard line >= 0 else { return nil }
        var value = YuStorageAccessibilityRange()
        let status = yu_storage_session_accessibility_line_range(
            handle,
            revision,
            UInt64(line),
            &value
        )
        guard status == StorageStatus.ok else { return nil }
        return NativeAccessibilityRange(value)
    }

    func accessibilityLine(for offset: Int, revision: UInt64) -> Int? {
        guard offset >= 0 else { return nil }
        var line: UInt64 = 0
        let status = yu_storage_session_accessibility_line_for_position(
            handle,
            revision,
            UInt64(offset),
            &line
        )
        guard status == StorageStatus.ok else { return nil }
        return Int(line)
    }

    var composition: NativeComposition {
        var value = YuStorageCompositionState()
        let status = yu_storage_session_composition(handle, &value)
        precondition(status == StorageStatus.ok, "Rust composition query failed: \(status)")
        return NativeComposition(value)
    }

    var compositionIfAvailable: NativeComposition? {
        var value = YuStorageCompositionState()
        let status = yu_storage_session_composition(handle, &value)
        guard status == StorageStatus.ok else { return nil }
        return NativeComposition(value)
    }

    /// 正向选区就是 anchor 在前、focus 在后的端点形式。
    func setSelection(_ range: NSRange, affinity: UInt8 = 1) throws {
        try setSelectionEndpoints(
            anchorUTF16: UInt64(range.location),
            focusUTF16: UInt64(range.location + range.length),
            affinity: affinity
        )
    }

    func setSelectionEndpoints(
        anchorUTF16: UInt64,
        focusUTF16: UInt64,
        affinity: UInt8 = 1
    ) throws {
        let current = selection
        let status = yu_storage_session_set_selection_endpoints(
            handle,
            current.revision,
            anchorUTF16,
            focusUTF16,
            affinity
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    /// 换一组选区。
    ///
    /// **不在这里排序、不在这里合并。** 归一化归 Rust 的 `Selections` 一家做
    /// ——平台这边送逆序的、重叠的、同一个偏移两次的都行（⌥ 点在一段选区里就是
    /// 最后那种）。自己先排一遍就是仓库里的第二份合并实现，而两份合并必定分叉。
    func setSelections(_ ranges: [NSRange], primary: Int, affinity: UInt8 = 1, affinities: [UInt8]? = nil) throws {
        guard !ranges.isEmpty, primary >= 0, primary < ranges.count,
              affinities == nil || affinities?.count == ranges.count else {
            throw BridgeError.operation(StorageStatus.invalidSelection)
        }
        let current = revision
        let entries = ranges.enumerated().map { index, range in
            YuStorageSelectionEndpoints(
                revision: current,
                anchor_utf16: UInt64(range.location),
                focus_utf16: UInt64(range.location + range.length),
                affinity: affinities?[index] ?? affinity
            )
        }
        let status = entries.withUnsafeBufferPointer { buffer in
            yu_storage_session_set_selections(
                handle,
                current,
                buffer.baseAddress,
                buffer.count,
                primary
            )
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func insertText(_ text: String) throws -> NativeCommandResult {
        let current = revision
        let bytes = Array(text.utf8)
        var result = YuStorageCommandResult()
        let status = bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_insert_text(
                handle,
                current,
                buffer.baseAddress,
                buffer.count,
                &result
            )
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    static func imageURI(forLocalPath path: String) throws -> String {
        let bytes = Array(path.utf8)
        return try bytes.withUnsafeBufferPointer { input in
            var count = 0
            var status = yu_storage_encode_local_image_path(input.baseAddress, input.count, nil, 0, &count)
            guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
            var result = [UInt8](repeating: 0, count: count)
            status = result.withUnsafeMutableBufferPointer { output in
                yu_storage_encode_local_image_path(input.baseAddress, input.count, output.baseAddress, output.count, &count)
            }
            guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
            return String(decoding: result.prefix(count), as: UTF8.self)
        }
    }

    func imageProperties(at source: Int) throws -> NativeImageProperties {
        guard source >= 0 else { throw BridgeError.operation(Int32(YU_STORAGE_INVALID_SELECTION)) }
        var info = YuStorageImageProperties()
        let status = yu_storage_session_image_properties(handle, revision, UInt64(source), &info)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        let destination = try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_image_property(handle, &info, 0, output, capacity, written)
        }
        let alternative = try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_image_property(handle, &info, 1, output, capacity, written)
        }
        return NativeImageProperties(identity: info, destination: destination, alternative: alternative)
    }

    func documentReferenceTarget(at source: Int) throws -> NSRange? {
        guard source >= 0 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var target = YuStorageAccessibilityRange()
        let status = yu_storage_session_document_reference_target(handle, revision, UInt64(source), &target)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        guard target.end_utf16 > target.start_utf16 else { return nil }
        return NSRange(location: Int(target.start_utf16), length: Int(target.end_utf16 - target.start_utf16))
    }

    func revealSourceRange(_ range: NSRange) throws -> Bool {
        guard range.location >= 0, range.length >= 0,
              range.location <= Int.max - range.length else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var changed: UInt8 = 0
        let status = yu_storage_session_reveal_source_range(handle, revision, UInt64(range.location), UInt64(range.location + range.length), &changed)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return changed != 0
    }

    func disclosureHeader(at source: Int, expectedRevision: UInt64) throws -> (range: NSRange, open: Bool)? {
        guard source >= 0 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var target = YuStorageAccessibilityRange()
        var expanded: UInt8 = 0
        let status = yu_storage_session_disclosure_header(handle, expectedRevision, UInt64(source), &target, &expanded)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        guard target.end_utf16 > target.start_utf16 else { return nil }
        return (NSRange(location: Int(target.start_utf16), length: Int(target.end_utf16-target.start_utf16)), expanded != 0)
    }

    func toggleDisclosure(at source: Int, expectedRevision: UInt64) throws -> NativeCommandResult {
        guard source >= 0 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var result = YuStorageCommandResult()
        let status = yu_storage_session_toggle_disclosure(handle, expectedRevision, UInt64(source), &result)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func linkDestination(at source: Int, expectedRevision: UInt64) throws -> String? {
        guard source >= 0 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        let destination = try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_link_destination(handle, expectedRevision, UInt64(source), output, capacity, written)
        }
        return destination.isEmpty ? nil : destination
    }

    func documentDiagnostic(at source: Int) throws -> String {
        guard source >= 0 else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        return try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_document_diagnostic(handle, revision, UInt64(source), output, capacity, written)
        }
    }

    func spellingRanges(in range: NSRange, revision: UInt64) throws -> [NSRange] {
        guard range.location >= 0, range.length >= 0, range.location <= Int.max - range.length else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var count = 0
        var status = yu_storage_session_spelling_ranges(handle, revision, UInt64(range.location), UInt64(NSMaxRange(range)), nil, 0, &count)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        var records = Array(repeating: YuStorageAccessibilityRange(), count: count)
        status = records.withUnsafeMutableBufferPointer {
            yu_storage_session_spelling_ranges(handle, revision, UInt64(range.location), UInt64(NSMaxRange(range)), $0.baseAddress, $0.count, &count)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return records.prefix(count).map { NSRange(location: Int($0.start_utf16), length: Int($0.end_utf16 - $0.start_utf16)) }
    }

    func setSpellingDiagnostics(_ ranges: [NSRange], revision: UInt64) throws {
        guard ranges.count <= 4096, ranges.allSatisfy({ $0.location >= 0 && $0.length > 0 && $0.location <= Int.max - $0.length }) else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        let records = ranges.map { YuStorageAccessibilityRange(revision: revision, start_utf16: UInt64($0.location), end_utf16: UInt64(NSMaxRange($0))) }
        let status = records.withUnsafeBufferPointer {
            yu_storage_session_set_spelling_diagnostics(handle, revision, $0.baseAddress, $0.count)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func replaceSpelling(in range: NSRange, revision: UInt64, with text: String) throws -> NativeCommandResult {
        guard range.location >= 0, range.length > 0, range.location <= Int.max - range.length else { throw BridgeError.operation(StorageStatus.invalidSelection) }
        var info = YuStorageAccessibilityRange(revision: revision, start_utf16: UInt64(range.location), end_utf16: UInt64(NSMaxRange(range)))
        let bytes = Array(text.utf8)
        var result = YuStorageCommandResult()
        let status = bytes.withUnsafeBufferPointer {
            yu_storage_session_replace_spelling(handle, &info, $0.baseAddress, $0.count, &result)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func imageResourceStatus(_ properties: NativeImageProperties) throws -> UInt8 {
        var info = properties.identity
        var resourceStatus: UInt8 = 0
        let status = yu_storage_session_image_resource_status(handle, &info, &resourceStatus)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return resourceStatus
    }

    func retryImage(_ properties: NativeImageProperties) throws {
        var info = properties.identity
        let status = yu_storage_session_retry_image(handle, &info)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func updateImageProperties(_ properties: NativeImageProperties) throws -> NativeCommandResult {
        var info = properties.identity
        let destination = Array(properties.destination.utf8)
        let alternative = Array(properties.alternative.utf8)
        var result = YuStorageCommandResult()
        let status = destination.withUnsafeBufferPointer { path in
            alternative.withUnsafeBufferPointer { label in
                yu_storage_session_update_image_properties(handle, &info,
                    path.baseAddress, path.count, label.baseAddress, label.count, &result)
            }
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func insertLocalImages(_ images: [NativeImageResources.Prepared], at dropTarget: NativeSelectionEndpoints? = nil) throws -> NativeCommandResult {
        var bytes: [UInt8] = []
        var items: [YuStorageImageInput] = []
        for item in images {
            let pathStart = bytes.count
            bytes.append(contentsOf: item.image.destination.utf8)
            let pathEnd = bytes.count
            bytes.append(contentsOf: item.alternative.utf8)
            items.append(YuStorageImageInput(path_start: pathStart, path_end: pathEnd,
                alternative_start: pathEnd, alternative_end: bytes.count))
        }
        var result = YuStorageCommandResult()
        var target = YuStorageSelectionEndpoints()
        if let dropTarget {
            target = YuStorageSelectionEndpoints(revision: dropTarget.revision,
                anchor_utf16: dropTarget.anchorUTF16, focus_utf16: dropTarget.focusUTF16, affinity: dropTarget.affinity)
        }
        let status = withUnsafePointer(to: &target) { targetPointer in
            bytes.withUnsafeBufferPointer { text in
                items.withUnsafeBufferPointer { entries in
                    yu_storage_session_insert_local_images(handle, dropTarget?.revision ?? revision, text.baseAddress, text.count,
                        entries.baseAddress, entries.count, dropTarget == nil ? nil : targetPointer, &result)
                }
            }
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func pasteClipboardText(_ text: String, tabular: Bool) throws -> NativeCommandResult {
        let bytes = Array(text.utf8)
        var result = YuStorageCommandResult()
        let status = bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_paste_text(handle, revision, buffer.baseAddress, buffer.count,
                UInt8(tabular ? YU_STORAGE_PASTE_TABULAR_TEXT : YU_STORAGE_PASTE_PLAIN_TEXT), &result)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func pasteFragments(_ fragments: [String], columns: Int = 0, format: UInt8 = UInt8(YU_STORAGE_FRAGMENT_TEXT)) throws -> NativeCommandResult {
        var bytes: [UInt8] = []
        var ends: [Int] = []
        for fragment in fragments {
            bytes.append(contentsOf: fragment.utf8)
            ends.append(bytes.count)
        }
        var result = YuStorageCommandResult()
        let status = bytes.withUnsafeBufferPointer { text in
            ends.withUnsafeBufferPointer { offsets in
                yu_storage_session_paste_fragments(
                    handle, revision, text.baseAddress, text.count,
                    offsets.baseAddress, offsets.count, columns, format, &result
                )
            }
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    var tableSelectionColumns: Int {
        var columns = 0
        let status = yu_storage_session_table_selection_columns(handle, revision, &columns)
        return status == StorageStatus.ok ? columns : 0
    }

    func selectTableCells(anchor: Int, focus: Int, revision: UInt64) throws {
        guard anchor >= 0, focus >= 0 else { throw BridgeError.clipboard }
        let status = yu_storage_session_select_table_cells(handle, revision, UInt64(anchor), UInt64(focus))
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func copySelectionMarkdown(revision: UInt64) throws -> String {
        try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_selection(handle, revision, UInt8(YU_STORAGE_CLIPBOARD_MARKDOWN), output, capacity, written)
        }
    }

    struct FragmentPayload: Decodable {
        let fragments: [String]
        let format: UInt8
        let tableSource: String?
    }

    func copySelectionPayload(revision: UInt64) throws -> FragmentPayload {
        let json = try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_selection(handle, revision, UInt8(YU_STORAGE_CLIPBOARD_FRAGMENTS), output, capacity, written)
        }
        return try JSONDecoder().decode(FragmentPayload.self, from: Data(json.utf8))
    }

    func copySelectionFragments(revision: UInt64) throws -> [String] {
        try copySelectionPayload(revision: revision).fragments
    }

    func executeCommand(_ command: UInt8, block: UInt64 = 0) throws -> NativeCommandResult {
        var result = YuStorageCommandResult()
        let status = yu_storage_session_execute_command(handle, command, block, &result)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func executeShapedVerticalCommand(
        _ command: UInt8,
        size: Float,
        maxWidth: Float
    ) throws -> NativeCommandResult {
        var result = YuStorageCommandResult()
        let status = yu_storage_session_move_vertical(
            handle,
            revision,
            command,
            size,
            maxWidth,
            &result
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return NativeCommandResult(result)
    }

    func commandAvailable(_ command: UInt8, block: UInt64 = 0) -> Bool {
        var available: UInt8 = 0
        let status = yu_storage_session_command_available(handle, command, block, &available)
        // Availability is a capability query, not a reason to abort the
        // host. During a close/reload race the session can reject it; the
        // native editor should simply leave the command disabled and retain
        // the source fallback.
        guard status == StorageStatus.ok else { return false }
        return available != 0
    }

    func beginComposition(replacementRange: NSRange, preedit: String, selection: NSRange) throws {
        let current = revision
        let bytes = Array(preedit.utf8)
        let status = bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_begin_composition(
                handle,
                current,
                UInt64(replacementRange.location),
                UInt64(replacementRange.location + replacementRange.length),
                buffer.baseAddress,
                buffer.count,
                UInt64(selection.location),
                UInt64(selection.location + selection.length)
            )
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func updateComposition(preedit: String, selection: NSRange) throws {
        let current = composition
        let bytes = Array(preedit.utf8)
        let status = bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_update_composition(
                handle,
                current.revision,
                current.generation,
                buffer.baseAddress,
                buffer.count,
                UInt64(selection.location),
                UInt64(selection.location + selection.length)
            )
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func commitComposition(_ text: String) throws {
        let current = composition
        let bytes = Array(text.utf8)
        let status = bytes.withUnsafeBufferPointer { buffer in
            yu_storage_session_commit_composition(
                handle,
                current.revision,
                current.generation,
                buffer.baseAddress,
                buffer.count
            )
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func cancelComposition() throws {
        let current = composition
        guard current.active else { return }
        let status = yu_storage_session_cancel_composition(
            handle,
            current.revision,
            current.generation
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func copyComposition(_ value: NativeComposition) -> String {
        guard value.active else { return "" }
        return copyBytes { output, capacity, written in
            yu_storage_session_copy_composition(
                handle,
                value.revision,
                value.generation,
                output,
                capacity,
                written
            )
        }
    }

    func compositionProjection(revision: UInt64) throws -> NativeCompositionProjection {
        var value = YuStorageCompositionProjection()
        let status = yu_storage_session_composition_projection(handle, revision, &value)
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeCompositionProjection(value)
    }

    func compositionShapedCaret(
        revision: UInt64,
        generation: UInt64,
        sourceUTF16: UInt64,
        affinity: UInt8,
        size: Float,
        maxWidth: Float
    ) throws -> NativeCompositionShapedCaret {
        var value = YuStorageCompositionShapedCaret()
        let status = yu_storage_session_composition_shaped_caret(
            handle,
            revision,
            generation,
            sourceUTF16,
            affinity,
            size,
            maxWidth,
            &value
        )
        guard status == StorageStatus.ok else {
            throw BridgeError.operation(status)
        }
        return NativeCompositionShapedCaret(value)
    }

    func copySourceRange(_ range: NSRange, revision: UInt64) -> String {
        copyBytes { output, capacity, written in
            yu_storage_session_copy_source_range(
                handle,
                revision,
                UInt64(range.location),
                UInt64(range.location + range.length),
                output,
                capacity,
                written
            )
        }
    }

    func copySourceRangeIfAvailable(_ range: NSRange, revision: UInt64) -> String? {
        copyBytesIfAvailable { output, capacity, written in
            yu_storage_session_copy_source_range(
                handle,
                revision,
                UInt64(range.location),
                UInt64(range.location + range.length),
                output,
                capacity,
                written
            )
        }
    }

    func copyAccessibilityLabel(_ range: NSRange, revision: UInt64) -> String? {
        copyBytesIfAvailable { output, capacity, written in
            yu_storage_session_copy_accessibility_label(
                handle, revision, UInt64(range.location), UInt64(range.location + range.length),
                output, capacity, written
            )
        }
    }

    func copySelection() -> String {
        let current = revision
        return copyBytes { output, capacity, written in
            yu_storage_session_copy_selection(
                handle,
                current,
                UInt8(YU_STORAGE_CLIPBOARD_TEXT),
                output,
                capacity,
                written
            )
        }
    }

    func copySelectionHTML(revision: UInt64) throws -> String {
        try copyBytesThrowing { output, capacity, written in
            yu_storage_session_copy_selection(
                handle,
                revision,
                UInt8(YU_STORAGE_CLIPBOARD_HTML),
                output,
                capacity,
                written
            )
        }
    }

    /// Runs the stateless, allowlisted Rust HTML importer. A policy rejection
    /// is deliberately represented as `nil`, allowing the native paste path
    /// to use its plain-text fallback without exposing parser internals to
    /// Swift.
    func importHTML(_ html: String) throws -> String? {
        let input = Array(html.utf8)
        var required = 0
        let queryStatus = input.withUnsafeBufferPointer { buffer in
            yu_storage_import_html_fragment(
                buffer.baseAddress,
                buffer.count,
                nil,
                0,
                &required
            )
        }
        if queryStatus == StorageStatus.htmlImportRejected {
            return nil
        }
        guard queryStatus == StorageStatus.ok else {
            throw BridgeError.operation(queryStatus)
        }

        var bytes = Array(repeating: UInt8(0), count: required)
        var written = 0
        let copyStatus = bytes.withUnsafeMutableBufferPointer { buffer in
            input.withUnsafeBufferPointer { inputBuffer in
                yu_storage_import_html_fragment(
                    inputBuffer.baseAddress,
                    inputBuffer.count,
                    buffer.baseAddress,
                    buffer.count,
                    &written
                )
            }
        }
        if copyStatus == StorageStatus.htmlImportRejected {
            return nil
        }
        guard copyStatus == StorageStatus.ok,
              written >= 0,
              written <= bytes.count else {
            throw BridgeError.operation(copyStatus)
        }
        return String(decoding: bytes.prefix(written), as: UTF8.self)
    }

    func saveAs(_ url: URL, replaceExisting: Bool, stagingDirectory: URL? = nil) throws {
        let bytes = Array(url.path.utf8)
        let status = bytes.withUnsafeBufferPointer { target in
            if let stagingDirectory {
                let stagingBytes = Array(stagingDirectory.path.utf8)
                return stagingBytes.withUnsafeBufferPointer { staging in
                    yu_storage_session_save_as_with_replacer(handle,
                        target.baseAddress, target.count, replaceExisting ? 1 : 0,
                        staging.baseAddress, staging.count, sandboxReplacement)
                }
            }
            return yu_storage_session_save_as(handle, target.baseAddress, target.count,
                replaceExisting ? 1 : 0)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        openedPath = path
    }

    func writeRecovery(in root: URL) throws {
        try recoveryAction(0, root: root)
    }

    func clearRecovery(in root: URL) throws {
        try recoveryAction(1, root: root)
    }

    private func recoveryAction(_ action: UInt8, root: URL) throws {
        let bytes = Array(root.path.utf8)
        let status = bytes.withUnsafeBufferPointer {
            yu_storage_session_recovery(handle, $0.baseAddress, $0.count, action)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func recoveryURL(in root: URL) throws -> URL {
        try Self.recoveryURL(for: URL(fileURLWithPath: path), in: root)
    }

    static func recoveryURL(for target: URL, in root: URL) throws -> URL {
        let rootBytes = Array(root.path.utf8)
        let targetBytes = Array(target.path.utf8)
        return try rootBytes.withUnsafeBufferPointer { rootBuffer in
            try targetBytes.withUnsafeBufferPointer { targetBuffer in
                var count = 0
                let measured = yu_storage_recovery_copy_path(rootBuffer.baseAddress, rootBuffer.count,
                    targetBuffer.baseAddress, targetBuffer.count, nil, 0, &count)
                guard measured == StorageStatus.ok, count > 0 else { throw BridgeError.operation(measured) }
                var bytes = [UInt8](repeating: 0, count: count)
                let status = bytes.withUnsafeMutableBufferPointer {
                    yu_storage_recovery_copy_path(rootBuffer.baseAddress, rootBuffer.count,
                        targetBuffer.baseAddress, targetBuffer.count, $0.baseAddress, $0.count, &count)
                }
                guard status == StorageStatus.ok, count > 0, count <= bytes.count else { throw BridgeError.operation(status) }
                return URL(fileURLWithPath: String(decoding: bytes.prefix(count), as: UTF8.self))
            }
        }
    }

    static func recoveryTarget(at record: URL) throws -> URL {
        let path = Array(record.path.utf8)
        return try path.withUnsafeBufferPointer { buffer in
            var length = 0
            let measured = yu_storage_recovery_copy_target(buffer.baseAddress, buffer.count, nil, 0, &length)
            guard measured == StorageStatus.ok, length > 0 else { throw BridgeError.operation(measured) }
            var bytes = [UInt8](repeating: 0, count: length)
            let status = bytes.withUnsafeMutableBufferPointer {
                yu_storage_recovery_copy_target(buffer.baseAddress, buffer.count, $0.baseAddress, $0.count, &length)
            }
            guard status == StorageStatus.ok, length > 0, length <= bytes.count else { throw BridgeError.operation(status) }
            return URL(fileURLWithPath: String(decoding: bytes.prefix(length), as: UTF8.self))
        }
    }

    func abortClose() {
        _ = yu_storage_session_close_resolve(handle, UInt8(YU_STORAGE_CLOSE_RESOLVE_ABORT))
    }

    func save(stagingDirectory: URL? = nil) throws {
        var revision: UInt64 = 0
        var bytes: Int = 0
        var changed: UInt8 = 0
        let status: Int32
        if let stagingDirectory {
            let path = Array(stagingDirectory.path.utf8)
            status = path.withUnsafeBufferPointer {
                yu_storage_session_save_with_replacer(handle, $0.baseAddress, $0.count,
                    sandboxReplacement, &revision, &bytes, &changed)
            }
        } else {
            status = yu_storage_session_save(handle, &revision, &bytes, &changed)
        }
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func reload() throws {
        // Reload can reset Revision even if a later presentation restore fails.
        // Keep fallback bytes, but never reuse their old revision as a new base.
        cachedSourceRevision = nil
        var revision: UInt64 = 0
        let status = yu_storage_session_reload(
            handle,
            &revision
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    func requestClose() throws -> YuStorageCloseRequest {
        var request = YuStorageCloseRequest()
        let status = yu_storage_session_request_close(
            handle,
            &request
        )
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
        return request
    }

    /// 结束一次关闭协商。取消 / 保存后关闭 / 丢弃后关闭是同一个协商的三个出口。
    func resolveClose(_ action: UInt8) throws {
        let status = yu_storage_session_close_resolve(handle, action)
        guard status == StorageStatus.ok else { throw BridgeError.operation(status) }
    }

    private func copyBytes(
        _ operation: (
            UnsafeMutablePointer<UInt8>?, Int, UnsafeMutablePointer<Int>?
        ) -> Int32
    ) -> String {
        var required = 0
        let sizeStatus = operation(nil, 0, &required)
        guard sizeStatus == StorageStatus.ok, required >= 0 else { return "" }
        var bytes = Array(repeating: UInt8(0), count: required)
        let copyStatus = bytes.withUnsafeMutableBufferPointer { buffer in
            operation(buffer.baseAddress, buffer.count, &required)
        }
        guard copyStatus == StorageStatus.ok,
              required >= 0,
              required <= bytes.count else {
            return ""
        }
        return String(decoding: bytes.prefix(required), as: UTF8.self)
    }

    private func copyBytesThrowing(
        _ operation: (
            UnsafeMutablePointer<UInt8>?, Int, UnsafeMutablePointer<Int>?
        ) -> Int32
    ) throws -> String {
        var required = 0
        let sizeStatus = operation(nil, 0, &required)
        guard sizeStatus == StorageStatus.ok else {
            throw BridgeError.operation(sizeStatus)
        }
        var bytes = Array(repeating: UInt8(0), count: required)
        var written = required
        let copyStatus = bytes.withUnsafeMutableBufferPointer { buffer in
            operation(buffer.baseAddress, buffer.count, &written)
        }
        guard copyStatus == StorageStatus.ok, written >= 0, written <= bytes.count else {
            throw BridgeError.operation(copyStatus)
        }
        return String(decoding: bytes.prefix(written), as: UTF8.self)
    }

    private func copyBytesIfAvailable(
        _ operation: (
            UnsafeMutablePointer<UInt8>?, Int, UnsafeMutablePointer<Int>?
        ) -> Int32
    ) -> String? {
        var required = 0
        guard operation(nil, 0, &required) == StorageStatus.ok, required >= 0 else {
            return nil
        }
        var bytes = Array(repeating: UInt8(0), count: required)
        var written = required
        let status = bytes.withUnsafeMutableBufferPointer { buffer in
            operation(buffer.baseAddress, buffer.count, &written)
        }
        guard status == StorageStatus.ok, written >= 0, written <= bytes.count else {
            return nil
        }
        return String(decoding: bytes.prefix(written), as: UTF8.self)
    }
}
enum BridgeError: LocalizedError {
    case open(Int32)
    case operation(Int32)
    case clipboard
    case watcher(Int32)

    var errorDescription: String? {
        switch self {
        case .open(let status): return L10n.format("Could not open Markdown file (Rust status %d)", status)
        case .operation(24): return L10n.tr("Could not paste table: row/column count, target range, or cell content is invalid. The document was not modified.")
        case .operation(let status): return L10n.format("Document operation failed (Rust status %d)", status)
        case .clipboard: return L10n.tr("Could not access the macOS clipboard")
        case .watcher(let status):
            let reason = String(cString: strerror(status))
            return L10n.format("Could not monitor the document directory (%@)", reason)
        }
    }
}

struct NativeImageProperties {
    var identity: YuStorageImageProperties
    var destination: String
    var alternative: String
}
