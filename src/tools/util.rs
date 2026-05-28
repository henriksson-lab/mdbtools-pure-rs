use std::os::raw::c_void;

use crate::libmdb::fakeglib::g_free;

pub(super) struct GPtr<T>(*mut T);

impl<T> GPtr<T> {
    pub(super) unsafe fn from_raw(ptr: *mut T) -> Self {
        Self(ptr)
    }

    pub(super) fn as_ptr(&self) -> *mut T {
        self.0
    }

    pub(super) fn as_mut_raw(&mut self) -> *mut *mut T {
        &mut self.0
    }
}

impl<T> Drop for GPtr<T> {
    fn drop(&mut self) {
        unsafe { g_free(self.0 as *mut c_void) };
    }
}
