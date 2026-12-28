use crate::window_info::wide;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject,
};

const MUTEX_NAME: &str = "Local\\RoyoVoz.SingletonMutex.v1";
const RELOAD_EVENT_NAME: &str = "Local\\RoyoVoz.ReloadConfig.v1";

pub struct InstanceGuard {
    handle: HANDLE,
    pub is_primary: bool,
}

impl InstanceGuard {
    pub fn acquire() -> Self {
        unsafe {
            let handle = CreateMutexW(core::ptr::null(), 1, wide(MUTEX_NAME).as_ptr());
            let err = GetLastError();
            Self {
                handle,
                is_primary: !handle.is_null() && err != ERROR_ALREADY_EXISTS,
            }
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

pub struct ReloadSignal {
    handle: isize,
}

impl ReloadSignal {
    pub fn open_or_create() -> Self {
        unsafe {
            let handle = CreateEventW(core::ptr::null(), 0, 0, wide(RELOAD_EVENT_NAME).as_ptr());
            Self {
                handle: handle as isize,
            }
        }
    }

    pub fn notify(&self) {
        if self.handle != 0 {
            unsafe {
                SetEvent(self.handle as HANDLE);
            }
        }
    }

    pub fn poll_triggered(&self) -> bool {
        if self.handle == 0 {
            return false;
        }
        unsafe { WaitForSingleObject(self.handle as HANDLE, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for ReloadSignal {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                CloseHandle(self.handle as HANDLE);
            }
        }
    }
}
