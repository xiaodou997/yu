#ifndef YU_STORAGE_FFI_H
#define YU_STORAGE_FFI_H

#include <stddef.h>
#include <stdint.h>

enum {
    YU_STORAGE_OK = 0,
    YU_STORAGE_NULL_POINTER = 1,
    YU_STORAGE_INVALID_UTF8 = 2,
    YU_STORAGE_IO_ERROR = 3,
    YU_STORAGE_EXTERNAL_CHANGE = 4,
    YU_STORAGE_UNSAVED_CHANGES = 5,
    YU_STORAGE_INVALID_PATH = 6,
    YU_STORAGE_EDITOR_ERROR = 7,
    YU_STORAGE_BUFFER_TOO_SMALL = 8,
    YU_STORAGE_INVALID_STATE = 9,
    YU_STORAGE_KEY_UNHANDLED = 10,
    YU_STORAGE_INVALID_COMMAND = 11,
    YU_STORAGE_INVALID_KEY = 12,
    YU_STORAGE_STALE_REVISION = 13,
    YU_STORAGE_INVALID_SELECTION = 14,
    YU_STORAGE_NO_OVERLAY = 15,
    YU_STORAGE_STALE_COMPOSITION = 16,
    /* 17 退休：S7 第六刀之后导出没有第三种失败了。编号不复用。 */
    YU_STORAGE_HTML_IMPORT_REJECTED = 18,
    YU_STORAGE_SHAPER_UNAVAILABLE = 19,
    YU_STORAGE_INVALID_VIEWPORT_CONFIG = 20,
    YU_STORAGE_RENDER_HOST_UNAVAILABLE = 21,
    YU_STORAGE_TABLE_RESIZE_NOT_ACTIVE = 22,
    /* Temporary presentation backpressure; retry the latest geometry later. */
    YU_STORAGE_RENDER_BUSY = 23,
    YU_STORAGE_INVALID_TABLE_PASTE = 24,
    YU_STORAGE_INVALID_RECOVERY = 25,
};

enum {
    YU_STORAGE_SCENE_PRIMITIVE_BACKGROUND = 0,
    YU_STORAGE_SCENE_PRIMITIVE_TEXT_BOUNDS = 1,
};

enum {
    YU_STORAGE_COMMAND_DELETE_BACKWARD = 1,
    YU_STORAGE_COMMAND_DELETE_FORWARD = 2,
    YU_STORAGE_COMMAND_MOVE_LEFT = 3,
    YU_STORAGE_COMMAND_MOVE_RIGHT = 4,
    YU_STORAGE_COMMAND_INSERT_NEWLINE = 5,
    YU_STORAGE_COMMAND_INDENT_LIST = 6,
    YU_STORAGE_COMMAND_OUTDENT_LIST = 7,
    YU_STORAGE_COMMAND_UNDO = 8,
    YU_STORAGE_COMMAND_REDO = 9,
    YU_STORAGE_COMMAND_TOGGLE_TASK = 10,
    YU_STORAGE_COMMAND_MOVE_WORD_LEFT = 11,
    YU_STORAGE_COMMAND_MOVE_WORD_RIGHT = 12,
    YU_STORAGE_COMMAND_MOVE_UP = 13,
    YU_STORAGE_COMMAND_MOVE_DOWN = 14,
    YU_STORAGE_COMMAND_MOVE_UP_EXTEND = 15,
    YU_STORAGE_COMMAND_MOVE_DOWN_EXTEND = 16,
    YU_STORAGE_COMMAND_MOVE_LEFT_EXTEND = 17,
    YU_STORAGE_COMMAND_MOVE_RIGHT_EXTEND = 18,
    YU_STORAGE_COMMAND_MOVE_WORD_LEFT_EXTEND = 19,
    YU_STORAGE_COMMAND_MOVE_WORD_RIGHT_EXTEND = 20,
    YU_STORAGE_COMMAND_MOVE_DOCUMENT_START = 21,
    YU_STORAGE_COMMAND_MOVE_DOCUMENT_END = 22,
    YU_STORAGE_COMMAND_MOVE_DOCUMENT_START_EXTEND = 23,
    YU_STORAGE_COMMAND_MOVE_DOCUMENT_END_EXTEND = 24,
    YU_STORAGE_COMMAND_TABLE_NEXT = 25,
    YU_STORAGE_COMMAND_TABLE_PREVIOUS = 26,
    YU_STORAGE_COMMAND_DELETE_SELECTIONS = 27,
    YU_STORAGE_COMMAND_TABLE_INSERT_ROW_BEFORE = 28,
    YU_STORAGE_COMMAND_TABLE_INSERT_ROW_AFTER = 29,
    YU_STORAGE_COMMAND_TABLE_DELETE_ROW = 30,
    YU_STORAGE_COMMAND_TABLE_INSERT_COLUMN_BEFORE = 31,
    YU_STORAGE_COMMAND_TABLE_INSERT_COLUMN_AFTER = 32,
    YU_STORAGE_COMMAND_TABLE_DELETE_COLUMN = 33,
    YU_STORAGE_COMMAND_TABLE_ALIGN_LEFT = 34,
    YU_STORAGE_COMMAND_TABLE_ALIGN_CENTER = 35,
    YU_STORAGE_COMMAND_TABLE_ALIGN_RIGHT = 36,
    YU_STORAGE_COMMAND_TABLE_ALIGN_DEFAULT = 37,
    YU_STORAGE_COMMAND_DELETE_WORD_BACKWARD = 38,
    YU_STORAGE_COMMAND_DELETE_WORD_FORWARD = 39,

};

enum {
    YU_STORAGE_SOURCE_SYNC_NONE = 0,
    YU_STORAGE_SOURCE_SYNC_RANGE = 1,
    YU_STORAGE_SOURCE_SYNC_FULL = 2,
    YU_STORAGE_CARET_AFFINITY_UPSTREAM = 0,
    YU_STORAGE_CARET_AFFINITY_DOWNSTREAM = 1,
};

/* Stable parser-owned block tags used by projection snapshots. These values
 * mirror BlockKind::viewport_tag(), but the Rust enum layout is not part of
 * the C ABI. */
enum {
    YU_STORAGE_PROJECTION_BLOCK_BLANK_LINE = 0,
    YU_STORAGE_PROJECTION_BLOCK_REFERENCE_DEFINITION = 1,
    YU_STORAGE_PROJECTION_BLOCK_PARAGRAPH = 2,
    YU_STORAGE_PROJECTION_BLOCK_HEADING = 3,
    YU_STORAGE_PROJECTION_BLOCK_FENCED_CODE = 4,
    YU_STORAGE_PROJECTION_BLOCK_BLOCK_QUOTE = 5,
    YU_STORAGE_PROJECTION_BLOCK_LIST_ITEM = 6,
    YU_STORAGE_PROJECTION_BLOCK_TASK_LIST_ITEM = 7,
    YU_STORAGE_PROJECTION_BLOCK_THEMATIC_BREAK = 8,
    YU_STORAGE_PROJECTION_BLOCK_INDENTED_CODE = 9,
    YU_STORAGE_PROJECTION_BLOCK_HTML_BLOCK = 10,
    YU_STORAGE_PROJECTION_BLOCK_FRONT_MATTER = 11,
};

enum {
    YU_STORAGE_PROJECTION_INLINE = 0,
    YU_STORAGE_PROJECTION_FENCED_CODE = 1,
    YU_STORAGE_PROJECTION_REFERENCE_DEFINITION = 2,
    YU_STORAGE_PROJECTION_TASK_LIST = 3,
    YU_STORAGE_PROJECTION_HEADING = 4,
    YU_STORAGE_PROJECTION_BLOCK_QUOTE = 5,
    YU_STORAGE_PROJECTION_LIST = 6,
    YU_STORAGE_PROJECTION_TABLE = 7,
};

