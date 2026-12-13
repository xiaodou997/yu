#![forbid(unsafe_code)]

//! Product-facing integration between the editor model and retained scenes.
//!
//! `yu-editor` owns canonical source, Markdown, viewport measurements and
//! block-local layout caches. This crate is the first layer allowed to combine
//! those results with `yu-scene`/`yu-render`; neither side needs to depend on
//! the other.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use yu_assets::{
    EmbeddedRenderPayload, EmbeddedRenderPublication, ImageIntrinsicPublication, ImageKey,
    ImagePublication,
};
use yu_core::{Revision, TextRange, TextRole, VisualRange};
use yu_editor::{
    Bias, BlockCluster, BlockKind, BlockOrnament, BlockView, BlockWidget, CaretAffinity,
    CheckboxPlacement, EditorDocumentError, ImageSpan, LayoutContext, LayoutError, LayoutSnapshot,
    Selections, ShapingProvider, TableLayout, TableResizeCommit, TableResizeTarget, TaskState,
    ViewportSpan,
    layout_tokens::{
        code_block_background_rect, fenced_code_toolbar_height, is_code_block,
        quote_block_background_rect,
    },
};
#[cfg(test)]
use yu_editor::{EditorDocument, layout_tokens::content_origin_y};
use yu_font::GlyphAtlas;
use yu_layout::{ImageIntrinsicSize, LayoutPoint, LayoutRect};
use yu_render::{RenderError, RenderPlan, RenderPlanBuilder};
use yu_scene::{
    EditorDecorationPrimitive, EditorDecorationPrimitiveRole, EmbeddedSvgPrimitive, ImagePrimitive,
    OrnamentPrimitive, OrnamentRole, Point, Primitive, Rect, Rgba8, Scene, SceneBuilder,
    SceneError, SceneGlyph, ViewportBlockContent, ViewportBlockGeometry, ViewportSceneInput,
    translate_block_rect,
};

mod frame_builder;
mod frame_key;
mod workspace;

pub use frame_builder::{
    ViewportFrameBuildError, ViewportFrameBuildInput, ViewportFrameBuildOutput,
    ViewportFrameBuilder,
};
pub use frame_key::{
    FrameBuildGeometry, FrameBuildKey, FrameBuildRequest, FrameGeometry, FrameKey,
    FramePresentationState, FrameTableResize,
};
pub use workspace::{
    CloseAction, CloseResult, OpenTabResult, TabId, Workspace, WorkspaceCloseRequest,
    WorkspaceError, WorkspaceTab,
};

/// `BlockKind::TaskListItem` 在视口输入里的标签。见
/// `yu_markdown::BlockKind::viewport_tag`。
const TASK_LIST_ITEM_TAG: u8 = 7;

/// A validated scene together with the viewport metadata that produced it.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportSceneFrame {
    input: ViewportSceneInput,
    scene: Scene,
    background: Rgba8,
    tables: Vec<ViewportTableGeometry>,
    code_blocks: Vec<ViewportCodeBlockControl>,
}

/// Revision-bound semantics and geometry for one ordinary fenced code block.
///
/// The parser owns the info and content ranges; the native shells only render
/// controls and copy the exact content range, so fences and language text can
/// never leak into the clipboard payload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportCodeBlockControl {
    block_index: usize,
    info: TextRange,
    content: TextRange,
    bounds: Rect,
    copy_bounds: Rect,
}

impl ViewportCodeBlockControl {
    #[must_use]
    pub const fn block_index(&self) -> usize {
        self.block_index
    }

    #[must_use]
    pub const fn info(&self) -> TextRange {
        self.info
    }

    #[must_use]
    pub const fn content(&self) -> TextRange {
        self.content
    }

    #[must_use]
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    #[must_use]
    pub const fn copy_bounds(&self) -> Rect {
        self.copy_bounds
    }
}

/// Immutable table geometry from the exact layouts used to draw a frame.
/// Contains no shaper, glyph cache or platform accessibility objects.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportTableGeometry {
    block_index: usize,
    source: yu_core::TextRange,
    bounds: Rect,
    column_widths: Vec<f32>,
    adjust_step: f32,
}

impl ViewportTableGeometry {
    pub fn from_layout(
        block_index: usize,
        block_y: f32,
        table: &TableLayout,
    ) -> Result<Self, SceneError> {
        let bounds = table.bounds();
        Ok(Self {
            block_index,
            source: table.source_range(),
            bounds: Rect::new(
                bounds.x(),
                block_y + bounds.y(),
                bounds.width(),
                bounds.height(),
            )?,
            column_widths: table.column_widths().to_vec(),
            adjust_step: (table.rows().first().map_or(0.0, |row| row.height()) * 0.5)
                .clamp(8.0, 16.0),
        })
    }

    #[must_use]
    pub const fn block_index(&self) -> usize {
        self.block_index
    }
    #[must_use]
    pub const fn source(&self) -> yu_core::TextRange {
        self.source
    }
    #[must_use]
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }
    #[must_use]
    pub fn column_widths(&self) -> &[f32] {
        &self.column_widths
    }
    #[must_use]
    pub const fn adjust_step(&self) -> f32 {
        self.adjust_step
    }

    /// Column-only hover uses the same inclusive divider tolerance and strict
    /// vertical table extent as TableLayout::resize_hit_test.
    #[must_use]
    pub fn column_resize_hover(&self, x: f32, y: f32, tolerance: f32) -> bool {
        if !x.is_finite()
            || !y.is_finite()
            || !tolerance.is_finite()
            || tolerance < 0.0
            || y < self.bounds.y()
            || y > self.bounds.y() + self.bounds.height()
        {
            return false;
        }
        let mut divider = self.bounds.x();
        self.column_widths
            .iter()
            .take(self.column_widths.len().saturating_sub(1))
            .any(|width| {
                divider += width;
                (x - divider).abs() <= tolerance
            })
    }
}

/// A parser- and Revision-bound task checkbox target from one published scene.
///
/// `source` is the exact `[ ]`/`[x]` marker range rather than the containing
/// list item. Platform shells use `block_index` only to invoke the existing
/// canonical `ToggleTask` editor command after validating this hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskCheckboxHit {
    revision: Revision,
    block_index: usize,
    source: yu_core::TextRange,
    bounds: Rect,
}

impl TaskCheckboxHit {
    #[must_use]
    pub const fn revision(self) -> Revision {
        self.revision
    }

    #[must_use]
    pub const fn block_index(self) -> usize {
        self.block_index
    }

    #[must_use]
    pub const fn source(self) -> yu_core::TextRange {
        self.source
    }

    #[must_use]
    pub const fn bounds(self) -> Rect {
        self.bounds
    }
}

/// Returns the optional background used by the product visual projection for
/// one parser block. The scene crate receives only the resulting color, so
/// Markdown semantics stay at this editor-to-scene integration boundary.
///
/// 数值住在 [`Theme`]，这里只做 `BlockKind` → token 的映射。这个自由函数留着
/// 是因为 `yu-markdown` 的文档指着它（`extension/indented_code.rs`），
/// 名字与签名不许动。
#[must_use]
pub fn viewport_block_background(appearance: Appearance, kind: BlockKind) -> Option<Rgba8> {
    let theme = appearance.theme();
    match kind {
        // 缩进代码与围栏共用这一块底色，而不是各挑一种。它们是同一种东西的
        // 两种拼法（`BlockKind` 把它们分成两个变体是为了负载不同，不是为了
        // 长得不同），两块底色不一样的话，同一份文档里换个写法就换个颜色。
        BlockKind::FencedCodeBlock { .. } | BlockKind::IndentedCode | BlockKind::FrontMatter => {
            Some(theme.code_block_background())
        }
        BlockKind::BlockQuote { .. } => Some(theme.quote_block_background()),
        _ => None,
    }
}

/// 系统外观。**这是平台知道而 Rust 不知道的一件事**，与几何同类：
/// AppKit 的 `effectiveAppearance`、Windows 的 `AppsUseLightTheme`。
///
/// # 为什么它必须跨 ABI 进来，而不是让平台直接送一份颜色
///
/// 「产品选色住在 `yu-workspace`」这条在别处已经写了三遍
/// （[`Theme`]、`EditorDecorationStyle` 的文档）。让平台送颜色等于把主题选择挪到壳里，
/// 于是第二端要把同一套配色再挑一遍，而两端挑出来的**一定会漂开**——那正是
/// 「唯一实现」这条规矩要防的东西。进来的是**一个事实**（现在是深还是浅），
/// 出去的是一整套颜色：那个「一整套」就是 [`Theme`]。
///
/// # 它必须进 [`FrameKey`]
///
/// 换外观**既不推进 Revision 也不改变几何**——它正是 `FrameKey` 那份文档说的
/// 「新增一种不推进 Revision 的可视状态时必须同时加进来，否则静默跳过」。
/// 漏掉的表现是：切到深色，面板变深了而文档区一动不动，直到你碰一下文档。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
    YuLight,
    YuDark,
}

impl Appearance {
    #[must_use]
    pub const fn theme_id(self) -> yu_core::ThemeId {
        match self {
            Self::Light => yu_core::ThemeId::Github,
            Self::Dark => yu_core::ThemeId::Night,
            Self::YuLight => yu_core::ThemeId::YuLight,
            Self::YuDark => yu_core::ThemeId::YuDark,
        }
    }

    /// 这一外观对应的整张主题表。
    ///
    /// 「一个事实进来、一整套颜色出去」的门开在这里，且只在这里：
    /// `Appearance` 是跨 ABI 进来的唯一视觉事实，[`Theme`] 是它在本 crate 的
    /// 唯一解释。新增加任何产品颜色，先进 [`Theme::light`] / [`Theme::dark`]，
    /// 再经这一道门选表——绕开 `Theme` 另挑颜色等于开了第二份实现，两端一定
    /// 漂开（理由见这个 enum 的文档）。
    #[must_use]
    pub const fn theme(self) -> Theme {
        match self {
            Self::Light => Theme::light(),
            Self::Dark => Theme::dark(),
            Self::YuLight => Theme::yu(false),
            Self::YuDark => Theme::yu(true),
        }
    }

    /// 编辑区背景。数值住在 [`Theme`]，这里只是委托。
    ///
    /// 删除 TextKit fallback 之后 Rust surface 是唯一渲染路径（不变量 I5），
    /// 背景必须由这一帧自己画出来：Metal layer 是透明的，未触及的像素会露出
    /// 下层视图，而下层视图已经不再绘制任何东西。
    #[must_use]
    pub const fn background(self) -> Rgba8 {
        self.theme().background()
    }

    /// 正文色。数值住在 [`Theme`]，这里只是委托。
    #[must_use]
    pub const fn text(self) -> Rgba8 {
        self.theme().text()
    }

    /// 选区、caret 与搜索高亮。数值住在 [`Theme`]，这里只是委托。
    ///
    /// 选区是半透明的，**两种外观下都要压得住底下的字**：浅色下 97/255 的蓝
    /// 压在白底上，深色下同一个 alpha 压在深底上会几乎看不见，所以深色那一份
    /// 提了亮度也提了 alpha。搜索的两种命中同理——它们要与半透明选区叠在一起
    /// 还分得清（选区画在它们上面）。
    #[must_use]
    pub const fn editor_decorations(self) -> EditorDecorationStyle {
        self.theme().editor_decorations()
    }
}

/// 产品主题表：一种外观下的全部产品选色，外加一排排版 token。
///
/// # 为什么收成一张表
///
/// M1 之前颜色散成一排自由函数与 `Appearance` 方法：每加一个颜色多一个函数，
/// 「这一套颜色配不配」只能人肉对照。收成一张表之后，**两种外观就是
/// [`Theme::light`] / [`Theme::dark`] 两个构造函数**，一张表一眼看完；
/// M3/M4 改视觉只动这两个函数，diff 就是设计稿。
///
/// # 数值的纪律
///
/// 这里每一个数值都是现状的**原文搬迁**，M1 不改任何一个像素。深色代码
/// 高亮按自己的底重新挑过、不是浅色反相（理由在 [`CodeRolePalette::dark`]）；
/// 深色选区提了 alpha（理由在 `editor_decorations` 字段）。改数值是后续
/// 里程碑的事，各带自己的截图判据；`theme_tables_pin_every_product_color`
/// 那个用例把现状值逐个点名，改动会留下刻意的 diff。
///
/// # 排版 token 为什么也在这里
///
/// 底部 `body_font_size` 起那排字段是 **M3/M4 的登记表**。依赖方向卡死了
/// 它们的消费者：`yu-editor` 不依赖这一 crate（是反过来），所以这些字段只
/// 可能由本 crate 自己读；要把它们送进排版链路，得走 `yu-editor` 已有的
/// config 门，而不是指望 `yu-editor` 反向引用 `Theme`。圆角那一组（M4）已
/// 拆实接线——块背景、行内 chip、图片各取一个常量；其余字段仍是中性预留位，
/// 接了线却不改值才算本事。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    /// 编辑区背景。深色那份不用纯黑：macOS 深色下的文本背景也不是纯黑，纯黑
    /// 配浅字会过冲。
    background: Rgba8,
    /// 正文色。
    text: Rgba8,
    /// 选区、caret 与搜索高亮。两种外观各自的取值理由见 [`Appearance`] 上
    /// `editor_decorations` 的委托注释。
    editor_decorations: EditorDecorationStyle,
    /// 代码块（围栏与缩进共用）的底色。两块拼法是同一种东西，底色必须同一张
    /// （理由在 [`viewport_block_background`]）。
    code_block_background: Rgba8,
    /// 引用块底色。
    quote_block_background: Rgba8,
    /// 引用竖条。比分隔线重一档：竖条标示一整段引文的范围，读者要能一眼看出
    /// 它管到哪里；横线只是一道分隔。
    quote_bar: Rgba8,
    /// 表格网格的颜色与线宽。
    table: TableSceneStyle,
    /// 代码高亮的调色板：[`TextRole`] → RGBA。
    ///
    /// # 为什么在这一层
    ///
    /// 与表格、引用竖条同一个理由：**产品选色住在这一层**。装饰产出的是
    /// 「这是一个关键字」，不是 `#0550AE`——`yu-markdown` 里写死颜色就等于把
    /// 主题焊进解析层，而 `yu-layout` / `yu-scene` 按不变量 E1 连角色都不该
    /// 解释。
    ///
    /// 每一份都按**自己那块底**挑对比度（浅色 `(241,244,248)`、深色
    /// `(34,38,45)`），不是按纯白或纯黑，也**不是把另一份反相**——反相出来
    /// 的颜色在深底上要么发糊要么刺眼。
    code_palette: CodeRolePalette,
    /// 分隔线那条横线的颜色。比引用竖条淡一档，与 `quote_bar` 那一条互为
    /// 正反：横线画得和正文一样重就喧宾夺主。深色那份同样不是把浅色反相，
    /// 理由与 [`CodeRolePalette::dark`] 相同。
    thematic_break: Rgba8,
    /// 目标解析不出来的图片那个空框。比图片 fallback 再深一点：那一种是
    /// 「还在加载」，这一种是「加载不了」。
    broken_image: Rgba8,
    /// 已排进版面的图片在像素就绪前落在 primitive 上的 fallback 色。
    image_fallback: Rgba8,
    task_checkbox: yu_core::TaskCheckboxStyle,
    /// 链接文字的颜色。下划线取它的 80% alpha，不再单开 token——两处要一起
    /// 换色，分两个 token 只会漂开。
    link_color: Rgba8,
    /// 行内代码 chip 的底色。比代码块底色略浅一档（行内 chip 小，对比度需求
    /// 低一档），深色那份贴近代码块深色但略抬一点，免得 chip 和代码块糊成一片。
    inline_code_background: Rgba8,

    // ---- 排版 token ----
    //
    // 数值的纪律见结构体文档；消费者只有本 crate（`yu-editor` 不依赖这一层）。
    /// 正文字号。
    /// 行高倍率。现状的行高由平台经 viewport config 给绝对值。
    /// 标题字号倍率。现状的分级倍率住在 `yu-editor` 的 `BlockStyleTable`。
    /// 块间额外间距。0.0 = 现状块与块之间不加任何额外间距。
    /// 圆角半径按用途拆实：块背景最显眼，取 8；行内 chip 小，取 5；图片与块
    /// 背景同档，取 8。一个 token 一个用途常量——三处换角各自独立，不共享
    /// 「那个圆角」。
    block_corner_radius: f32,
    /// 行内代码 chip 的圆角半径。
    inline_chip_corner_radius: f32,
    /// 图片圆角半径。
    image_corner_radius: f32,
}

const fn theme_color(value: u32) -> Rgba8 {
    let [r, g, b, a] = value.to_be_bytes();
    Rgba8::new(r, g, b, a)
}

impl Theme {
    pub const fn yu(dark: bool) -> Self {
        let spec = if dark {
            yu_core::ThemeSpec::YU_DARK
        } else {
            yu_core::ThemeSpec::YU_LIGHT
        };
        let mut theme = if dark { Self::dark() } else { Self::light() };
        theme.background = theme_color(spec.background);
        theme.text = theme_color(spec.text);
        theme.code_block_background = theme_color(spec.code_background);
        theme.quote_block_background = theme_color(spec.background);
        theme.quote_bar = theme_color(spec.quote_border_color);
        theme.table.border_color = theme_color(spec.table_border);
        theme.table.header_fill = Some(theme_color(spec.table_header));
        theme.table.stripe_fill = theme_color(spec.table_stripe);
        theme.link_color = theme_color(spec.link);
        theme.inline_code_background = theme_color(spec.inline_background);
        theme.block_corner_radius = spec.block_radius;
        theme.inline_chip_corner_radius = spec.inline_radius;
        theme
    }
    /// 浅色表。数值即 M1 之前的现状，逐一点名在
    /// `theme_tables_pin_every_product_color` 用例里。
    #[must_use]
    pub const fn light() -> Self {
        let spec = yu_core::ThemeSpec::GITHUB;
        Self {
            background: theme_color(spec.background),
            text: theme_color(spec.text),
            editor_decorations: EditorDecorationStyle::new(
                Rgba8::new(0, 122, 255, 97),
                Rgba8::black(),
                Rgba8::new(0, 122, 255, 255),
                1.0,
            )
            .with_search(Rgba8::new(255, 214, 10, 120), Rgba8::new(255, 149, 0, 140)),
            code_block_background: theme_color(spec.code_background),
            quote_block_background: theme_color(spec.background),
            quote_bar: theme_color(spec.quote_border_color),
            table: TableSceneStyle {
                border_color: theme_color(spec.table_border),
                header_fill: Some(theme_color(spec.table_header)),
                stripe_fill: theme_color(spec.table_stripe),
                selection_fill: Some(Rgba8::new(210, 225, 255, 255)),
            },
            code_palette: CodeRolePalette::light(),
            thematic_break: Rgba8::new(214, 218, 224, 255),
            broken_image: Rgba8::new(198, 203, 212, 255),
            image_fallback: Rgba8::new(232, 234, 238, 255),
            task_checkbox: yu_core::ThemeId::Github.task_checkbox_style(),
            link_color: theme_color(spec.link),
            inline_code_background: theme_color(spec.inline_background),
            block_corner_radius: spec.block_radius,
            inline_chip_corner_radius: spec.inline_radius,
            image_corner_radius: 0.0,
        }
    }

    /// 深色表。深色的取舍（代码高亮不是反相、选区提了 alpha）写在
    /// [`CodeRolePalette::dark`] 与 `editor_decorations` 字段的文档里。
    #[must_use]
    pub const fn dark() -> Self {
        let spec = yu_core::ThemeSpec::NIGHT;
        Self {
            background: theme_color(spec.background),
            text: theme_color(spec.text),
            editor_decorations: EditorDecorationStyle::new(
                Rgba8::new(10, 132, 255, 130),
                Rgba8::new(233, 233, 236, 255),
                Rgba8::new(10, 132, 255, 255),
                1.0,
            )
            .with_search(Rgba8::new(255, 214, 10, 90), Rgba8::new(255, 159, 10, 130)),
            code_block_background: theme_color(spec.code_background),
            quote_block_background: theme_color(spec.background),
            quote_bar: theme_color(spec.quote_border_color),
            table: TableSceneStyle {
                border_color: theme_color(spec.table_border),
                header_fill: Some(theme_color(spec.table_header)),
                stripe_fill: theme_color(spec.table_stripe),
                selection_fill: Some(Rgba8::new(38, 66, 110, 255)),
            },
            code_palette: CodeRolePalette::dark(),
            thematic_break: Rgba8::new(70, 76, 86, 255),
            broken_image: Rgba8::new(72, 78, 88, 255),
            image_fallback: Rgba8::new(232, 234, 238, 255),
            task_checkbox: yu_core::ThemeId::Night.task_checkbox_style(),
            link_color: theme_color(spec.link),
            inline_code_background: theme_color(spec.inline_background),
            block_corner_radius: spec.block_radius,
            inline_chip_corner_radius: spec.inline_radius,
            image_corner_radius: 0.0,
        }
    }

    /// 编辑区背景。
    #[must_use]
    pub const fn background(self) -> Rgba8 {
        self.background
    }

    /// 正文色。
    #[must_use]
    pub const fn text(self) -> Rgba8 {
        self.text
    }

    /// 选区、caret 与搜索高亮。
    #[must_use]
    pub const fn editor_decorations(self) -> EditorDecorationStyle {
        self.editor_decorations
    }

    /// 代码块（围栏与缩进共用）的底色。
    #[must_use]
    pub const fn code_block_background(self) -> Rgba8 {
        self.code_block_background
    }

    /// 引用块底色。
    #[must_use]
    pub const fn quote_block_background(self) -> Rgba8 {
        self.quote_block_background
    }

    /// 引用竖条。
    #[must_use]
    pub const fn quote_bar(self) -> Rgba8 {
        self.quote_bar
    }

    /// 表格网格的颜色与线宽。
    #[must_use]
    pub const fn table(self) -> TableSceneStyle {
        self.table
    }

    /// 代码高亮调色板。
    #[must_use]
    pub const fn code_palette(self) -> CodeRolePalette {
        self.code_palette
    }

    /// 单个 [`TextRole`] 的颜色；不着色的角色返回 `None`（用正文色）。
    ///
    /// `Link` 在调色板**之前**拦截：链接色住在 Theme（`link_color` 字段），
    /// 不经 [`CodeRolePalette`]——链接不是代码角色，调色板那份表里没有它。
    #[must_use]
    pub const fn code_role_color(self, role: TextRole) -> Option<Rgba8> {
        match role {
            TextRole::Link => Some(self.link_color),
            role => self.code_palette.color(role),
        }
    }

    /// 分隔线那条横线的颜色。
    #[must_use]
    pub const fn thematic_break(self) -> Rgba8 {
        self.thematic_break
    }

    /// 目标解析不出来的图片那个空框。
    #[must_use]
    pub const fn broken_image(self) -> Rgba8 {
        self.broken_image
    }

    /// 图片像素就绪前的 fallback 色。
    #[must_use]
    pub const fn image_fallback(self) -> Rgba8 {
        self.image_fallback
    }

    /// 任务框「待办」态的边框。
    #[must_use]
    pub const fn task_todo_border(self) -> Rgba8 {
        theme_color(self.task_checkbox.border)
    }

    /// 任务框「完成」态的边框。
    #[must_use]
    pub const fn task_done_border(self) -> Rgba8 {
        theme_color(self.task_checkbox.checked_fill)
    }

    /// 任务框的主题底色；完成态的对勾颜色独立解析。
    #[must_use]
    pub const fn task_checkbox_fill(self) -> Rgba8 {
        theme_color(self.task_checkbox.fill)
    }

    /// 链接文字的颜色。下划线取它的 80% alpha（
    /// [`link_underline_color`]），换链接色两处一起换。
    #[must_use]
    pub const fn link_color(self) -> Rgba8 {
        self.link_color
    }

    /// 行内代码 chip 的底色。
    #[must_use]
    pub const fn inline_code_background(self) -> Rgba8 {
        self.inline_code_background
    }

    /// 块背景（代码块/引用块）的圆角半径。
    #[must_use]
    pub const fn block_corner_radius(self) -> f32 {
        self.block_corner_radius
    }

    /// 行内代码 chip 的圆角半径。
    #[must_use]
    pub const fn inline_chip_corner_radius(self) -> f32 {
        self.inline_chip_corner_radius
    }

    /// 图片圆角半径。
    #[must_use]
    pub const fn image_corner_radius(self) -> f32 {
        self.image_corner_radius
    }
}

/// 链接下划线的颜色：链接色压到 80% alpha。压在链接文字底下、不抢正文的
/// 阅读优先级——全 alpha 的下划线在浅底上比字还重。
#[must_use]
const fn link_underline_color(link: Rgba8) -> Rgba8 {
    Rgba8::new(
        link.red(),
        link.green(),
        link.blue(),
        (link.alpha() as u16 * 4 / 5) as u8,
    )
}

/// 代码高亮的调色板：[`TextRole`] → RGBA。
///
/// # 两份，按外观选
///
/// 第五刀那时这里只有一份写死的浅色，理由是「整个编辑区就是浅色的」——
/// `macos_render_host_config` 把背景写死成 `Rgba8::white()`，单独给高亮开一条
/// 深色路会造出「深色的代码配白色的底」。**那条理由现在不成立了**：背景跟着
/// [`Appearance`] 走，这里也就跟着走，两份各是 [`Theme::light`] /
/// [`Theme::dark`] 的一个字段。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeRolePalette {
    keyword: Rgba8,
    literal: Rgba8,
    number: Rgba8,
    comment: Rgba8,
    function: Rgba8,
    type_name: Rgba8,
    constant: Rgba8,
    operator: Rgba8,
}

impl CodeRolePalette {
    /// Native role colors resolved from the shared Github theme.
    #[must_use]
    pub const fn light() -> Self {
        Self::from_colors(yu_core::ThemeId::Github.code_colors())
    }

    /// Native role colors resolved from the shared Night theme.
    #[must_use]
    pub const fn dark() -> Self {
        Self::from_colors(yu_core::ThemeId::Night.code_colors())
    }

    const fn from_colors(colors: [u32; 8]) -> Self {
        Self {
            keyword: theme_color(colors[0]),
            literal: theme_color(colors[1]),
            number: theme_color(colors[2]),
            comment: theme_color(colors[3]),
            function: theme_color(colors[4]),
            type_name: theme_color(colors[5]),
            constant: theme_color(colors[6]),
            operator: theme_color(colors[7]),
        }
    }

    /// 关键字。
    #[must_use]
    pub const fn keyword(self) -> Rgba8 {
        self.keyword
    }

    /// 字符串与字符字面量。
    #[must_use]
    pub const fn literal(self) -> Rgba8 {
        self.literal
    }

    /// 数字字面量。
    #[must_use]
    pub const fn number(self) -> Rgba8 {
        self.number
    }

    /// 注释。
    #[must_use]
    pub const fn comment(self) -> Rgba8 {
        self.comment
    }

    /// 函数名与宏名。
    #[must_use]
    pub const fn function(self) -> Rgba8 {
        self.function
    }

    /// 类型名（`TextRole::Type`，`type` 是关键字，字段名用 `type_name`）。
    #[must_use]
    pub const fn type_name(self) -> Rgba8 {
        self.type_name
    }

    /// 常量与内置值。
    #[must_use]
    pub const fn constant(self) -> Rgba8 {
        self.constant
    }

    /// 运算符。
    #[must_use]
    pub const fn operator(self) -> Rgba8 {
        self.operator
    }

