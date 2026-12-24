//! The VR view's window (models/overlay/window_capture.py): Tauri's hidden "VRCT VR Panel" window,
//! kept off-screen. Its size follows the layout; it is captured with PrintWindow when
//! Windows.Graphics.Capture (vrct-graphics) has no frame of the right size yet, and mouse input
//! is posted to it (the OS cursor does not move). Or the view has no such window (host.rs): then only
//! `Mouse` is used.
//! All sizes and coordinates are physical px: the sidecar is Per-Monitor V2 DPI aware (vrct-backend's main).
use crate::host::{MouseEvent, PanelHost};
use std::ffi::c_void;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetWindowDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, GetClassNameW, GetClientRect, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, PostMessageW, SetWindowPos,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

// Set only on the "vr_panel" window in src-tauri/src/lib.rs.
const VR_PANEL_WINDOW_CLASS: windows::core::PCWSTR = windows::core::w!("VRCT.VrPanel");
const PW_RENDERFULLCONTENT: u32 = 2;
const MK_LBUTTON: usize = 1;

/// (left, top, right, bottom) of the client area in a capture of the window
pub type ClientBox = (u32, u32, u32, u32);

/// A window handle that can cross threads (only ever passed back to Win32)
pub type Hwnd = isize;

fn h(hwnd: Hwnd) -> HWND {
    hwnd as HWND
}

pub(crate) fn find_vr_panel(owner_pid: u32) -> Option<Hwnd> {
    // Explorer can give its proxy the same title. The class identifies our panel, and
    // the PID distinguishes different running copies of VRCT.
    let mut hwnd = std::ptr::null_mut();
    loop {
        hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, VR_PANEL_WINDOW_CLASS.as_ptr(), std::ptr::null()) };
        if hwnd.is_null() {
            return None;
        }
        if is_vr_panel(hwnd as Hwnd, owner_pid) {
            return Some(hwnd as Hwnd);
        }
    }
}

pub(crate) fn is_vr_panel(hwnd: Hwnd, owner_pid: u32) -> bool {
    let hwnd = h(hwnd);
    let mut pid = 0;
    let mut class = [0u16; 64];
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid == owner_pid
            && IsWindowVisible(hwnd) != 0
            && {
                let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
                &class[..len] == VR_PANEL_WINDOW_CLASS.as_wide()
            }
    }
}

/// PrintWindow(PW_RENDERFULLCONTENT) of the whole window into a top-down BGRX buffer. It returns
/// only after the window has drawn (seconds when it hangs): call it off the overlay thread.
pub fn print_window(hwnd: Hwnd, width: i32, height: i32) -> Option<Vec<u8>> {
    let hwnd = h(hwnd);
    unsafe {
        let window_dc = GetWindowDC(hwnd);
        if window_dc.is_null() {
            return None;
        }
        let memory_dc = CreateCompatibleDC(window_dc);
        let bitmap = if memory_dc.is_null() { std::ptr::null_mut() } else { CreateCompatibleBitmap(window_dc, width, height) };
        let mut result = None;
        if !bitmap.is_null() {
            let old = SelectObject(memory_dc, bitmap);
            if PrintWindow(hwnd, memory_dc, PW_RENDERFULLCONTENT) != 0 {
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    ..std::mem::zeroed()
                };
                let mut data = vec![0u8; width as usize * height as usize * 4];
                if GetDIBits(memory_dc, bitmap, 0, height as u32, data.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) != 0 {
                    result = Some(data);
                }
            }
            SelectObject(memory_dc, old);
            DeleteObject(bitmap);
        }
        if !memory_dc.is_null() {
            DeleteDC(memory_dc);
        }
        ReleaseDC(hwnd, window_dc);
        result
    }
}

/// captureWindowRaw: the whole window (BGRX), its size and the client box in it
pub struct Printed {
    pub data: Vec<u8>,
    pub size: (u32, u32),
    pub client: ClientBox,
}