enum {
    YU_STORAGE_TABLE_ALIGNMENT_DEFAULT = 0,
    YU_STORAGE_TABLE_ALIGNMENT_LEFT = 1,
    YU_STORAGE_TABLE_ALIGNMENT_CENTER = 2,
    YU_STORAGE_TABLE_ALIGNMENT_RIGHT = 3,
};

/* System appearance. The platform sends one byte per frame; the colors are
 * chosen in yu-workspace, not here — what crosses is a fact, what comes back
 * is a whole palette. Unknown values are treated as light rather than
 * rejected: refusing a frame over an unrecognised enum would blank the
 * window, and a light frame is at least readable (invariant I5). */
enum {
    YU_STORAGE_APPEARANCE_LIGHT = 0,
    YU_STORAGE_APPEARANCE_DARK = 1,
    YU_STORAGE_THEME_YU_LIGHT = 2,
    YU_STORAGE_THEME_YU_DARK = 3,
};

/* Clipboard payload format for yu_storage_session_copy_selection. */
enum {
    YU_STORAGE_CLIPBOARD_TEXT = 0,
    YU_STORAGE_CLIPBOARD_HTML = 1,
    YU_STORAGE_CLIPBOARD_MARKDOWN = 2,
    YU_STORAGE_CLIPBOARD_FRAGMENTS = 3,
    YU_STORAGE_FRAGMENT_TEXT = 0,
    YU_STORAGE_FRAGMENT_MARKDOWN = 1,
    YU_STORAGE_FRAGMENT_HTML = 2,
    YU_STORAGE_FRAGMENT_HTML_TABLE = 3,
};

/* Which axis a table divider belongs to. */
enum {
    YU_STORAGE_TABLE_RESIZE_NONE = 0,
    YU_STORAGE_TABLE_RESIZE_COLUMN = 1,
    YU_STORAGE_TABLE_RESIZE_ROW = 2,
};

/* Actions for yu_storage_session_table_resize_at_point. */
enum {
    YU_STORAGE_TABLE_RESIZE_PROBE = 0,
    YU_STORAGE_TABLE_RESIZE_BEGIN = 1,
};

/* Actions for yu_storage_session_table_resize_action. */
enum {
    YU_STORAGE_TABLE_RESIZE_UPDATE = 0,
    YU_STORAGE_TABLE_RESIZE_FINISH = 1,
    YU_STORAGE_TABLE_RESIZE_CANCEL = 2,
};

enum {
    YU_STORAGE_DISK_UNCHANGED = 0,
    YU_STORAGE_DISK_CHANGED = 1,
    YU_STORAGE_DISK_MISSING = 2,
};

enum {
    YU_STORAGE_BOM_ABSENT = 0,
    YU_STORAGE_BOM_PRESENT = 1,
};

enum {
    YU_STORAGE_CLOSE_OPEN = 0,
    YU_STORAGE_CLOSE_CLOSED = 1,
    YU_STORAGE_CLOSE_PROMPT_SAVE = 2,
    YU_STORAGE_CLOSE_PROMPT_EXTERNAL_CHANGED = 3,
    YU_STORAGE_CLOSE_PROMPT_EXTERNAL_MISSING = 4,
};

enum {
    YU_STORAGE_CLOSE_NOW = 0,
    YU_STORAGE_CLOSE_PROMPT = 1,
    YU_STORAGE_CLOSE_ALREADY_CLOSED = 2,
};

enum {
    YU_STORAGE_CLOSE_RESOLVE_CANCEL = 0,
    YU_STORAGE_CLOSE_RESOLVE_SAVE = 1,
    YU_STORAGE_CLOSE_RESOLVE_DISCARD = 2,
    YU_STORAGE_CLOSE_RESOLVE_ABORT = 3,
};

enum {
    YU_STORAGE_ACCESSIBILITY_PARENT_NONE = UINT32_MAX,
    /* 大纲里没有上一级标题的那几条（文档的根级标题）。 */
    YU_STORAGE_OUTLINE_PARENT_NONE = UINT32_MAX,
    YU_STORAGE_ACCESSIBILITY_FLAG_ORDERED = 1 << 0,
    YU_STORAGE_ACCESSIBILITY_FLAG_TASK_DONE = 1 << 1,
    YU_STORAGE_ACCESSIBILITY_FLAG_EXPANDED = 1 << 2,
    YU_STORAGE_ACCESSIBILITY_KIND_DOCUMENT = 1,
    YU_STORAGE_ACCESSIBILITY_KIND_HEADING = 2,
    YU_STORAGE_ACCESSIBILITY_KIND_PARAGRAPH = 3,
    YU_STORAGE_ACCESSIBILITY_KIND_CODE_BLOCK = 4,
    YU_STORAGE_ACCESSIBILITY_KIND_BLOCK_QUOTE = 5,
    YU_STORAGE_ACCESSIBILITY_KIND_LIST_ITEM = 6,
    YU_STORAGE_ACCESSIBILITY_KIND_TASK_LIST_ITEM = 7,
    YU_STORAGE_ACCESSIBILITY_KIND_EMPHASIS = 8,
    YU_STORAGE_ACCESSIBILITY_KIND_STRONG = 9,
    YU_STORAGE_ACCESSIBILITY_KIND_CODE_SPAN = 10,
    YU_STORAGE_ACCESSIBILITY_KIND_LINK = 11,
    YU_STORAGE_ACCESSIBILITY_KIND_IMAGE = 12,
    YU_STORAGE_ACCESSIBILITY_KIND_AUTOLINK = 13,
    YU_STORAGE_ACCESSIBILITY_KIND_REFERENCE_LINK = 14,
    YU_STORAGE_ACCESSIBILITY_KIND_REFERENCE_IMAGE = 15,
    YU_STORAGE_ACCESSIBILITY_KIND_DISCLOSURE = 16,
};

#define YU_STORAGE_ACCESSIBILITY_NO_RANGE UINT64_MAX
#define YU_STORAGE_ACCESSIBILITY_NO_ACTION_BLOCK UINT64_MAX

typedef struct YuStorageSession YuStorageSession;
typedef struct YuStorageWorkspaceIndex YuStorageWorkspaceIndex;
/* Metadata-only background scan. Destroy cancels without blocking the UI.
 * Query returns RENDER_BUSY while loading; otherwise a stable UTF-8 JSON
 * snapshot {root, total, truncated, skipped, files:[{path,relative}]}.
 * Query/resolve use length-then-copy; handles are confined to one UI thread. */
int32_t yu_storage_workspace_start(const uint8_t *root, size_t length, YuStorageWorkspaceIndex **output);
void yu_storage_workspace_destroy(YuStorageWorkspaceIndex *handle);
int32_t yu_storage_workspace_query(YuStorageWorkspaceIndex *handle,
    const uint8_t *query, size_t length, uint8_t *output, size_t capacity, size_t *written);
int32_t yu_storage_workspace_resolve(const YuStorageWorkspaceIndex *handle,
    const uint8_t *path, size_t length, uint8_t *output, size_t capacity, size_t *written);
typedef struct YuStorageHtmlExport YuStorageHtmlExport;

/* Whole-document export; task owns an immutable snapshot and independent helper.
 * All handle calls remain serialized on the owner thread; conversion is async. */
int32_t yu_storage_session_html_export_start(const YuStorageSession *session,
    const uint8_t *target, size_t target_length, const uint8_t *config,
    size_t config_length, YuStorageHtmlExport **output);
/* Thread-safe callback; overwrite is the captured consent. No pointer retention. */
typedef int32_t (*YuStorageExportReplaceCallback)(const uint8_t *, size_t,
    const uint8_t *, size_t, uint8_t);