    /// 角色 → 颜色。`Plain` / `Variable` / `Punctuation` 返回 `None`：
    /// 不着色，正文色由这一帧给（`ViewportRenderConfig::color`）。
    ///
    /// `Link` 也返回 `None`：链接色住在 [`Theme`]，由 `Theme::code_role_color`
    /// 在调色板之前拦截。调色板不认识链接——它只服务代码高亮。
    ///
    /// 括号与分号不着色：全部着上之后代码看着像圣诞树，而它们本来就靠形状
    /// 而不是颜色区分。
    #[must_use]
    pub const fn color(self, role: TextRole) -> Option<Rgba8> {
        match role {
            TextRole::Plain | TextRole::Variable | TextRole::Punctuation | TextRole::Link => None,
            TextRole::Keyword => Some(self.keyword),
            TextRole::Literal => Some(self.literal),
            TextRole::Number => Some(self.number),
            TextRole::Comment => Some(self.comment),
            TextRole::Function | TextRole::Definition => Some(self.function),
            TextRole::Type => Some(self.type_name),
            TextRole::Constant => Some(self.constant),
            TextRole::Operator => Some(self.operator),
            TextRole::ControlCharacter => Some(Rgba8::new(255, 0, 0, 255)),
        }
    }
}

/// 表格网格的颜色与线宽。产品选色住在这一层，不住在场景层；[`Theme`] 按外观
/// 收了两份，这个 struct 是那两张表共用的形状。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableSceneStyle {
    border_color: Rgba8,
    header_fill: Option<Rgba8>,
    stripe_fill: Rgba8,
    selection_fill: Option<Rgba8>,
}

impl TableSceneStyle {
    /// 网格线颜色。
    #[must_use]
    pub const fn border_color(self) -> Rgba8 {
        self.border_color
    }

    /// 表头底色。`None` = 不画。
    #[must_use]
    pub const fn header_fill(self) -> Option<Rgba8> {
        self.header_fill
    }

    /// 选中格的底色。`None` = 不画。
    #[must_use]
    pub const fn selection_fill(self) -> Option<Rgba8> {
        self.selection_fill
    }
}

#[must_use]
const fn viewport_table_style(appearance: Appearance) -> TableSceneStyle {
    appearance.theme().table()
}

/// 代码高亮的调色板：[`TextRole`] → RGBA。数值住在 [`Theme`]，这里只是委托。
#[must_use]
const fn viewport_code_role_color(appearance: Appearance, role: TextRole) -> Option<Rgba8> {
    appearance.theme().code_role_color(role)
}

/// 把横线对齐到整逻辑像素。
///
/// **不这么做的表现是三条线粗细不一样。** 块的纵坐标是一路累加出来的浮点数，
/// 半个像素的零头很常见；后端画的是「这个矩形覆盖到的物理像素」，于是同一条
/// 一点宽的线落在 `y = k` 上占 2 个物理像素、落在 `y = k + 0.25` 上占 3 个。
/// 实测（900×652 逻辑 / 1800×1304 物理）三条只有拼法不同的分隔线各自落在不同
/// 的零头上，第一条比另外两条**粗 50%**——而「三条线一模一样」正是「拼法不进
/// 语义」这句话在画面上的样子。一条断言都看不住它，只有真实窗口看得见。
///
/// **只有横线做这件事。** 引用竖条与表格网格线有同一个毛病，但这一刀的截图
/// 判据是「除了分隔线与缩进代码那几行，别的一个像素都不许动」——顺手把它们
/// 一起对齐会让判据说不清是哪一半动了画面。登记在案。
///
/// 它**不是**保证：这里对齐的是文档坐标，滚动位移如果带零头，落到设备上仍然
/// 带零头。今天的位移由 `ViewportSpan` 给，产品链路上是整数。
fn snap_rule_to_pixel_grid(rect: Rect) -> Result<Rect, ViewportSceneError> {
    // 只动纵坐标：粗细已经是整数（`THEMATIC_BREAK_THICKNESS`），横向铺满
    // 正文栏，两端本来就落在别人定的边界上。
    Ok(Rect::new(
        rect.x(),
        rect.y().round(),
        rect.width(),
        rect.height(),
    )?)
}

/// 分隔线那条横线的颜色。数值住在 [`Theme`]，这里只是委托。
#[must_use]
const fn viewport_thematic_break_color(appearance: Appearance) -> Rgba8 {
    appearance.theme().thematic_break()
}

/// 引用竖条的颜色。数值住在 [`Theme`]，这里只是委托。
#[must_use]
const fn viewport_block_quote_color(appearance: Appearance) -> Rgba8 {
    appearance.theme().quote_bar()
}

/// 目标解析不出来的图片那个空框。数值住在 [`Theme`]，这里只是委托。
#[must_use]
const fn viewport_broken_image_color(appearance: Appearance) -> Rgba8 {
    appearance.theme().broken_image()
}

/// 表格的底色、选中高亮与网格线。
///
/// 这段几何原来住在 `yu-scene::append_table`——场景层为此认识「表头」
/// 「单元格」「分隔线」，一种语法一条全链路（overview-v2 §2.1）。现在它在
/// 这里算完，交给场景层的只有矩形与一个渲染中立的角色。
fn append_table_ornaments(
    ornaments: &mut Vec<OrnamentPrimitive>,
    table: &TableLayout,
    origin: Point,
    style: TableSceneStyle,
    selection: Option<TextRange>,
) -> Result<(), ViewportSceneError> {
    let table_source = table.source_range();
    if let Some(color) = style.header_fill {
        for cell in table
            .cells()
            .iter()
            .copied()
            .filter(|cell| cell.is_header())
        {
            ornaments.push(OrnamentPrimitive::new(
                cell.source(),
                translate_block_rect(cell.bounds(), origin)?,
                color,
                OrnamentRole::Background,
            ));
        }
    }
    // tbody's nth-child(2n) excludes the header row.
    for cell in table
        .cells()
        .iter()
        .copied()
        .filter(|cell| style.stripe_fill.alpha() != 0 && cell.row() > 0 && cell.row() % 2 == 0)
    {
        ornaments.push(OrnamentPrimitive::new(
            cell.source(),
            translate_block_rect(cell.bounds(), origin)?,
            style.stripe_fill,
            OrnamentRole::Background,
        ));
    }
    if let Some(color) = style.selection_fill {
        for cell in table.cells().iter().copied() {
            if selection.is_some_and(|range| ranges_intersect_or_caret(range, cell.source())) {
                ornaments.push(OrnamentPrimitive::new(
                    cell.source(),
                    translate_block_rect(cell.bounds(), origin)?,
                    color,
                    OrnamentRole::Fill,
                ));
            }
        }
    }

    for rect in table.border_rects()? {
        ornaments.push(OrnamentPrimitive::new(
            table_source,
            translate_block_rect(rect, origin)?,
            style.border_color,
            OrnamentRole::Border,
        ));
    }
    Ok(())
}

fn ranges_intersect_or_caret(selection: TextRange, cell: TextRange) -> bool {
    if selection.is_empty() {
        if cell.is_empty() {
            return selection.start() == cell.start();
        }
        return cell.contains(selection.start());
    }
    selection.start() < cell.end() && cell.start() < selection.end()
}

/// 画一个任务项复选框。
///
/// 几何**全部**来自排版排出来的那个盒子（`placement.bounds()`）。此前是这里
/// 自己算：拿标记起点的 caret 当左上角、行高乘 0.68 当边长。那套算法在
/// `[x]` 是 `Decoration::Replace` 的时候是唯一能做的事——被藏掉的三个字节
/// 塌成一个点，点上没有宽度可用——代价是方框压在正文的第一个字上。复选框
/// 成为 widget 之后盒子在排版里占位，画的人不需要、也不许再算第二遍。
///
/// Shape and colors resolve from the shared native theme. The semantic border
/// retains the exact checkbox hit bounds, including when the mark is a stroke.
fn append_task_checkbox(
    ornaments: &mut Vec<OrnamentPrimitive>,
    origin: Point,
    appearance: Appearance,
    placement: CheckboxPlacement,
) -> Result<(), ViewportSceneError> {
    let theme_id = appearance.theme_id();
    let style = theme_id.task_checkbox_style();
    let done = placement.state() == TaskState::Done;
    let source = placement.source();
    let bounds = placement.bounds();
    let size = bounds.width().min(bounds.height());
    let zoom = size / theme_id.task_checkbox_size();
    let radius = style.radius * zoom;
    let rect = translate_block_rect(bounds, origin)?;
    ornaments.push(
        OrnamentPrimitive::new(
            source,
            rect,
            theme_color(if done {
                style.checked_fill
            } else {
                style.border
            }),
            OrnamentRole::Border,
        )
        .with_shape(yu_scene::OrnamentShape::Rounded { radius }),
    );
    if !done || theme_id == yu_core::ThemeId::Night {
        let inset = style.border_width * zoom;
        ornaments.push(
            OrnamentPrimitive::new(
                source,
                translate_block_rect(
                    LayoutRect::new(
                        bounds.x() + inset,
                        bounds.y() + inset,
                        size - 2.0 * inset,
                        size - 2.0 * inset,
                    )?,
                    origin,
                )?,
                theme_color(style.fill),
                OrnamentRole::Background,
            )
            .with_shape(yu_scene::OrnamentShape::Rounded {
                radius: (radius - inset).max(0.0),
            }),
        );
    }
    if done {
        let points = style
            .mark_points
            .map(|(x, y)| Point::new(x * size, y * size));
        ornaments.push(
            OrnamentPrimitive::new(source, rect, theme_color(style.mark), OrnamentRole::Mark)
                .with_shape(yu_scene::OrnamentShape::Polyline {
                    points,
                    width: style.mark_width * zoom,
                }),
        );
    }
    Ok(())
}

/// Platform-selected colors and geometry for selection/caret scene layers.
///
/// This stays outside `yu-scene`: the retained scene records semantic roles,
/// while the workspace/platform boundary chooses product colors and whether
/// editor chrome belongs in a publication at all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorDecorationStyle {
    selection: Rgba8,
    caret: Rgba8,
    composition_caret: Rgba8,
    caret_width: f32,
    search_match: Rgba8,
    search_current: Rgba8,
    focus_mode: bool,
}

impl EditorDecorationStyle {
    #[must_use]
    pub const fn new(
        selection: Rgba8,
        caret: Rgba8,
        composition_caret: Rgba8,
        caret_width: f32,
    ) -> Self {
        Self {
            selection,
            caret,
            composition_caret,
            caret_width,
            // 不给搜索高亮编一个默认颜色：全透明等于「没配置就不画」，
            // 而随手编一个会让平台忘了配也看不出来。
            search_match: Rgba8::new(0, 0, 0, 0),
            search_current: Rgba8::new(0, 0, 0, 0),
            focus_mode: false,
        }
    }

    /// Dim inactive blocks without changing shaping or source projections.
    #[must_use]
    pub const fn with_focus_mode(mut self, enabled: bool) -> Self {
        self.focus_mode = enabled;
        self
    }

    /// 搜索命中与「当前命中」两种底色。
    #[must_use]
    pub const fn with_search(mut self, search_match: Rgba8, search_current: Rgba8) -> Self {
        self.search_match = search_match;
        self.search_current = search_current;
        self
    }
}

/// 一段视觉区间在一个块里覆盖的那几行矩形。
///
/// 选区与搜索命中是这件事的**两个消费者**，形状完全一样：一段源码 → 视觉
/// 区间 → 逐行按 cluster 收左右边界 → 一条矩形。抽出来是因为第二个消费者
/// 到了；在那之前它只是选区那一段循环体，抽了也没多出唯一性。
///
/// 高度与纵向位置取已排版文字的 ascent / descent 范围，与光标使用相同几何。
/// 段落行间距和较高的内联对象只影响排版，不拉高选区或搜索底色；标题的字体
/// 缩放与回退字体度量则反映在实际 cluster 范围中。
///
/// `origin_y` 是 `content_origin_y(kind)`：代码块的内容在盒里从上内边距起排，
/// 块局部坐标折进文档坐标时所有消费方补同一个数（
/// `EditorDocument::block_box_height` 的反向）。
#[allow(clippy::too_many_arguments)]
fn append_visual_span_rects(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    block_y: f32,
    origin_y: f32,
    layer_source: TextRange,
    visual: VisualRange,
    color: Rgba8,
    role: EditorDecorationPrimitiveRole,
) -> Result<(), ViewportSceneError> {
    if visual.is_empty() {
        return Ok(());
    }
    for line in layout.lines() {
        let line_start = line.visual().start().max(visual.start());
        let line_end = line.visual().end().min(visual.end());
        if line_start >= line_end {
            continue;
        }
        let mut left = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        let mut top = f32::INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        for cluster_index in line.cluster_range() {
            let cluster = layout.clusters()[cluster_index];
            if cluster.is_line_break()
                || cluster.visual().end() <= line_start
                || cluster.visual().start() >= line_end
            {
                continue;
            }
            left = left.min(cluster.x());
            right = right.max(cluster.x() + cluster.width());
            top = top.min(cluster.y());
            bottom = bottom.max(cluster.y() + cluster.line_height());
        }
        if left.is_finite() && right.is_finite() && right > left {
            builder.editor_decoration(EditorDecorationPrimitive::new(
                layer_source,
                Rect::new(left, block_y + origin_y + top, right - left, bottom - top)?,
                color,
                role,
            ))?;
        }
    }
    Ok(())
}

/// Spell markers use the same cluster baselines as links and table cells.
/// No host-side rectangle calculation or independent text layout is involved.
fn append_spelling_underlines(
    builder: &mut SceneBuilder,
    document: &LayoutContext,
    input: &ViewportSceneInput,
    layouts: &[Arc<BlockView>],
    origins: &[f32],
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    let diagnostics = document.spelling_diagnostics();
    if diagnostics.is_empty() {
        return Ok(());
    }
    let color = match appearance {
        Appearance::Dark | Appearance::YuDark => Rgba8::new(255, 105, 105, 255),
        _ => Rgba8::new(200, 40, 45, 255),
    };
    for ((geometry, layout), origin) in input.blocks().iter().zip(layouts).zip(origins) {
        let block = geometry.source();
        let start = diagnostics.partition_point(|range| range.end() <= block.start());
        for range in diagnostics[start..]
            .iter()
            .take_while(|range| range.start() < block.end())
        {
            let from = layout
                .visual()
                .source_to_visual(range.start().max(block.start()), Bias::Before)
                .map_err(EditorDocumentError::from)?;
            let to = layout
                .visual()
                .source_to_visual(range.end().min(block.end()), Bias::After)
                .map_err(EditorDocumentError::from)?;
            for (baseline, left, right) in grouped_cluster_spans(layout, |cluster| {
                cluster.visual().start() < to && from < cluster.visual().end()
            }) {
                let mut x = left;
                while x < right {
                    builder.fill_rect(
                        Rect::new(
                            x,
                            geometry.y() + origin + baseline + 2.0,
                            (right - x).min(2.0),
                            1.0,
                        )?,
                        color,
                    )?;
                    x += 4.0;
                }
            }
        }
    }
    Ok(())
}

/// 链接下划线的粗细（pt）。压在基线下面 1pt 处——再往下就离开字了。
const LINK_UNDERLINE_THICKNESS: f32 = 1.0;

/// Group selected clusters by their actual paragraph baseline and adjacent x.
/// A table row may contain many independent text lines; its synthetic BlockLine
/// is never used for underline placement. Visual sorting also handles RTL runs.
fn grouped_cluster_spans(
    layout: &BlockView,
    keep: impl Fn(BlockCluster) -> bool,
) -> Vec<(f32, f32, f32)> {
    const GAP_TOLERANCE: f32 = 0.5;
    let mut clusters: Vec<_> = layout
        .clusters()
        .iter()
        .copied()
        .filter(|cluster| !cluster.is_line_break() && keep(*cluster))
        .collect();
    clusters.sort_by(|a, b| {
        a.baseline_y()
            .total_cmp(&b.baseline_y())
            .then(a.x().total_cmp(&b.x()))
    });
    let mut spans: Vec<(f32, f32, f32)> = Vec::new();
    for cluster in clusters {
        let right = cluster.x() + cluster.width();
        match spans.last_mut() {
            Some(span)
                if (span.0 - cluster.baseline_y()).abs() < 0.01
                    && cluster.x() <= span.2 + GAP_TOLERANCE =>
            {
                span.2 = span.2.max(right);
            }
            _ => spans.push((cluster.baseline_y(), cluster.x(), right)),
        }
    }
    spans
}

/// Highlight follows the same shaped clusters as selection and hit testing.
/// Drawing after table fills also keeps highlights visible inside cells.
fn append_text_highlights(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    origin_y: f32,
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    let mut highlighted: Vec<_> = layout
        .glyphs()
        .iter()
        .filter(|glyph| glyph.highlighted())
        .map(|glyph| glyph.visual())
        .collect();
    if highlighted.is_empty() {
        return Ok(());
    }
    highlighted.sort_by_key(|range| (range.start(), range.end()));
    let mut ranges: Vec<yu_core::VisualRange> = Vec::new();
    for range in highlighted {
        if let Some(last) = ranges.last_mut()
            && range.start() <= last.end()
        {
            *last = yu_core::VisualRange::new(last.start(), last.end().max(range.end()))
                .expect("merged visual range");
        } else {
            ranges.push(range);
        }
    }
    let color = theme_color(appearance.theme_id().spec().highlight_background);
    for cluster in layout.clusters().iter().filter(|cluster| {
        let index = ranges.partition_point(|range| range.end() <= cluster.visual().start());
        !cluster.is_line_break()
            && ranges
                .get(index)
                .is_some_and(|range| range.start() < cluster.visual().end())
    }) {
        // Opaque fills meet exactly at cluster edges, avoiding alpha seams.
        let height = cluster.line_height();
        builder.fill_rect(
            Rect::new(cluster.x(), origin_y + cluster.y(), cluster.width(), height)?,
            color,
        )?;
    }
    Ok(())
}

/// 行内代码 chip：一行里连续的 `Code` 簇垫一块圆角矩形，衬在字形底下。
///
/// **代码块不画**——块里每个簇都是 `Code`，chip 会逐行盖在代码块背景上，
/// 多此一举还难看；chip 是行内代码的待遇，代码块有它自己的背景。
fn append_inline_code_chips(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    kind: BlockKind,
    block_y: f32,
    origin_y: f32,
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    if is_code_block(kind) {
        return Ok(());
    }
    let theme_id = appearance.theme_id();
    let theme = appearance.theme();
    let zoom = layout.config().line_height() / theme_id.spec().body_size;
    let border = theme_id.inline_border() * zoom;
    let radius = theme.inline_chip_corner_radius() * zoom;
    for fragment in layout.inline_boxes().map_err(EditorDocumentError::Layout)? {
        let b = fragment.bounds;
        let bounds = Rect::new(b.x(), block_y + origin_y + b.y(), b.width(), b.height())?;
        let square_ends = |builder: &mut SceneBuilder,
                           rect: Rect,
                           radius: f32,
                           color|
         -> Result<(), SceneError> {
            let width = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
            if width > 0.0 && !fragment.left_edge {
                builder.fill_rect(Rect::new(rect.x(), rect.y(), width, rect.height())?, color)?;
            }
            if width > 0.0 && !fragment.right_edge {
                builder.fill_rect(
                    Rect::new(
                        rect.x() + rect.width() - width,
                        rect.y(),
                        width,
                        rect.height(),
                    )?,
                    color,
                )?;
            }
            Ok(())
        };
        if border > 0.0 {
            let color = theme_color(theme_id.spec().border);
            builder.rounded_fill_rect(bounds, radius, color, None)?;
            square_ends(builder, bounds, radius, color)?;
            let left = if fragment.left_edge { border } else { 0.0 };
            let right = if fragment.right_edge { border } else { 0.0 };
            let inner = Rect::new(
                bounds.x() + left,
                bounds.y() + border,
                (bounds.width() - left - right).max(0.0),
                (bounds.height() - border * 2.0).max(0.0),
            )?;
            let inner_radius = (radius - border).max(0.0);
            builder.rounded_fill_rect(inner, inner_radius, theme.inline_code_background(), None)?;
            square_ends(builder, inner, inner_radius, theme.inline_code_background())?;
        } else {
            builder.rounded_fill_rect(bounds, radius, theme.inline_code_background(), None)?;
            square_ends(builder, bounds, radius, theme.inline_code_background())?;
        }
    }
    Ok(())
}

/// 链接下划线：链接簇下方 1pt 横线，链接色压到 80% alpha（
/// [`link_underline_color`]），衬在字形底下、与 chip 同层。
///
/// y 取行盒基线 + 1pt：行盒知道基线，这一层不需要字体度量。跨行的链接一段
/// 一行，断行处自然分成两条——与选区矩形的待遇一致。
///
/// 链接身份按**字形**的 `TextRole::Link` 认（簇不背角色），再把字形映射回
/// 簇取 x 边界——同视觉簇的字形与一一对应，映射丢不了边界。
fn append_text_lines(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    origin_y: f32,
    font_size: f32,
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    for strike in [false, true] {
        let marked = layout
            .glyphs()
            .iter()
            .filter(|glyph| {
                if strike {
                    glyph.struck()
                } else {
                    glyph.underlined()
                }
            })
            .collect::<Vec<_>>();
        let mut styles = Vec::new();
        for glyph in &marked {
            let key = (glyph.size_scale().to_bits(), glyph.role());
            if !styles.contains(&key) {
                styles.push(key);
            }
        }
        for (scale, role) in styles {
            let spans = grouped_cluster_spans(layout, |cluster| {
                marked.iter().any(|glyph| {
                    glyph.size_scale().to_bits() == scale
                        && glyph.role() == role
                        && glyph.visual().start() < cluster.visual().end()
                        && cluster.visual().start() < glyph.visual().end()
                })
            });
            let size = font_size * f32::from_bits(scale);
            let thickness = (size / 16.0).max(1.0);
            let offset = if strike { -size * 0.3 } else { thickness };
            let color = appearance
                .theme()
                .code_role_color(role)
                .unwrap_or(appearance.text());
            for (baseline, left, right) in spans {
                builder.fill_rect(
                    Rect::new(left, origin_y + baseline + offset, right - left, thickness)?,
                    color,
                )?;
            }
        }
    }
    Ok(())
}

fn append_link_underlines(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    block_y: f32,
    origin_y: f32,
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    let link_visuals = layout
        .glyphs()
        .iter()
        .copied()
        .filter(|glyph| glyph.role() == TextRole::Link)
        .map(|glyph| glyph.visual())
        .collect::<Vec<_>>();
    if link_visuals.is_empty() {
        return Ok(());
    }
    let color = link_underline_color(appearance.theme().link_color());
    for (baseline_y, left, right) in grouped_cluster_spans(layout, |cluster| {
        link_visuals.iter().any(|visual| {
            visual.start() < cluster.visual().end() && cluster.visual().start() < visual.end()
        })
    }) {
        builder.fill_rect(
            Rect::new(
                left,
                block_y + origin_y + baseline_y + 1.0,
                right - left,
                LINK_UNDERLINE_THICKNESS,
            )?,
            color,
        )?;
    }
    Ok(())
}

/// 块背景：内容列宽 ×（内容高 + 上内边距 + 下内边距），块空间
/// x 从 0（列左缘）起——水平内边距已由断行收窄 + 内容右移让出来（
/// `layout_tokens::box_layout_config`），按 M3 的 helper 原样画就是「文字离
/// 背景边正好一个内边距」。圆角、无阴影；色经 [`viewport_block_background`]
/// 选，`BlockKind` → token 的映射仍住在那一处。
///
/// 不再走 `ViewportBlockContent::with_fill` 那条「铺满视口宽的直角矩形」老路：
/// 几何住在场景层，而内容列几何（列宽、内边距、内容高）只有这一层拼得出来。
/// damage 走 `RoundedFillRect` 的 `damage_bounds`（无阴影时退化为几何 bounds）。
///
/// `origin` 是这一块左上角在文档里的位置。
fn append_block_background(
    builder: &mut SceneBuilder,
    kind: BlockKind,
    layout: &BlockView,
    column_width: f32,
    origin: Point,
    appearance: Appearance,
) -> Result<(), ViewportSceneError> {
    if !layout.embedded().is_empty() {
        return Ok(());
    }
    let Some(color) = viewport_block_background(appearance, kind) else {
        return Ok(());
    };
    // 背景与内容原点使用同一主题及缩放的四边盒模型。
    let background = if is_code_block(kind) {
        code_block_background_rect(
            (column_width - layout.container_left()).max(1.0),
            layout.height() + fenced_code_toolbar_height(kind, layout.config()),
            layout.config(),
        )
    } else {
        quote_block_background_rect(column_width, layout.height())
    }
    .map_err(EditorDocumentError::from)?;
    // 内容高为零的退化块（空的引用）不衬底：高非正是几何错误，跳过这一块
    // 比整帧失败便宜。
    if background.height() <= 0.0 {
        return Ok(());
    }
    let bounds = translate_block_rect(
        background,
        Point::new(
            origin.x()
                + if is_code_block(kind) {
                    layout.container_left()
                } else {
                    0.0
                },
            origin.y(),
        ),
    )?;
    let radius = appearance.theme().block_corner_radius();
    let spec = layout.config().theme().spec();
    let border = if is_code_block(kind) {
        spec.code_border_width * layout.config().line_height() / spec.body_size
    } else {
        0.0
    };
    if border > 0.0 {
        builder.rounded_fill_rect(bounds, radius, theme_color(spec.code_border_color), None)?;
        if bounds.width() > 2.0 * border && bounds.height() > 2.0 * border {
            let inner = Rect::new(
                bounds.x() + border,
                bounds.y() + border,
                bounds.width() - 2.0 * border,
                bounds.height() - 2.0 * border,
            )?;
            builder.rounded_fill_rect(inner, (radius - border).max(0.0), color, None)?;
        }
    } else {
        builder.rounded_fill_rect(bounds, radius, color, None)?;
    }
    Ok(())
}

fn fenced_code_control(
    block_index: usize,
    kind: BlockKind,
    layout: &BlockView,
    column_width: f32,
    origin: Point,
) -> Result<Option<ViewportCodeBlockControl>, ViewportSceneError> {
    if !matches!(kind, BlockKind::FencedCodeBlock { .. }) || !layout.embedded().is_empty() {
        return Ok(None);
    }
    let Some((info, content)) =
        layout
            .decorations()
            .line_ornaments()
            .iter()
            .find_map(|(_, ornament)| match ornament {
                BlockOrnament::FencedCode { info, content } => Some((*info, *content)),
                _ => None,
            })
    else {
        return Ok(None);
    };
    let background = code_block_background_rect(
        (column_width - layout.container_left()).max(1.0),
        layout.height() + fenced_code_toolbar_height(kind, layout.config()),
        layout.config(),
    )
    .map_err(EditorDocumentError::from)?;
    let bounds = translate_block_rect(
        background,
        Point::new(origin.x() + layout.container_left(), origin.y()),
    )?;
    let spec = layout.config().theme().spec();
    let zoom = layout.config().line_height() / spec.body_size;
    let copy_width = 48.0 * zoom;
    let copy_height = 20.0 * zoom;
    let inset = 5.0 * zoom;
    let copy_bounds = Rect::new(
        (bounds.right() - inset - copy_width).max(bounds.x()),
        bounds.y() + inset,
        copy_width.min(bounds.width()),
        copy_height,
    )?;
    Ok(Some(ViewportCodeBlockControl {
        block_index,
        info,
        content,
        bounds,
        copy_bounds,
    }))
}

/// 搜索命中的底色。
///
/// **这不是装饰**（不变量 D1 管的是文字自己的视觉表现）：它与选区同形状，
/// 一段源码区间加一份 `BlockLayout` 直接产出场景图元。`DecorationCache` 与
/// `DecorationSet` 只在坐标映射上被用到，一个字节都不用清。
///
/// 搜索底色分成前后两层，中间夹着选区。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchHighlightLayer {
    /// 选区之下：其余命中。
    UnderSelection,
    /// 选区之上、caret 之下：当前命中。
    OverSelection,
}

// SearchState emits ordered, non-overlapping, nonempty matches. Both endpoints
// are monotone, including when a match starts in the preceding block.
fn search_hit_indices(hits: &[TextRange], block: TextRange) -> std::ops::Range<usize> {
    if block.is_empty() {
        return 0..0;
    }
    let first = hits.partition_point(|hit| hit.end() <= block.start());
    let last = hits.partition_point(|hit| hit.start() < block.end());
    first..last
}