/// captureWindowRaw: None when minimized or it cannot be captured
pub fn capture(hwnd: Hwnd) -> Option<Printed> {
    unsafe {
        if IsIconic(h(hwnd)) != 0 {
            return None;
        }
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut rect);
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 {
            return None;
        }
        let data = print_window(hwnd, width, height)?;
        // without the frame (a few px remain even undecorated): the box the input coordinates use
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(h(hwnd), &mut client);
        let mut origin = POINT { x: 0, y: 0 };
        ClientToScreen(h(hwnd), &mut origin);
        let (left, top) = ((origin.x - rect.left).max(0) as u32, (origin.y - rect.top).max(0) as u32);
        Some(Printed { data, size: (width as u32, height as u32), client: (left, top, left + client.right as u32, top + client.bottom as u32) })
    }
}

/// _frameClientBox: the size of the window as Windows.Graphics.Capture sees it (its visible frame)
/// and the client box in it, physical px (the process is Per-Monitor V2: vrct-backend's main)
pub fn frame_client_box(hwnd: Hwnd) -> Option<((u32, u32), ClientBox)> {
    unsafe {
        let mut frame: RECT = std::mem::zeroed();
        let mut client: RECT = std::mem::zeroed();
        let mut origin = POINT { x: 0, y: 0 };
        if DwmGetWindowAttribute(h(hwnd), DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut frame as *mut RECT).cast::<c_void>(),
                                 size_of::<RECT>() as u32) != 0 {
            return None;
        }
        GetClientRect(h(hwnd), &mut client);
        ClientToScreen(h(hwnd), &mut origin);
        let (left, top) = ((origin.x - frame.left).max(0) as u32, (origin.y - frame.top).max(0) as u32);
        let size = ((frame.right - frame.left).max(0) as u32, (frame.bottom - frame.top).max(0) as u32);
        Some((size, (left, top, left + client.right as u32, top + client.bottom as u32)))
    }
}