int32_t yu_storage_html_export_set_publisher(const YuStorageHtmlExport *task,
    const uint8_t *staging, size_t staging_length, YuStorageExportReplaceCallback replace);
int32_t yu_storage_html_export_copy_status(const YuStorageHtmlExport *task,
    uint8_t *output, size_t capacity, size_t *written);
int32_t yu_storage_html_export_commit(const YuStorageHtmlExport *task, uint8_t allow_warnings);
/* Replay a zero-based frozen page into the caller-owned live CGContext. */
int32_t yu_storage_print_draw_page(const YuStorageHtmlExport *task, uint32_t page, void *context);
/* Print-preparation tasks only: 0 = capture approved target, 1 = publish private spool. */
int32_t yu_storage_print_output(const YuStorageHtmlExport *task, const uint8_t *path,
    size_t length, uint8_t action);
void yu_storage_html_export_cancel(const YuStorageHtmlExport *task);
void yu_storage_html_export_destroy(YuStorageHtmlExport *task);

typedef struct YuStorageState {
    uint64_t revision;
    uint64_t saved_revision;
    uint8_t dirty;
    uint8_t disk_state;
    uint8_t bom;
    uint8_t close_state;
} YuStorageState;

typedef struct YuStorageCloseRequest {
    uint8_t result;
    uint8_t close_state;
} YuStorageCloseRequest;


/* Revision-bound selection endpoints. The anchor/focus pair preserves the
 * direction of a native visual drag; the ordered range is derived by the
 * caller from min/max and does not need its own ABI entry. */
typedef struct YuStorageSelectionEndpoints {
    uint64_t revision;
    uint64_t anchor_utf16;
    uint64_t focus_utf16;
    uint8_t affinity;
} YuStorageSelectionEndpoints;

typedef struct YuStorageProjectionCaret {
    uint64_t revision;
    uint64_t source_utf16;
    uint64_t visual_utf16;
    uint64_t round_trip_source_utf16;
    uint8_t affinity;
} YuStorageProjectionCaret;



/* Reverse selection mapping for a native visual mirror. Non-collapsed visual
 * edges map to the outer source range, retaining hidden Markdown syntax. */
typedef struct YuStorageProjectionSourceSelection {
    uint64_t revision;
    uint64_t visual_start_utf16;
    uint64_t visual_end_utf16;
    uint64_t source_start_utf16;
    uint64_t source_end_utf16;
    uint64_t round_trip_visual_start_utf16;
    uint64_t round_trip_visual_end_utf16;
    uint8_t affinity;
} YuStorageProjectionSourceSelection;

/* Canonical source position and snapped document-space caret coordinates. */
typedef struct YuStorageSourceHit {
    uint64_t revision;
    uint64_t source_utf16;
    float x;
    float y;
    uint8_t affinity;
} YuStorageSourceHit;

/* Revision-bound metrics-layout hit-test result. x/y are projection-local
 * layout coordinates, not screen coordinates. */
typedef struct YuStorageProjectionHit {
    uint64_t revision;
    uint64_t source_utf16;
    uint64_t visual_utf16;
    uint64_t round_trip_source_utf16;
    /* Complete Markdown image source range, or
     * YU_STORAGE_IMAGE_DESTINATION_NONE for a regular text hit. */
    uint64_t image_source_start_utf16;
    uint64_t image_source_end_utf16;
    uint64_t content_source_start_utf16;
    uint64_t content_source_end_utf16;
    uint64_t navigation_target_start_utf16;
    uint64_t navigation_target_end_utf16;
    uint64_t line;
    float x;
    float y;
    /* Document-space image bounds for an image hit; all zero otherwise. */
    float image_x;
    float image_y;
    float image_width;
    float image_height;
    uint8_t affinity;
} YuStorageProjectionHit;

/* Revision/generation-bound transient source/visual projection metadata.
 * Canonical source remains unchanged while a composition is active. */
typedef struct YuStorageCompositionProjection {
    uint64_t revision;
    uint64_t generation;
    uint64_t replacement_start_utf16;
    uint64_t replacement_end_utf16;
    uint64_t preedit_selection_start_utf16;
    uint64_t preedit_selection_end_utf16;
    uint64_t visual_selection_start_utf16;
    uint64_t visual_selection_end_utf16;
    uint64_t projected_utf16_length;
    uint64_t projected_utf8_length;
    /* UTF-16 range occupied by transient preedit in the visual projection. */
    uint64_t visual_replacement_start_utf16;
    uint64_t visual_replacement_end_utf16;
} YuStorageCompositionProjection;


/* Revision/generation-bound shaped caret geometry for the active
 * marked-text projection. caret_x/caret_y use document content coordinates; visual
 * UTF-16 ranges remain in the full transient projected stream. */
typedef struct YuStorageCompositionShapedCaret {
    uint64_t revision;
    uint64_t generation;
    uint64_t source_utf16;
    uint64_t block_index;
    uint64_t visual_utf16;
    uint64_t round_trip_source_utf16;
    uint64_t line_index;
    float caret_x;
    float caret_y;
    float caret_width;
    float caret_height;
    uint64_t visual_selection_start_utf16;
    uint64_t visual_selection_end_utf16;
    uint64_t visual_replacement_start_utf16;
    uint64_t visual_replacement_end_utf16;
    uint8_t affinity;
} YuStorageCompositionShapedCaret;






/* One source-backed task checkbox from the currently published retained
 * frame. Bounds use document-space scene coordinates; the marker range is the
 * exact parser-owned [ ]/[x] source range. */
typedef struct YuStorageTaskCheckboxHit {
    uint64_t revision;
    uint64_t block_index;
    uint64_t marker_start_utf16;
    uint64_t marker_end_utf16;
    float x;
    float y;
    float width;
    float height;
} YuStorageTaskCheckboxHit;

/* One visible fenced-code toolbar from the currently published retained frame.
 * Source ranges are exact parser-owned UTF-16 ranges; bounds are document-space. */
typedef struct YuStorageCodeBlockControl {
    uint64_t revision;
    uint64_t block_index;
    uint64_t info_start_utf16;
    uint64_t info_end_utf16;
    uint64_t content_start_utf16;
    uint64_t content_end_utf16;
    float x;
    float y;
    float width;
    float height;
    float copy_x;
    float copy_y;
    float copy_width;
    float copy_height;
} YuStorageCodeBlockControl;

/* Revision-bound hit-test result for an internal visible table divider. kind
 * is YU_STORAGE_TABLE_RESIZE_COLUMN or YU_STORAGE_TABLE_RESIZE_ROW; index is
 * the column/row immediately before the divider and position is local x/y. */
typedef struct YuStorageTableResizeHit {
    uint64_t revision;
    uint64_t block_index;
    uint8_t kind;
    uint64_t index;
    float position;
} YuStorageTableResizeHit;

/* Revision-bound, document-space metadata for one visible table column
 * divider. This is a read-only Accessibility/inspection descriptor; it does
 * not open a resize gesture or mutate source, selection, history or layout.
 * When a session-only column preview exists, geometry reflects that preview. */
typedef struct YuStorageTableResizeAccessibilityDivider {
    uint64_t revision;
    uint64_t block_index;
    uint8_t kind;
    uint64_t index;
    uint64_t column_count;
    float x;
    float y;
    float width;
    float height;
    uint64_t table_source_start_utf16;
    uint64_t table_source_end_utf16;
    /* Column-width step for one VoiceOver increment/decrement, derived from the
     * table's own row height. This is a policy, not platform information: the
     * platform used to query font metrics through a dedicated FFI just to
     * compute it (I3). */
    float adjust_step;
} YuStorageTableResizeAccessibilityDivider;

/* Revision-bound, source-neutral geometry produced by a native table resize
 * gesture. update returns a preview; finish returns the final candidate. */