// Keep both boundaries: empty carets and the focus of a reversed selection
// can sit exactly on a block edge. The document still resolves caret ownership.
fn selections_at_block(selections: &Selections, block: TextRange) -> &[yu_editor::EditorSelection] {
    let ranges = selections.as_slice();
    let first = ranges.partition_point(|sel| sel.ordered_range().end() < block.start());
    let last = ranges.partition_point(|sel| sel.ordered_range().start() <= block.end());
    &ranges[first..last]
}

/// 这一段是不是整个落在某一条**非空**选区里。
///
/// 选区按起点升序且互不重叠（不变量 B9），所以只用查「起点不晚于它的最后一条」
/// ——线性扫会让「N 处命中 × N 条选区」在全部选中之后变成 O(N²)。
fn covered_by_a_selection(selections: &Selections, source: TextRange) -> bool {
    let ranges = selections.as_slice();
    let upper =
        ranges.partition_point(|selection| selection.ordered_range().start() <= source.start());
    let Some(candidate) = upper.checked_sub(1).and_then(|index| ranges.get(index)) else {
        return false;
    };
    let range = candidate.ordered_range();
    !range.is_empty() && range.start() <= source.start() && source.end() <= range.end()
}

/// **分两层发，因为「当前命中」按定义就是选区那一段。**
///
/// 普通命中排在选区**之前**：选区是半透明的蓝，压上去两者都还看得见。
/// 而当前命中排在选区**之后**——把它画在选区下面，半透明的蓝会把橙色调成
/// 一块说不清的灰（实测 `(255,184,85)` 叠 `(0,122,255,97)` 得到
/// `(158,160,150)`）。这是真实窗口截图抓出来的：所有断言都绿，画面只是脏。
/// 它仍然排在 caret **之前**，caret 是最后一层。
///
/// **IME 组字期间整个跳过**：那时块的视觉字节流带着 preedit 覆盖层，匹配是
/// 按 canonical 源码算的，两者对不上。少画几个框好过画在错的位置上。
fn append_search_highlights(
    builder: &mut SceneBuilder,
    document: &LayoutContext,
    input: &ViewportSceneInput,
    layouts: &[Arc<BlockView>],
    content_origins: &[f32],
    style: EditorDecorationStyle,
    layer: SearchHighlightLayer,
) -> Result<(), ViewportSceneError> {
    if document.composition().is_some() {
        return Ok(());
    }
    let Some(search) = document.search() else {
        return Ok(());
    };
    if search.is_empty() {
        return Ok(());
    }
    // **「当前命中」按 primary 判。**
    //
    // `SearchState::current` 仍然收一个区间，理由没变（见 `yu-editor/src/
    // search.rs` 的模块文档：不存下标，只留一份真相）。多光标之后要收紧到
    // primary：「选中全部匹配」之后每一条选区都恰好等于一处命中，按「有没有
    // 某条选区等于它」判会让**每一处**都变成当前命中——那正是那份文档里担心
    // 的「全选点亮每一个」换了个形状回来。
    //
    // primary 不是第二个可以对不上的下标：它是 `Selections` 自己的一部分，
    // 由导航必然更新的那条路带着走。
    let selections = document.selections();
    let current = search.current(selections.primary().ordered_range());
    let hits = search.matches();
    let (color, role) = match layer {
        SearchHighlightLayer::UnderSelection => (
            style.search_match,
            EditorDecorationPrimitiveRole::SearchMatch,
        ),
        SearchHighlightLayer::OverSelection => (
            style.search_current,
            EditorDecorationPrimitiveRole::SearchCurrent,
        ),
    };
    for ((geometry, layout), origin_y) in input
        .blocks()
        .iter()
        .copied()
        .zip(layouts.iter())
        .zip(content_origins.iter().copied())
    {
        let block = geometry.source();
        let indices = match layer {
            SearchHighlightLayer::UnderSelection => search_hit_indices(hits, block),
            SearchHighlightLayer::OverSelection => match current {
                Some(index) => index..index + 1,
                None => return Ok(()),
            },
        };
        for index in indices {
            if layer == SearchHighlightLayer::UnderSelection && current == Some(index) {
                continue;
            }
            let hit = hits[index];
            let start = hit.start().max(block.start());
            let end = hit.end().min(block.end());
            if start >= end {
                continue;
            }
            let source = TextRange::new(start, end).expect("ordered search intersection");
            let visual_start = layout
                .visual()
                .source_to_visual(start, Bias::Before)
                .map_err(EditorDocumentError::from)?;
            let visual_end = layout
                .visual()
                .source_to_visual(end, Bias::After)
                .map_err(EditorDocumentError::from)?;
            let Some(visual) = VisualRange::new(visual_start, visual_end) else {
                continue;
            };
            // **被选区完全盖住的普通命中不画。**
            //
            // 第三刀把「其余命中」排在选区之下，理由是「选区是半透明的蓝，
            // 压上去两者都还看得见」——那句话的前提是**选区与那些命中不是同一
            // 段**。多光标之后前提没了：「选中全部匹配」让每一处命中同时也是
            // 一段选区，黄底垫在半透明蓝之下合成出一块脏灰绿（与第三刀在
            // 当前命中上抓到的 `(158,160,150)` 是同一族颜色）。这是截图抓出来
            // 的，全部自动化断言都绿。
            //
            // 当前命中不受影响：它排在选区**之上**，而且按定义就等于选区那一段。
            if current != Some(index) && covered_by_a_selection(selections, source) {
                continue;
            }
            append_visual_span_rects(
                builder,
                layout,
                geometry.y(),
                origin_y,
                source,
                visual,
                color,
                role,
            )?;
        }
    }
    Ok(())
}

/// 一根待发的 caret：位置算完了，但要等搜索的「当前命中」那一层发完才发。
struct PendingCaret {
    source: TextRange,
    caret: yu_editor::BlockCaret,
    role: EditorDecorationPrimitiveRole,
    block_y: f32,
    line_height: f32,
}

fn append_table_cell_selection(
    builder: &mut SceneBuilder,
    layout: &BlockView,
    content_y: f32,
    selections: &Selections,
    style: EditorDecorationStyle,
) -> Result<(), SceneError> {
    if selections.table_columns().is_none() {
        return Ok(());
    }
    let Some(table) = layout.table() else {
        return Ok(());
    };
    for cell in table.cells() {
        if selections
            .as_slice()
            .binary_search_by_key(&cell.source().start(), |selection| {
                selection.ordered_range().start()
            })
            .ok()
            .is_some_and(|index| selections.as_slice()[index].ordered_range() == cell.source())
        {
            let bounds = cell.bounds();
            builder.editor_decoration(EditorDecorationPrimitive::new(
                cell.source(),
                Rect::new(
                    bounds.x(),
                    content_y + bounds.y(),
                    bounds.width(),
                    bounds.height(),
                )?,
                style.selection,
                EditorDecorationPrimitiveRole::Selection,
            ))?;
        }
    }
    Ok(())
}

fn append_editor_decorations(
    builder: &mut SceneBuilder,
    document: &LayoutContext,
    input: &ViewportSceneInput,
    layouts: &[Arc<BlockView>],
    content_origins: &[f32],
    style: EditorDecorationStyle,
) -> Result<(), ViewportSceneError> {
    if !style.caret_width.is_finite() || style.caret_width <= 0.0 {
        return Err(
            SceneError::InvalidGeometry("editor caret width must be finite and positive").into(),
        );
    }
    let selections = document.selections();
    let composition = document.composition();
    let composition_blocks = document.composition_block_range();

    // An empty canonical document intentionally has no Markdown block or text
    // layout. Publish its insertion point directly so the retained frame can
    // still own the visible editor instead of requiring a TextKit glyph pass.
    if input.blocks().is_empty() && document.snapshot().is_empty() && composition.is_none() {
        builder.editor_decoration(EditorDecorationPrimitive::new(
            TextRange::empty(selections.primary().focus()),
            Rect::new(
                0.0,
                0.0,
                style.caret_width,
                document.viewport_config().layout().line_height(),
            )?,
            style.caret,
            EditorDecorationPrimitiveRole::Caret,
        ))?;
        return Ok(());
    }

    // 其余命中在选区之下。
    append_search_highlights(
        builder,
        document,
        input,
        layouts,
        content_origins,
        style,
        SearchHighlightLayer::UnderSelection,
    )?;

    let mut carets: Vec<PendingCaret> = Vec::new();
    for ((geometry, layout), origin_y) in input
        .blocks()
        .iter()
        .copied()
        .zip(layouts.iter())
        .zip(content_origins.iter().copied())
    {
        if let Some(overlay) = composition {
            // 组字期间选区已经塌回一条（`EditorDocument::begin_composition`），
            // 所以这条路仍然是单数的。
            let focus_block = composition_blocks.as_ref().map(|span| span.start);
            let Some(visual) = layout.visual().composition_selection_visual() else {
                if focus_block == Some(geometry.index()) {
                    let visual = layout
                        .visual()
                        .source_to_visual(overlay.replacement_range().start(), Bias::Before)
                        .map_err(EditorDocumentError::from)?;
                    let layout_caret = layout
                        .caret_for_visual(visual, Bias::After)
                        .map_err(EditorDocumentError::from)?;
                    carets.push(PendingCaret {
                        source: TextRange::empty(overlay.replacement_range().start()),
                        caret: layout_caret,
                        role: EditorDecorationPrimitiveRole::CompositionCaret,
                        block_y: geometry.y() + origin_y,
                        line_height: layout.caret_line_height(layout_caret),
                    });
                }
                continue;
            };
            if focus_block == Some(geometry.index()) {
                let layout_caret = layout
                    .caret_for_visual(visual.end(), Bias::After)
                    .map_err(EditorDocumentError::from)?;
                carets.push(PendingCaret {
                    source: TextRange::empty(overlay.replacement_range().start()),
                    caret: layout_caret,
                    role: EditorDecorationPrimitiveRole::CompositionCaret,
                    block_y: geometry.y() + origin_y,
                    line_height: layout.caret_line_height(layout_caret),
                });
            }
            if let Some(visual) = VisualRange::new(visual.start(), visual.end()) {
                append_visual_span_rects(
                    builder,
                    layout,
                    geometry.y(),
                    origin_y,
                    overlay.replacement_range(),
                    visual,
                    style.selection,
                    EditorDecorationPrimitiveRole::Selection,
                )?;
            }
            continue;
        }

        if selections.table_columns().is_some() {
            // Whole-cell selection was painted below the glyphs and borders.
            continue;
        }

        // **每一条选区各与这个块求一次交，各发各的矩形；每一根落在这个块里的
        // focus 各发一根 caret。** 只画 primary 的表现是「屏幕上只有一个光标」
        // ——多光标看上去完全没生效，而不报错。
        for selection in selections_at_block(selections, geometry.source()) {
            if document.block_index_for_source(selection.focus()) == Some(geometry.index()) {
                let bias = match selection.affinity() {
                    CaretAffinity::Upstream => Bias::Before,
                    CaretAffinity::Downstream => Bias::After,
                };
                let layout_caret = layout
                    .caret_for_source(selection.focus(), bias)
                    .map_err(EditorDocumentError::from)?;
                carets.push(PendingCaret {
                    source: TextRange::empty(selection.focus()),
                    caret: layout_caret,
                    role: EditorDecorationPrimitiveRole::Caret,
                    block_y: geometry.y() + origin_y,
                    line_height: layout.caret_line_height(layout_caret),
                });
            }
            if selection.is_empty() {
                continue;
            }
            let range = selection.ordered_range();
            let start = range.start().max(geometry.source().start());
            let end = range.end().min(geometry.source().end());
            if start >= end {
                continue;
            }
            let source = TextRange::new(start, end).expect("ordered selection intersection");
            let visual_start = layout
                .visual()
                .source_to_visual(start, Bias::Before)
                .map_err(EditorDocumentError::from)?;
            let visual_end = layout
                .visual()
                .source_to_visual(end, Bias::After)
                .map_err(EditorDocumentError::from)?;
            // 起点在终点之后是「这个块里没有选区」，不是错误。
            if let Some(visual) = VisualRange::new(visual_start, visual_end) {
                append_visual_span_rects(
                    builder,
                    layout,
                    geometry.y(),
                    origin_y,
                    source,
                    visual,
                    style.selection,
                    EditorDecorationPrimitiveRole::Selection,
                )?;
            }
        }
    }

    // 当前命中在选区之上、caret 之下。**这个次序是这一层的唯一权威**——
    // 把它拆到调用方去排，caret 就会被盖住（它在这个函数的末尾才发出）。
    append_search_highlights(
        builder,
        document,
        input,
        layouts,
        content_origins,
        style,
        SearchHighlightLayer::OverSelection,
    )?;

    for pending in carets {
        let color = if pending.role == EditorDecorationPrimitiveRole::CompositionCaret {
            style.composition_caret
        } else {
            style.caret
        };
        builder.editor_decoration(EditorDecorationPrimitive::new(
            pending.source,
            Rect::new(
                pending.caret.point().x(),
                pending.block_y + pending.caret.point().y(),
                style.caret_width,
                pending.line_height,
            )?,
            color,
            pending.role,
        ))?;
    }
    Ok(())
}

impl ViewportSceneFrame {
    #[must_use]
    pub fn code_blocks(&self) -> &[ViewportCodeBlockControl] {
        &self.code_blocks
    }

    #[must_use]
    pub fn tables(&self) -> &[ViewportTableGeometry] {
        &self.tables
    }
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.scene.revision()
    }

    #[must_use]
    pub fn input(&self) -> &ViewportSceneInput {
        &self.input
    }

    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    #[must_use]
    pub const fn background(&self) -> Rgba8 {
        self.background
    }

    #[must_use]
    pub fn into_parts(self) -> (ViewportSceneInput, Scene) {
        (self.input, self.scene)
    }

    /// Resolves a document-space point against the task checkbox borders in
    /// this exact published frame. Interior/check painter layers are ignored,
    /// so one visible checkbox can produce at most one semantic hit.
    pub fn task_checkbox_hit_test(
        &self,
        expected_revision: Revision,
        point: Point,
    ) -> Result<Option<TaskCheckboxHit>, ViewportFrameError> {
        if self.revision() != expected_revision {
            return Err(ViewportFrameError::Stale {
                expected: expected_revision,
                actual: self.revision(),
            });
        }
        // 场景层不再有「任务框」这个 primitive，只有渲染中立的装饰
        // （不变量 E1）。命中判定因此改为：一块 `Border` 装饰，落点在它里面，
        // 而它的源码属于一个 task 块。块的语法类型由视口输入带着走，不用
        // 回头去解析文档（不变量 I1）。
        let Some((task, block)) = self.scene.primitives().iter().find_map(|primitive| {
            let Primitive::Ornament(ornament) = primitive else {
                return None;
            };
            if ornament.role() != OrnamentRole::Border || !ornament.bounds().contains(point) {
                return None;
            }
            let block = self.input.blocks().iter().copied().find(|block| {
                block.kind() == TASK_LIST_ITEM_TAG
                    && block.source().start() <= ornament.source().start()
                    && ornament.source().end() <= block.source().end()
            })?;
            Some((*ornament, block))
        }) else {
            return Ok(None);
        };
        Ok(Some(TaskCheckboxHit {
            revision: self.revision(),
            block_index: block.index(),
            source: task.source(),
            bounds: task.bounds(),
        }))
    }
}

/// A scene and its backend-neutral render plan published as one revision-bound
/// frame. Keeping them together prevents a new scene from being paired with an
/// older command list (or vice versa) at a platform boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportRenderFrame {
    scene: ViewportSceneFrame,
    plan: RenderPlan,
}

impl ViewportRenderFrame {
    pub fn new(scene: ViewportSceneFrame, plan: RenderPlan) -> Result<Self, ViewportFrameError> {
        if scene.revision() != plan.revision() {
            return Err(ViewportFrameError::RevisionMismatch {
                scene: scene.revision(),
                plan: plan.revision(),
            });
        }
        Ok(Self { scene, plan })
    }

    #[must_use]
    pub fn revision(&self) -> Revision {
        self.scene.revision()
    }

    #[must_use]
    pub fn scene(&self) -> &ViewportSceneFrame {
        &self.scene
    }

    #[must_use]
    pub fn plan(&self) -> &RenderPlan {
        &self.plan
    }

    #[must_use]
    pub fn into_parts(self) -> (ViewportSceneFrame, RenderPlan) {
        (self.scene, self.plan)
    }
}

/// Immutable inputs shared by one scene/render frame build.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportRenderConfig {
    contrast: Option<yu_scene::ContrastPalette>,
    viewport: ViewportSpan,
    font_size: f32,
    /// 编辑区背景色。
    ///
    /// 删除 TextKit fallback 后，Rust surface 是唯一渲染路径（不变量 I5），
    /// 背景必须由这一帧自己画出来：Metal layer 是透明的，未触及的像素会露出
    /// 下层视图，而下层视图已经不再绘制任何东西。
    background: Rgba8,
    /// glyph 栅格化相对逻辑尺寸的倍率，默认 `1.0`。
    ///
    /// Retina 上应设为 backing scale：字形按 `font_size × raster_scale`
    /// 取样，后端再把 atlas 矩形除回逻辑坐标，纹理才能与物理像素 1:1 对应。
    raster_scale: f32,
    scene_viewport: Rect,
    color: Rgba8,
    table_resize: Option<TableResizeCommit>,
    editor_decorations: Option<EditorDecorationStyle>,
    /// 系统外观。见 [`Appearance`]——**它必须同时进 [`FrameKey`]**，
    /// 否则换外观时画面静默不动。
    appearance: Appearance,
}

impl ViewportRenderConfig {
    #[must_use]
    pub const fn with_contrast_palette(
        mut self,
        contrast: Option<yu_scene::ContrastPalette>,
    ) -> Self {
        self.contrast = contrast;
        self
    }

    #[must_use]
    pub const fn contrast_palette(self) -> Option<yu_scene::ContrastPalette> {
        self.contrast
    }
    #[must_use]
    pub const fn new(
        viewport: ViewportSpan,
        font_size: f32,
        scene_viewport: Rect,
        color: Rgba8,
    ) -> Self {
        Self {
            viewport,
            font_size,
            contrast: None,
            background: Rgba8::white(),
            raster_scale: 1.0,
            scene_viewport,
            color,
            table_resize: None,
            editor_decorations: None,
            appearance: Appearance::Light,
        }
    }

    /// 换一份系统外观。默认是浅色——**默认值不能是「跟随系统」**，那要一个
    /// Rust 拿不到的事实；平台不说的时候只能是一个确定的值。
    #[must_use]
    pub const fn with_appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    #[must_use]
    pub const fn appearance(self) -> Appearance {
        self.appearance
    }

    /// Returns a copy that carries one caller-owned, session-only table
    /// geometry override into the next scene/render-plan build.
    #[must_use]
    pub const fn with_table_resize(mut self, resize: TableResizeCommit) -> Self {
        self.table_resize = Some(resize);
        self
    }

    #[must_use]
    pub const fn with_editor_decorations(mut self, style: EditorDecorationStyle) -> Self {
        self.editor_decorations = Some(style);
        self
    }

    #[must_use]
    pub const fn viewport(self) -> ViewportSpan {
        self.viewport
    }

    #[must_use]
    pub const fn font_size(self) -> f32 {
        self.font_size
    }

    #[must_use]
    pub const fn with_background(mut self, background: Rgba8) -> Self {
        self.background = background;
        self
    }

    #[must_use]
    pub const fn background(self) -> Rgba8 {
        self.background
    }

    /// 设置 glyph 栅格化倍率。非有限或非正值会被忽略，保留原值。
    #[must_use]
    pub fn with_raster_scale(mut self, scale: f32) -> Self {
        if scale.is_finite() && scale > 0.0 {
            self.raster_scale = scale;
        }
        self
    }

    #[must_use]
    pub const fn raster_scale(self) -> f32 {
        self.raster_scale
    }

    #[must_use]
    pub const fn scene_viewport(self) -> Rect {
        self.scene_viewport
    }

    #[must_use]
    pub const fn color(self) -> Rgba8 {
        self.color
    }

    #[must_use]
    pub const fn table_resize(self) -> Option<TableResizeCommit> {
        self.table_resize
    }

    #[must_use]
    pub const fn editor_decorations(self) -> Option<EditorDecorationStyle> {
        self.editor_decorations
    }
}

/// Errors raised when a scene and render plan are combined or published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportFrameError {
    RevisionMismatch {
        scene: Revision,
        plan: Revision,
    },
    Stale {
        expected: Revision,
        actual: Revision,
    },
}

impl fmt::Display for ViewportFrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RevisionMismatch { scene, plan } => {
                write!(
                    formatter,
                    "viewport scene revision {scene:?} does not match plan {plan:?}"
                )
            }
            Self::Stale { expected, actual } => {
                write!(
                    formatter,
                    "viewport frame {actual:?} is stale for {expected:?}"
                )
            }
        }
    }
}

impl Error for ViewportFrameError {}

/// Single-entry cache for the latest publishable viewport frame.
///
/// A lookup is revision-aware and never returns a frame for another source
/// revision. Hosts can call `invalidate_stale` after an edit to eagerly drop
/// the old scene and plan, while a stale publish is rejected even if the host
/// forgot to clear first.
#[derive(Clone, Debug, Default)]
pub struct ViewportFrameCache {
    current: Option<Arc<ViewportRenderFrame>>,
}

impl ViewportFrameCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn current_revision(&self) -> Option<Revision> {
        self.current.as_ref().map(|frame| frame.revision())
    }

    #[must_use]
    pub fn get(&self, revision: Revision) -> Option<&ViewportRenderFrame> {
        self.current
            .as_ref()
            .filter(|frame| frame.revision() == revision)
            .map(Arc::as_ref)
    }

    #[must_use]
    pub fn current_frame_handle(&self, revision: Revision) -> Option<Arc<ViewportRenderFrame>> {
        self.current
            .as_ref()
            .filter(|frame| frame.revision() == revision)
            .map(Arc::clone)
    }

    /// Drops the cached frame unless it belongs to `revision`.
    ///
    /// Returns `true` when an old frame was removed. An empty cache is already
    /// synchronized and returns `false`.
    pub fn invalidate_stale(&mut self, revision: Revision) -> bool {
        if self
            .current
            .as_ref()
            .is_some_and(|frame| frame.revision() != revision)
        {
            self.current = None;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.current = None;
    }

    /// Publishes a complete frame only if it still belongs to the caller's
    /// current document revision. Replacement is atomic at the cache level.
    pub fn publish_if_current(
        &mut self,
        current_revision: Revision,
        frame: ViewportRenderFrame,
    ) -> Result<(), ViewportFrameError> {
        self.publish_shared_if_current(current_revision, Arc::new(frame))
    }

    /// Publishes a shared immutable frame handle without cloning the scene or
    /// render plan. The caller may retain another handle for a platform
    /// handoff; all handles still refer to the same revision-bound frame.
    pub fn publish_shared_if_current(
        &mut self,
        current_revision: Revision,
        frame: Arc<ViewportRenderFrame>,
    ) -> Result<(), ViewportFrameError> {
        if frame.revision() != current_revision {
            return Err(ViewportFrameError::Stale {
                expected: current_revision,
                actual: frame.revision(),
            });
        }
        if let Some(existing) = self.current.as_ref()
            && existing.revision() > frame.revision()
        {
            return Err(ViewportFrameError::Stale {
                expected: existing.revision(),
                actual: frame.revision(),
            });
        }
        self.current = Some(frame);
        Ok(())
    }
}

/// Errors raised while assembling an editor viewport into a retained scene.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportSceneError {
    Document(EditorDocumentError),
    Scene(SceneError),
    Render(RenderError),
    Frame(ViewportFrameError),
    InvalidTaskMarker { block: usize },
}

impl fmt::Display for ViewportSceneError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(error) => error.fmt(formatter),
            Self::Scene(error) => error.fmt(formatter),
            Self::Render(error) => error.fmt(formatter),
            Self::Frame(error) => error.fmt(formatter),
            Self::InvalidTaskMarker { block } => {
                write!(
                    formatter,
                    "task-list block {block} has no parser-owned marker"
                )
            }
        }
    }
}

impl Error for ViewportSceneError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Document(error) => Some(error),
            Self::Scene(error) => Some(error),
            Self::Render(error) => Some(error),
            Self::Frame(error) => Some(error),
            Self::InvalidTaskMarker { .. } => None,
        }
    }
}

impl From<EditorDocumentError> for ViewportSceneError {
    fn from(error: EditorDocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<yu_core::GeometryError> for ViewportSceneError {
    fn from(error: yu_core::GeometryError) -> Self {
        Self::Scene(SceneError::from(error))
    }
}

impl From<SceneError> for ViewportSceneError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

impl From<RenderError> for ViewportSceneError {
    fn from(error: RenderError) -> Self {
        Self::Render(error)
    }
}

impl From<ViewportFrameError> for ViewportSceneError {
    fn from(error: ViewportFrameError) -> Self {
        Self::Frame(error)
    }
}

/// An owned viewport frame handed from the shared workspace publisher to a
/// platform host. The frame keeps the scene, render plan, source Revision and
/// publication serial together so a host cannot accidentally pair a frame
/// with metadata from another build.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportFramePublication {
    layout: Arc<LayoutSnapshot>,
    revision: Revision,
    serial: u64,
    frame: Arc<ViewportRenderFrame>,
}

impl ViewportFramePublication {
    pub fn layout_snapshot(&self) -> Arc<LayoutSnapshot> {
        Arc::clone(&self.layout)
    }
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    #[must_use]
    pub const fn serial(&self) -> u64 {
        self.serial
    }

    #[must_use]
    pub fn frame(&self) -> &ViewportRenderFrame {
        self.frame.as_ref()
    }

    #[must_use]
    pub fn frame_handle(&self) -> Arc<ViewportRenderFrame> {
        Arc::clone(&self.frame)
    }

    #[must_use]
    pub fn into_parts(self) -> (Revision, u64, Arc<ViewportRenderFrame>) {
        (self.revision, self.serial, self.frame)
    }
}

/// Errors raised while assembling and publishing a workspace viewport frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportPublishError {
    Scene(ViewportSceneError),
    SerialOverflow,
}

impl fmt::Display for ViewportPublishError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scene(error) => error.fmt(formatter),
            Self::SerialOverflow => formatter.write_str("viewport publication serial overflowed"),
        }
    }
}

impl Error for ViewportPublishError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Scene(error) => Some(error),
            Self::SerialOverflow => None,
        }
    }
}

impl From<ViewportSceneError> for ViewportPublishError {
    fn from(error: ViewportSceneError) -> Self {
        Self::Scene(error)
    }
}

/// Shared, platform-free owner of the latest assembled viewport frame.
///
/// The publisher reads the current `EditorDocument` Revision, assembles the
/// revision-bound scene and render plan, and returns an owned publication with
/// a monotonic serial. It does not own source text, an editor document, a
/// native surface or a GPU object. A host may retain the returned publication
/// while the publisher keeps a revision-aware cache for the latest frame.
#[derive(Clone, Debug, Default)]
pub struct ViewportFramePublisher {
    cache: ViewportFrameCache,
    next_serial: u64,
    last_publication: Option<ViewportFramePublication>,
}

impl ViewportFramePublisher {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a publisher whose next publication serial follows an existing
    /// publisher. This is used when a platform rebuilds only its shaping or
    /// layout state while retaining the same document/session lifecycle.
    #[must_use]
    pub fn with_next_serial(next_serial: u64) -> Self {
        Self {
            cache: ViewportFrameCache::new(),
            next_serial,
            last_publication: None,
        }
    }

    #[must_use]
    pub fn current_revision(&self) -> Option<Revision> {
        self.cache.current_revision()
    }

