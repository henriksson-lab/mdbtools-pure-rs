use std::io::Write;
use std::os::raw::{c_char, c_void};

use crate::libmdb::fakeglib::{g_free, g_ptr_array_item, GPtrArray};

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

pub(super) unsafe fn g_ptr_array_items<T>(array: *mut GPtrArray, len: usize) -> Vec<*mut T> {
    (0..len).map(|i| g_ptr_array_item(array, i)).collect()
}

pub(super) fn cstr_copy(dst: &mut [c_char], src: &[u8]) {
    for (i, &b) in src.iter().enumerate() {
        dst[i] = b as c_char;
    }
    dst[src.len()] = 0;
}

pub(super) fn cstr_append(dst: &mut [c_char], src: &[u8]) {
    let dlen = dst.iter().position(|&b| b == 0).unwrap_or(dst.len());
    for (i, &b) in src.iter().enumerate() {
        dst[dlen + i] = b as c_char;
    }
    dst[dlen + src.len()] = 0;
}

/// Slice view of a NUL-terminated C string. Returns "(null)" bytes for null
/// pointers, matching glibc's printf %s rendering of NULL.
pub(super) unsafe fn cstr_bytes_or_null<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        return b"(null)";
    }
    std::ffi::CStr::from_ptr(p).to_bytes()
}

pub(super) unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    std::ffi::CStr::from_ptr(p).to_bytes()
}

pub(super) unsafe fn cstr_len(p: *const c_char) -> usize {
    cstr_bytes(p).len()
}

pub(super) unsafe fn write_cstr(w: &mut dyn Write, p: *const c_char) {
    if p.is_null() {
        return;
    }
    let _ = w.write_all(std::ffi::CStr::from_ptr(p).to_bytes());
}

/// Destructive single-byte tokenizer for C-string buffers.
///
/// Scans `*state` for `delim`, replaces it with NUL, advances `*state`, and
/// returns the token start. This mirrors the subset of libc `strtok` behavior
/// used by the translated CLI tools while keeping the cursor explicit.
pub(super) unsafe fn strtok_byte(state: &mut *mut c_char, delim: u8) -> *mut c_char {
    let mut p = *state;
    if p.is_null() {
        return std::ptr::null_mut();
    }
    while *p as u8 == delim {
        p = p.add(1);
    }
    if *p == 0 {
        *state = std::ptr::null_mut();
        return std::ptr::null_mut();
    }
    let start = p;
    while *p != 0 && *p as u8 != delim {
        p = p.add(1);
    }
    if *p == 0 {
        *state = std::ptr::null_mut();
    } else {
        *p = 0;
        *state = p.add(1);
    }
    start
}

pub(super) struct StrtokState {
    next: *mut c_char,
}

impl StrtokState {
    pub(super) fn new() -> Self {
        Self {
            next: std::ptr::null_mut(),
        }
    }

    /// Destructive tokenizer for C-string buffers. `delims` is a set of
    /// delimiter bytes; matched delimiters are replaced with NUL.
    pub(super) unsafe fn next(&mut self, s: Option<*mut c_char>, delims: &[u8]) -> *mut c_char {
        let mut p = s.unwrap_or(self.next);
        if p.is_null() {
            return std::ptr::null_mut();
        }
        while *p != 0 && delims.contains(&(*p as u8)) {
            p = p.add(1);
        }
        if *p == 0 {
            self.next = std::ptr::null_mut();
            return std::ptr::null_mut();
        }
        let start = p;
        while *p != 0 && !delims.contains(&(*p as u8)) {
            p = p.add(1);
        }
        if *p == 0 {
            self.next = std::ptr::null_mut();
        } else {
            *p = 0;
            self.next = p.add(1);
        }
        start
    }
}
