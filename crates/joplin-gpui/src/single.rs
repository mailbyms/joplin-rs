//! Single-instance guard: a second launch exits and brings the running
//! window to the foreground.

#[cfg(windows)]
pub fn already_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let name: Vec<u16> = "Local\\joplin-rs-single-instance\0".encode_utf16().collect();
    // The first instance keeps the mutex handle for the life of the process.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    if handle.is_null() {
        return false;
    }
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        return false;
    }
    unsafe { CloseHandle(handle) };
    let title: Vec<u16> = "Joplin RS\0".encode_utf16().collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
    true
}

#[cfg(not(windows))]
pub fn already_running() -> bool {
    false
}