    #[must_use]
    pub fn current_frame(&self, revision: Revision) -> Option<&ViewportRenderFrame> {
        self.cache.get(revision)
    }

    #[must_use]
    pub fn current_frame_handle(&self, revision: Revision) -> Option<Arc<ViewportRenderFrame>> {
        self.cache.current_frame_handle(revision)
    }

    #[must_use]
    pub fn last_publication(&self) -> Option<&ViewportFramePublication> {
        self.last_publication.as_ref()
    }

    /// Drops the cached frame and publication unless they belong to `revision`.
    pub fn invalidate_stale(&mut self, revision: Revision) -> bool {
        let cache_dropped = self.cache.invalidate_stale(revision);
        let publication_dropped = self
            .last_publication
            .as_ref()
            .is_some_and(|publication| publication.revision() != revision);
        if publication_dropped {
            self.last_publication = None;
        }
        cache_dropped || publication_dropped
    }

    /// Assembles and publishes the editor's current viewport as one owned
    /// publication. All mutable state is updated only after assembly and the
    /// next serial have both been validated.
    pub fn publish<S: ShapingProvider>(
        &mut self,
        document: &mut LayoutContext,
        config: ViewportRenderConfig,
        shaper: &S,
        atlas: &GlyphAtlas,
        render_plans: &mut RenderPlanBuilder,
    ) -> Result<ViewportFramePublication, ViewportPublishError> {
        self.publish_with_images(document, config, shaper, atlas, render_plans, &[])
    }

    /// Publishes the viewport while applying dimensions from already-ready
    /// image publications. Missing images keep the normal placeholder layout.
    pub fn publish_with_images<S: ShapingProvider>(
        &mut self,
        document: &mut LayoutContext,
        config: ViewportRenderConfig,
        shaper: &S,
        atlas: &GlyphAtlas,
        render_plans: &mut RenderPlanBuilder,
        image_publications: &[ImagePublication],
    ) -> Result<ViewportFramePublication, ViewportPublishError> {
        self.publish_with_images_and_intrinsics(
            document,
            config,
            shaper,
            atlas,
            render_plans,
            image_publications,
            &[],
        )
    }

    /// Publishes the viewport while applying ready pixels and/or intrinsic
    /// dimensions retained after those pixels were evicted.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_with_images_and_intrinsics<S: ShapingProvider>(
        &mut self,
        document: &mut LayoutContext,
        config: ViewportRenderConfig,
        shaper: &S,
        atlas: &GlyphAtlas,
        render_plans: &mut RenderPlanBuilder,
        image_publications: &[ImagePublication],
        image_intrinsics: &[ImageIntrinsicPublication],
    ) -> Result<ViewportFramePublication, ViewportPublishError> {
        self.publish_with_resources(
            document,
            config,
            shaper,
            atlas,
            render_plans,
            image_publications,
            image_intrinsics,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn publish_with_resources<S: ShapingProvider>(
        &mut self,
        document: &mut LayoutContext,
        config: ViewportRenderConfig,
        shaper: &S,
        atlas: &GlyphAtlas,
        render_plans: &mut RenderPlanBuilder,
        image_publications: &[ImagePublication],
        image_intrinsics: &[ImageIntrinsicPublication],
        embedded_publications: &[EmbeddedRenderPublication],
    ) -> Result<ViewportFramePublication, ViewportPublishError> {
        // RenderPlanBuilder carries page-fingerprint state across frames. Build against a
        // staged copy so a later publication failure cannot advance caller-owned state.
        let mut staged_render_plans = render_plans.clone();
        let frame = assemble_viewport_render_frame_with_images_and_intrinsics_and_embedded(
            document,
            config.viewport(),
            config,
            shaper,
            atlas,
            &mut staged_render_plans,
            image_publications,
            image_intrinsics,
            embedded_publications,
        )?;
        let revision = document.revision();
        if frame.revision() != revision {
            return Err(ViewportPublishError::Scene(ViewportSceneError::Frame(
                ViewportFrameError::Stale {
                    expected: revision,
                    actual: frame.revision(),
                },
            )));
        }
        let serial = self
            .next_serial
            .checked_add(1)
            .ok_or(ViewportPublishError::SerialOverflow)?;
        let layout = document.current_layout_snapshot().ok_or_else(|| {
            ViewportPublishError::Scene(ViewportSceneError::Document(EditorDocumentError::Layout(
                LayoutError::Upstream("scene has no matching layout snapshot".into()),
            )))
        })?;
        let frame = Arc::new(frame);
        self.cache
            .publish_shared_if_current(revision, Arc::clone(&frame))
            .map_err(|error| ViewportPublishError::Scene(ViewportSceneError::Frame(error)))?;

        *render_plans = staged_render_plans;
        let publication = ViewportFramePublication {
            layout,
            revision,
            serial,
            frame,
        };
        self.next_serial = serial;
        self.last_publication = Some(publication.clone());
        Ok(publication)
    }
}

/// Prepare the exact document geometry once, before either rasterizing or
/// querying it. Ready pixels and retained image dimensions share this path.
pub fn prepare_layout_snapshot_with_resources<S: ShapingProvider>(
    document: &mut LayoutContext,
    query: impl Into<yu_editor::LayoutQuery>,
    shaper: &S,
    images: &[ImagePublication],
    intrinsics: &[ImageIntrinsicPublication],
    table_resize: Option<TableResizeCommit>,
) -> Result<Arc<LayoutSnapshot>, EditorDocumentError> {
    prepare_layout_snapshot_with_resources_cancelable(
        document,
        query,
        shaper,
        images,
        intrinsics,
        table_resize,
        &mut || false,
    )
}

pub fn prepare_layout_snapshot_with_resources_cancelable<S: ShapingProvider, C: FnMut() -> bool>(
    document: &mut LayoutContext,
    query: impl Into<yu_editor::LayoutQuery>,
    shaper: &S,
    images: &[ImagePublication],
    intrinsics: &[ImageIntrinsicPublication],
    table_resize: Option<TableResizeCommit>,
    should_cancel: &mut C,
) -> Result<Arc<LayoutSnapshot>, EditorDocumentError> {
    let resolver = layout_image_resolver(document, images, intrinsics);
    document.prepare_query_layout_snapshot_with_images_cancelable(
        query.into(),
        shaper,
        &resolver,
        table_resize,
        should_cancel,
    )
}

fn layout_image_resolver<'a>(
    document: &LayoutContext,
    images: &'a [ImagePublication],
    intrinsics: &'a [ImageIntrinsicPublication],
) -> impl Fn(ImageSpan) -> Option<ImageIntrinsicSize> + 'a {
    let source = document.snapshot();
    let revision = document.revision();
    let definitions = document.markdown().reference_definitions().clone();
    move |image: ImageSpan| {
        let key = ImageKey::new(yu_editor::image_destination_text(
            &source,
            image,
            &definitions,
        )?)
        .ok()?;
        if let Some(publication) = images.iter().find(|image| {
            image.revision() == revision && image.key().fingerprint() == key.fingerprint()
        }) {
            let dimensions = publication.image().dimensions();
            return ImageIntrinsicSize::new(dimensions.width(), dimensions.height()).ok();
        }
        let dimensions = intrinsics
            .iter()
            .find(|image| {
                image.revision() == revision && image.key().fingerprint() == key.fingerprint()
            })?
            .dimensions();
        ImageIntrinsicSize::new(dimensions.width(), dimensions.height()).ok()
    }
}

pub fn measure_background_paragraphs_with_resources<S: ShapingProvider, C: FnMut() -> bool>(
    document: &mut LayoutContext,
    shaper: &S,
    images: &[ImagePublication],
    intrinsics: &[ImageIntrinsicPublication],
    table_resize: Option<TableResizeCommit>,
    should_cancel: &mut C,
) -> Result<usize, EditorDocumentError> {
    let resolver = layout_image_resolver(document, images, intrinsics);
    document.measure_background_paragraphs(shaper, &resolver, table_resize, should_cancel)
}

/// Measures the current editor viewport, converts its block metadata into the
/// scene boundary, materializes matching shaped block layouts, and appends
/// them atomically through `SceneBuilder::append_viewport`.
pub fn assemble_viewport_scene<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    assemble_viewport_scene_with_images(
        document,
        viewport,
        shaper,
        font_size,
        scene_viewport,
        atlas,
        color,
        &[],
    )
}

/// Builds a viewport scene with one caller-owned session-only table resize.
/// The override is applied only to the transient block layout used by this
/// scene; source, selection, history and the document layout cache remain
/// unchanged.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_scene_with_table_resize<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
    table_resize: TableResizeCommit,
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    assemble_viewport_scene_with_images_and_intrinsics_and_table_resize(
        document,
        viewport,
        shaper,
        font_size,
        scene_viewport,
        atlas,
        color,
        &[],
        &[],
        Some(table_resize),
    )
}

/// Builds a viewport scene with dimensions from ready image publications.
/// Publications are optional and are matched by the same source-backed
/// destination fingerprint used by the image primitive.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_scene_with_images<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
    image_publications: &[ImagePublication],
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    assemble_viewport_scene_with_images_and_intrinsics(
        document,
        viewport,
        shaper,
        font_size,
        scene_viewport,
        atlas,
        color,
        image_publications,
        &[],
    )
}

/// Builds a viewport scene with ready pixels and/or retained intrinsic image
/// dimensions. Intrinsic publications are deliberately separate from decoded
/// pixels so CPU/GPU cache eviction cannot make document geometry jump.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_scene_with_images_and_intrinsics<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
    image_publications: &[ImagePublication],
    image_intrinsics: &[ImageIntrinsicPublication],
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    assemble_viewport_scene_with_images_and_intrinsics_and_table_resize(
        document,
        viewport,
        shaper,
        font_size,
        scene_viewport,
        atlas,
        color,
        image_publications,
        image_intrinsics,
        None,
    )
}

/// Builds a viewport scene with ready image dimensions and an optional
/// caller-owned session-only table column override. The override is rejected
/// when stale or when it targets the deferred variable-row path.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_scene_with_images_and_intrinsics_and_table_resize<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
    image_publications: &[ImagePublication],
    image_intrinsics: &[ImageIntrinsicPublication],
    table_resize: Option<TableResizeCommit>,
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    assemble_viewport_scene_with_images_and_intrinsics_and_embedded_and_table_resize(
        document,
        viewport,
        shaper,
        font_size,
        scene_viewport,
        atlas,
        color,
        // 这些兼容入口不带背景配置，按白底渲染。
        Rgba8::white(),
        image_publications,
        image_intrinsics,
        &[],
        table_resize,
        None,
        // 这些兼容入口同样不带外观配置，与上面那行白底是同一句话。
        Appearance::Light,
    )
}

/// Prepare resource geometry before text measurement and glyph collection.
fn prepare_embedded_geometry(
    document: &mut LayoutContext,
    embedded_publications: &[EmbeddedRenderPublication],
) -> Result<(), EditorDocumentError> {
    let resource_sizes = embedded_publications
        .iter()
        .filter(|publication| publication.revision() == document.revision())
        .filter_map(|publication| {
            let size = publication.payload().dimensions();
            yu_layout::ImageIntrinsicSize::new(size.width(), size.height())
                .and_then(|size| size.with_baseline(publication.payload().baseline_milli()))
                .ok()
                .map(|size| (publication.source_range(), size))
        })
        .collect();
    document.set_embedded_sizes(document.revision(), resource_sizes)?;
    Ok(())
}

/// Place native vectors using the same measured widget boxes as text and hits.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_scene_with_images_and_intrinsics_and_embedded_and_table_resize<
    S: ShapingProvider,
>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    shaper: &S,
    font_size: f32,
    scene_viewport: Rect,
    atlas: &GlyphAtlas,
    color: Rgba8,
    background: Rgba8,
    image_publications: &[ImagePublication],
    image_intrinsics: &[ImageIntrinsicPublication],
    embedded_publications: &[EmbeddedRenderPublication],
    table_resize: Option<TableResizeCommit>,
    editor_decorations: Option<EditorDecorationStyle>,
    appearance: Appearance,
) -> Result<ViewportSceneFrame, ViewportSceneError> {
    prepare_embedded_geometry(document, embedded_publications)?;
    let source = document.snapshot();
    let definitions = document.markdown().reference_definitions().clone();
    let document_revision = document.revision();
    if let Some(resize) = table_resize {
        if resize.revision() != document_revision {
            return Err(EditorDocumentError::Layout(LayoutError::Upstream(
                "table resize and viewport document revisions differ".into(),
            ))
            .into());
        }
        if matches!(resize.target(), TableResizeTarget::Row { .. }) {
            return Err(EditorDocumentError::Layout(LayoutError::Upstream(
                "row resize requires variable-row table layout".into(),
            ))
            .into());
        }
    }
    let selection = document
        .selections()
        .table_columns()
        .is_none()
        .then(|| document.selection().ordered_range());
    let image_key = |image: ImageSpan| {
        ImageKey::new(yu_editor::image_destination_text(
            &source,
            image,
            &definitions,
        )?)
        .ok()
    };
    let layout_snapshot = prepare_layout_snapshot_with_resources(
        document,
        viewport,
        shaper,
        image_publications,
        image_intrinsics,
        table_resize,
    )?;
    let viewport_snapshot = layout_snapshot.viewport();
    let revision = viewport_snapshot.revision();
    let config = document.viewport_config().layout();
    let geometries = viewport_snapshot
        .blocks()
        .iter()
        .copied()
        .map(|block| {
            ViewportBlockGeometry::new(
                revision,
                block.index(),
                block.source(),
                block.y(),
                block.height(),
                block.is_measured(),
                block.kind().viewport_tag(),
            )
        })
        .collect::<Result<Vec<_>, SceneError>>()?;
    let content_height = if viewport_snapshot.blocks().is_empty()
        && source.is_empty()
        && document.composition().is_none()
    {
        config.line_height()
    } else {
        viewport_snapshot.content_height()
    };
    let input = ViewportSceneInput::new(
        revision,
        viewport_snapshot.range().start()..viewport_snapshot.range().end(),
        content_height,
        geometries,
    )?;

    let layouts = layout_snapshot
        .blocks()
        .iter()
        .map(|block| block.layout_handle())
        .collect::<Vec<_>>();
    let mut builder = SceneBuilder::new(revision, scene_viewport)?;
    // 背景必须是这一帧的第一个 primitive：Metal layer 透明，未触及的像素会
    // 露出下层视图，而 TextKit fallback 删除后下层已不再绘制任何东西
    // （不变量 I5）。放在最前面也保证它位于所有内容之下。
    builder.fill_rect(scene_viewport, background)?;
    // 每个可见块的内容原点（`content_origin_y`）：代码块的内容在盒里从上内
    // 边距起排，glyph/caret/选区/搜索高亮把块局部坐标折进文档坐标时都要补这
    // 同一个数——与 `EditorDocument::block_box_height` 折块高时加在内容上方
    // 的那 5pt 互为反向。
    let content_origins = layout_snapshot
        .blocks()
        .iter()
        .map(|block| block.content_y() - block.metadata().y())
        .collect::<Vec<_>>();
    // 每个可见块的装饰、字形与图片，全部搬到文档坐标之后交给场景层。
    // 「这些装饰是什么语法」到这里为止：场景层只看见矩形与角色。
    let mut ornaments = Vec::with_capacity(layouts.len());
    let mut overlays = Vec::with_capacity(layouts.len());
    let mut images = Vec::with_capacity(layouts.len());
    let mut glyphs = Vec::with_capacity(layouts.len());
    let mut tables = Vec::new();
    let mut code_blocks = Vec::new();
    for ((block, layout), content_origin) in viewport_snapshot
        .blocks()
        .iter()
        .zip(layouts.iter())
        .zip(content_origins.iter().copied())
    {
        let origin = Point::new(0.0, block.y());
        let mut block_ornaments = Vec::new();
        // 块背景（代码灰底、引用蓝底）：列宽圆角矩形，衬在这一块所有内容底下。
        // 先于装饰发出——画家顺序上背景必须在引用竖条、表格网格之下。
        append_block_background(
            &mut builder,
            block.kind(),
            layout,
            config.max_width(),
            origin,
            appearance,
        )?;
        if let Some(control) = fenced_code_control(
            block.index(),
            block.kind(),
            layout,
            config.max_width(),
            origin,
        )? {
            code_blocks.push(control);
        }
        for marker in layout.ornaments().markers() {
            let Some(shape) = marker.shape() else {
                continue;
            };
            let Some(local) = layout
                .marker_bounds_for(marker)
                .map_err(EditorDocumentError::Layout)?
            else {
                continue;
            };
            let bounds = Rect::new(
                local.x(),
                block.y() + content_origin + local.y(),
                local.width(),
                local.height(),
            )?;
            let marker_color = if marker.is_quoted() {
                theme_color(config.theme().quote_text_color())
            } else {
                color
            };
            match shape.kind {
                yu_editor::MarkerShapeKind::Square => {
                    builder.fill_rect(bounds, marker_color)?;
                }
                yu_editor::MarkerShapeKind::Disc | yu_editor::MarkerShapeKind::Circle => {
                    builder.rounded_fill_rect(bounds, bounds.width() * 0.5, marker_color, None)?;
                    if shape.kind == yu_editor::MarkerShapeKind::Circle {
                        let stroke = shape.stroke.min(shape.size * 0.5);
                        let inner = Rect::new(
                            bounds.x() + stroke,
                            bounds.y() + stroke,
                            (bounds.width() - 2.0 * stroke).max(0.0),
                            (bounds.width() - 2.0 * stroke).max(0.0),
                        )?;
                        builder.rounded_fill_rect(
                            inner,
                            inner.width() * 0.5,
                            appearance.theme().background(),
                            None,
                        )?;
                    }
                }
            }
        }
        if let Some(table) = layout.table() {
            tables.push(ViewportTableGeometry::from_layout(
                block.index(),
                block.y() + content_origin,
                table,
            )?);
            let mut table_ornaments = Vec::new();
            append_table_ornaments(
                &mut table_ornaments,
                table,
                Point::new(0.0, block.y() + content_origin),
                viewport_table_style(appearance),
                selection,
            )?;
            // Cell fills share the block-background pass. Deferred ornaments
            // are appended after inline chips, so an opaque header/stripe
            // there would erase code backgrounds and link underlines.
            for ornament in table_ornaments {
                if ornament.role() == OrnamentRole::Background {
                    builder.ornament(ornament)?;
                } else {
                    block_ornaments.push(ornament);
                }
            }
        }
        // 行内代码 chip 与链接下划线同样衬在字形底下；chip 必须在代码块背景
        // 之上（引用块里的行内代码压在引用蓝底上），所以排在块背景之后。
        append_text_highlights(&mut builder, layout, block.y() + content_origin, appearance)?;
        append_inline_code_chips(
            &mut builder,
            layout,
            block.kind(),
            block.y(),
            content_origin,
            appearance,
        )?;
        append_link_underlines(&mut builder, layout, block.y(), content_origin, appearance)?;
        append_text_lines(
            &mut builder,
            layout,
            block.y() + content_origin,
            font_size,
            appearance,
        )?;
        // Tint cell/chip backgrounds, then draw crisp grid lines and untouched
        // theme glyph colors above the selection rather than tinting the text.
        if let Some(style) = editor_decorations
            && document.composition().is_none()
        {
            append_table_cell_selection(
                &mut builder,
                layout,
                block.y() + content_origin,
                document.selections(),
                style,
            )?;
        }
        if let Some(heading) = layout.ornaments().heading() {
            let (width, color) = config.theme().heading_border(heading.level());
            let width = width * config.line_height() / config.theme().spec().body_size;
            if width > 0.0 {
                block_ornaments.push(OrnamentPrimitive::new(
                    heading.source(),
                    Rect::new(
                        layout.container_left(),
                        block.y() + content_origin + layout.height(),
                        (config.max_width() - layout.container_left()).max(1.0),
                        width,
                    )?,
                    theme_color(color),
                    OrnamentRole::Border,
                ));
            }
        }
        // 分隔线那条横线。角色用既有的 `Border`——场景层的词汇是**渲染中立**
        // 的（overview-v2 §2.1），一条线就是一条线，不管它属于表格、任务框还
        // 是分隔线。为它新开一个角色就是「一种语法一条全链路」那种泄漏的第一
        // 步，而后端对两者做的事一模一样：落成一个实心矩形。
        //
        // 「这一块是不是分隔线」不问 `BlockKind`，问排出来的装饰——与复选框
        // 那一条同一个理由：装饰产出了它、排版给了它位置，画的人照着画。光标
        // 进这一块时 `yu-markdown` 就不产这条装饰了（`---` 要露出来给人改），
        // 于是「露出源码」与「不画线」由同一个事实带着走，不是两处各判一次。
        if let Some(rule) = layout.ornaments().rule() {
            block_ornaments.push(OrnamentPrimitive::new(
                rule.source(),
                snap_rule_to_pixel_grid(translate_block_rect(
                    rule.bounds(layout.height())
                        .map_err(EditorDocumentError::from)?,
                    origin,
                )?)?,
                viewport_thematic_break_color(appearance),
                OrnamentRole::Border,
            ));
        }
        // 任务框压在文字上面，不是衬在下面。
        //
        // 「这个块有没有复选框」不再问 `BlockKind`，问排出来的盒子——装饰
        // 产出了 widget，排版给了它位置，画的人照着画。少一次「块类型说有
        // 而标记问不出来」的错误路径。
        let mut block_overlays = Vec::new();
        for placement in layout.checkboxes() {
            append_task_checkbox(&mut block_overlays, origin, appearance, *placement)?;
        }
        overlays.push(block_overlays);

        let mut block_images = Vec::new();
        for placement in layout.images() {
            let Some(image) = layout
                .decorations()
                .widgets()
                .iter()
                .copied()
                .filter_map(|widget| match widget {
                    BlockWidget::Image(image) => Some(image),
                    BlockWidget::Checkbox(_) | BlockWidget::Embedded(_) => None,
                })
                .find(|image| image.source() == placement.source())
            else {
                continue;
            };
            let Some(key) = image_key(image) else {
                // widget 在行里占了一个盒子，而这一层查不到目标。什么都不画
                // 的话那块就是**白的**——用户看不出那里有过一张图，而替代
                // 文字已经进 widget 了。画一个空框，让它看得见。
                //
                // **走到这里意味着装饰与这一层看的不是同一份引用表。**
                // 装饰阶段现在自己查表（不变量 C6），查不到的候选根本不产
                // widget；而 `DecorationCache` 在引用表的指纹变了的时候整个
                // 清掉。两道合起来，编辑器自己那条路走不到这一支。留着它是
                // 因为「什么都不画」比「画错一个框」更难发现——这一支没有
                // 用例，它守的是别的调用方拿一份对不上的表来渲染。
                block_ornaments.push(OrnamentPrimitive::new(
                    image.source(),
                    translate_block_rect(placement.bounds(), origin)?,
                    viewport_broken_image_color(appearance),
                    OrnamentRole::Border,
                ));
                continue;
            };
            block_images.push(
                ImagePrimitive::new(
                    key.fingerprint(),
                    translate_block_rect(placement.bounds(), origin)?,
                    appearance.theme().image_fallback(),
                )
                // 产品选角住在 Theme（M4）：图片与块背景同档的 8pt 圆角。
                .with_corner_radius(appearance.theme().image_corner_radius()),
            );
        }
        ornaments.push(block_ornaments);
        images.push(block_images);

        let theme_id = appearance.theme_id();
        let semantic_color = if let Some(heading) = layout.ornaments().heading() {
            Some(theme_color(theme_id.heading_color(heading.level())))
        } else if layout.ornaments().quote().is_some() && !is_code_block(block.kind()) {
            Some(theme_color(theme_id.quote_text_color()))
        } else {
            None
        };
        glyphs.push(
            layout
                .glyphs()
                .iter()
                .copied()
                .map(|glyph| {
                    let scene_glyph = SceneGlyph::new(
                        glyph.face(),
                        glyph.glyph(),
                        // 内容原点折进字形位置：代码块里第一行文字的基线比
                        // 盒顶低一个上内边距（`block_box_height` 折块高时把它
                        // 加在了内容上方）。漏掉它，代码块里的字整体上移 5pt，
                        // 不报错。
                        LayoutPoint::new(glyph.origin().x(), glyph.origin().y() + content_origin),
                        glyph.size_scale(),
                    );
                    // A source-backed marker inherits its own ancestors, not
                    // the deeper paragraph's heading or quote style.
                    let semantic_color = if glyph.visual().is_empty() {
                        layout
                            .ornaments()
                            .markers()
                            .find(|marker| marker.source() == glyph.source())
                            .map(|marker| {
                                if marker.is_quoted() {
                                    theme_color(theme_id.quote_text_color())
                                } else {
                                    color
                                }
                            })
                            .or(semantic_color)
                    } else {
                        semantic_color
                    };
                    // Night assigns an explicit color to strong text (including
                    // table headers); Github inherits the enclosing quote/body.
                    // Headings retain their own semantic color and code/link
                    // roles below still take precedence.
                    let semantic_color =
                        if glyph.style().is_strong() && layout.ornaments().heading().is_none() {
                            let strong = theme_id.spec().strong_text;
                            (strong != 0)
                                .then(|| theme_color(strong))
                                .or(semantic_color)
                        } else {
                            semantic_color
                        };
                    // 「这个字什么颜色」到这里为止：场景层拿到的是 RGBA，
                    // 不是 `TextRole`。
                    match viewport_code_role_color(appearance, glyph.role()) {
                        Some(color) => scene_glyph.with_color(color),
                        None => semantic_color
                            .map_or(scene_glyph, |color| scene_glyph.with_color(color)),
                    }
                })
                .collect::<Vec<_>>(),
        );
    }
    // Container borders use the measured semantic span, including internal
    // paragraph gaps. Emit after all backgrounds, before paragraph glyphs.
    for container in layout_snapshot.containers() {
        if let Some(bar) = container.quote_bar.filter(|bar| bar.height() > 0.0) {
            builder.ornament(OrnamentPrimitive::new(
                container.source,
                Rect::new(bar.x(), bar.y(), bar.width(), bar.height())?,
                viewport_block_quote_color(appearance),
                OrnamentRole::Bar,
            ))?;
        }
    }
    let contents = viewport_snapshot
        .blocks()
        .iter()
        .enumerate()
        .map(|(offset, block)| {
            ViewportBlockContent::new(revision, block.source(), &glyphs[offset])
                .with_ornaments(&ornaments[offset])
                .with_images(&images[offset])
                .with_overlays(&overlays[offset])
        })
        .collect::<Vec<_>>();
    builder.append_viewport(&input, &contents, atlas, font_size, color)?;
    for (index, (block, layout)) in viewport_snapshot
        .blocks()
        .iter()
        .zip(layouts.iter())
        .enumerate()
    {
        for (resource, placement) in layout.embedded() {
            let Some(publication) = embedded_publications.iter().find(|publication| {
                publication.revision() == revision && publication.source_range() == resource.source
            }) else {
                continue;
            };
            let EmbeddedRenderPayload::Svg { dimensions, .. } = publication.payload() else {
                continue;
            };
            let origin = Point::new(0.0, block.y() + content_origins[index]);
            let bounds = translate_block_rect(placement.bounds(), origin)?;
            builder.embedded_svg(EmbeddedSvgPrimitive::new(
                publication.key().fingerprint(),
                publication.generation(),
                publication.kind().tag(),
                publication.source_range(),
                bounds,
                dimensions.width(),
                dimensions.height(),
                Rgba8::new(0, 0, 0, 0),
            ))?;
        }
    }
    if editor_decorations.is_some_and(|style| style.focus_mode) {
        let active = document.block_index_for_source(document.selection().focus());
        let wash = Rgba8::new(background.red(), background.green(), background.blue(), 112);
        for block in viewport_snapshot.blocks() {
            if Some(block.index()) != active && block.height() > 0.0 {
                builder.fill_rect(
                    Rect::new(0.0, block.y(), scene_viewport.width(), block.height())?,
                    wash,
                )?;
            }
        }
    }
    if editor_decorations.is_some() {
        append_spelling_underlines(
            &mut builder,
            document,
            &input,
            &layouts,
            &content_origins,
            appearance,
        )?;
    }
    if let Some(style) = editor_decorations {
        // 搜索底色的两层夹着选区，次序归 `append_editor_decorations` 排——
        // caret 是它的末尾一层，拆出来排会把 caret 盖掉。
        append_editor_decorations(
            &mut builder,
            document,
            &input,
            &layouts,
            &content_origins,
            style,
        )?;
    }
    Ok(ViewportSceneFrame {
        input,
        scene: builder.finish(),
        background,
        tables,
        code_blocks,
    })
}

