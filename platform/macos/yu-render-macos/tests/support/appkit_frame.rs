use super::CoreTextViewportFrameBuilder;
use yu_workspace::ViewportFramePublication;

pub(super) fn appkit_probe_publication() -> ViewportFramePublication {
    use yu_editor::{EditorDocument, LayoutConfig, ViewportConfig, ViewportSpan};
    use yu_font::{FontRequest, GlyphAtlasConfig};
    use yu_scene::{Rect, Rgba8};
    use yu_workspace::ViewportRenderConfig;

    let font_size = 14.0;
    let shaper = yu_font_macos::CoreTextShaper::from_system_ui(
        FontRequest::new(".SFNS-Regular", font_size).expect("probe font request"),
    )
    .expect("CoreText probe shaper");
    let metrics = shaper
        .viewport_metrics("A羽🙂")
        .expect("CoreText probe metrics");
    let viewport = ViewportSpan::new(0.0, 160.0);
    let mut document = EditorDocument::new("# Yu Metal\n\nhello **viewport**");
    document
        .set_viewport_config(ViewportConfig::new(
            LayoutConfig::new(280.0, metrics.line_height()),
            metrics.line_height(),
            0.0,
        ))
        .expect("probe viewport config");
    let mut builder = CoreTextViewportFrameBuilder::with_shaper(
        shaper,
        ViewportRenderConfig::new(
            viewport,
            font_size,
            Rect::new(0.0, 0.0, 320.0, 180.0).expect("probe scene viewport"),
            Rgba8::new(24, 28, 36, 255),
        ),
        GlyphAtlasConfig::new(1024, 1024, 2).expect("atlas config"),
    )
    .expect("CoreText viewport builder");
    builder
        .publish(&mut document)
        .expect("CoreText workspace frame")
}