typedef struct YuStorageTableResizeCommit {
    uint64_t revision;
    uint64_t block_index;
    uint8_t kind;
    uint64_t index;
    float initial_position;
    float final_position;
    float delta;
} YuStorageTableResizeCommit;



/* Revision-bound source caret from the shared layout snapshot.
 * caret_x/caret_y use document content coordinates, excluding reading-column
 * padding; caret_height is the actual shaped line height. */
typedef struct YuStorageBlockCaret {
    uint64_t revision;
    uint64_t source_utf16;
    uint64_t block_index;
    uint64_t visual_utf16;
    uint64_t round_trip_source_utf16;
    uint64_t line_index;
    float caret_x;
    float caret_y;
    float caret_width;
    float caret_height;
    uint8_t affinity;
    uint8_t shaped;
} YuStorageBlockCaret;

/* Document-space bounds of a source range from shaped visual lines. */
typedef struct YuStorageSourceBounds {
    uint64_t revision;
    float x;
    float y;
    float width;
    float height;
} YuStorageSourceBounds;



/* Revision-bound shaped caret geometry and absolute document scroll target. */
typedef struct YuStorageCaretScrollRequest {
    uint64_t revision;
    uint64_t source_utf16;
    uint64_t block_index;
    float caret_x;
    float caret_y;
    float caret_width;
    float caret_height;
    float current_scroll_y;
    float target_scroll_y;
    float margin;
    uint8_t needs_scroll;
} YuStorageCaretScrollRequest;

enum {
    YU_STORAGE_RENDER_COMMAND_FILL_RECT = 0,
    YU_STORAGE_RENDER_COMMAND_GLYPH = 1,
    YU_STORAGE_RENDER_COMMAND_IMAGE = 2,
    YU_STORAGE_RENDER_COMMAND_EMBEDDED_SVG = 3,
    YU_STORAGE_RENDER_COMMAND_TASK_CHECKBOX = 4,
    YU_STORAGE_RENDER_PAGE_NONE = UINT32_MAX,
    YU_STORAGE_IMAGE_DESTINATION_NONE = UINT64_MAX,
    YU_STORAGE_IMAGE_INLINE = 0,
    YU_STORAGE_IMAGE_REFERENCE = 1,
    YU_STORAGE_IMAGE_RESOURCE_UNKNOWN = 0,
    YU_STORAGE_IMAGE_RESOURCE_PENDING = 1,
    YU_STORAGE_IMAGE_RESOURCE_READY = 2,
    YU_STORAGE_IMAGE_RESOURCE_FAILED = 3,
    YU_STORAGE_EMBEDDED_RESOURCE_UNKNOWN = 0,
    YU_STORAGE_EMBEDDED_RESOURCE_PENDING = 1,
    YU_STORAGE_EMBEDDED_RESOURCE_READY = 2,
    YU_STORAGE_EMBEDDED_RESOURCE_FAILED = 3,
    YU_STORAGE_EMBEDDED_RESOURCE_UNSUPPORTED = 4,
    YU_STORAGE_EMBEDDED_MATH = 0,
    YU_STORAGE_EMBEDDED_MERMAID = 1,
};







/* Scalar lifecycle state owned by the persistent Rust macOS render host.
 * UINT64_MAX in frame_revision/frame_serial means that no frame has been
 * accepted for the current Revision yet. Render commands and atlas bytes
 * remain Rust-owned; this snapshot is for native lifecycle coordination. */
typedef struct YuStorageMacosRenderHostSnapshot {
    uint64_t revision;
    uint64_t composition_generation;
    uint64_t frame_revision;
    uint64_t surface_generation;
    uint64_t frame_serial;
    uint64_t command_count;
    uint64_t upload_count;
    uint64_t damage_count;
    uint64_t atlas_page_count;
    uint64_t atlas_glyph_count;
    uint64_t atlas_bytes;
    float content_height;
    float scroll_y;
    float viewport_height;
    float max_scroll_y;
    float viewport_width;
    uint8_t published;
    uint64_t selection_decoration_count;
    uint64_t caret_decoration_count;
    uint64_t search_decoration_count;
    /* How many glyphs in this frame carry a code-highlight color (a color
     * other than this frame's body text color). This is the real-window
     * criterion for syntax highlighting: it is counted from scene primitives,
     * not from the decoration path that produced it. */
    uint64_t highlighted_glyph_count;
    /* Non-zero when the visible range still has an image or embedded resource
     * that has not settled. The platform schedules one more submit so Rust can
     * drain its worker results; it does not classify resource states itself. */
    uint8_t resource_refresh_pending;
    uint8_t resource_retry_pending;
    uint8_t layout_pending;
} YuStorageMacosRenderHostSnapshot;

typedef struct YuStorageMacosRenderHostSurfaceSnapshot {
    uint64_t revision;
    uint64_t composition_generation;
    uint64_t surface_generation;
    uint64_t frame_serial;
    uint64_t uploaded_pages;
    uint64_t uploaded_images;
    uint64_t command_count;
    uint64_t damage_count;
    uint64_t atlas_page_count;
    uint64_t image_resource_count;
    uint64_t image_request_count;
    uint64_t image_failure_count;
    uint64_t image_eviction_count;
    uint64_t image_atlas_eviction_count;
    uint64_t image_candidate_count;
    uint64_t image_duplicate_count;
    uint64_t image_visible_candidate_count;
    uint64_t image_overscan_candidate_count;
    uint64_t image_retry_count;
    uint8_t submitted;
    /* Non-zero when the existing retained frame was presented at a new scroll
     * origin without rebuilding Markdown layout or glyphs. */
    uint8_t presentation_reused;
    uint64_t selection_decoration_count;
    uint64_t caret_decoration_count;
    uint64_t search_decoration_count;
    uint64_t highlighted_glyph_count;
    uint8_t resource_refresh_pending;
    uint8_t resource_retry_pending;
    uint8_t layout_pending;
    /* Rendered document height for this frame. The scrollable extent must come
     * from here: the platform has no second layout to derive it from (I5). */
    float content_height;
} YuStorageMacosRenderHostSurfaceSnapshot;

typedef struct YuStorageAccessibilitySnapshot {
    uint64_t revision;
    uint64_t number_of_characters_utf16;
    uint64_t selection_start_utf16;
    uint64_t selection_end_utf16;
    uint64_t line_count;
    uint8_t selection_affinity;
} YuStorageAccessibilitySnapshot;

typedef struct YuStorageAccessibilityRange {
    uint64_t revision;
    uint64_t start_utf16;
    uint64_t end_utf16;
} YuStorageAccessibilityRange;

typedef struct YuStorageAccessibilityNodeV2 {
    uint64_t revision;
    uint32_t index;
    uint32_t parent;
    uint8_t kind;
    uint8_t flags;
    uint8_t level;
    uint8_t reserved;
    uint64_t source_start_utf16;
    uint64_t source_end_utf16;
    uint64_t label_start_utf16;
    uint64_t label_end_utf16;
    uint64_t destination_start_utf16;
    uint64_t destination_end_utf16;
    uint64_t action_block;
} YuStorageAccessibilityNodeV2;

/* 大纲里的一条标题。与 YuStorageAccessibilityNodeV2 是并列的两份派生视图，
 * 不是一份套着另一份：语义树是扁平的（每个块都挂在 Document 下），大纲的
 * 全部内容恰恰是标题之间的层级。
 *
 * 导航不另开入口：拿 label_start_utf16 调
 * yu_storage_session_set_selection_endpoints，再调
 * yu_storage_session_shaped_caret_scroll_request。 */
/* Label-relative UTF-16 runs; traits: bold=1, italic=2, code=4. */
typedef struct YuStorageOutlineStyleRun {
    uint64_t start_utf16;
    uint64_t end_utf16;
    uint8_t traits;
    uint8_t reserved[7];
} YuStorageOutlineStyleRun;