/// Builds a scene and its backend-neutral render plan from one editor viewport
/// measurement. The render-plan builder is updated only after scene assembly
/// succeeds; callers can then publish the returned pair through
/// `ViewportFrameCache::publish_if_current`.
pub fn assemble_viewport_render_frame<S: ShapingProvider>(
    document: &mut LayoutContext,
    config: ViewportRenderConfig,
    shaper: &S,
    atlas: &GlyphAtlas,
    render_plans: &mut RenderPlanBuilder,
) -> Result<ViewportRenderFrame, ViewportSceneError> {
    assemble_viewport_render_frame_with_images(
        document,
        config.viewport(),
        config,
        shaper,
        atlas,
        render_plans,
        &[],
    )
}

/// Builds a render frame while applying ready image intrinsic dimensions.
pub fn assemble_viewport_render_frame_with_images<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    config: ViewportRenderConfig,
    shaper: &S,
    atlas: &GlyphAtlas,
    render_plans: &mut RenderPlanBuilder,
    image_publications: &[ImagePublication],
) -> Result<ViewportRenderFrame, ViewportSceneError> {
    assemble_viewport_render_frame_with_images_and_intrinsics(
        document,
        viewport,
        config,
        shaper,
        atlas,
        render_plans,
        image_publications,
        &[],
    )
}

/// Builds a render frame while applying ready image pixels and retained
/// intrinsic dimensions.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_render_frame_with_images_and_intrinsics<S: ShapingProvider>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    config: ViewportRenderConfig,
    shaper: &S,
    atlas: &GlyphAtlas,
    render_plans: &mut RenderPlanBuilder,
    image_publications: &[ImagePublication],
    image_intrinsics: &[ImageIntrinsicPublication],
) -> Result<ViewportRenderFrame, ViewportSceneError> {
    assemble_viewport_render_frame_with_images_and_intrinsics_and_embedded(
        document,
        viewport,
        config,
        shaper,
        atlas,
        render_plans,
        image_publications,
        image_intrinsics,
        &[],
    )
}

/// Builds a render frame while applying ready image dimensions and explicit
/// revision-bound embedded SVG publications. The same publication list is
/// passed to scene assembly and RenderPlan construction so a command cannot
/// be emitted without its matching upload payload.
#[allow(clippy::too_many_arguments)]
pub fn assemble_viewport_render_frame_with_images_and_intrinsics_and_embedded<
    S: ShapingProvider,
