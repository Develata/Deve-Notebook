use live_render_spike::editor::*;
use std::sync::Arc;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    window::{Window, WindowId},
};
struct Display {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
}
impl Display {
    fn new(el: &ActiveEventLoop, visible: bool) -> Self {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Deve Live Render B")
                    .with_visible(visible)
                    .with_active(visible)
                    .with_resizable(false)
                    .with_inner_size(LogicalSize::new(W, H)),
            )
            .unwrap(),
        );
        let context = softbuffer::Context::new(window.clone()).unwrap();
        let mut surface = softbuffer::Surface::new(&context, window.clone()).unwrap();
        let size = window.inner_size();
        surface
            .resize(
                size.width.try_into().unwrap(),
                size.height.try_into().unwrap(),
            )
            .unwrap();
        Self { window, surface }
    }
}
#[cfg(feature = "alloc-probe")]
mod alloc_probe;
mod measure;
mod native;
mod probe;
struct App(Option<native::Native>);
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if let Some(name) = std::env::args()
            .nth(1)
            .filter(|s| s.starts_with("native") || s.starts_with("manual"))
        {
            self.0 = Some(native::Native::start(el, name));
            return;
        }
        let mut d = Display::new(el, false);
        println!(
            "in-process, not M2 {:?} dpi={}",
            d.window.inner_size(),
            d.window.scale_factor()
        );
        match std::env::args().nth(1).as_deref() {
            Some("math") => probe::math_matrix(&mut d),
            Some("matrix") => probe::matrix(&mut d, 3),
            Some("stress") => probe::stress(&mut d),
            #[cfg(feature = "alloc-probe")]
            Some("alloc") => {
                alloc_probe::compare();
                probe::stress(&mut d)
            }
            _ => {
                probe::setup(&mut d, true, true);
            }
        }
        el.exit()
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(n) = self.0.as_mut() {
            n.event(el, event)
        }
    }
}
fn main() {
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        if !std::env::args()
            .nth(1)
            .is_some_and(|s| s.starts_with("native") || s.starts_with("manual"))
        {
            builder
                .with_activation_policy(ActivationPolicy::Accessory)
                .with_activate_ignoring_other_apps(false);
        }
    }
    builder.build().unwrap().run_app(&mut App(None)).unwrap()
}
