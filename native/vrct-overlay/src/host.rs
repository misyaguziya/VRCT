//! The VR view drawn without a window that is captured (VRCT.exe's vr_panel.rs): what is captured
//! is a visual of the app's own, and the mouse is given to the view instead of being posted.
use std::sync::Arc;
pub use vrct_graphics::capture::Item;

/// Where the VR view is
#[derive(Clone)]
pub enum PanelSource {
    /// in a window kept off the desktop, made by this process (window.rs)
    Window(u32),
    View(Arc<dyn PanelHost>),
}

/// Called from the overlay's thread; nothing here waits for the view's own thread
pub trait PanelHost: Send + Sync {
    /// The view, once its page is there. None while it is made or made again
    fn view(&self) -> Option<View>;
    /// The view to this size (px); `view` tells once it is done, with a new `revision`
    fn resize(&self, width: u32, height: u32);
    /// To the page of this `View::id`, in the order given
    fn mouse(&self, view: u64, event: MouseEvent);
    /// The page draws this number (layout::probe_points), once it shows the current state
    fn probe(&self, number: u64);
}

#[derive(Clone)]
pub struct View {
    /// a new one each time the page starts anew (from 1)
    pub id: u64,
    /// a new one each time the size was set: a still page sends no picture of the new size, only a
    /// capture started after it does
    pub revision: u64,
    pub size: (u32, u32),
    pub item: Item,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEvent {
    Move { x: i32, y: i32, pressed: bool },
    Down { x: i32, y: i32 },
    Up { x: i32, y: i32 },
    Wheel { x: i32, y: i32, delta: i32 },
}