>(
    document: &mut LayoutContext,
    viewport: ViewportSpan,
    config: ViewportRenderConfig,
    shaper: &S,
    atlas: &GlyphAtlas,
    render_plans: &mut RenderPlanBuilder,
    image_publications: &[ImagePublication],
    image_intrinsics: &[ImageIntrinsicPublication],
    embedded_publications: &[EmbeddedRenderPublication],
) -> Result<ViewportRenderFrame, ViewportSceneError> {
    let mut scene =
        assemble_viewport_scene_with_images_and_intrinsics_and_embedded_and_table_resize(
            document,
            viewport,
            shaper,
            config.font_size(),
            config.scene_viewport(),
            atlas,
            config.color(),
            config.background(),
            image_publications,
            image_intrinsics,
            embedded_publications,
            config.table_resize(),
            config.editor_decorations(),
            config.appearance(),
        )?;
    if let Some(contrast) = config.contrast_palette() {
        scene.scene = scene
            .scene
            .with_contrast_palette(contrast, config.raster_scale());
        scene.background = contrast.background;
    }
    if scene.revision() != document.revision() {
        return Err(ViewportFrameError::Stale {
            expected: document.revision(),
            actual: scene.revision(),
        }
        .into());
    }
    let plan = render_plans.build_with_embedded(scene.scene(), atlas, embedded_publications)?;
    ViewportRenderFrame::new(scene, plan).map_err(ViewportSceneError::from)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use yu_assets::{EmbeddedRenderPayload, EmbeddedRenderRequest, EmbeddedResourceKind};
    use yu_core::{ByteOffset, TextRange, Utf16Offset, Utf16Range};
    use yu_editor::{
        CaretAffinity,
        EditorCommand,
        EditorSelection,
        LayoutConfig,
        LayoutPoint,
        TableResizeGesture,
        ViewportConfig,
        // 复选框的源码区间由 widget 带着走，用例拿 `block_sequence` 那一份
        // 当参照——**判据不来自被测的那条路**（两份判断由
        // `yu-markdown/tests/task_identity.rs` 锁在一起）。
        task_marker,
    };
    use yu_font::{
        FontDatabase, FontFaceSpec, FontRequest, FontShaper, GlyphAtlasConfig, GlyphBitmap,
        GlyphMetrics, GlyphRasterKey, RasterizedGlyph,
    };
    use yu_render::RenderPlanBuilder;
    use yu_scene::{Primitive, Rgba8};

    use super::*;

    fn shaper(font_size: f32) -> FontShaper {
        let mut database = FontDatabase::new();
        database
            .register(FontFaceSpec::new("Test", 0.5))
            .expect("font face");
        FontShaper::new(
            Arc::new(database),
            FontRequest::new("Test", font_size).expect("font request"),
        )
        .expect("shaper")
    }

    fn atlas_for_document(
        document: &mut EditorDocument,
        viewport: ViewportSpan,
        shaper: &FontShaper,
        font_size: f32,
    ) -> GlyphAtlas {
        let snapshot = document
            .visible_blocks_with_visual_state_and_shaper(viewport, shaper)
            .expect("viewport");
        let config = document.viewport_config().layout();
        let mut atlas = GlyphAtlas::new(GlyphAtlasConfig::new(64, 64, 1).expect("atlas config"));
        for block in snapshot.blocks() {
            let layout = document
                .block_layout_for_visual_state_with_shaper(block.index(), config, shaper)
                .expect("layout");
            for placement in layout.glyphs() {
                let key = GlyphRasterKey::new(
                    placement.face(),
                    placement.glyph(),
                    font_size * placement.size_scale(),
                )
                .expect("glyph key");
                if atlas.entry(key).is_none() {
                    let glyph = RasterizedGlyph::new(
                        key,
                        GlyphMetrics::new(0.0, 10.0, 7.0).expect("metrics"),
                        GlyphBitmap::new(2, 3, 2, vec![255; 6]).expect("bitmap"),
                    );
                    atlas.insert(glyph).expect("atlas insert");
                }
            }
        }
        atlas
    }

    #[test]
    fn editor_viewport_is_assembled_into_revision_bound_render_plan() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 200.0);
        let mut document = EditorDocument::new("# title\n\nhello **world**");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 200.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("scene frame");

        assert_eq!(frame.revision(), document.revision());
        assert_eq!(frame.input().revision(), document.revision());
        assert_eq!(frame.input().blocks().len(), 3);
        assert!(!frame.scene().primitives().is_empty());
        let mut plans = RenderPlanBuilder::new();
        let plan = plans.build(frame.scene(), &atlas).expect("render plan");
        assert_eq!(plan.revision(), document.revision());
        assert_eq!(plan.commands().len(), frame.scene().primitives().len());
        assert!(
            plan.commands()
                .iter()
                .any(|command| matches!(command, yu_render::RenderCommand::Glyph { .. }))
        );
        // The title contributes a border; all other content primitives are glyphs.
        let primitives = frame.scene().primitives();
        assert!(matches!(primitives[0], Primitive::FillRect { .. }));
        assert!(
            primitives[1..]
                .iter()
                .all(|primitive| matches!(primitive, Primitive::Glyph(_) | Primitive::Ornament(_)))
        );
    }

    #[test]
    fn blockquote_bar_precedes_glyphs_and_lowers_to_source_backed_fill() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let source = "> quoted\n> second\n";
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        );
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("blockquote frame");
        let primitives = frame.scene().scene().primitives();
        let quote_index = primitives
            .iter()
            .position(|primitive| matches!(primitive, Primitive::Ornament(ornament) if ornament.role() == OrnamentRole::Bar))
            .expect("blockquote primitive");
        let glyph_index = primitives
            .iter()
            .position(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .expect("glyph primitive");
        assert!(quote_index < glyph_index);

        let Primitive::Ornament(quote) = primitives[quote_index] else {
            unreachable!("located blockquote primitive");
        };
        assert_eq!(
            quote.source(),
            TextRange::new(
                ByteOffset::ZERO,
                ByteOffset::new(source.trim_end().len() as u64)
            )
            .expect("source range")
        );
        assert_eq!(quote.color(), viewport_block_quote_color(Appearance::Light));
        // Both outer 0.8em margins occupy document height, not border ink.
        assert_eq!(quote.bounds().y(), 16.0);
        assert_eq!(
            quote.bounds().height(),
            frame.scene().input().blocks()[0].height() - 32.0
        );
        assert!(quote.bounds().right() < 7.0);

        let yu_render::RenderCommand::FillRect { bounds, color } =
            frame.plan().commands()[quote_index]
        else {
            panic!("blockquote must lower to a fill command");
        };
        assert_eq!(bounds, quote.bounds());
        assert_eq!(color, quote.color());
    }

    /// 分隔线在这一帧里是一条 source-backed 的横线，横跨正文栏，衬在字形
    /// 底下。
    ///
    /// 三件事一起断，少任何一件都会放过一个真实缺陷：**角色**（用既有的
    /// `Border` 而不是新开一个——场景层的词汇是渲染中立的）、**几何**（横跨
    /// 那一栏；只断「有一条 Ornament」的话，一条 1×1 的线也会绿）、
    /// **source**（指着这一块，选中与命中才认得出它）。
    #[test]
    fn thematic_break_lowers_to_a_source_backed_rule_across_the_text_column() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        // 正文行高 1.6（M3 起）之后这一块之前的内容超过 120pt——视口放大到
        // 240，分隔线块才进得了可见范围。这是测试视口的问题，不是产品的问题。
        let viewport = ViewportSpan::new(0.0, 240.0);
        let source = "para\n\n---\n";
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 240.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("scene frame");

        let primitives = frame.scene().primitives();
        let rule = primitives
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Ornament(ornament) if ornament.role() == OrnamentRole::Border => {
                    Some(*ornament)
                }
                _ => None,
            })
            .expect("分隔线必须在这一帧里");
        assert_eq!(
            rule.source(),
            TextRange::new(ByteOffset::new(6), ByteOffset::new(10)).expect("source range"),
            "横线指着 `---\n` 那一块"
        );
        assert_eq!(
            rule.color(),
            viewport_thematic_break_color(Appearance::Light)
        );
        assert_eq!(rule.bounds().x(), 0.0);
        assert_eq!(rule.bounds().width(), 240.0, "横跨正文那一栏");
        assert!(
            rule.bounds().height() <= 2.0,
            "一道分隔，不是一块底色：{:?}",
            rule.bounds()
        );
        // 线在这一块自己的行盒里：块从 y 起，高一行。
        let block = frame.input().blocks()[2];
        assert!(
            rule.bounds().y() > block.y() && rule.bounds().bottom() < block.y() + block.height(),
            "线要落在分隔线那一块里：{:?} vs {}..{}",
            rule.bounds(),
            block.y(),
            block.y() + block.height()
        );
    }

    /// 横线落在整逻辑像素上，不管块的纵坐标带着多少零头。
    ///
    /// 这条钉的是「三条只有拼法不同的线画出来一模一样」。它是真实窗口抓出来
    /// 的：块的 y 是累加出来的浮点数，同一条一点宽的线在 `y = k` 上占 2 个
    /// 物理像素、在 `y = k + 0.25` 上占 3 个，第一条比另外两条粗 50%。
    /// 判据写成「零头不同的几个 y 归到同一批整数」，不写死某一个 y——写死的话
    /// 换个字号这条用例就自己作废了。
    #[test]
    fn a_rule_is_snapped_to_whole_pixels_whatever_fraction_its_block_lands_on() {
        for (y, snapped) in [
            (100.0_f32, 100.0_f32),
            (100.25, 100.0),
            (100.49, 100.0),
            (100.5, 101.0),
            (100.75, 101.0),
        ] {
            let rect = snap_rule_to_pixel_grid(Rect::new(0.0, y, 240.0, 1.0).expect("rule rect"))
                .expect("snap");
            assert_eq!(rect.y(), snapped, "y = {y}");
            assert_eq!(rect.height(), 1.0, "粗细不该被对齐动过");
            assert_eq!(rect.x(), 0.0);
            assert_eq!(rect.width(), 240.0);
        }
    }

    /// M1 的判据：两张主题表的每一个数值都是现状的原文搬迁。
    ///
    /// 把两种外观的全部产品颜色逐个点名——M3/M4 改视觉时，这里留下的 diff
    /// 就是设计稿，而不是「什么时候动的数值」。
    #[test]
    fn theme_tables_pin_every_product_color() {
        let light = Theme::light();
        assert_eq!(light.background(), Rgba8::new(255, 255, 255, 255));
        assert_eq!(light.text(), Rgba8::new(51, 51, 51, 255));
        assert_eq!(
            light.editor_decorations(),
            EditorDecorationStyle::new(
                Rgba8::new(0, 122, 255, 97),
                Rgba8::black(),
                Rgba8::new(0, 122, 255, 255),
                1.0,
            )
            .with_search(Rgba8::new(255, 214, 10, 120), Rgba8::new(255, 149, 0, 140))
        );
        assert_eq!(
            light.code_block_background(),
            Rgba8::new(248, 248, 248, 255)
        );
        assert_eq!(
            light.quote_block_background(),
            Rgba8::new(255, 255, 255, 255)
        );
        assert_eq!(light.quote_bar(), Rgba8::new(223, 226, 229, 255));
        assert_eq!(light.table().border_color(), Rgba8::new(223, 226, 229, 255));
        assert_eq!(
            light.table().header_fill(),
            Some(Rgba8::new(248, 248, 248, 255))
        );
        assert_eq!(
            light.table().selection_fill(),
            Some(Rgba8::new(210, 225, 255, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Keyword),
            Some(Rgba8::new(119, 0, 136, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Literal),
            Some(Rgba8::new(170, 17, 17, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Number),
            Some(Rgba8::new(17, 102, 68, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Comment),
            Some(Rgba8::new(170, 85, 0, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Function),
            Some(Rgba8::new(0, 0, 255, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Type),
            Some(Rgba8::new(0, 136, 85, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Constant),
            Some(Rgba8::new(34, 17, 153, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Operator),
            Some(Rgba8::new(152, 26, 26, 255))
        );
        assert_eq!(
            light.code_role_color(TextRole::Definition),
            light.code_role_color(TextRole::Function)
        );
        assert_eq!(light.code_role_color(TextRole::Plain), None);
        assert_eq!(light.code_role_color(TextRole::Variable), None);
        assert_eq!(light.code_role_color(TextRole::Punctuation), None);
        // 链接色在调色板之前由 Theme 拦截，不经代码高亮那份表。
        assert_eq!(
            light.code_role_color(TextRole::Link),
            Some(Rgba8::new(65, 131, 196, 255))
        );
        assert_eq!(light.thematic_break(), Rgba8::new(214, 218, 224, 255));
        assert_eq!(light.broken_image(), Rgba8::new(198, 203, 212, 255));
        assert_eq!(light.image_fallback(), Rgba8::new(232, 234, 238, 255));
        assert_eq!(light.task_todo_border(), Rgba8::new(128, 128, 128, 255));
        assert_eq!(light.task_done_border(), Rgba8::new(0, 122, 255, 255));
        assert_eq!(light.task_checkbox_fill(), Rgba8::white());
        assert_eq!(light.link_color(), Rgba8::new(65, 131, 196, 255));
        assert_eq!(
            light.inline_code_background(),
            Rgba8::new(243, 244, 244, 255)
        );

        let dark = Theme::dark();
        assert_eq!(dark.background(), Rgba8::new(54, 59, 64, 255));
        assert_eq!(dark.text(), Rgba8::new(184, 191, 198, 255));
        assert_eq!(
            dark.editor_decorations(),
            EditorDecorationStyle::new(
                Rgba8::new(10, 132, 255, 130),
                Rgba8::new(233, 233, 236, 255),
                Rgba8::new(10, 132, 255, 255),
                1.0,
            )
            .with_search(Rgba8::new(255, 214, 10, 90), Rgba8::new(255, 159, 10, 130))
        );
        assert_eq!(dark.code_block_background(), Rgba8::new(51, 51, 51, 255));
        assert_eq!(dark.quote_block_background(), Rgba8::new(54, 59, 64, 255));
        assert_eq!(dark.quote_bar(), Rgba8::new(71, 77, 84, 255));
        assert_eq!(dark.table().border_color(), Rgba8::new(71, 77, 84, 255));
        assert_eq!(
            dark.table().header_fill(),
            Some(Rgba8::new(54, 59, 64, 255))
        );
        assert_eq!(
            dark.table().selection_fill(),
            Some(Rgba8::new(38, 66, 110, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Keyword),
            Some(Rgba8::new(200, 143, 208, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Literal),
            Some(Rgba8::new(210, 107, 107, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Number),
            Some(Rgba8::new(100, 171, 143, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Comment),
            Some(Rgba8::new(218, 146, 74, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Function),
            Some(Rgba8::new(141, 141, 240, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Type),
            Some(Rgba8::new(28, 198, 133, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Constant),
            Some(Rgba8::new(132, 182, 203, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Operator),
            Some(Rgba8::new(184, 191, 198, 255))
        );
        assert_eq!(
            dark.code_role_color(TextRole::Definition),
            dark.code_role_color(TextRole::Function)
        );
        assert_eq!(dark.code_role_color(TextRole::Plain), None);
        assert_eq!(dark.code_role_color(TextRole::Variable), None);
        assert_eq!(dark.code_role_color(TextRole::Punctuation), None);
        assert_eq!(
            dark.code_role_color(TextRole::Link),
            Some(Rgba8::new(224, 224, 224, 255))
        );
        assert_eq!(dark.thematic_break(), Rgba8::new(70, 76, 86, 255));
        assert_eq!(dark.broken_image(), Rgba8::new(72, 78, 88, 255));
        assert_eq!(dark.image_fallback(), Rgba8::new(232, 234, 238, 255));
        assert_eq!(dark.task_todo_border(), Rgba8::new(184, 191, 198, 255));
        assert_eq!(dark.task_done_border(), Rgba8::new(184, 191, 198, 255));
        assert_eq!(dark.task_checkbox_fill(), Rgba8::new(54, 59, 64, 255));
        assert_eq!(dark.link_color(), Rgba8::new(224, 224, 224, 255));
        assert_eq!(dark.inline_code_background(), Rgba8::new(0, 0, 0, 13));

        // 跨 ABI 进来的事实与表之间只隔 theme() 这一道门，门必须选对表。
        assert_eq!(Appearance::Light.theme(), light);
        assert_eq!(Appearance::Dark.theme(), dark);

        // 两个主题分别定义行内背景圆角。
        assert_eq!(light.inline_chip_corner_radius(), 3.0);
        assert_eq!(dark.inline_chip_corner_radius(), 0.0);
        assert_eq!(light.block_corner_radius(), 3.0);
        assert_eq!(dark.block_corner_radius(), 0.0);
        for theme in [light, dark] {
            assert_eq!(theme.image_corner_radius(), 0.0);
        }
    }

    /// 缩进代码块与围栏共用同一块底色。
    ///
    /// 两块底色一旦各挑一种，同一份文档里换个写法就换个颜色——而它们是同一
    /// 种东西的两种拼法。判据取的是**场景层实际发出的那一帧**里那块 fill，
    /// 不是配置里存了什么。
    #[test]
    fn an_indented_code_block_shares_the_fenced_code_background() {
        assert_eq!(
            viewport_block_background(Appearance::Light, BlockKind::IndentedCode),
            viewport_block_background(
                Appearance::Light,
                BlockKind::FencedCodeBlock {
                    marker: '`',
                    closed: true,
                },
            ),
        );
        assert_eq!(
            viewport_block_background(Appearance::Dark, BlockKind::IndentedCode),
            viewport_block_background(
                Appearance::Dark,
                BlockKind::FencedCodeBlock {
                    marker: '`',
                    closed: true,
                },
            ),
        );

        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("para\n\n    code\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("scene frame");

        let background = viewport_block_background(Appearance::Light, BlockKind::IndentedCode)
            .expect("缩进代码块有底色");
        // 第一个 `FillRect` 是整帧背景（不变量 I5），代码块那一块排在它后面——
        // M4 起块背景是列宽圆角矩形（`RoundedFillRect`），不再是铺满视口的
        // 直角 `FillRect`。
        assert!(
            frame.scene().primitives().iter().any(|primitive| matches!(
                primitive,
                Primitive::RoundedFillRect { color, radius, shadow: None, .. }
                    if *color == background && *radius == Theme::light().block_corner_radius() - 1.25
            )),
            "缩进代码块的底色必须真的进了这一帧"
        );
    }

    #[test]
    fn nested_table_borders_follow_cell_bounds() {
        let font_size = 16.0;
        let shaper = shaper(font_size);
        let mut document = EditorDocument::new(
            "intro\n\n> | a | b |\n> | --- | --- |\n> | c | d |\n> | e | f |\n",
        );
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 16.0),
                16.0,
                0.0,
            ))
            .expect("config");
        let snapshot = document
            .prepare_layout_snapshot(ViewportSpan::new(0.0, 400.0), &shaper)
            .expect("snapshot");
        let table = snapshot
            .blocks()
            .iter()
            .find_map(|block| block.layout().table())
            .expect("table");
        let mut ornaments = Vec::new();
        append_table_ornaments(
            &mut ornaments,
            table,
            Point::new(0.0, 0.0),
            viewport_table_style(Appearance::Light),
            None,
        )
        .expect("ornaments");
        assert_eq!(
            ornaments
                .iter()
                .filter(|o| o.role() == OrnamentRole::Background)
                .count(),
            4,
            "header and second body row receive Github backgrounds"
        );
        let mut night = Vec::new();
        append_table_ornaments(
            &mut night,
            table,
            Point::new(0.0, 0.0),
            viewport_table_style(Appearance::Dark),
            None,
        )
        .expect("night ornaments");
        assert_eq!(
            night
                .iter()
                .filter(|o| o.role() == OrnamentRole::Background)
                .count(),
            2,
            "Night does not add Github body stripes"
        );
        for ornament in ornaments {
            assert!(ornament.bounds().x() >= table.bounds().x());
            assert!(
                ornament.bounds().x() + ornament.bounds().width() <= table.bounds().right() + 0.01
            );
        }
    }

    #[test]
    fn nested_code_background_starts_at_its_container() {
        let font_size = 16.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 400.0);
        let mut document = EditorDocument::new("intro\n\n> ```rust\n> let value = 1;\n> ```\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 16.0),
                16.0,
                0.0,
            ))
            .expect("nested code fixture");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 400.0).expect("nested code fixture"),
            &atlas,
            Rgba8::black(),
        )
        .expect("nested code fixture");
        let background = theme_color(yu_core::ThemeSpec::GITHUB.code_border_color);
        let bounds = frame
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::RoundedFillRect { color, bounds, .. } if *color == background => {
                    Some(*bounds)
                }
                _ => None,
            })
            .expect("code background");
        assert_eq!(bounds.x(), 19.0);
        assert_eq!(bounds.width(), 221.0);
    }

    #[test]
    fn heading_and_body_share_a_frame_with_distinct_raster_sizes() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 180.0);
        let mut document = EditorDocument::new("# title\n\nplain");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 180.0).expect("scene viewport"),
            Rgba8::black(),
        );
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("mixed typography frame");

        let glyph_sizes = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::Glyph(glyph) => Some(glyph.key().size()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let heading = glyph_sizes
            .iter()
            .position(|size| *size == 31.5)
            .expect("H1 raster size");
        let body = glyph_sizes
            .iter()
            .position(|size| *size == 14.0)
            .expect("body raster size");
        assert!(heading < body);
        assert_eq!(
            frame.plan().commands().len(),
            frame.scene().scene().primitives().len()
        );
        assert!(frame.scene().input().blocks()[0].height() > 20.0);
    }

    #[test]
    fn focus_mode_dims_only_inactive_blocks_without_changing_glyphs_or_source() {
        let size = 14.0;
        let shaper = shaper(size);
        let viewport = ViewportSpan::new(0.0, 240.0);
        let mut document = EditorDocument::new("alpha\n\nbeta");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("config");
        let source = document.snapshot();
        let revision = document.revision();
        let atlas = atlas_for_document(&mut document, viewport, &shaper, size);
        let style = EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::black(),
            1.0,
        );
        let config = ViewportRenderConfig::new(
            viewport,
            size,
            Rect::new(0.0, 0.0, 240.0, 240.0).expect("rect"),
            Rgba8::black(),
        )
        .with_editor_decorations(style);
        let mut plans = RenderPlanBuilder::new();
        let normal =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("normal");
        let focused = assemble_viewport_render_frame(
            &mut document,
            config.with_editor_decorations(style.with_focus_mode(true)),
            &shaper,
            &atlas,
            &mut plans,
        )
        .expect("focused");
        let original = normal.scene().scene().primitives();
        let primitives = focused.scene().scene().primitives();
        let washes = primitives
            .iter()
            .filter_map(|p| match p {
                Primitive::FillRect { bounds, color } if color.alpha() == 112 => Some(*bounds),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!washes.is_empty());
        let first = &normal.scene().input().blocks()[0];
        assert!(
            washes
                .iter()
                .all(|rect| rect.y() >= first.y() + first.height())
        );
        let unwashed = primitives
            .iter()
            .filter(|p| !matches!(p, Primitive::FillRect { color, .. } if color.alpha() == 112))
            .collect::<Vec<_>>();
        assert_eq!(unwashed, original.iter().collect::<Vec<_>>());
        assert_eq!(document.revision(), revision);
        assert_eq!(document.snapshot().as_str(), source.as_str());
    }

    #[test]
    fn spelling_diagnostics_add_baseline_dots_without_layout_or_source_changes() {
        let size = 14.0;
        let shaper = shaper(size);
        let viewport = ViewportSpan::new(0.0, 240.0);
        let mut document = EditorDocument::new("wrld and correct");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, size);
        let config = ViewportRenderConfig::new(
            viewport,
            size,
            Rect::new(0.0, 0.0, 240.0, 240.0).expect("viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::black(),
            Rgba8::black(),
            Rgba8::black(),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let normal =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("normal");
        let revision = document.revision();
        document
            .set_spelling_diagnostics(
                revision,
                vec![TextRange::new(ByteOffset::new(0), ByteOffset::new(4)).expect("word")],
            )
            .expect("diagnostic");
        let marked =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("marked");
        let primitives = marked.scene().scene().primitives();
        let is_dot = |p: &&Primitive| matches!(p, Primitive::FillRect { color, .. } if *color == Rgba8::new(200, 40, 45, 255));
        let dots = primitives.iter().filter(is_dot).collect::<Vec<_>>();
        assert!(!dots.is_empty());
        assert!(
            dots.iter()
                .all(|p| p.bounds().height() == 1.0 && p.bounds().width() <= 2.0)
        );
        let rest = primitives.iter().filter(|p| !is_dot(p)).collect::<Vec<_>>();
        assert_eq!(
            rest,
            normal
                .scene()
                .scene()
                .primitives()
                .iter()
                .collect::<Vec<_>>()
        );
        assert_eq!(document.snapshot().as_str(), "wrld and correct");
    }

    #[test]
    fn empty_document_publishes_one_line_retained_caret_frame() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("empty retained frame");

        assert!(frame.scene().input().blocks().is_empty());
        assert_eq!(frame.scene().input().content_height(), 20.0);
        let primitives = frame.scene().scene().primitives();
        // 背景 + caret：空文档也必须画出背景，否则透出下层视图。
        assert_eq!(primitives.len(), 2);
        assert!(matches!(primitives[0], Primitive::FillRect { .. }));
        let Primitive::EditorDecoration(caret) = primitives[1] else {
            panic!("empty scene must contain its background and caret");
        };
        assert_eq!(caret.role(), EditorDecorationPrimitiveRole::Caret);
        assert_eq!(caret.source(), TextRange::empty(ByteOffset::new(0)));
        assert_eq!(
            caret.bounds(),
            Rect::new(0.0, 0.0, 1.0, 20.0).expect("empty caret bounds")
        );
        // 背景 + caret 两条 fill 指令。
        assert!(matches!(
            frame.plan().commands(),
            [
                yu_render::RenderCommand::FillRect { .. },
                yu_render::RenderCommand::FillRect { .. }
            ]
        ));
    }

    #[test]
    fn whitespace_document_keeps_a_submittable_retained_caret_frame() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("   \n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("whitespace retained frame");

        assert!(frame.scene().input().content_height() >= 20.0);
        assert!(!frame.plan().commands().is_empty());
        assert!(frame.scene().scene().primitives().iter().any(|primitive| {
            matches!(
                primitive,
                Primitive::EditorDecoration(decoration)
                    if decoration.role() == EditorDecorationPrimitiveRole::Caret
            )
        }));
    }

    #[test]
    fn empty_document_composition_does_not_hide_unprojected_preedit() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        document
            .begin_composition(
                TextRange::empty(ByteOffset::new(0)),
                "日",
                Utf16Range::new(Utf16Offset::new(0), Utf16Offset::new(1))
                    .expect("preedit selection"),
            )
            .expect("begin composition");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("composition fallback frame");

        // 只剩背景：preedit 未投影时不得凭空画出内容，但背景仍要覆盖，
        // 否则会透出下层视图。
        assert!(matches!(
            frame.plan().commands(),
            [yu_render::RenderCommand::FillRect { .. }]
        ));
        assert!(matches!(
            frame.scene().scene().primitives(),
            [Primitive::FillRect { .. }]
        ));
    }

    #[test]
    fn configured_editor_decorations_publish_selection_and_caret_layers() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("alpha beta");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let snapshot = document.snapshot();
        document
            .set_selection(
                EditorSelection::range(
                    &snapshot,
                    ByteOffset::new(0),
                    ByteOffset::new(5),
                    CaretAffinity::Downstream,
                )
                .expect("selection"),
            )
            .expect("set selection");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let style = EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        );
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(style);
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("decorated frame");
        let decorations = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::EditorDecoration(decoration) => Some(*decoration),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            decorations
                .iter()
                .filter(|decoration| {
                    decoration.role() == EditorDecorationPrimitiveRole::Selection
                })
                .count(),
            1
        );
        let caret = decorations
            .iter()
            .find(|decoration| decoration.role() == EditorDecorationPrimitiveRole::Caret)
            .expect("caret decoration");
        assert_eq!(caret.source(), TextRange::empty(ByteOffset::new(5)));
        assert_eq!(caret.bounds().width(), 1.0);
        assert_eq!(
            frame.plan().commands().len(),
            frame.scene().scene().primitives().len()
        );
    }

    #[test]
    fn retained_frame_reveals_active_markdown_syntax_without_source_edit() {
        let source = "# before **strong** after\n\nplain";
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new(source);
        // 基线要求「没有任何语法被聚焦」。新文档的光标落在文首，正好会揭示
        // 第一个块的语法，因此这里把它显式移到最后一个普通段落里。
        {
            let snapshot = document.snapshot();
            document
                .set_selection(
                    EditorSelection::cursor(
                        &snapshot,
                        snapshot.len_bytes(),
                        CaretAffinity::Downstream,
                    )
                    .expect("baseline caret"),
                )
                .expect("baseline selection");
        }
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let style = EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        );
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(style);
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut plans = RenderPlanBuilder::new();
        let hidden =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("hidden frame");
        let hidden_glyphs = hidden
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .count();
        let revision = document.revision();

        let strong = source.find("strong").expect("strong content");
        let snapshot = document.snapshot();
        document
            .set_selection(
                EditorSelection::cursor(
                    &snapshot,
                    ByteOffset::new((strong + 2) as u64),
                    CaretAffinity::Downstream,
                )
                .expect("selection"),
            )
            .expect("set selection");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let revealed =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("revealed frame");
        let revealed_glyphs = revealed
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .count();

        assert_eq!(document.revision(), revision);
        assert_eq!(revealed.revision(), revision);
        assert_eq!(revealed_glyphs, hidden_glyphs + 6);
        let caret = revealed
            .scene()
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::EditorDecoration(decoration)
                    if decoration.role() == EditorDecorationPrimitiveRole::Caret =>
                {
                    Some(*decoration)
                }
                _ => None,
            })
            .expect("revealed caret");
        assert_eq!(
            caret.source(),
            TextRange::empty(ByteOffset::new((strong + 2) as u64))
        );
        assert!(caret.bounds().x() > 0.0);
    }

    #[test]
    fn composition_decorations_use_transient_projection_without_source_edit() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("日本 alpha");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let revision = document.revision();
        document
            .begin_composition(
                TextRange::new(ByteOffset::new(7), ByteOffset::new(12)).expect("replacement"),
                "日本",
                Utf16Range::new(Utf16Offset::new(0), Utf16Offset::new(1))
                    .expect("preedit selection"),
            )
            .expect("begin composition");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("composition frame");
        assert_eq!(document.revision(), revision);
        let roles = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::EditorDecoration(decoration) => Some(decoration.role()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(roles.contains(&EditorDecorationPrimitiveRole::Selection));
        assert!(roles.contains(&EditorDecorationPrimitiveRole::CompositionCaret));
        assert!(!roles.contains(&EditorDecorationPrimitiveRole::Caret));
    }

    /// 复选框画在**排版给它的那个盒子**里，不是画在一个自己算出来的点上。
    ///
    /// 这一条压的是它成为 widget 的全部理由。此前场景层拿标记起点的 caret
    /// 当左上角、行高乘 0.68 当边长自己算一遍——那是「同一个几何两套实现」，
    /// 而被隐藏的 `[x]` 塌成一个点，点上没有宽度可用，于是方框压在正文的
    /// 第一个字上。截图一眼就看得见，当时所有断言都是绿的。
    ///
    /// 判据来自 `BlockView::checkboxes()`——排版那一条路，与场景层画的那一条
    /// 分开。
    #[test]
    fn a_checkbox_is_painted_where_layout_put_its_box() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("- [x] done\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let config = document.viewport_config().layout();
        let placement = document
            .block_layout_for_visual_state_with_shaper(0, config, &shaper)
            .expect("block layout")
            .checkboxes()
            .first()
            .copied()
            .expect("这个块上有一个复选框");

        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("task scene");
        let border = frame
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Ornament(ornament) if ornament.role() == OrnamentRole::Border => {
                    Some(*ornament)
                }
                _ => None,
            })
            .expect("复选框的边框");

        let bounds = placement.bounds();
        assert_eq!(border.bounds().width(), bounds.width());
        assert_eq!(border.bounds().height(), bounds.height());
        assert_eq!(border.bounds().x(), bounds.x(), "x 必须来自排好的盒子");
        assert!(bounds.width() > 0.0, "盒子没有宽度就等于没有占位");
        assert_eq!(border.source(), placement.source());
    }

    #[test]
    fn task_markers_become_source_backed_checkbox_layers() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("- [ ] todo\n- [x] done\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("task scene");
        let layers = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::Ornament(task) => Some(*task),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(layers.len(), 4);
        let snapshot = document.snapshot();
        let todo = task_marker(
            &snapshot,
            document.markdown().blocks().get(0).expect("todo block"),
        )
        .expect("todo marker")
        .range();
        let done = task_marker(
            &snapshot,
            document.markdown().blocks().get(1).expect("done block"),
        )
        .expect("done marker")
        .range();
        assert_eq!(
            layers.iter().filter(|layer| layer.source() == todo).count(),
            2
        );
        assert_eq!(
            layers.iter().filter(|layer| layer.source() == done).count(),
            2
        );
        assert!(
            layers.iter().any(|layer| {
                layer.source() == todo && layer.role() == OrnamentRole::Background
            })
        );
        assert!(
            layers
                .iter()
                .any(|layer| { layer.source() == done && layer.role() == OrnamentRole::Mark })
        );
        assert!(
            layers
                .iter()
                .all(|layer| { layer.bounds().width() > 0.0 && layer.bounds().height() > 0.0 })
        );

        assert!(layers.iter().filter(|layer| layer.role()==OrnamentRole::Border).all(|layer| matches!(layer.shape(), yu_scene::OrnamentShape::Rounded { radius } if radius > 0.0)));
        let mark = layers
            .iter()
            .find(|layer| layer.role() == OrnamentRole::Mark)
            .expect("continuous mark");
        assert!(
            matches!(mark.shape(), yu_scene::OrnamentShape::Polyline { width, .. } if width > 0.0)
        );

        let initial_revision = document.revision();
        document
            .execute(EditorCommand::toggle_task(0))
            .expect("toggle todo");
        assert!(document.revision() > initial_revision);
        let toggled_atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let toggled = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            &toggled_atlas,
            Rgba8::black(),
        )
        .expect("toggled task scene");
        assert_eq!(
            toggled
                .scene()
                .primitives()
                .iter()
                .filter(|primitive| {
                    matches!(
                        primitive,
                        Primitive::Ornament(layer) if layer.source() == todo
                    )
                })
                .count(),
            2
        );
    }

    #[test]
    fn task_checkbox_hit_test_uses_published_revision_and_border_geometry() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 120.0);
        let mut document = EditorDocument::new("- [ ] todo\nparagraph\n- [x] done\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 120.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("task scene");
        let border = frame
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Ornament(task) if task.role() == OrnamentRole::Border => Some(*task),
                _ => None,
            })
            .expect("todo checkbox border");
        let bounds = border.bounds();
        let point = Point::new(
            bounds.x() + bounds.width() * 0.5,
            bounds.y() + bounds.height() * 0.5,
        );
        let hit = frame
            .task_checkbox_hit_test(frame.revision(), point)
            .expect("current revision")
            .expect("checkbox hit");
        assert_eq!(hit.revision(), document.revision());
        assert_eq!(hit.block_index(), 0);
        assert_eq!(hit.source(), border.source());
        assert_eq!(hit.bounds(), bounds);
        assert_eq!(
            frame
                .task_checkbox_hit_test(
                    frame.revision(),
                    Point::new(bounds.right() + 1.0, bounds.y())
                )
                .expect("outside query"),
            None
        );
        assert!(matches!(
            frame.task_checkbox_hit_test(Revision::new(frame.revision().get() + 1), point),
            Err(ViewportFrameError::Stale { .. })
        ));
        assert_eq!(
            frame
                .task_checkbox_hit_test(frame.revision(), Point::new(f32::NAN, bounds.y()))
                .expect("non-finite point is not a hit"),
            None
        );
    }

    #[test]
    fn published_math_is_consumed_by_viewport_scene_and_render_plan() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 240.0);
        let mut document = EditorDocument::new("```math\nx^2 + y^2\n```\n\nfollowing");
        document
            .set_selection(
                yu_editor::EditorSelection::cursor(
                    &document.snapshot(),
                    ByteOffset::new(24),
                    yu_core::CaretAffinity::Downstream,
                )
                .expect("valid caret"),
            )
            .expect("caret outside formula");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let source_range = document
            .block_decorations(0)
            .expect("math decorations")
            .range();
        let request = EmbeddedRenderRequest::new(
            document.revision(),
            source_range,
            EmbeddedResourceKind::Math,
            "x^2 + y^2",
        )
        .expect("math request");
        let mut cache = yu_assets::EmbeddedResourceCache::new();
        let publication = cache
            .publish(
                request,
                document.revision(),
                EmbeddedRenderPayload::svg(640, 320, "<svg viewBox=\"0 0 640 320\"/>")
                    .expect("math SVG"),
            )
            .expect("math publication");
        let mut plans = RenderPlanBuilder::new();
        let frame = assemble_viewport_render_frame_with_images_and_intrinsics_and_embedded(
            &mut document,
            viewport,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 240.0).expect("scene viewport"),
                Rgba8::black(),
            ),
            &shaper,
            &atlas,
            &mut plans,
            &[],
            &[],
            std::slice::from_ref(&publication),
        )
        .expect("embedded frame");
        assert!(frame.scene().scene().primitives().iter().any(|primitive| {
            matches!(primitive, Primitive::EmbeddedSvg(svg) if svg.source() == source_range)
        }));
        assert!(frame.plan().commands().iter().any(|command| {
            matches!(command, yu_render::RenderCommand::EmbeddedSvg {
                resource,
                generation,
                ..
            } if *resource == publication.key().fingerprint()
                && *generation == publication.generation())
        }));
        assert_eq!(frame.plan().embedded_uploads().len(), 1);
        assert_eq!(frame.plan().embedded_uploads()[0].source(), source_range);
    }

    /// 网格的横线画在**每一行自己的上沿**，不是按常数行高等距排。
    ///
    /// 行高不是常数：一格里的内容换行之后那一行更高。按 `行号 × 常数行高`
    /// 画的话，越往下横线与格子错得越开——不 panic、不报错，只是画歪。
    #[test]
    fn table_grid_lines_follow_each_row_top() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 400.0);
        // 中间那一行的一格长到必须换行，于是它比上下两行都高。**要三行**：
        // 只有两行时，第一行的高度恰好等于到第二行的间距，「按第一行的高度
        // 等距画」与「按每行自己的上沿画」画出来一样，压不住。
        let mut document = EditorDocument::new(
            "| a | b |\n| --- | --- |\n| 这一格的内容长到必须换行才放得下 | x |\n| c | d |\n",
        );
        // 宽度窄到列必须压缩：压缩之后长的那一格放不下，只能换行。
        let config = LayoutConfig::new(10.0, 20.0);
        document
            .set_viewport_config(ViewportConfig::new(config, 20.0, 0.0))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);

        // 参照必须来自**场景走的那一条路**：场景按 shaper 排，而
        // `block_layout` 按 `MonospaceMetrics` 排，两者断行不同，行高也就
        // 不同。拿后者当判据会得到一条假红。
        let laid_out = document
            .block_layout_for_visual_state_with_shaper(0, config, &shaper)
            .expect("block layout");
        let table = laid_out.table().expect("这个块是一张表");
        let rows: Vec<(f32, f32)> = table
            .rows()
            .iter()
            .map(|row| (row.y(), row.height()))
            .collect();
        let total_width = table.bounds().width();
        assert!(
            rows.iter()
                .any(|(_, height)| *height > config.line_height()),
            "语料要造出一行比 line_height 高的行，实际是 {rows:?}"
        );

        let frame = assemble_viewport_scene_with_images(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 160.0, 400.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
            &[],
        )
        .expect("scene frame");
        // 横线是「宽度等于整张表、高度等于线宽」的那些 Border。
        let mut tops: Vec<f32> = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::Ornament(ornament)
                    if ornament.role() == OrnamentRole::Border
                        && (ornament.bounds().width() - total_width).abs() < 0.001 =>
                {
                    Some(ornament.bounds().y())
                }
                _ => None,
            })
            .collect();
        tops.sort_by(f32::total_cmp);
        tops.dedup_by(|a, b| (*a - *b).abs() < 0.001);

        for (index, (y, _)) in rows.iter().enumerate() {
            let expected_top = frame.tables()[0].bounds().y() + y
                - if index == 0 {
                    0.0
                } else {
                    table.border_width() * 0.5
                };
            assert!(
                tops.iter().any(|top| (top - expected_top).abs() < 0.001),
                "第 {y} 行的上沿没有横线，横线在 {tops:?}，行是 {rows:?}"
            );
        }
    }

    /// 查不到定义的引用**根本不是**图片，一个盒子都不占。
    ///
    /// 不变量 C6 说 parser 只产出候选引用，成立与否由装饰阶段判定。此前装饰
    /// 阶段不查表，于是 `![alt][undefined]` 也占一个 widget，而这一层查不到
    /// `ImageKey`——画面上是一个空框（S6 第七刀登记的那条行为变化）。现在它是
    /// 一段普通文字。
    #[test]
    fn an_unresolvable_reference_is_not_an_image_at_all() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("![alt][undefined]");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene_with_images(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
            &[],
        )
        .expect("scene frame");
        let boxes = frame
            .scene()
            .primitives()
            .iter()
            .filter(|primitive| {
                matches!(primitive, Primitive::Ornament(ornament)
                    if ornament.role() == OrnamentRole::Border
                        && ornament.bounds().width() > 0.0)
            })
            .count();
        assert_eq!(boxes, 0, "不成立的引用不该留一个空框");
    }

    #[test]
    fn ready_image_publication_updates_scene_intrinsic_bounds() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("![alt](image.png)");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let source = document
            .block_decorations(0)
            .expect("image decorations")
            .widgets()
            .iter()
            .copied()
            .filter_map(|widget| match widget {
                BlockWidget::Image(image) => Some(image.source()),
                BlockWidget::Checkbox(_) | BlockWidget::Embedded(_) => None,
            })
            .next()
            .expect("这个块上有一张图");
        let mut cache = yu_assets::ImageCache::new();
        let publication = cache
            .publish_decoded(
                yu_assets::ImageRequest::new(document.revision(), source, "image.png")
                    .expect("image request"),
                document.revision(),
                yu_assets::DecodedImage::new(200, 100, vec![255; 200 * 100 * 4])
                    .expect("decoded image"),
            )
            .expect("image publication");
        let intrinsic = publication.intrinsic_publication();
        let frame = assemble_viewport_scene_with_images(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
            &[publication],
        )
        .expect("scene frame");
        let image = frame
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Image(image) => Some(*image),
                Primitive::FillRect { .. }
                | Primitive::RoundedFillRect { .. }
                | Primitive::Glyph(_)
                | Primitive::EmbeddedSvg(_)
                | Primitive::Ornament(_)
                | Primitive::EditorDecoration(_) => None,
            })
            .expect("image primitive");
        assert_eq!(image.bounds().width(), 200.0);
        assert_eq!(image.bounds().height(), 100.0);
        // M4：图片圆角住在 Theme，与块背景同档（8pt）。
        assert_eq!(image.corner_radius(), Theme::light().image_corner_radius());
        assert!(frame.input().content_height() >= 100.0);

        let metadata_only = assemble_viewport_scene_with_images_and_intrinsics(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
            &[],
            &[intrinsic],
        )
        .expect("metadata-only scene frame");
        let metadata_image = metadata_only
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Image(image) => Some(*image),
                Primitive::FillRect { .. }
                | Primitive::RoundedFillRect { .. }
                | Primitive::Glyph(_)
                | Primitive::EmbeddedSvg(_)
                | Primitive::Ornament(_)
                | Primitive::EditorDecoration(_) => None,
            })
            .expect("metadata-only image primitive");
        assert_eq!(metadata_image.bounds().width(), 200.0);
        assert_eq!(metadata_image.bounds().height(), 100.0);
        assert!(metadata_only.input().content_height() >= 100.0);
    }

    #[test]
    fn thumbnail_pixels_do_not_change_intrinsic_layout_dimensions() {
        let mut document = EditorDocument::new("![alt](image.png)");
        let image = document
            .block_decorations(0)
            .expect("decorations")
            .widgets()
            .iter()
            .find_map(|widget| match widget {
                BlockWidget::Image(image) => Some(*image),
                _ => None,
            })
            .expect("image");
        let mut cache = yu_assets::ImageCache::new();
        let publication = cache
            .publish_decoded(
                yu_assets::ImageRequest::new(document.revision(), image.source(), "image.png")
                    .expect("request"),
                document.revision(),
                yu_assets::DecodedImage::new(20, 10, vec![255; 800])
                    .expect("thumbnail")
                    .with_intrinsic(yu_assets::ImageDimensions::new(800, 400).expect("intrinsic")),
            )
            .expect("publication");
        let ready = [publication.clone()];
        let metadata = [publication.intrinsic_publication()];
        let pixels =
            layout_image_resolver(&document, &ready, &[])(image).expect("ready dimensions");
        let evicted =
            layout_image_resolver(&document, &[], &metadata)(image).expect("retained dimensions");
        assert_eq!((pixels.width(), pixels.height()), (800, 400));
        assert_eq!(pixels, evicted);
    }

    /// 高亮真的画到了屏幕上——判据是**场景里的字形颜色**。
    ///
    /// 差分的两边只差一个语言名：`\u{60}\u{60}\u{60}rust` 与 `\u{60}\u{60}\u{60}`。文本、几何、
    /// 字形数量全部相同，所以「颜色变了」不可能来自别的原因。**判据不来自
    /// 被测的那条路**：这里一次都没问过 `TextRole`，只数场景图元的颜色。
    #[test]
    fn code_highlight_reaches_the_scene_as_glyph_colors() {
        let body = "fn main() {\n    let x: u32 = 1;\n}\n";
        let highlighted = scene_glyph_colors(&format!(
            "\u{60}\u{60}\u{60}rust\n{body}\u{60}\u{60}\u{60}\n"
        ));
        let plain = scene_glyph_colors(&format!("\u{60}\u{60}\u{60}\n{body}\u{60}\u{60}\u{60}\n"));

        assert_eq!(
            highlighted.len(),
            plain.len(),
            "两边的字形数量必须相同——不同就说明差的不只是颜色"
        );
        assert_eq!(distinct(&plain), 1, "没有语言名的代码块只该有一种字形颜色");
        // 数的是**正文色之外**还有几种。把正文色也算进去的话，「所有角色都
        // 用同一种颜色」这个变异就是 2 种（黑 + 那一种），照样大于 1——它活过
        // 一次，正是因为这里少减了正文色那一项。
        let extra = highlighted
            .iter()
            .copied()
            .filter(|color| *color != Rgba8::black())
            .collect::<std::collections::HashSet<_>>();
        assert!(
            extra.len() >= 2,
            "关键字、注释、字符串该是不同的颜色，实际只有 {} 种：{extra:?}",
            extra.len()
        );
        // 没被着色的那些字形仍然用这一帧的正文颜色。这半句压的是「颜色覆盖
        // 漏给了所有字形」——那样两边的颜色集合都会变，上面两条却都还过。
        assert!(
            highlighted.contains(&Rgba8::black()),
            "未着色的字形该保持正文颜色"
        );
    }

    #[test]
    fn swift_fixture_emits_colored_glyphs_without_changing_geometry() {
        let body = "// 中文注释\nlet greeting = \"Hello, 世界 👨‍👩‍👧‍👦\"\nprint(greeting)\n";
        let highlighted = scene_glyph_colors(&format!("```swift\n{body}```\n"));
        let plain = scene_glyph_colors(&format!("```\n{body}```\n"));
        assert_eq!(highlighted.len(), plain.len());
        assert_eq!(
            distinct(&plain),
            2,
            "plain code also displays control markers"
        );
        let control = Rgba8::new(255, 0, 0, 255);
        assert_eq!(plain.iter().filter(|color| **color == control).count(), 3);
        assert_eq!(
            highlighted
                .iter()
                .filter(|color| **color == control)
                .count(),
            3
        );
        assert!(
            distinct(&highlighted) >= 3,
            "Swift comment, keyword and string must reach painting"
        );
    }

    #[test]
    fn heading_border_follows_content_origin_and_reserves_scaled_height() {
        for zoom in [0.75, 1.0, 1.5] {
            for level in [1, 2] {
                let font_size = 16.0 * zoom;
                let shaper = shaper(font_size);
                let source = format!(
                    "{} A long heading that wraps across lines\n",
                    "#".repeat(level)
                );
                let mut document = EditorDocument::new(&source);
                let viewport = ViewportSpan::new(0.0, 600.0);
                document
                    .set_viewport_config(ViewportConfig::new(
                        LayoutConfig::new(200.0, font_size),
                        font_size,
                        0.0,
                    ))
                    .expect("config");
                let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
                let frame = assemble_viewport_scene(
                    &mut document,
                    viewport,
                    &shaper,
                    font_size,
                    Rect::new(0.0, 0.0, 200.0, 600.0).expect("viewport"),
                    &atlas,
                    Rgba8::black(),
                )
                .expect("scene");
                let snapshot = document.current_layout_snapshot().expect("snapshot");
                let block = &snapshot.blocks()[0];
                let expected_y = block.content_y() + block.layout().height();
                assert!(
                    block.content_y() > block.metadata().y(),
                    "first heading has top margin"
                );
                let borders: Vec<_> = frame
                    .scene()
                    .primitives()
                    .iter()
                    .filter_map(|p| match p {
                        Primitive::Ornament(ornament)
                            if ornament.color() == Rgba8::new(238, 238, 238, 255) =>
                        {
                            Some(ornament.bounds())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(borders.len(), 1);
                assert!((borders[0].y() - expected_y).abs() < 0.001);
                assert!((borders[0].height() - zoom).abs() < 0.001);
                assert!(
                    (block.metadata().y() + block.metadata().height()
                        - expected_y
                        - zoom
                        - font_size)
                        .abs()
                        < 0.001,
                    "document extent contains the border once and the final heading margin"
                );
            }
        }
    }

    #[test]
    fn ordered_ancestor_markers_inherit_their_own_quote_color() {
        for (appearance, theme) in [
            (Appearance::Light, yu_core::ThemeId::Github),
            (Appearance::Dark, yu_core::ThemeId::Night),
        ] {
            let colors = scene_glyph_colors_with_focus("3. > 7. nested\n\nend", appearance, true);
            assert!(colors.len() > 4);
            assert_eq!(&colors[..2], &[theme_color(theme.spec().text); 2]);
            assert!(
                colors[2..10]
                    .iter()
                    .all(|color| *color == theme_color(theme.quote_text_color()))
            );
        }
    }

    #[test]
    fn heading_and_quote_colors_reach_glyphs_and_links_keep_their_own_color() {
        for (appearance, heading, quote) in [
            (
                Appearance::Light,
                Rgba8::new(51, 51, 51, 255),
                Rgba8::new(119, 119, 119, 255),
            ),
            (
                Appearance::Dark,
                Rgba8::new(222, 222, 222, 255),
                Rgba8::new(157, 162, 166, 255),
            ),
        ] {
            let colors = scene_glyph_colors_with_appearance("# Heading\n", appearance);
            assert!(!colors.is_empty());
            assert!(colors.iter().all(|color| *color == heading));
            let colors = scene_glyph_colors_with_appearance(
                "> quoted [link](https://example.com)\n",
                appearance,
            );
            assert!(colors.contains(&quote));
            assert!(colors.contains(&appearance.theme().link_color()));
        }
    }

    #[test]
    fn strong_text_and_table_headers_follow_theme_without_recoloring_plain_quotes() {
        let strong = Rgba8::new(222, 222, 222, 255);
        let quote = Rgba8::new(157, 162, 166, 255);
        for source in ["**bold**\n", "| Header |\n| --- |\n| **bold** |\n"] {
            let colors = scene_glyph_colors_with_appearance(source, Appearance::Dark);
            assert!(!colors.is_empty());
            assert!(colors.iter().all(|color| *color == strong));
        }
        let quoted = scene_glyph_colors_with_appearance(
            "> plain **bold** [link](https://example.com)\n",
            Appearance::Dark,
        );
        assert!(quoted.contains(&strong));
        assert!(quoted.contains(&quote));
        assert!(quoted.contains(&Appearance::Dark.theme().link_color()));
        let light = scene_glyph_colors_with_appearance("> plain **bold**\n", Appearance::Light);
        assert!(
            light
                .iter()
                .all(|color| *color == Rgba8::new(119, 119, 119, 255))
        );
    }

    fn distinct(colors: &[Rgba8]) -> usize {
        colors
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    /// 一份文档排出来的全部字形颜色，按场景顺序。
    /// **深色下文档区真的变深，而且不是只换了背景。**
    ///
    /// 判据取的是**场景层实际发出去的那一帧**，不是配置里存了什么枚举——
    /// 存进去而没有人读，两者在任何「配置断言」下都一样。
    ///
    /// 三件事一起断，少任何一件都会让一个真实的缺陷溜过去：
    ///
    /// 1. **背景真的换了**：只改正文色的话画面是「白底浅灰字」，几乎看不见；
    /// 2. **正文色真的换了**：只改背景的话是「深底黑字」，同样看不见；
    /// 3. **代码高亮跟着换**：那份调色板以前写死成浅色，理由是「整个编辑区
    ///    就是浅色的」。那条理由现在不成立了，漏掉它的表现是深底上一片按白底
    ///    挑的深红深蓝。
    #[test]
    fn dark_appearance_repaints_the_document_area_not_just_the_background() {
        let body = "fn main() {\n    let x: u32 = 1;\n}\n";
        let source = format!("\u{60}\u{60}\u{60}rust\n{body}\u{60}\u{60}\u{60}\n");

        let light = scene_appearance_probe(&source, Appearance::Light);
        let dark = scene_appearance_probe(&source, Appearance::Dark);

        assert_ne!(light.background, dark.background, "背景必须跟着外观换");
        assert_ne!(light.text, dark.text, "正文色必须跟着外观换");
        // 深色的背景要真的比浅色暗，而不只是「不一样」。
        assert!(
            luminance(dark.background) < luminance(light.background),
            "深色的背景 {:?} 不比浅色的 {:?} 暗",
            dark.background,
            light.background
        );
        assert!(
            luminance(dark.text) > luminance(dark.background),
            "深色下正文比背景还暗，读不了"
        );
        assert_ne!(
            light.code_colors, dark.code_colors,
            "代码高亮那份调色板必须跟着外观换——它以前写死成浅色"
        );
        assert!(
            dark.code_colors.len() > 1,
            "深色下代码块要么没着色要么只剩一种颜色"
        );
    }

    struct AppearanceProbe {
        background: Rgba8,
        text: Rgba8,
        code_colors: std::collections::BTreeSet<[u8; 4]>,
    }

    /// 一次装配之后从**场景**里读回背景、正文色与代码块里的着色。
    fn scene_appearance_probe(source: &str, appearance: Appearance) -> AppearanceProbe {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 200.0);
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(400.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 400.0, 200.0).expect("scene viewport"),
            appearance.text(),
        )
        .with_background(appearance.background())
        .with_appearance(appearance);
        let frame = assemble_viewport_render_frame(
            &mut document,
            config,
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect("frame");

        // 背景是这一帧铺的第一块矩形——`assemble` 一进门就 `fill_rect`。
        let background = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::FillRect { color, .. } => Some(*color),
                _ => None,
            })
            .expect("这一帧必须自己画背景（不变量 I5）");
        let glyph_colors: Vec<Rgba8> = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::Glyph(glyph) => Some(glyph.color()),
                _ => None,
            })
            .collect();
        let text = appearance.text();
        let code_colors = glyph_colors
            .iter()
            .filter(|color| **color != text)
            .map(|color| [color.red(), color.green(), color.blue(), color.alpha()])
            .collect();
        AppearanceProbe {
            background,
            text,
            code_colors,
        }
    }

    fn luminance(color: Rgba8) -> f32 {
        0.2126 * f32::from(color.red())
            + 0.7152 * f32::from(color.green())
            + 0.0722 * f32::from(color.blue())
    }

    fn scene_glyph_colors(source: &str) -> Vec<Rgba8> {
        scene_glyph_colors_with_appearance(source, Appearance::Light)
    }

    fn scene_glyph_colors_with_appearance(source: &str, appearance: Appearance) -> Vec<Rgba8> {
        scene_glyph_colors_with_focus(source, appearance, false)
    }

    fn scene_glyph_colors_with_focus(
        source: &str,
        appearance: Appearance,
        inactive: bool,
    ) -> Vec<Rgba8> {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 200.0);
        let mut document = EditorDocument::new(source);
        if inactive {
            let snapshot = document.snapshot();
            let end = ByteOffset::new(source.len() as u64);
            document
                .set_selection(
                    EditorSelection::range(&snapshot, end, end, CaretAffinity::Downstream)
                        .expect("caret"),
                )
                .expect("selection");
        }
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(400.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 400.0, 200.0).expect("scene viewport"),
                if inactive {
                    theme_color(appearance.theme_id().spec().text)
                } else {
                    Rgba8::black()
                },
            )
            .with_appearance(appearance),
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect("frame");
        frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::Glyph(glyph) => Some(glyph.color()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn fenced_code_viewport_emits_fill_before_glyphs() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("```rust\nlet x = 1;\n```\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
                Rgba8::black(),
            ),
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect("code block frame");

        let primitives = frame.scene().scene().primitives();
        // 跳过整帧背景，再检查代码块自己的底色先于字形。
        let Some((background, primitives)) = primitives.split_first() else {
            panic!("code block scene should not be empty");
        };
        assert!(matches!(background, Primitive::FillRect { .. }));
        let Some((first, rest)) = primitives.split_first() else {
            panic!("code block scene should carry its own fill");
        };
        // M4 起块背景是**列宽圆角矩形**：宽 = 内容列宽（断行宽度 + 两侧水平
        // 内边距），高 = 内容高 + 上下内边距，块从 y=0 起画。
        match first {
            Primitive::RoundedFillRect {
                bounds,
                radius,
                color,
                shadow,
            } => {
                assert!(shadow.is_none(), "块背景不带阴影");
                assert_eq!(*color, Rgba8::new(231, 234, 237, 255));
                assert_eq!(bounds.x(), 0.0);
                assert_eq!(bounds.y(), 0.0);
                assert_eq!(bounds.width(), 240.0);
                assert!(bounds.height() > 0.0);
                assert_eq!(*radius, Theme::light().block_corner_radius());
            }
            Primitive::Glyph(_)
            | Primitive::Image(_)
            | Primitive::FillRect { .. }
            | Primitive::EmbeddedSvg(_)
            | Primitive::Ornament(_)
            | Primitive::EditorDecoration(_) => {
                panic!("code block background must precede glyphs")
            }
        }
        let Primitive::RoundedFillRect { bounds: outer, .. } = first else {
            unreachable!()
        };
        let Some(Primitive::RoundedFillRect {
            bounds: inner,
            color,
            radius,
            ..
        }) = rest.first()
        else {
            panic!("border must be followed by inset fill");
        };
        assert_eq!(*color, Rgba8::new(248, 248, 248, 255));
        assert_eq!(inner.x() - outer.x(), 1.25);
        assert_eq!(inner.y() - outer.y(), 1.25);
        assert_eq!(outer.width() - inner.width(), 2.5);
        assert!((outer.height() - inner.height() - 2.5).abs() < 0.001);
        assert_eq!(*radius, 1.75);
        // 内容原点折进了字形位置：代码块第一行的基线比块顶低一个上内边距。
        let first_glyph = rest
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::Glyph(glyph) => Some(*glyph),
                _ => None,
            })
            .expect("code block scene carries glyphs");
        assert!(
            first_glyph.origin().y()
                >= content_origin_y(BlockKind::IndentedCode, document.viewport_config().layout()),
            "代码块字形必须下移内容原点，实际 y = {}",
            first_glyph.origin().y()
        );
        assert!(matches!(
            frame.plan().commands().first(),
            Some(yu_render::RenderCommand::FillRect { .. })
        ));
        assert!(
            frame
                .plan()
                .commands()
                .iter()
                .any(|command| matches!(command, yu_render::RenderCommand::Glyph { .. }))
        );
    }

    #[test]
    fn cell_selection_paints_complete_empty_cells_without_insertion_carets() {
        let source = "| A | B |\n| --- | --- |\n|  | 🪶 |\n";
        let mut document = EditorDocument::new(source);
        document
            .execute(EditorCommand::SelectTableCells {
                anchor: ByteOffset::new(2),
                focus: ByteOffset::new(source.find('🪶').expect("cell") as u64),
            })
            .expect("select cells");
        let font_size = 16.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 500.0);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(400.0, font_size),
                20.0,
                0.0,
            ))
            .expect("config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 400.0, 500.0).expect("viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let mut plans = RenderPlanBuilder::new();
        let rendered =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("frame");
        let frame = rendered.scene();
        let selected: Vec<_> = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|p| match p {
                Primitive::EditorDecoration(d)
                    if d.role() == EditorDecorationPrimitiveRole::Selection =>
                {
                    Some(*d)
                }
                _ => None,
            })
            .collect();
        assert_eq!(selected.len(), 4);
        let primitives = frame.scene().primitives();
        let last_selection = primitives.iter().rposition(|p| matches!(p, Primitive::EditorDecoration(d) if d.role() == EditorDecorationPrimitiveRole::Selection)).expect("selection");
        let first_glyph = primitives
            .iter()
            .position(|p| matches!(p, Primitive::Glyph(_)))
            .expect("glyphs");
        assert!(
            last_selection < first_glyph,
            "cell selection must not tint glyph foregrounds"
        );
        assert!(
            primitives
                .iter()
                .enumerate()
                .filter_map(|(i, p)| match p {
                    Primitive::Ornament(o) if o.role() == OrnamentRole::Border => Some(i),
                    _ => None,
                })
                .all(|i| i > last_selection),
            "grid borders must remain above the highlight"
        );
        assert_eq!(selected.iter().filter(|d| d.source().is_empty()).count(), 1);
        assert!(
            selected
                .iter()
                .all(|d| d.bounds().width() > 100.0 && d.bounds().height() > font_size)
        );
        assert!(frame.scene().primitives().iter().all(|p| !matches!(p, Primitive::EditorDecoration(d) if d.role() == EditorDecorationPrimitiveRole::Caret)));
        assert!((selected[0].bounds().y() - frame.tables()[0].bounds().y()).abs() < 0.001);
    }

    #[test]
    fn writing_highlight_uses_theme_and_precedes_glyphs_in_paragraphs_and_tables() {
        for appearance in [
            Appearance::Light,
            Appearance::Dark,
            Appearance::YuLight,
            Appearance::YuDark,
        ] {
            for source in [
                "outside ==中文 **bold** text== after\n",
                "| ==head== | B |\n| --- | --- |\n| ==cell== | plain |\n",
            ] {
                let font_size = 16.0;
                let shaper = shaper(font_size);
                let viewport = ViewportSpan::new(0.0, 500.0);
                let mut document = EditorDocument::new(source);
                document
                    .set_viewport_config(ViewportConfig::new(
                        LayoutConfig::new(220.0, font_size),
                        20.0,
                        0.0,
                    ))
                    .expect("valid highlight fixture");
                let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
                let config = ViewportRenderConfig::new(
                    viewport,
                    font_size,
                    Rect::new(0.0, 0.0, 220.0, 500.0).expect("valid highlight fixture"),
                    appearance.text(),
                )
                .with_background(appearance.background())
                .with_appearance(appearance);
                let frame = assemble_viewport_render_frame(
                    &mut document,
                    config,
                    &shaper,
                    &atlas,
                    &mut RenderPlanBuilder::new(),
                )
                .expect("valid highlight fixture");
                let primitives = frame.scene().scene().primitives();
                let expected = theme_color(appearance.theme_id().spec().highlight_background);
                let fills: Vec<_> = primitives
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| match p {
                        Primitive::FillRect { bounds, color } if *color == expected => {
                            Some((i, bounds))
                        }
                        _ => None,
                    })
                    .collect();
                assert!(!fills.is_empty(), "{source} {appearance:?}");
                let first_glyph = primitives
                    .iter()
                    .position(|p| matches!(p, Primitive::Glyph(_)))
                    .expect("valid highlight fixture");
                assert!(
                    fills
                        .iter()
                        .all(|(i, b)| *i < first_glyph && b.width() > 0.0 && b.height() > 0.0)
                );
                let last_cell_fill = primitives.iter().rposition(|p| {
                    matches!(p,
                    Primitive::Ornament(o) if o.role() == OrnamentRole::Background)
                });
                if let Some(last) = last_cell_fill {
                    assert!(fills.iter().all(|(i, _)| *i > last));
                }
                assert_eq!(document.snapshot().as_str(), source);
            }
        }
    }

    #[test]
    fn table_backgrounds_never_cover_inline_code_chips() {
        let font_size = 16.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 500.0);
        let mut document = EditorDocument::new(
            "| `head` | B |\n| --- | --- |\n| `first` | one |\n| `striped` | two |\n",
        );
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(400.0, font_size),
                20.0,
                0.0,
            ))
            .expect("config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 400.0, 500.0).expect("viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("frame");
        assert!(
            (frame.tables()[0].bounds().y() - yu_core::ThemeSpec::TABLE_MARGIN_EM * font_size)
                .abs()
                < 0.001
        );
        let primitives = frame.scene().primitives();
        let backgrounds = primitives
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                Primitive::Ornament(o) if o.role() == OrnamentRole::Background => {
                    Some((i, o.bounds()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(backgrounds.len(), 4, "two header and two striped cells");
        let chips = primitives
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                Primitive::RoundedFillRect { bounds, color, .. }
                    if *color == Theme::light().inline_code_background() =>
                {
                    Some((i, *bounds))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(chips.len(), 3);
        for (chip_index, chip) in chips {
            for (background_index, background) in &backgrounds {
                if chip.x() < background.x() + background.width()
                    && background.x() < chip.x() + chip.width()
                    && chip.y() < background.y() + background.height()
                    && background.y() < chip.y() + chip.height()
                {
                    assert!(
                        *background_index < chip_index,
                        "cell background paints over inline code"
                    );
                }
            }
        }
    }

    /// 行内代码背景消费排版片段及主题边框，不重新扩张字形几何。
    /// 独立代码片段各自绘制，代码块不产生行内背景。
    #[test]
    fn inline_code_spans_become_rounded_chips_under_glyphs() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("para `one` mid `two` tail\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("chip frame");

        let theme = Theme::light();
        let chips = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::RoundedFillRect {
                    bounds,
                    radius,
                    color,
                    ..
                } if *color == theme.inline_code_background() => Some((*bounds, *radius)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(chips.len(), 2, "两段行内代码 = 两块 chip：{chips:?}");
        for (bounds, radius) in chips {
            assert_eq!(radius, 2.5);
            // 三个代码字形加上按缩放后的主题内边距，边框单独绘制。
            assert!((bounds.width() - (3.0 * 7.0 * 0.9 + 2.0 * 2.0 * (20.0 / 16.0))).abs() < 0.001);
            // 背景使用文字高度，不占满段落行盒。
            assert!(bounds.height() >= font_size * 0.9 && bounds.height() < 32.0);
        }
        // chip 衬在字形底下：第一个 chip 的位置在第一个 glyph 之前。
        let first_chip = frame
            .scene()
            .primitives()
            .iter()
            .position(|primitive| {
                matches!(
                    primitive,
                    Primitive::RoundedFillRect { color, .. }
                        if *color == theme.inline_code_background()
                )
            })
            .expect("chip primitive");
        let first_glyph = frame
            .scene()
            .primitives()
            .iter()
            .position(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .expect("glyph primitive");
        assert!(first_chip < first_glyph);

        // 代码块里没有 chip：每个簇都是 `Code`，chip 只服务行内代码。
        let mut code_document = EditorDocument::new("```\nbody\n```\n");
        code_document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut code_document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut code_document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("code frame");
        let fills = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::RoundedFillRect { bounds, .. } => Some(bounds),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            fills.len(),
            2,
            "code border and inset background, no inline chips"
        );
        assert_eq!(fills[0].width(), 240.0);
        assert_eq!(fills[1].width(), 237.5);
        assert!(!frame.scene().primitives().iter().any(|primitive| matches!(
            primitive, Primitive::RoundedFillRect { color, .. }
                if *color == Theme::light().inline_code_background()
        )));
    }

    /// 链接文字：`TextRole::Link` 着 Theme 的链接色，run 下方压一条 1pt、
    /// 80% alpha 的下划线，都在字形底下。未解析的引用式链接不是链接，两样都没有。
    #[test]
    fn link_text_is_colored_and_underlined_below_the_glyphs() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("see [text](url) here\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("link frame");

        let theme = Theme::light();
        // 链接字形着链接色。
        assert!(
            frame.scene().primitives().iter().any(|primitive| matches!(
                primitive,
                Primitive::Glyph(glyph) if glyph.color() == theme.link_color()
            )),
            "链接文字该着链接色 {:?}",
            theme.link_color()
        );
        // 下划线：1pt 高、链接色 80% alpha、宽 = 4 个 grapheme × 7pt。
        let underlines = frame
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::FillRect { bounds, color } => Some((*bounds, *color)),
                _ => None,
            })
            .filter(|(_, color)| *color == link_underline_color(theme.link_color()))
            .collect::<Vec<_>>();
        assert_eq!(underlines.len(), 1, "一段链接 = 一条下划线：{underlines:?}");
        let (bounds, color) = underlines[0];
        assert_eq!(
            color.alpha(),
            (theme.link_color().alpha() as u16 * 4 / 5) as u8
        );
        assert_eq!(bounds.height(), LINK_UNDERLINE_THICKNESS);
        assert_eq!(bounds.width(), 4.0 * 7.0);
        // 下划线在字形底下：它的位置在第一个链接 glyph 之前。
        let underline_index = frame
            .scene()
            .primitives()
            .iter()
            .position(|primitive| {
                matches!(
                    primitive,
                    Primitive::FillRect { color, .. }
                        if *color == link_underline_color(theme.link_color())
                )
            })
            .expect("underline primitive");
        let first_link_glyph = frame
            .scene()
            .primitives()
            .iter()
            .position(|primitive| {
                matches!(
                    primitive,
                    Primitive::Glyph(glyph) if glyph.color() == theme.link_color()
                )
            })
            .expect("link glyph");
        assert!(underline_index < first_link_glyph);
    }

    #[test]
    fn table_link_underlines_follow_each_cell_text_baseline() {
        for width in [160.0, 320.0] {
            let font_size = 14.0;
            let shaper = shaper(font_size);
            let viewport = ViewportSpan::new(0.0, 1000.0);
            let source = "> | [Header](url) | B |\n> | --- | --- |\n> | [long linked text wraps across several lines](url) | [first](url)<br>[second](url) |\n";
            let mut document = EditorDocument::new(source);
            document
                .set_viewport_config(ViewportConfig::new(
                    LayoutConfig::new(width, 20.0),
                    20.0,
                    0.0,
                ))
                .expect("config");
            let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
            let frame = assemble_viewport_scene(
                &mut document,
                viewport,
                &shaper,
                font_size,
                Rect::new(0.0, 0.0, width, 1000.0).expect("viewport"),
                &atlas,
                Rgba8::black(),
            )
            .expect("frame");
            let link = Theme::light().link_color();
            let lines: Vec<_> = frame
                .scene()
                .primitives()
                .iter()
                .filter_map(|p| match p {
                    Primitive::FillRect { bounds, color }
                        if *color == link_underline_color(link) =>
                    {
                        Some(*bounds)
                    }
                    _ => None,
                })
                .collect();
            let glyphs: Vec<_> = frame
                .scene()
                .primitives()
                .iter()
                .filter_map(|p| match p {
                    Primitive::Glyph(g) if g.color() == link => Some(*g),
                    _ => None,
                })
                .collect();
            assert!(
                lines.len() >= 4,
                "wrapped cells require separate underlines: {lines:?}"
            );
            assert!(!glyphs.is_empty());
            for glyph in &glyphs {
                assert!(
                    lines
                        .iter()
                        .any(|line| (line.y() - glyph.origin().y() - 1.0).abs() < 0.01
                            && glyph.origin().x() >= line.x() - 0.01
                            && glyph.origin().x() <= line.x() + line.width() + 0.01),
                    "link glyph missing baseline underline: {glyph:?}, {lines:?}"
                );
            }
            for line in &lines {
                assert!(
                    glyphs
                        .iter()
                        .any(|g| (line.y() - g.origin().y() - 1.0).abs() < 0.01),
                    "underline has no matching text baseline"
                );
            }
        }
    }

    /// 引用块背景：列宽圆角矩形，**高就是内容高**——折进块高贡献的段间距不属于
    /// 背景。这一点正是老 `with_fill`（铺满视口、高含间距）做不到、换
    /// `RoundedFillRect` 的原因。
    #[test]
    fn quote_background_covers_the_column_at_content_height() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 200.0);
        let mut document = EditorDocument::new("> quoted\n\npara\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 200.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("quote frame");

        let theme = Theme::light();
        let background = frame
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::RoundedFillRect {
                    bounds,
                    radius,
                    color,
                    shadow: None,
                } if *color == theme.quote_block_background() => Some((*bounds, *radius)),
                _ => None,
            })
            .expect("引用块背景");
        let (bounds, radius) = background;
        assert_eq!(radius, theme.block_corner_radius());
        assert_eq!(bounds.x(), 0.0);
        assert_eq!(bounds.y(), 0.0);
        assert_eq!(bounds.width(), 240.0, "背景铺满内容列");
        // 内容一个文字行盒 32pt（20 × 1.6），块尾换行符结束段落；
        // 引用块高里还折着到段落的缝（0.6 行），那一段不属于背景。
        assert_eq!(bounds.height(), 32.0, "引用背景没有垂直内边距");
        let quote_block = frame.input().blocks()[0];
        assert!(
            quote_block.height() > bounds.height(),
            "折进块高的段间距不该画进背景"
        );
    }

    /// 代码块里的 caret 吃内容原点：块局部坐标（caret 点）折进文档坐标时补
    /// `content_origin_y`——与 `EditorDocument::caret_scroll_request` 的换算
    /// 是同一个数，两边对不上时滚动目标与画出来的光标就差 5pt。
    #[test]
    fn caret_in_a_code_block_sits_below_the_top_padding() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new("```\nbody\n```\n");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        // 光标落在代码第一行的行首（源码偏移 4）。
        document
            .set_selection(
                EditorSelection::cursor(
                    &document.snapshot(),
                    ByteOffset::new(4),
                    CaretAffinity::Downstream,
                )
                .expect("caret selection"),
            )
            .expect("set selection");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        ));
        let frame = assemble_viewport_render_frame(
            &mut document,
            config,
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect("code caret frame");
        let caret = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .find_map(|primitive| match primitive {
                Primitive::EditorDecoration(decoration)
                    if decoration.role() == EditorDecorationPrimitiveRole::Caret =>
                {
                    Some(*decoration)
                }
                _ => None,
            })
            .expect("caret decoration");
        // 块 y（0）+ fenced toolbar + 代码上内边距 + 行内偏移（0）。
        assert_eq!(
            caret.bounds().y(),
            content_origin_y(
                BlockKind::FencedCodeBlock {
                    marker: '`',
                    closed: true,
                },
                document.viewport_config().layout()
            )
        );
    }

    #[test]
    fn table_viewport_emits_decorations_before_source_backed_cell_glyphs() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let source = "| A | B |\n| --- | :---: |\n| 1 | 2 |\n";
        let viewport = ViewportSpan::new(0.0, 160.0);
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let body_offset = ByteOffset::new(source.rfind('2').expect("body cell") as u64);
        let selection = EditorSelection::range(
            &document.snapshot(),
            body_offset,
            ByteOffset::new(body_offset.get() + 1),
            CaretAffinity::Downstream,
        )
        .expect("selection");
        document.set_selection(selection).expect("set selection");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("table scene frame");

        let primitives = frame.scene().primitives();
        assert!(matches!(primitives[0], Primitive::FillRect { .. }));
        // 背景之后、首个字形之前只应有表格装饰。
        let primitives = &primitives[1..];
        let first_glyph = primitives
            .iter()
            .position(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .expect("cell glyph");
        assert!(
            primitives[..first_glyph]
                .iter()
                .all(|primitive| matches!(primitive, Primitive::Ornament(_)))
        );
        assert!(primitives[..first_glyph].iter().any(|primitive| {
            matches!(
                primitive,
                Primitive::Ornament(table) if table.role() == OrnamentRole::Background
            )
        }));
        assert!(primitives[..first_glyph].iter().any(|primitive| {
            matches!(
                primitive,
                Primitive::Ornament(table)
                    if table.role() == OrnamentRole::Fill
                        && table.source().contains(body_offset)
            )
        }));
        assert!(
            primitives[first_glyph..]
                .iter()
                .any(|primitive| matches!(primitive, Primitive::Glyph(_)))
        );
    }

    #[test]
    fn table_resize_override_reaches_scene_and_render_plan_without_mutating_document() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 160.0);
        let source = "| A | B |\n| --- | :---: |\n| 1 | 2 |\n";
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let layout_config = document.viewport_config().layout();
        let canonical = document
            .block_layout_with_shaper(0, layout_config, &shaper)
            .expect("canonical table layout")
            .clone();
        let table = canonical.table().expect("table metadata");
        let divider = table.bounds().x() + table.column_widths()[0];
        let hover_geometry = ViewportTableGeometry::from_layout(0, 137.0, table)
            .expect("document-space hover geometry");
        for tolerance in [0.0, 6.4] {
            for x in [
                divider - tolerance - 0.01,
                divider - tolerance,
                divider,
                divider + tolerance,
                divider + tolerance + 0.01,
                -100.0,
                340.0,
            ] {
                for y in [
                    -0.01,
                    0.0,
                    table.bounds().height() * 0.5,
                    table.bounds().height(),
                    table.bounds().height() + 0.01,
                ] {
                    let canonical_hit = table
                        .resize_hit_test(LayoutPoint::new(x, y), tolerance)
                        .expect("valid point")
                        .is_some_and(|hit| {
                            matches!(hit.target(), yu_editor::TableResizeTarget::Column { .. })
                        });
                    assert_eq!(
                        hover_geometry.column_resize_hover(x, y + 137.0, tolerance),
                        canonical_hit,
                        "x={x} y={y} tolerance={tolerance}"
                    );
                }
            }
        }
        assert!(!hover_geometry.column_resize_hover(f32::NAN, 137.0, 6.4));
        assert!(!hover_geometry.column_resize_hover(divider, 137.0, -1.0));
        let hit = table
            .resize_hit_test(LayoutPoint::new(divider, 0.5), 0.0)
            .expect("divider hit-test")
            .expect("column divider");
        let mut gesture = TableResizeGesture::begin(canonical.revision(), 0, hit, divider)
            .expect("resize gesture");
        gesture
            .update(canonical.revision(), divider + 1.0)
            .expect("resize update");
        let commit = gesture.finish(canonical.revision()).expect("resize commit");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
                Rgba8::black(),
            )
            .with_table_resize(commit),
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect("transient table render frame");

        let expected_divider = divider + 1.0;
        let geometry = frame.scene().tables();
        assert_eq!(geometry.len(), 1);
        let geometry = &geometry[0];
        assert_eq!(geometry.block_index(), 0);
        assert_eq!(geometry.source(), table.source_range());
        assert_eq!(geometry.column_widths().len(), 2);
        assert!(
            (geometry.bounds().x() + geometry.column_widths()[0] - expected_divider).abs() < 0.001
        );
        assert!((geometry.bounds().height() - table.bounds().height()).abs() < 0.001);
        assert!((8.0..=16.0).contains(&geometry.adjust_step()));
        assert!(frame.scene().scene().primitives().iter().any(|primitive| {
            matches!(
                primitive,
                Primitive::Ornament(table)
                    if table.role() == OrnamentRole::Border
                        && (table.bounds().x() + table.bounds().width() * 0.5 - expected_divider).abs() < 0.001
            )
        }));
        assert!(frame.plan().commands().iter().any(|command| {
            matches!(
                command,
                yu_render::RenderCommand::FillRect { bounds, .. }
                    if (bounds.x() + bounds.width() * 0.5 - expected_divider).abs() < 0.001
            )
        }));
        assert_eq!(document.snapshot().as_str(), source);
        let canonical_after = document
            .block_layout_with_shaper(0, layout_config, &shaper)
            .expect("canonical layout after frame");
        assert!(
            (canonical_after.table().expect("table").column_widths()[0] - table.column_widths()[0])
                .abs()
                < 0.001
        );
        assert_eq!(document.layout_cache_stats().entries(), 1);

        document
            .apply_transaction(&yu_text::Transaction::new(
                canonical.revision(),
                [yu_text::Edit::new(
                    yu_core::TextRange::empty(ByteOffset::ZERO),
                    "前",
                )],
            ))
            .expect("source edit");
        let stale_error = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 160.0).expect("scene viewport"),
                Rgba8::black(),
            )
            .with_table_resize(commit),
            &shaper,
            &atlas,
            &mut RenderPlanBuilder::new(),
        )
        .expect_err("stale table override");
        let ViewportSceneError::Document(EditorDocumentError::Layout(
            yu_editor::LayoutError::Upstream(message),
        )) = stale_error
        else {
            panic!("expected a stale table override error, got {stale_error:?}");
        };
        assert_eq!(
            message,
            "table resize and viewport document revisions differ"
        );
    }

    #[test]
    fn missing_atlas_is_rejected_before_frame_publication() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 80.0);
        let mut document = EditorDocument::new("paragraph");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let empty_atlas = GlyphAtlas::new(GlyphAtlasConfig::new(64, 64, 1).expect("atlas config"));
        let error = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 80.0).expect("scene viewport"),
            &empty_atlas,
            Rgba8::black(),
        )
        .expect_err("missing glyph must fail");
        assert!(matches!(
            error,
            ViewportSceneError::Scene(SceneError::MissingGlyphAtlas(_))
        ));
    }

    #[test]
    fn frame_cache_rejects_stale_publish_and_replaces_after_edit() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 80.0);
        let mut document = EditorDocument::new("paragraph");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut plans = RenderPlanBuilder::new();
        let old_frame = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 80.0).expect("scene viewport"),
                Rgba8::black(),
            ),
            &shaper,
            &atlas,
            &mut plans,
        )
        .expect("old frame");
        let old_revision = document.revision();
        let mut cache = ViewportFrameCache::new();
        cache
            .publish_if_current(old_revision, old_frame.clone())
            .expect("initial publish");
        assert_eq!(cache.current_revision(), Some(old_revision));
        assert!(cache.get(old_revision).is_some());

        document
            .execute(EditorCommand::insert_text("!"))
            .expect("edit");
        let new_revision = document.revision();
        assert_ne!(new_revision, old_revision);
        assert_eq!(
            cache.publish_if_current(new_revision, old_frame.clone()),
            Err(ViewportFrameError::Stale {
                expected: new_revision,
                actual: old_revision,
            })
        );
        assert_eq!(cache.current_revision(), Some(old_revision));
        assert!(cache.invalidate_stale(new_revision));
        assert!(cache.get(old_revision).is_none());
        assert!(!cache.invalidate_stale(new_revision));

        let new_atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let new_frame = assemble_viewport_render_frame(
            &mut document,
            ViewportRenderConfig::new(
                viewport,
                font_size,
                Rect::new(0.0, 0.0, 240.0, 80.0).expect("scene viewport"),
                Rgba8::black(),
            ),
            &shaper,
            &new_atlas,
            &mut plans,
        )
        .expect("new frame");
        cache
            .publish_if_current(new_revision, new_frame)
            .expect("new publish");
        assert_eq!(cache.current_revision(), Some(new_revision));
        assert_eq!(
            cache.get(new_revision).expect("new frame").revision(),
            new_revision
        );
        assert_eq!(
            cache.publish_if_current(old_revision, old_frame),
            Err(ViewportFrameError::Stale {
                expected: new_revision,
                actual: old_revision,
            })
        );
    }

    #[test]
    fn frame_publisher_returns_owned_revision_bound_publications() {
        use std::sync::Arc;

        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 80.0);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 80.0).expect("scene viewport"),
            Rgba8::black(),
        );
        let mut document = EditorDocument::new("paragraph");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut plans = RenderPlanBuilder::new();
        let mut publisher = ViewportFramePublisher::new();

        let first = publisher
            .publish(&mut document, config, &shaper, &atlas, &mut plans)
            .expect("first publication");
        let first_revision = document.revision();
        assert_eq!(first.revision(), first_revision);
        assert_eq!(first.frame().revision(), first_revision);
        assert_eq!(first.serial(), 1);
        assert_eq!(publisher.current_revision(), Some(first_revision));
        assert_eq!(publisher.last_publication(), Some(&first));
        assert_eq!(publisher.current_frame(first_revision), Some(first.frame()));
        let cached_handle = publisher
            .current_frame_handle(first_revision)
            .expect("cached frame handle");
        assert!(Arc::ptr_eq(&cached_handle, &first.frame_handle()));

        document
            .execute(EditorCommand::insert_text("!"))
            .expect("edit");
        let second_revision = document.revision();
        assert!(publisher.invalidate_stale(second_revision));
        assert_eq!(publisher.current_revision(), None);
        assert_eq!(publisher.last_publication(), None);
        assert_eq!(first.frame().revision(), first_revision);

        let new_atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let second = publisher
            .publish(&mut document, config, &shaper, &new_atlas, &mut plans)
            .expect("second publication");
        assert_eq!(second.revision(), second_revision);
        assert_eq!(second.serial(), 2);
        assert_eq!(publisher.last_publication(), Some(&second));
    }

    #[test]
    fn frame_publisher_failure_does_not_commit_builder_or_cache() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 80.0);
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 80.0).expect("scene viewport"),
            Rgba8::black(),
        );
        let mut document = EditorDocument::new("paragraph");
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut initial_plans = RenderPlanBuilder::new();
        let mut publisher = ViewportFramePublisher::new();
        let first = publisher
            .publish(&mut document, config, &shaper, &atlas, &mut initial_plans)
            .expect("initial publication");
        let first_revision = first.revision();

        document
            .execute(EditorCommand::insert_text("!"))
            .expect("edit");
        let new_atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut retry_plans = RenderPlanBuilder::new();
        publisher.next_serial = u64::MAX;

        let error = publisher
            .publish(&mut document, config, &shaper, &new_atlas, &mut retry_plans)
            .expect_err("serial overflow must reject publication");
        assert_eq!(error, ViewportPublishError::SerialOverflow);
        assert_eq!(retry_plans.uploaded_page_count(), 0);
        assert_eq!(publisher.current_revision(), Some(first_revision));
        assert_eq!(publisher.last_publication(), Some(&first));
        assert_eq!(publisher.next_serial, u64::MAX);

        publisher.next_serial = first.serial();
        let retry = publisher
            .publish(&mut document, config, &shaper, &new_atlas, &mut retry_plans)
            .expect("retry after overflow");
        assert_eq!(retry.serial(), 2);
        assert_eq!(retry.revision(), document.revision());
        assert!(retry_plans.uploaded_page_count() > 0);
    }

    /// 守护不变量 I5：Rust 渲染器是唯一渲染路径，不存在第二条兜底路径。
    ///
    /// parser 能产出的每一种 block kind 都必须能被投影、布局并产出 glyph。
    /// 一旦某个 kind 画不出来，删掉 TextKit fallback 后它就会变成空白区域，
    /// 因此这条断言是「允许删除 fallback」的前提证明，不能降级为警告。
    #[test]
    fn every_parser_block_kind_produces_renderable_glyphs() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        // 盒模型折进块高（段间距/内边距）之后 9 块总高超 900pt；视口取 2400
        // 只为让全部 block kind 同屏，好让这条「每个 kind 都画得出」的断言
        // 真正覆盖它声称的范围。
        let viewport = ViewportSpan::new(0.0, 2400.0);
        let source = concat!(
            "# heading\n",
            "\n",
            "paragraph with **bold**\n",
            "\n",
            "> quoted line\n",
            "\n",
            "- list item\n",
            "- [ ] task item\n",
            "\n",
            "```rust\n",
            "code line\n",
            "```\n",
            "\n",
            "| a | b |\n",
            "| --- | --- |\n",
            "| 1 | 2 |\n",
            "\n",
            "[ref]: /url\n",
        );
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let frame = assemble_viewport_scene(
            &mut document,
            viewport,
            &shaper,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 2400.0).expect("scene viewport"),
            &atlas,
            Rgba8::black(),
        )
        .expect("scene frame");

        // 全部 8 种 parser block kind 都必须出现在这一个 viewport 里，
        // 否则这条测试就没有真正覆盖到它声称覆盖的范围。
        let kinds: std::collections::BTreeSet<u8> = frame
            .input()
            .blocks()
            .iter()
            .map(|block| block.kind())
            .collect();
        let expected: std::collections::BTreeSet<u8> = (0..=7).collect();
        assert_eq!(
            kinds, expected,
            "fixture 未覆盖全部 block kind，实际 {kinds:?}"
        );

        // 每个非空行 block 都必须产出 glyph。
        let config = document.viewport_config().layout();
        for block in frame.input().blocks() {
            if block.kind() == 0 {
                continue; // BlankLine 没有可见字形
            }
            let layout = document
                .block_layout_for_visual_state_with_shaper(block.index(), config, &shaper)
                .expect("block layout");
            assert!(
                !layout.glyphs().is_empty(),
                "block kind {} (source {:?}) 没有产出任何 glyph，\
                 删除 TextKit fallback 后它会变成空白",
                block.kind(),
                block.source()
            );
        }

        // 这些 glyph 必须真的进入 scene，而不是只存在于 layout 里。
        let glyph_count = frame
            .scene()
            .primitives()
            .iter()
            .filter(|primitive| matches!(primitive, Primitive::Glyph(_)))
            .count();
        assert!(glyph_count > 0, "scene 中没有任何 glyph primitive");
    }

    /// 搜索高亮真的进了场景，「当前命中」与其余分得开，跨块的命中两边都画。
    ///
    /// 判据来自**场景**，不来自 `SearchState`：后者是被测的那条路的上游，
    /// 拿它当参照只能证明「我把它读出来了」。
    /// **N 个光标与 N 块选区底色真的进了场景。**
    ///
    /// 判据来自**场景里的图元**，不是 `document.selections()`——后者是被测的
    /// 那条路。只画 primary 的表现是「屏幕上只有一个光标」，多光标看上去完全
    /// 没生效，而所有编辑器层的断言仍然全绿。
    #[test]
    fn every_selection_and_caret_reaches_the_scene() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 400.0);
        let source = "alpha beta gamma\n\nsecond line here\n";
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");

        let style = EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        );
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 400.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(style);

        let roles = |document: &mut EditorDocument| -> Vec<EditorDecorationPrimitiveRole> {
            let atlas = atlas_for_document(document, viewport, &shaper, font_size);
            let mut plans = RenderPlanBuilder::new();
            let frame =
                assemble_viewport_render_frame(document, config, &shaper, &atlas, &mut plans)
                    .expect("frame");
            frame
                .scene()
                .scene()
                .primitives()
                .iter()
                .filter_map(|primitive| match primitive {
                    Primitive::EditorDecoration(decoration) => Some(decoration.role()),
                    _ => None,
                })
                .collect()
        };
        let count = |roles: &[EditorDecorationPrimitiveRole],
                     role: EditorDecorationPrimitiveRole| {
            roles.iter().filter(|found| **found == role).count()
        };

        let caret_at = |document: &mut EditorDocument, offsets: &[u64]| {
            let snapshot = document.snapshot();
            let carets: Vec<_> = offsets
                .iter()
                .map(|offset| {
                    EditorSelection::cursor(
                        &snapshot,
                        ByteOffset::new(*offset),
                        CaretAffinity::Downstream,
                    )
                    .expect("caret")
                })
                .collect();
            document.set_selections(carets, 0).expect("selections");
        };

        // 一根光标：一根 caret，没有选区底色。
        caret_at(&mut document, &[1]);
        let single = roles(&mut document);
        assert_eq!(count(&single, EditorDecorationPrimitiveRole::Caret), 1);
        assert_eq!(count(&single, EditorDecorationPrimitiveRole::Selection), 0);

        // 三根光标，两根在第一个块里、一根在第二个块里——**跨块也要各画各的**。
        let second_block = source.find("second").expect("第二个块") as u64;
        caret_at(&mut document, &[1, 7, second_block + 2]);
        let three = roles(&mut document);
        assert_eq!(
            count(&three, EditorDecorationPrimitiveRole::Caret),
            3,
            "三根光标必须画出三根 caret"
        );

        // 两段非空选区：两块底色，外加两根 caret（focus 各在自己那一段的末尾）。
        let snapshot = document.snapshot();
        let spans: Vec<_> = [(0_u64, 5_u64), (6, 10)]
            .iter()
            .map(|(anchor, focus)| {
                EditorSelection::range(
                    &snapshot,
                    ByteOffset::new(*anchor),
                    ByteOffset::new(*focus),
                    CaretAffinity::Downstream,
                )
                .expect("selection")
            })
            .collect();
        document.set_selections(spans, 0).expect("selections");
        let selected = roles(&mut document);
        assert_eq!(
            count(&selected, EditorDecorationPrimitiveRole::Selection),
            2,
            "两段选区必须画出两块底色"
        );
        assert_eq!(
            count(&selected, EditorDecorationPrimitiveRole::Caret),
            2,
            "两段选区各有一根 caret"
        );

        // **caret 仍然是最后一层。** 多光标之后 caret 从「一个 Option」变成
        // 「一个 Vec」，最容易丢的就是这条次序——丢了不报错，只是光标被底色盖住。
        let first_selection = selected
            .iter()
            .position(|role| *role == EditorDecorationPrimitiveRole::Selection)
            .expect("选区图元");
        let first_caret = selected
            .iter()
            .position(|role| *role == EditorDecorationPrimitiveRole::Caret)
            .expect("caret 图元");
        assert!(
            first_caret > first_selection,
            "全部 caret 必须排在全部选区底色之后"
        );
    }

    #[test]
    fn block_candidates_match_full_scan_at_every_boundary() {
        let range = |start, end| {
            TextRange::new(ByteOffset::new(start), ByteOffset::new(end)).expect("test range")
        };
        let hits = [range(0, 1), range(2, 8), range(8, 10), range(12, 16)];
        let mut document = EditorDocument::new("abcdefghijklmnop");
        let source = document.snapshot();
        let selections = [(0, 0), (3, 1), (3, 6), (7, 7), (14, 9), (16, 16)].map(|(a, f)| {
            EditorSelection::range(
                &source,
                ByteOffset::new(a),
                ByteOffset::new(f),
                CaretAffinity::Downstream,
            )
            .expect("selection")
        });
        document
            .set_selections(selections, 4)
            .expect("set selections");
        for start in 0..=16 {
            for end in start..=16 {
                let block = range(start, end);
                let expected = hits.iter().enumerate().filter_map(|(index, hit)| {
                    (hit.start().max(block.start()) < hit.end().min(block.end())).then_some(index)
                });
                assert!(search_hit_indices(&hits, block).eq(expected), "{block:?}");
                // The owning block can start at a selection's focus, even
                // when the selection itself is entirely in the previous block.
                let expected = selections.iter().filter(|selection| {
                    let selected = selection.ordered_range();
                    selected.start() <= block.end() && selected.end() >= block.start()
                });
                assert!(
                    selections_at_block(document.selections(), block)
                        .iter()
                        .eq(expected),
                    "{block:?}"
                );
            }
        }
    }

    #[test]
    fn search_highlights_reach_the_scene_and_mark_the_current_match() {
        let font_size = 14.0;
        let shaper = shaper(font_size);
        let viewport = ViewportSpan::new(0.0, 400.0);
        let source = "# alpha\n\nalpha and alpha\n";
        let mut document = EditorDocument::new(source);
        document
            .set_viewport_config(ViewportConfig::new(
                LayoutConfig::new(240.0, 20.0),
                20.0,
                0.0,
            ))
            .expect("viewport config");

        let style = EditorDecorationStyle::new(
            Rgba8::new(0, 122, 255, 97),
            Rgba8::black(),
            Rgba8::new(0, 122, 255, 255),
            1.0,
        )
        .with_search(Rgba8::new(255, 214, 10, 120), Rgba8::new(255, 149, 0, 170));
        let config = ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 240.0, 400.0).expect("scene viewport"),
            Rgba8::black(),
        )
        .with_editor_decorations(style);

        let roles = |document: &mut EditorDocument| -> Vec<EditorDecorationPrimitiveRole> {
            let atlas = atlas_for_document(document, viewport, &shaper, font_size);
            let mut plans = RenderPlanBuilder::new();
            let frame =
                assemble_viewport_render_frame(document, config, &shaper, &atlas, &mut plans)
                    .expect("frame");
            frame
                .scene()
                .scene()
                .primitives()
                .iter()
                .filter_map(|primitive| match primitive {
                    Primitive::EditorDecoration(decoration) => Some(decoration.role()),
                    _ => None,
                })
                .collect()
        };
        let count = |roles: &[EditorDecorationPrimitiveRole],
                     role: EditorDecorationPrimitiveRole| {
            roles.iter().filter(|found| **found == role).count()
        };

        // 没有查询：一个搜索矩形都不该有。
        let baseline = roles(&mut document);
        assert_eq!(
            count(&baseline, EditorDecorationPrimitiveRole::SearchMatch),
            0
        );

        document.set_search_query("alpha");
        let searched = roles(&mut document);
        assert_eq!(
            count(&searched, EditorDecorationPrimitiveRole::SearchMatch),
            3,
            "标题一处、段落两处"
        );
        assert_eq!(
            count(&searched, EditorDecorationPrimitiveRole::SearchCurrent),
            0,
            "光标没有落在任何一处命中上"
        );

        // 把选区放到段落里第二个 `alpha` 上——那一处变成「当前」，其余不变。
        let second = source.rfind("alpha").expect("最后一处 alpha");
        let snapshot = document.snapshot();
        document
            .set_selection(
                EditorSelection::range(
                    &snapshot,
                    ByteOffset::new(second as u64),
                    ByteOffset::new((second + "alpha".len()) as u64),
                    CaretAffinity::Downstream,
                )
                .expect("selection"),
            )
            .expect("set selection");
        let current = roles(&mut document);
        assert_eq!(
            count(&current, EditorDecorationPrimitiveRole::SearchCurrent),
            1,
            "选区恰好落在一处命中上，它必须与其余分得开"
        );
        assert_eq!(
            count(&current, EditorDecorationPrimitiveRole::SearchMatch),
            2,
            "另外两处仍然是普通命中"
        );

        // **选中全部匹配之后，「当前命中」仍然只有一处。**
        //
        // 这条压住的是一个只在多光标下才存在的形状：每一条选区都恰好等于一处
        // 命中，如果按「有没有**某条**选区等于它」判定，每一处都会变成当前命中
        // ——正是 `yu-editor/src/search.rs` 模块文档里担心的「全选点亮每一个」
        // 换了个形状回来。判据必须收紧到 primary。
        //
        // 单选区的用例压不住它：那时「任意一条」与「primary」是同一条路。
        {
            let snapshot = document.snapshot();
            let all: Vec<_> = document
                .search()
                .expect("查询还在")
                .matches()
                .iter()
                .map(|hit| {
                    EditorSelection::range(
                        &snapshot,
                        hit.start(),
                        hit.end(),
                        CaretAffinity::Downstream,
                    )
                    .expect("selection")
                })
                .collect();
            let total = all.len();
            assert!(total >= 2, "语料里至少要有两处命中，否则这条压不住任何东西");
            let expected = all[1].ordered_range();
            document.set_selections(all, 1).expect("selections");

            let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
            let mut plans = RenderPlanBuilder::new();
            let frame =
                assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                    .expect("frame");
            let currents: Vec<_> = frame
                .scene()
                .scene()
                .primitives()
                .iter()
                .filter_map(|primitive| match primitive {
                    Primitive::EditorDecoration(decoration)
                        if decoration.role() == EditorDecorationPrimitiveRole::SearchCurrent =>
                    {
                        Some(decoration.source())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                currents.len(),
                1,
                "全部选中之后「当前命中」必须仍然只有一处"
            );
            // **判据是它指着哪一处，不只是有几处。** 只数条数的话，「按第一条
            // 选区判」与「按 primary 判」画出来都是一处——只是橙色套在了错的那
            // 一段上，不报错。
            assert_eq!(
                currents[0], expected,
                "「当前命中」必须是 primary 那一条选区所在的那一处"
            );

            // **被选区盖住的普通命中不再画黄底。**
            //
            // 第三刀让「其余命中」垫在半透明选区之下，前提是两者不是同一段；
            // 「选中全部匹配」之后前提没了，黄底垫在蓝下面合成出一块脏灰绿。
            // 这一条是截图抓出来的，在它之前全部断言都绿。
            let plain = count(
                &roles(&mut document),
                EditorDecorationPrimitiveRole::SearchMatch,
            );
            assert_eq!(
                plain, 0,
                "全部选中之后不该再有垫在选区下面的普通命中底色，实际 {plain} 块"
            );
        }

        // IME 组字期间整个跳过：那时块的视觉字节流带着 preedit 覆盖层，而匹配
        // 是按 canonical 源码算的。少画几个框好过画在错的位置上。
        document
            .begin_composition(
                TextRange::empty(ByteOffset::new(9)),
                "ぁ",
                yu_core::Utf16Range::new(
                    yu_core::Utf16Offset::new(1),
                    yu_core::Utf16Offset::new(1),
                )
                .expect("composition selection"),
            )
            .expect("begin composition");
        let composing = roles(&mut document);
        assert_eq!(
            count(&composing, EditorDecorationPrimitiveRole::SearchMatch),
            0,
            "组字期间不该画搜索高亮"
        );
        assert!(document.cancel_composition(), "取消组字");

        // **次序**：其余命中在选区之下，当前命中在选区之上、caret 之下。
        // 画反了不报错，只是当前那一处被半透明的选区调成一块脏灰——所以这条
        // 断言落在图元的先后上，那正是被改的那件事。
        let order = |roles: &[EditorDecorationPrimitiveRole],
                     role: EditorDecorationPrimitiveRole| {
            roles.iter().position(|found| *found == role)
        };
        let selection_at = order(&current, EditorDecorationPrimitiveRole::Selection)
            .expect("当前命中那一段是选中的，必须有选区图元");
        let match_at =
            order(&current, EditorDecorationPrimitiveRole::SearchMatch).expect("其余命中");
        let current_at =
            order(&current, EditorDecorationPrimitiveRole::SearchCurrent).expect("当前命中");
        let caret_at = order(&current, EditorDecorationPrimitiveRole::Caret).expect("caret");
        assert!(match_at < selection_at, "其余命中必须画在选区之下");
        assert!(current_at > selection_at, "当前命中必须画在选区之上");
        assert!(
            current_at < caret_at,
            "caret 必须是最后一层，不能被底色盖住"
        );

        // 矩形的**高度**必须是行盒自己的高度，不是基准行高。标题那一行更高，
        // 拿基准值会画出一条又矮又靠上的底色——不报错，只是没盖在字上。
        // 这一条是真实窗口截图抓出来的；在那之前选区也一直这么画，没有断言。
        document
            .set_selection(
                EditorSelection::cursor(
                    &document.snapshot(),
                    ByteOffset::new(0),
                    CaretAffinity::Downstream,
                )
                .expect("caret"),
            )
            .expect("set selection");
        let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
        let mut plans = RenderPlanBuilder::new();
        let frame =
            assemble_viewport_render_frame(&mut document, config, &shaper, &atlas, &mut plans)
                .expect("frame");
        let layout_config = document.viewport_config().layout();
        let heading_line_height = document
            .block_layout_for_visual_state_with_shaper(0, layout_config, &shaper)
            .expect("heading layout")
            .lines()
            .first()
            .expect("heading has a line")
            .height();
        let base_line_height = document.viewport_config().layout().line_height();
        assert!(
            heading_line_height > base_line_height,
            "标题那一行必须比基准行高更高，否则这一条压不住任何东西：\
             {heading_line_height} vs {base_line_height}"
        );
        let heading_highlight = frame
            .scene()
            .scene()
            .primitives()
            .iter()
            .filter_map(|primitive| match primitive {
                Primitive::EditorDecoration(decoration)
                    if decoration.role() == EditorDecorationPrimitiveRole::SearchMatch
                        || decoration.role() == EditorDecorationPrimitiveRole::SearchCurrent =>
                {
                    Some(*decoration)
                }
                _ => None,
            })
            .min_by(|a, b| {
                a.bounds()
                    .y()
                    .partial_cmp(&b.bounds().y())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .expect("标题那一处高亮");
        assert!(
            (heading_highlight.bounds().height() - heading_line_height).abs() < 0.01,
            "标题那一处底色高 {}，而那一行是 {heading_line_height}",
            heading_highlight.bounds().height()
        );

        // 收掉搜索，矩形必须一起消失。
        document.clear_search();
        let cleared = roles(&mut document);
        assert_eq!(
            count(&cleared, EditorDecorationPrimitiveRole::SearchMatch),
            0
        );
        assert_eq!(
            count(&cleared, EditorDecorationPrimitiveRole::SearchCurrent),
            0
        );
    }
    #[test]
    fn html_text_lines_follow_wrapped_paragraph_and_table_baselines() {
        for source in [
            "<p><u>underlined words wrap across several lines</u> <s>removed words wrap too</s></p>",
            "<table><tr><td><u>underlined words wrap across several lines</u></td><td><del>removed words wrap too</del></td></tr></table>",
        ] {
            let font_size = 14.0;
            let shaper = shaper(font_size);
            let viewport = ViewportSpan::new(0.0, 1000.0);
            let source = format!("{source}\n\nTail.");
            let mut document = EditorDocument::new(&source);
            document
                .set_selection(
                    yu_editor::EditorSelection::cursor(
                        &document.snapshot(),
                        yu_core::ByteOffset::new((source.len() - 1) as u64),
                        yu_editor::CaretAffinity::Downstream,
                    )
                    .expect("cursor"),
                )
                .expect("selection");
            document
                .set_viewport_config(ViewportConfig::new(
                    LayoutConfig::new(200.0, 20.0),
                    20.0,
                    0.0,
                ))
                .expect("config");
            let atlas = atlas_for_document(&mut document, viewport, &shaper, font_size);
            let frame = assemble_viewport_scene(
                &mut document,
                viewport,
                &shaper,
                font_size,
                Rect::new(0.0, 0.0, 200.0, 1000.0).expect("viewport"),
                &atlas,
                Rgba8::black(),
            )
            .expect("scene");
            let lines = frame
                .scene()
                .primitives()
                .iter()
                .filter_map(|p| match p {
                    Primitive::FillRect { bounds, color }
                        if *color == Theme::light().text() && bounds.height() == 1.0 =>
                    {
                        Some(*bounds)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(lines.len() >= 3, "wrapped line decorations: {lines:?}");
            assert!(lines.iter().all(|line| line.width() > 0.0));
            let glyphs = frame
                .scene()
                .primitives()
                .iter()
                .filter_map(|primitive| match primitive {
                    Primitive::Glyph(glyph) => Some(glyph),
                    _ => None,
                })
                .collect::<Vec<_>>();
            for line in &lines {
                assert!(
                    glyphs.iter().any(|glyph| {
                        let dy = line.y() - glyph.origin().y();
                        ((dy - 1.0).abs() < 0.01 || (dy + font_size * 0.3).abs() < 0.01)
                            && glyph.origin().x() >= line.x() - 0.01
                            && glyph.origin().x() <= line.x() + line.width() + 0.01
                    }),
                    "decoration detached from actual text baseline: {line:?}"
                );
            }
            assert_eq!(document.snapshot().as_str(), source);
        }
    }
}