typedef struct YuStorageOutlineItem {
    uint64_t revision;
    uint32_t index;
    uint32_t parent;
    uint8_t level;
    uint8_t reserved[7];
    uint64_t block;
    uint64_t source_start_utf16;
    uint64_t source_end_utf16;
    uint64_t label_start_utf16;
    uint64_t label_end_utf16;
    /* 直接孩子的条数。这份表按文档顺序，也就是前序，所以「前序 + 直接孩子
     * 数」足以无歧义地还原整棵树——壳里因此没有一次查表，也没有「父亲查不到
     * 怎么办」那一支。parent 留着，两者互为对方的参照。 */
    uint64_t child_count;
    /* 面板上显示的那一行文字，在同一次调用拷出的 UTF-8 缓冲里的位置。
     * 它不是 label_*_utf16 那一段源码：行内标记已经减掉，Setext 的两行也已经
     * 折成一行。 */
    uint64_t display_utf8_offset;
    uint64_t display_utf8_length;
    /* 跨刷新的身份，同一个缓冲里的位置。展开状态与选中行按它记，不按下标记
     * ——在文首插一条标题会把每一条的 index 与 block 一起推后。 */
    uint64_t identity_utf8_offset;
    uint64_t identity_utf8_length;
    uint64_t style_offset;
    uint64_t style_count;
} YuStorageOutlineItem;

/* 结果面板上的一行：一处命中，加上它显示成的那行字。
 *
 * 这里原来还有 block 与 block_*_utf16 三个字段，它们存在的唯一理由是让壳自己
 * 把「命中所在的那一行」裁进块里，好满足 yu_storage_session_block_hidden_spans
 * 的前置条件。裁剪与减法都挪进 Rust（yu_editor::SearchResults）之后，那个入口
 * 与这三个字段一起没有了消费者。 */
typedef struct YuStorageSearchMatch {
    uint64_t revision;
    uint64_t start_utf16;
    uint64_t end_utf16;
    /* 面板上显示的那一行文字，在同一次调用拷出的 UTF-8 缓冲里的位置。
     * 多个命中可以引用同一个文本区间。 */
    uint64_t display_utf8_offset;
    uint64_t display_utf8_length;
} YuStorageSearchMatch;

typedef struct YuStorageCommandResult {
    uint64_t revision;
    uint64_t selection_start_utf16;
    uint64_t selection_end_utf16;
    uint8_t affinity;
    uint8_t changed;
    uint8_t source_sync;
    uint64_t source_start_utf16;
    uint64_t source_old_end_utf16;
    uint64_t source_new_start_utf16;
    uint64_t source_new_end_utf16;
} YuStorageCommandResult;

typedef struct YuStorageCompositionState {
    uint64_t revision;
    uint64_t generation;
    uint64_t replacement_start_utf16;
    uint64_t replacement_end_utf16;
    uint64_t selection_start_utf16;
    uint64_t selection_end_utf16;
    uint64_t preedit_utf8_length;
    uint8_t active;
} YuStorageCompositionState;

/* Configure the compiled Metal library before a surface is attached. */
int32_t yu_storage_session_trim_render_caches(YuStorageSession *session);
int32_t yu_storage_session_set_shader_library(YuStorageSession *session, const uint8_t *path, size_t length);
int32_t yu_storage_session_spelling_ranges(const YuStorageSession *session, uint64_t expected_revision, uint64_t start_utf16, uint64_t end_utf16, YuStorageAccessibilityRange *output, size_t capacity, size_t *written);
int32_t yu_storage_session_disclosure_header(const YuStorageSession *session, uint64_t expected_revision, uint64_t source_utf16, YuStorageAccessibilityRange *output, uint8_t *open);
int32_t yu_storage_session_reveal_source_range(YuStorageSession *session, uint64_t expected_revision, uint64_t start_utf16, uint64_t end_utf16, uint8_t *changed);
int32_t yu_storage_session_toggle_disclosure(YuStorageSession *session, uint64_t expected_revision, uint64_t source_utf16, YuStorageCommandResult *output);
int32_t yu_storage_session_document_reference_target(const YuStorageSession *session, uint64_t expected_revision, uint64_t source_utf16, YuStorageAccessibilityRange *output);

/* Decoded UTF-8 link destination at a current UTF-16 label position; empty if absent. */
int32_t yu_storage_session_copy_link_destination(const YuStorageSession *session, uint64_t expected_revision, uint64_t source_utf16, uint8_t *output, size_t capacity, size_t *written);
int32_t yu_storage_session_copy_document_diagnostic(const YuStorageSession *session, uint64_t expected_revision, uint64_t source_utf16, uint8_t *output, size_t capacity, size_t *written);

int32_t yu_storage_session_set_spelling_diagnostics(YuStorageSession *session, uint64_t expected_revision, const YuStorageAccessibilityRange *records, size_t count);
int32_t yu_storage_session_replace_spelling(YuStorageSession *session, const YuStorageAccessibilityRange *info, const uint8_t *replacement, size_t length, YuStorageCommandResult *output);
int32_t yu_storage_session_set_focus_mode(YuStorageSession *session, uint8_t enabled);
int32_t yu_storage_session_macos_set_reference_day(YuStorageSession *session, int32_t day);
int32_t yu_storage_session_set_source_mode(YuStorageSession *session, uint8_t enabled);

/* Document lifecycle: create does not write a file; recovery restores the original disk baseline. */
int32_t yu_storage_session_create(const uint8_t *path, size_t path_length, YuStorageSession **output);
int32_t yu_storage_session_open_recovery(const uint8_t *path, size_t path_length, YuStorageSession **output);
int32_t yu_storage_recovery_copy_target(const uint8_t *path, size_t path_length, uint8_t *output, size_t capacity, size_t *written);
/* action: 0 write current recovery, 1 clear current recovery. */
int32_t yu_storage_session_recovery(const YuStorageSession *session, const uint8_t *root, size_t root_length, uint8_t action);
int32_t yu_storage_recovery_copy_path(const uint8_t *root, size_t root_length, const uint8_t *target, size_t target_length, uint8_t *output, size_t capacity, size_t *written);
typedef int32_t (*YuStorageReplaceCallback)(const uint8_t *staged_path,
                                             size_t staged_path_length,
                                             const uint8_t *target_path,
                                             size_t target_path_length);
int32_t yu_storage_session_save_as(YuStorageSession *session, const uint8_t *path, size_t path_length, uint8_t replace_existing);
int32_t yu_storage_session_save_as_with_replacer(YuStorageSession *session,
                                                  const uint8_t *path, size_t path_length,
                                                  uint8_t replace_existing,
                                                  const uint8_t *staging_dir, size_t staging_dir_length,
                                                  YuStorageReplaceCallback replace);

int32_t yu_storage_session_open(const uint8_t *path, size_t path_length,
                                YuStorageSession **output);
int32_t yu_storage_session_set_table_width_store(YuStorageSession *session, const uint8_t *root, size_t root_length);
int32_t yu_storage_session_persist_table_widths(YuStorageSession *session);
void yu_storage_session_destroy(YuStorageSession *session);

int32_t yu_storage_session_copy_path(const YuStorageSession *session,
                                     uint8_t *output, size_t capacity,
                                     size_t *written);
int32_t yu_storage_session_copy_source(const YuStorageSession *session,
                                       uint8_t *output, size_t capacity,
                                       size_t *written);
int32_t yu_storage_session_projection_caret(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t source_utf16, uint8_t affinity,
    YuStorageProjectionCaret *output);
int32_t yu_storage_session_projection_source_selection(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t visual_start_utf16, uint64_t visual_end_utf16,
    uint8_t affinity, YuStorageProjectionSourceSelection *output);