/// resizeClient: the client area to `width` x `height` logical px (position kept). Returns the
/// client size to expect, physical px (the capture has it once the change is done). Does not wait
/// for the window (it may hang).
pub fn resize_client(hwnd: Hwnd, width: u32, height: u32) -> (u32, u32) {
    unsafe {
        let dpi = GetDpiForWindow(h(hwnd));
        let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        let mut rect: RECT = std::mem::zeroed();
        let mut client: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut rect);
        GetClientRect(h(hwnd), &mut client);
        let target = ((width as f64 * scale).round_ties_even() as i32, (height as f64 * scale).round_ties_even() as i32);
        if (client.right, client.bottom) != target {
            let frame_w = (rect.right - rect.left) - client.right;
            let frame_h = (rect.bottom - rect.top) - client.bottom;
            SetWindowPos(h(hwnd), std::ptr::null_mut(), 0, 0, target.0 + frame_w, target.1 + frame_h,
                         SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
        (target.0 as u32, target.1 as u32)
    }
}

fn lparam(x: i32, y: i32) -> LPARAM {
    (((y & 0xFFFF) << 16) | (x & 0xFFFF)) as LPARAM
}

/// Posted mouse input. WebView2 takes it in a descendant (Chrome_RenderWidgetHostHWND), found once.
/// With a `host`, given to it instead (`hwnd` is then the view's id).
#[derive(Default)]
pub struct Mouse {
    pub host: Option<Arc<dyn PanelHost>>,
    #[cfg(test)]
    pub events: Vec<(&'static str, i32, i32)>,
    target: Option<(Hwnd, Hwnd)>,
}

impl Mouse {
    /// Taken by the host, if there is one
    fn hosted(&self, hwnd: Hwnd, event: MouseEvent) -> bool {
        let Some(host) = &self.host else { return false };
        host.mouse(hwnd as u64, event);
        true
    }

    fn target(&mut self, hwnd: Hwnd) -> HWND {
        if let Some((window, target)) = self.target
            && window == hwnd && unsafe { IsWindow(h(target)) != 0 }
        {
            return h(target);
        }
        unsafe extern "system" fn visit(child: HWND, found: LPARAM) -> windows_sys::core::BOOL {
            let mut name = [0u16; 64];
            let length = unsafe { GetClassNameW(child, name.as_mut_ptr(), 64) }.max(0) as usize;
            if String::from_utf16_lossy(&name[..length]) == "Chrome_RenderWidgetHostHWND" {
                unsafe { *(found as *mut HWND) = child };
                return 0;
            }
            1
        }
        let mut found: HWND = std::ptr::null_mut();
        unsafe { EnumChildWindows(h(hwnd), Some(visit), (&mut found as *mut HWND) as LPARAM) };
        if found.is_null() {
            return h(hwnd);
        }
        self.target = Some((hwnd, found as Hwnd));
        found
    }

    pub fn moved(&mut self, hwnd: Hwnd, x: i32, y: i32, pressed: bool) {
        #[cfg(test)]
        if hwnd == 0 { self.events.push(("move", x, y)); return; }
        if self.hosted(hwnd, MouseEvent::Move { x, y, pressed }) { return; }
        let target = self.target(hwnd);
        unsafe { PostMessageW(target, WM_MOUSEMOVE, if pressed { MK_LBUTTON } else { 0 }, lparam(x, y)) };
    }

    pub fn down(&mut self, hwnd: Hwnd, x: i32, y: i32) {
        #[cfg(test)]
        if hwnd == 0 { self.events.push(("down", x, y)); return; }
        if self.hosted(hwnd, MouseEvent::Down { x, y }) { return; }
        let target = self.target(hwnd);
        unsafe { PostMessageW(target, WM_LBUTTONDOWN, MK_LBUTTON, lparam(x, y)) };
    }

    pub fn up(&mut self, hwnd: Hwnd, x: i32, y: i32) {
        #[cfg(test)]
        if hwnd == 0 { self.events.push(("up", x, y)); return; }
        if self.hosted(hwnd, MouseEvent::Up { x, y }) { return; }
        let target = self.target(hwnd);
        unsafe { PostMessageW(target, WM_LBUTTONUP, 0, lparam(x, y)) };
    }

    /// Ordered with down/up; VR DOM handlers recognize the far-negative coordinates after DPI conversion.
    /// Release native capture/repeat without committing a pending flick or color.
    pub fn cancel(&mut self, hwnd: Hwnd) {
        self.up(hwnd, -30000, -30000);
    }

    /// WM_MOUSEWHEEL takes screen coordinates
    pub fn wheel(&mut self, hwnd: Hwnd, x: i32, y: i32, delta: i32) {
        if self.hosted(hwnd, MouseEvent::Wheel { x, y, delta }) { return; }
        let target = self.target(hwnd);
        let mut point = POINT { x, y };
        unsafe {
            ClientToScreen(target, &mut point);
            PostMessageW(target, WM_MOUSEWHEEL, ((delta as usize) & 0xFFFF) << 16, lparam(point.x, point.y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, ShowWindow,
        SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_POPUP, WS_VISIBLE,
    };

    #[test]
    fn finds_only_the_visible_panel_owned_by_the_requested_process() {
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0) };
            }
        }

        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        assert!(!instance.is_null());
        let class = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: VR_PANEL_WINDOW_CLASS.as_ptr(),
            ..Default::default()
        };
        assert_ne!(unsafe { RegisterClassW(&class) }, 0);
        let create = |class: windows::core::PCWSTR, style| {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE, class.as_ptr(), w!("VRCT VR Panel").as_ptr(), style,
                    -10000, -10000, 32, 32, std::ptr::null_mut(), std::ptr::null_mut(),
                    instance, std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            TestWindow(hwnd)
        };

        let pid = std::process::id();
        let panel = create(VR_PANEL_WINDOW_CLASS, WS_POPUP);
        let same_title = create(w!("STATIC"), WS_POPUP | WS_VISIBLE);
        assert!(!is_vr_panel(same_title.0 as Hwnd, pid));
        assert_eq!(find_vr_panel(pid), None);
        unsafe { ShowWindow(panel.0, SW_SHOWNOACTIVATE) };
        assert_eq!(find_vr_panel(pid), Some(panel.0 as Hwnd));
        assert!(!is_vr_panel(panel.0 as Hwnd, 0));
        assert_eq!(find_vr_panel(0), None);
        drop(panel);
        assert_eq!(find_vr_panel(pid), None);
        let replacement = create(VR_PANEL_WINDOW_CLASS, WS_POPUP | WS_VISIBLE);
        assert_eq!(find_vr_panel(pid), Some(replacement.0 as Hwnd));
    }
}
