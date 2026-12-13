//! Run with cargo test -p yu-render-macos --test appkit_surface -- --ignored.
//! AppKit needs the process main thread. Even a single libtest worker can
//! deadlock when it synchronously dispatches to the waiting harness thread.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
#[path = "support/appkit_frame.rs"]
mod appkit_frame;
#[cfg(target_os = "macos")]
use yu_render_macos::CoreTextViewportFrameBuilder;

#[cfg(target_os = "macos")]
fn main() {
    const NAME: &str = "macos_appkit_attachment_resize_and_drawable_probe_are_live";
    let args: Vec<_> = std::env::args().skip(1).collect();
    // A filtered workspace run for an unrelated ignored test must not open a window.
    let exact = args.iter().any(|arg| arg == "--exact");
    let matches = |filter: &str| {
        if exact {
            filter == NAME
        } else {
            NAME.contains(filter)
        }
    };
    let mut filters = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--skip" => {
                if iter.next().is_some_and(|value| matches(value)) {
                    return;
                }
            }
            "--test-threads" | "--format" | "--color" | "--logfile" => {
                iter.next();
            }
            value if !value.starts_with('-') => filters.push(value),
            _ => {}
        }
    }
    if !filters.is_empty() && !filters.into_iter().any(matches) {
        return;
    }
    if args.iter().any(|arg| arg == "--list") {
        println!("{NAME}: test");
        return;
    }
    if !args
        .iter()
        .any(|arg| arg == "--ignored" || arg == "--include-ignored")
    {
        println!("test {NAME} ... ignored, requires an AppKit session and Metal");
        return;
    }
    probe::macos_appkit_attachment_resize_and_drawable_probe_are_live();
    println!("test {NAME} ... ok");
}

#[cfg(target_os = "macos")]
mod probe {
    use super::appkit_frame;
    use std::ffi::c_void;
    use std::ptr::{self, NonNull};
    use yu_render::SurfaceConfig;
    use yu_render_macos::{
        MetalAtlas, MetalDevice, MetalFrameRenderer, MetalRenderError, MetalSurface, MetalUploader,
        MetalViewportHostError, MetalViewportHostSession,
    };
    use yu_workspace::ViewportFrameError;

    unsafe extern "C" {
        fn yu_metal_create_appkit_probe_host(
            width: f64,
            height: f64,
            out_host: *mut *mut c_void,
            out_view: *mut *mut c_void,
        ) -> i32;
        fn yu_metal_destroy_appkit_probe_host(host: *mut c_void);
    }

    struct Host(NonNull<c_void>);

    impl Drop for Host {
        fn drop(&mut self) {
            // SAFETY: only the owning main thread creates and drops this host.
            unsafe { yu_metal_destroy_appkit_probe_host(self.0.as_ptr()) };
        }
    }

    pub(super) fn macos_appkit_attachment_resize_and_drawable_probe_are_live() {
        let mut host = ptr::null_mut();
        let mut view = ptr::null_mut();
        // SAFETY: main owns both out pointers. The host outlives both attachments.
        let created =
            unsafe { yu_metal_create_appkit_probe_host(320.0, 180.0, &mut host, &mut view) };
        assert_ne!(created, 0, "AppKit probe host was not created");
        let _host = Host(NonNull::new(host).expect("probe host"));
        let view = NonNull::new(view).expect("probe view");
        let device = MetalDevice::system_default().expect("Metal device");
        let mut surface = MetalSurface::new(
            device.clone(),
            SurfaceConfig::new(320.0, 180.0, 2.0).expect("surface config"),
        )
        .expect("surface");
        let publication = appkit_frame::appkit_probe_publication();
        let revision = publication.revision();
        let mut session = MetalViewportHostSession::new(revision, surface.generation());
        session
            .accept_publication(publication.clone())
            .expect("probe frame publish");
        let mut renderer = MetalFrameRenderer::new(device.clone()).expect("renderer");
        let mut uploader = MetalUploader::new(device);
        let mut atlas = MetalAtlas::new();
        let mut submitted = false;
        for resize in [false, true] {
            if resize {
                surface
                    .resize(SurfaceConfig::new(300.0, 160.0, 2.0).expect("resize config"))
                    .expect("resize surface");
                assert!(
                    session
                        .sync_surface_generation(surface.generation())
                        .expect("new generation")
                );
            }
            // SAFETY: the host retains the main-thread view until after detach.
            let _attachment = unsafe { surface.attach_to_view(view) }.expect("attach layer");
            if !resize {
                let next = revision.next().expect("probe revision successor");
                let mut stale = MetalViewportHostSession::new(next, surface.generation());
                assert_eq!(
                    stale.accept_publication(publication.clone()),
                    Err(MetalViewportHostError::Frame(ViewportFrameError::Stale {
                        expected: next,
                        actual: revision,
                    }))
                );
            }
            match session.submit(&mut renderer, &surface, &mut uploader, &mut atlas) {
                Ok(frame) => {
                    assert_eq!(frame.revision(), revision);
                    assert_eq!(frame.surface_generation(), surface.generation());
                    submitted = true;
                }
                Err(MetalViewportHostError::Render(MetalRenderError::DrawableUnavailable)) => {}
                Err(error) => panic!("unexpected submission error: {error:?}"),
            }
        }
        assert_eq!(atlas.page_count(), 1);
        if submitted {
            assert_eq!(renderer.last_consumed_revision(), Some(revision));
        }
    }
}