/* Revision-bound shaped point hit-test. point_x/point_y are document-space
 * coordinates; returned x/y are snapped document-space caret coordinates.
 * Answering it needs a native shaper, not a native platform: the ABI carries
 * no platform bytes. The native text mirror is not consulted. */
int32_t yu_storage_session_projection_hit_test(
    YuStorageSession *session, uint64_t expected_revision,
    float point_x, float point_y, float size, float max_width,
    YuStorageProjectionHit *output);
/* Same shaped hit, returning only the canonical UTF-16 source offset.
 * No document-wide visual projection is needed for this query. */
int32_t yu_storage_session_source_hit_test(
    YuStorageSession *session, uint64_t expected_revision,
    float point_x, float point_y, float size, float max_width,
    uint64_t *output);
int32_t yu_storage_session_source_hit_geometry(
    YuStorageSession *session, uint64_t expected_revision,
    float point_x, float point_y, float size, float max_width,
    YuStorageSourceHit *output);
int32_t yu_storage_session_composition_projection(
    YuStorageSession *session, uint64_t expected_revision,
    YuStorageCompositionProjection *output);
int32_t yu_storage_session_composition_shaped_caret(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t expected_generation, uint64_t source_utf16, uint8_t affinity,
    float size, float max_width, YuStorageCompositionShapedCaret *output);
/* Advances one table divider drag. update/finish/cancel were three separate
 * entry points with identical parameters and preconditions; they are three
 * phases of one pointer gesture, which I3 already allows as an input event.
 * `pointer_position` is read only for UPDATE. `output` must be writable for
 * every action: failure paths clear it first and never leave a half-written
 * value (I4). */
int32_t yu_storage_session_table_resize_action(
    YuStorageSession *session, uint64_t expected_revision, uint8_t action,
    float pointer_position, YuStorageTableResizeCommit *output);
/* Probes or begins a table divider drag from one document-space point. The
 * read-only full probe and the gesture start differ only by
 * `pointer_position`; they are two uses of one hit test. PROBE never mutates
 * session state and never reads `pointer_position`. */
int32_t yu_storage_session_table_resize_at_point(
    YuStorageSession *session, uint64_t expected_revision, uint8_t action,
    float size, float max_width, float point_x, float point_y,
    float tolerance, float pointer_position, YuStorageTableResizeHit *output);
/* Resolves a document-space point against the exact task checkbox geometry in
 * the current persistent render-host publication. It is read-only and
 * rejects stale revisions, active composition and points outside a checkbox. */
int32_t yu_storage_session_task_checkbox_hit_test(
    YuStorageSession *session, uint64_t expected_revision,
    float point_x, float point_y, YuStorageTaskCheckboxHit *output);
/* Enumerates visible normal fenced-code toolbars from the exact published frame.
 * Null output with zero capacity queries the required count. */
int32_t yu_storage_session_code_block_controls(
    YuStorageSession *session, uint64_t expected_revision,
    YuStorageCodeBlockControl *controls, size_t capacity, size_t *written);
/* Resolves a source caret's shaped geometry without the caller naming a
 * block. The platform needs this for IME candidate-window placement: only the
 * shared layout snapshot supplies the document-space caret. The native view
 * applies reading-column and screen transforms exactly once. */
int32_t yu_storage_session_source_caret(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t source_utf16, uint8_t affinity,
    float size, float max_width, YuStorageBlockCaret *output);
/* Includes intermediate visual lines, table cells and bidirectional clusters.
 * Returns document-space coordinates; the native view applies padding and
 * screen conversion once. Invalid or stale ranges leave output zeroed. */
int32_t yu_storage_session_source_range_bounds(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t start_utf16, uint64_t end_utf16,
    float size, float max_width, YuStorageSourceBounds *output);
/* Read-only column hover. Attached windows use submitted geometry; stale
 * geometry returns OK with *output == 0. Does not start a resize gesture. */
int32_t yu_storage_session_table_resize_hover(
    YuStorageSession *session, uint64_t expected_revision,
    float size, float max_width, float scroll_y, float viewport_height,
    float point_x, float point_y, float tolerance, uint8_t *output);

/* Returns read-only, document-space descriptors for visible table column
 * dividers. The first call may use null output/zero capacity to query count;
 * an existing session-only column preview is reflected, but no resize session
 * is opened and source remains unchanged. */
int32_t yu_storage_session_table_resize_accessibility_dividers(
    YuStorageSession *session, uint64_t expected_revision, float size,
    float max_width, float scroll_y, float viewport_height,
    YuStorageTableResizeAccessibilityDivider *dividers, size_t capacity,
    size_t *written);
int32_t yu_storage_session_shaped_caret_scroll_request(
    YuStorageSession *session, uint64_t expected_revision, float size,
    float max_width, float scroll_y, float viewport_height,
    YuStorageCaretScrollRequest *output);
int32_t yu_storage_session_macos_render_host_frame(
    YuStorageSession *session, uint64_t expected_revision, float size,
    float max_width, float scroll_y, float viewport_height,
    uint64_t surface_generation, uint8_t appearance,
    YuStorageMacosRenderHostSnapshot *snapshot);
/* Geometry the platform supplies for one frame submission. Only AppKit knows
 * these values (view bounds, clip view scroll offset, backing scale); every
 * other decision stays in Rust. */
typedef struct YuStorageFrameGeometry {
    float size;
    float max_width;
    float scroll_y;
    float viewport_height;
    double surface_width;
    double surface_height;
    double scale;
} YuStorageFrameGeometry;
/* Reports whether submitting the next frame with this geometry would be
 * equivalent to the frame already on screen. Revision, composition generation
 * and geometry must all match; marked-text updates do not advance the
 * Revision, so the generation participates in the comparison. */
/* Actual CoreAnimation monotonic time; zero until the current source/geometry
 * has a matching presented submission. */
int32_t yu_storage_session_frame_presentation_time(
    YuStorageSession *session, const YuStorageFrameGeometry *geometry,
    uint8_t appearance, double *out_time);
int32_t yu_storage_session_frame_is_current(
    YuStorageSession *session, const YuStorageFrameGeometry *geometry,
    uint8_t appearance, uint8_t *out_current);
int32_t yu_storage_session_macos_render_host_surface_submit(
    YuStorageSession *session, uint64_t expected_revision, float size,
    float max_width, float scroll_y, float viewport_height,
    double surface_width, double surface_height, double scale,
    uint8_t appearance, void *view,
    YuStorageMacosRenderHostSurfaceSnapshot *snapshot);
int32_t yu_storage_session_macos_render_host_surface_detach(
    YuStorageSession *session);
int32_t yu_storage_session_copy_source_range(const YuStorageSession *session,
                                             uint64_t expected_revision,
                                             uint64_t start_utf16,
                                             uint64_t end_utf16,
                                             uint8_t *output, size_t capacity,
                                             size_t *written);
/* Copies a revision-bound label using resolved finite HTML text. */
int32_t yu_storage_session_copy_accessibility_label(const YuStorageSession *session,
                                                   uint64_t expected_revision,
                                                   uint64_t start_utf16,
                                                   uint64_t end_utf16,
                                                   uint8_t *output, size_t capacity,
                                                   size_t *written);
/* Copies the current selection in the requested format. Plain text and the
 * HTML fragment were two entry points with identical parameters differing only
 * in output format; the clipboard is one selection in several
 * representations. */
int32_t yu_storage_session_copy_selection(const YuStorageSession *session,
                                          uint64_t expected_revision,
                                          uint8_t format,
                                          uint8_t *output, size_t capacity,
                                          size_t *written);
int32_t yu_storage_encode_local_image_path(const uint8_t *path, size_t length,
    uint8_t *output, size_t capacity, size_t *written);
