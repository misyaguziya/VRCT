// VR 画面の窓をデスクトップ全体の右端の外に置き、モニターの構成や DPI が変わったら置き直す。
// 固定の座標 (以前の -10000, -10000) は、左や上に大きく広がったモニター構成では画面の中に入ってしまう。
// 撮影とマウス入力は窓の中の座標なので (vrct-overlay の window.rs)、どこに置いても変わらない
use windows::core::{Error, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, PostMessageW, SetWindowPos, SM_CXVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_NCDESTROY,
};

const SUBCLASS_ID: usize = 0x5652_4354; // "VRCT"
const REPOSITION: u32 = WM_APP + 1;

/// デスクトップ全体 (全モニター) の右端から 256px 外
pub fn offscreen_x() -> Result<i32> {
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    if width <= 0 {
        return Err(Error::new(E_FAIL, "could not read the virtual desktop width"));
    }
    Ok(unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } + width + 256)
}

/// 画面外へ置き、構成の変化を見張る
pub fn keep(hwnd: HWND) -> Result<()> {
    place(hwnd)?;
    if !unsafe { SetWindowSubclass(hwnd, Some(display_change_proc), SUBCLASS_ID, 0) }.as_bool() {
        return Err(Error::new(E_FAIL, "could not watch for display changes"));
    }
    Ok(())
}

fn place(hwnd: HWND) -> Result<()> {
    let x = offscreen_x()?;
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)?;
        if rect.left != x || rect.top != 0 {
            SetWindowPos(hwnd, None, x, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)?;
        }
    }
    Ok(())
}

unsafe extern "system" fn display_change_proc(
    hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, id: usize, _: usize,
) -> LRESULT {
    match msg {
        // Windows が並べ替えを終えてから動かす (動かすこと自体で DPI が変わることもある)
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if let Err(error) = unsafe { PostMessageW(Some(hwnd), REPOSITION, WPARAM(0), LPARAM(0)) } {
                crate::startup_log(&format!("VR panel repositioning could not be scheduled: {error}"));
            }
        }
        REPOSITION => {
            if let Err(error) = place(hwnd) {
                crate::startup_log(&format!("VR panel could not be moved outside the desktop: {error}"));
            }
            #[cfg(feature = "backend")]
            crate::vr_panel::parent_moved();
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(display_change_proc), id) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, SendMessageW, MSG, PM_REMOVE,
        WINDOW_EX_STYLE, WS_OVERLAPPED,
    };

    #[test]
    fn window_is_kept_outside_the_desktop_after_a_display_change() -> Result<()> {
        unsafe {
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("VRCT offscreen test"), WS_OVERLAPPED,
                                       0, 0, 400, 300, None, None, None, None)?;
            keep(hwnd)?;
            let mut placed = RECT::default();
            GetWindowRect(hwnd, &mut placed)?;
            let desktop_right = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN);
            assert!(placed.left >= desktop_right && placed.top == 0, "{placed:?}");

            // 置いた場所が画面の中になった (デスクトップが広がった) ときと同じ状態から、構成の変化を知らせる
            SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)?;
            SendMessageW(hwnd, WM_DISPLAYCHANGE, None, None);
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, Some(hwnd), REPOSITION, REPOSITION, PM_REMOVE).as_bool());
            DispatchMessageW(&msg);
            let mut restored = RECT::default();
            GetWindowRect(hwnd, &mut restored)?;
            assert_eq!(restored, placed);
            DestroyWindow(hwnd)
        }
    }
}