/* Revision-bound image identity. Zero dimension means intrinsic sizing. */
typedef struct {
    uint64_t revision, start_utf16, end_utf16;
    uint32_t width, height;
} YuStorageImageProperties;
int32_t yu_storage_session_image_properties(const YuStorageSession *session,
    uint64_t expected_revision, uint64_t source_utf16, YuStorageImageProperties *output);
/* Canonical local image catalog as JSON: {paths: [absolute paths], relative: bool}. */
int32_t yu_storage_session_copy_local_image_access(const YuStorageSession *session,
    uint8_t *output, size_t capacity, size_t *written);
/* Query YU_STORAGE_IMAGE_RESOURCE_* for the exact revision-bound image. */
int32_t yu_storage_session_image_resource_status(const YuStorageSession *session,
    const YuStorageImageProperties *info, uint8_t *output);
/* Retry a failed image without changing source, revision, selection or undo. */
int32_t yu_storage_session_retry_image(YuStorageSession *session,
    const YuStorageImageProperties *info);
/* field 0 = destination URI, 1 = alternative text; supports length query. */
int32_t yu_storage_session_copy_image_property(const YuStorageSession *session,
    const YuStorageImageProperties *info, uint8_t field,
    uint8_t *output, size_t capacity, size_t *written);
int32_t yu_storage_session_update_image_properties(YuStorageSession *session,
    const YuStorageImageProperties *info, const uint8_t *destination, size_t destination_length,
    const uint8_t *alternative, size_t alternative_length, YuStorageCommandResult *output);
typedef struct {
    size_t path_start, path_end, alternative_start, alternative_end;
} YuStorageImageInput;
/* Insert all prepared images through one Rust transaction and undo step.
 * Optional drop_target is a revision-bound caret; NULL pastes at selections. */
int32_t yu_storage_session_insert_local_images(
    YuStorageSession *session, uint64_t expected_revision,
    const uint8_t *text, size_t text_length,
    const YuStorageImageInput *items, size_t count,
    const YuStorageSelectionEndpoints *drop_target, YuStorageCommandResult *output);
/* Converts allowlisted HTML to Markdown; policy rejection must fall back to
 * the caller's text/plain payload. This function does not access a session. */
int32_t yu_storage_import_html_fragment(const uint8_t *html, size_t html_length,
                                        uint8_t *output, size_t capacity,
                                        size_t *written);
int32_t yu_storage_session_accessibility_snapshot(
    const YuStorageSession *session, YuStorageAccessibilitySnapshot *output);
int32_t yu_storage_session_accessibility_semantic_nodes_v2(
    const YuStorageSession *session, uint64_t expected_revision,
    YuStorageAccessibilityNodeV2 *output, size_t capacity, size_t *written);
/* 拷出这一版的大纲：全部标题，按文档顺序（也就是前序），带层级、面板上那一行
 * 文字、跨刷新的身份。
 *
 * 两遍协议，两个缓冲区一起：items 与 text 都传 NULL（两个容量都为 0）时只把
 * 两个长度写进 item_count 与 text_length。条目里的 display_utf8_offset /
 * identity_utf8_offset 指进 text，所以它们必须出自同一次调用——分成两个入口
 * 就有了两个可以对不上的答案，而对不上的表现是面板上那一行显示成别人的字。
 *
 * 交出的是文字而不是区间：一条标题的标签是一次派生的、有界的、绑在同一个
 * Revision 上的显示串，与 yu_storage_session_copy_source_range 交出选区字节
 * 同类。「跨边界的是区间不是文本」那条规矩针对的是整篇文档的视觉字节流，
 * 那条欠账仍然欠着。 */
int32_t yu_storage_session_outline_items(
    YuStorageSession *session, uint64_t expected_revision,
    YuStorageOutlineItem *items, size_t item_capacity, size_t *item_count,
    uint8_t *text, size_t text_capacity, size_t *text_length,
    YuStorageOutlineStyleRun *styles, size_t style_capacity, size_t *style_count);
/* Synchronous single-build alternative. The visitor runs exactly once on
 * success (including empty results), never on error, on the session owner
 * thread. Buffers are read-only and valid only during the visitor; lengths
 * may be zero. Do not retain pointers, reenter the session or unwind. */
typedef void (*YuStorageOutlineVisitor)(void *context,
    const YuStorageOutlineItem *items, size_t count,
    const uint8_t *text, size_t text_length,
    const YuStorageOutlineStyleRun *styles, size_t style_count);
int32_t yu_storage_session_visit_outline_items(
    YuStorageSession *session, uint64_t expected_revision,
    void *context, YuStorageOutlineVisitor visitor);
/* 换一份搜索查询，立刻在当前源码上扫出全部匹配。text 传 NULL、text_length
 * 传 0 表示收掉搜索。不校验 Revision：查询与源码正交。 */
int32_t yu_storage_session_set_search_query(
    YuStorageSession *session, const uint8_t *text, size_t text_length);
/* flags: bit 0 match case; bit 1 UAX #29 whole-word boundaries.
 * Other bits are invalid. NULL/0 clears; non-NULL/0 keeps an empty query. */
int32_t yu_storage_session_set_search_query_options(
    YuStorageSession *session, const uint8_t *text, size_t text_length, uint8_t flags);
/* Read-only shared navigation, forward=0/1. found=0 means no matches. */
int32_t yu_storage_session_next_search_match(
    const YuStorageSession *session, uint64_t expected_revision, uint8_t forward,
    YuStorageAccessibilityRange *output, uint8_t *found);
/* First match at or after selection end, wrapping to the first. Read-only. */
int32_t yu_storage_session_search_match_after_selection(
    const YuStorageSession *session, uint64_t expected_revision,
    YuStorageAccessibilityRange *output, uint8_t *found);
/* Ordered UTF-16 search ranges, without display labels. NULL/0 queries count. */
int32_t yu_storage_session_search_ranges(
    const YuStorageSession *session, uint64_t expected_revision,
    YuStorageAccessibilityRange *output, size_t capacity, size_t *written);
/* Two-pass UTF-8 selection query, <=4096 bytes; empty means ineligible. */
int32_t yu_storage_session_copy_search_selection(
    const YuStorageSession *session, uint64_t expected_revision,
    uint8_t *output, size_t capacity, size_t *length);
/* Revision-bound literal source replacement. all=0 replaces only an exact
 * current match; all!=0 replaces the snapshot's matches in one undo step.
 * Empty replacement deletes; empty query/no match is a no-op. */
int32_t yu_storage_session_replace_search(
    YuStorageSession *session, uint64_t expected_revision,
    const uint8_t *replacement, size_t length, uint8_t all,
    YuStorageCommandResult *output);
/* 拷出当前查询的全部结果行，按文档顺序，互不重叠。两遍协议，两个缓冲区一起，
 * 与 yu_storage_session_outline_items 同形。没有搜索时两个长度都是 0。
 *
 * 「命中所在的那一行显示成什么字」由 Rust 算：取那一行、裁进它所在的块、减掉
 * 被藏起来的区间。裁进块里不是可选的——不裁的后果不是画错，是那一行悄悄带回
 * 语法标记。
 *
 * 「跳到下一个」不在这里：那是一次导航，走已有的
 * yu_storage_session_set_selection_endpoints。 */
int32_t yu_storage_session_search_matches(
    YuStorageSession *session, uint64_t expected_revision,
    YuStorageSearchMatch *items, size_t item_capacity, size_t *item_count,
    uint8_t *text, size_t text_capacity, size_t *text_length);
/* Same synchronous lifetime and non-reentrancy contract as the outline visitor. */
typedef void (*YuStorageSearchVisitor)(void *context,
    const YuStorageSearchMatch *items, size_t count,
    const uint8_t *text, size_t text_length);
int32_t yu_storage_session_visit_search_matches(
    YuStorageSession *session, uint64_t expected_revision,
    void *context, YuStorageSearchVisitor visitor);
int32_t yu_storage_session_accessibility_line_range(
    const YuStorageSession *session, uint64_t expected_revision, uint64_t line,
    YuStorageAccessibilityRange *output);
int32_t yu_storage_session_accessibility_line_for_position(
    const YuStorageSession *session, uint64_t expected_revision,
    uint64_t offset_utf16, uint64_t *output);

int32_t yu_storage_session_selection_endpoints(
    const YuStorageSession *session, YuStorageSelectionEndpoints *output);
int32_t yu_storage_session_set_selection_endpoints(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t anchor_utf16, uint64_t focus_utf16, uint8_t affinity);
/* 全部选区的端点，按文档顺序，外加主选区的下标。两遍协议：output 传 NULL
 * （capacity 为 0）时只把条数写进 written。单数入口
 * yu_storage_session_selection_endpoints 仍然留着，它给的是 primary。 */
int32_t yu_storage_session_select_table_cells(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t anchor_utf16, uint64_t focus_utf16);
int32_t yu_storage_session_table_selection_columns(
    const YuStorageSession *session, uint64_t expected_revision, size_t *columns);
int32_t yu_storage_session_selections(
    const YuStorageSession *session, uint64_t expected_revision,
    YuStorageSelectionEndpoints *output, size_t capacity, size_t *written,
    size_t *primary);
/* 换一组选区。归一化（排序、合并、定位 primary）在 Rust 侧一家做：平台送来的
 * 可以是逆序、重叠、同一个偏移两次。count 为 0 是错误——永远至少有一条选区。 */
int32_t yu_storage_session_set_selections(
    YuStorageSession *session, uint64_t expected_revision,
    const YuStorageSelectionEndpoints *ranges, size_t count, size_t primary);
int32_t yu_storage_session_execute_command(YuStorageSession *session,
                                            uint8_t command, uint64_t block,
                                            YuStorageCommandResult *output);
int32_t yu_storage_session_move_vertical(
    YuStorageSession *session, uint64_t expected_revision, uint8_t command,
    float size, float max_width, YuStorageCommandResult *output);
int32_t yu_storage_session_command_available(const YuStorageSession *session,
                                             uint8_t command, uint64_t block,
                                             uint8_t *output);
int32_t yu_storage_session_insert_text(YuStorageSession *session,
                                        uint64_t expected_revision,
                                        const uint8_t *text, size_t text_length,
                                        YuStorageCommandResult *output);
enum { YU_STORAGE_PASTE_PLAIN_TEXT = 0, YU_STORAGE_PASTE_TABULAR_TEXT = 1 };
int32_t yu_storage_session_paste_text(
    YuStorageSession *session, uint64_t expected_revision,
    const uint8_t *text, size_t text_length, uint8_t format,
    YuStorageCommandResult *output);
/* Concatenated UTF-8 with cumulative fragment end offsets, including the
 * final text_length. columns=0 distributes source fragments; columns>0 pastes
 * a row-major table grid. format identifies text, Markdown, or finite HTML
 * cell source. Typed markup requires columns>0. All offsets and HTML cell
 * boundaries are validated before the atomic paste. */
int32_t yu_storage_session_paste_fragments(
    YuStorageSession *session, uint64_t expected_revision,
    const uint8_t *text, size_t text_length, const size_t *ends, size_t count, size_t columns, uint8_t format,
    YuStorageCommandResult *output);
int32_t yu_storage_session_composition(
    const YuStorageSession *session, YuStorageCompositionState *output);
int32_t yu_storage_session_copy_composition(
    const YuStorageSession *session, uint64_t expected_revision,
    uint64_t expected_generation, uint8_t *output, size_t capacity,
    size_t *written);
int32_t yu_storage_session_begin_composition(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t replacement_start_utf16,
    uint64_t replacement_end_utf16, const uint8_t *preedit,
    size_t preedit_length, uint64_t selection_start_utf16,
    uint64_t selection_end_utf16);
int32_t yu_storage_session_update_composition(
    YuStorageSession *session, uint64_t expected_revision,
    uint64_t expected_generation, const uint8_t *preedit, size_t preedit_length,
    uint64_t selection_start_utf16, uint64_t selection_end_utf16);
int32_t yu_storage_session_commit_composition(YuStorageSession *session,
                                              uint64_t expected_revision,
                                              uint64_t expected_generation,
                                              const uint8_t *committed_text,
                                              size_t committed_length);
int32_t yu_storage_session_cancel_composition(YuStorageSession *session,
                                              uint64_t expected_revision,
                                              uint64_t expected_generation);

/* In-memory canonical Revision; no disk access or cached fallback. */
int32_t yu_storage_session_revision(const YuStorageSession *session,
                                    uint64_t *output);
/* In-memory dirty flag; no disk inspection. */
int32_t yu_storage_session_is_dirty(const YuStorageSession *session,
                                    uint8_t *output);
/* Full state includes external disk fingerprint comparison. */
int32_t yu_storage_session_state(const YuStorageSession *session,
                                 YuStorageState *output);
int32_t yu_storage_session_save(YuStorageSession *session,
                                uint64_t *revision_output,
                                size_t *bytes_written_output,
                                uint8_t *changed_output);
int32_t yu_storage_session_save_with_replacer(YuStorageSession *session,
                                               const uint8_t *staging_dir,
                                               size_t staging_dir_length,
                                               YuStorageReplaceCallback replace,
                                               uint64_t *revision_output,
                                               size_t *bytes_written_output,
                                               uint8_t *changed_output);
int32_t yu_storage_session_reload(YuStorageSession *session,
                                  uint64_t *revision_output);

int32_t yu_storage_session_request_close(YuStorageSession *session,
                                          YuStorageCloseRequest *output);
/* Ends one close negotiation. cancel/save/discard were three separate entry
 * points with identical parameters, preconditions and status codes; they are
 * three exits from one negotiation, which I3 already allows as a file
 * operation. `request_close` stays separate: it is the query that starts the
 * negotiation and reports whether the user must be asked. */
int32_t yu_storage_session_close_resolve(YuStorageSession *session,
                                          uint8_t action);


/* Resolved sRGB colors are packed as 0xRRGGBBAA. All lengths are points. */
typedef struct {
    uint32_t body_font, heading_font, code_font, heading_bold[6];
    float heading_letter_spacing[6];
    float heading_margin_before[6], heading_margin_after[6], paragraph_margin_before;
    float body_size, body_line_ratio;
    float heading_sizes[6], heading_lines[6];
    float paragraph_margin, code_size_ratio, code_block_size_ratio, code_line_ratio;
    float code_padding_left, code_padding_right, code_padding_top, code_padding_bottom;
    float code_border_width;
    uint32_t code_border_color;
    float code_margin_before, code_margin_after;
    float table_padding_x, table_padding_y, quote_padding;
    float quote_padding_right, quote_margin_left, quote_margin_before, quote_margin_after;
    uint32_t quote_border_color;
    float quote_border_width, list_indent;
    float gutter, top, bottom, column_width, sidebar_width;
    float block_radius, inline_radius;
    uint32_t background, text, strong_text, sidebar, code_background, inline_background, highlight_background, border, table_border, table_header, table_stripe, link;
} YuStorageThemeSpec;
typedef struct {
    float origin_x, origin_y, content_width, camera_x, camera_y, bottom;
} YuStorageReadingGeometry;
int32_t yu_storage_theme_spec(uint8_t appearance, YuStorageThemeSpec *output);
int32_t yu_storage_reading_geometry(uint8_t appearance, float width, float window_width, float scroll_y, float column_width, YuStorageReadingGeometry *output);

#endif
