use std::ffi::{CStr, CString};
use std::io::Write;
use std::os::raw::{c_char, c_void};

use crate::libmdb::data::{mdb_bind_column, mdb_bind_column_by_name};
use crate::libmdb::fakeglib::{g_free, g_ptr_array_item, g_strfreev, GPtrArray};
use crate::mdbtools::MdbTableDef;
use crate::safe::Column;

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
        unsafe { g_free(self.0.cast::<c_void>()) };
    }
}

pub(super) struct GPtrArrayIter<T> {
    array: *mut GPtrArray,
    len: usize,
    idx: usize,
    _marker: std::marker::PhantomData<*mut T>,
}

impl<T> GPtrArrayIter<T> {
    pub(super) unsafe fn new(array: *mut GPtrArray, len: usize) -> Self {
        Self {
            array,
            len,
            idx: 0,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T> Iterator for GPtrArrayIter<T> {
    type Item = *mut T;

    fn next(&mut self) -> Option<Self::Item> {
        if self.idx >= self.len {
            return None;
        }
        let item = unsafe { g_ptr_array_item(self.array, self.idx) };
        self.idx += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.len.saturating_sub(self.idx);
        (remaining, Some(remaining))
    }
}

impl<T> ExactSizeIterator for GPtrArrayIter<T> {}

impl<T> std::iter::FusedIterator for GPtrArrayIter<T> {}

pub(super) struct GStrv(*mut *mut c_char);

impl GStrv {
    pub(super) unsafe fn from_raw(ptr: *mut *mut c_char) -> Self {
        Self(ptr)
    }

    pub(super) unsafe fn get(&self, idx: usize) -> *mut c_char {
        *self.0.add(idx)
    }
}

impl Drop for GStrv {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { g_strfreev(self.0) };
        }
    }
}

pub(super) struct BindBuffers {
    values: Vec<Box<[u8]>>,
    lens: Vec<i32>,
}

impl BindBuffers {
    pub(super) fn new(columns: usize, bind_size: usize) -> Self {
        Self {
            values: (0..columns)
                .map(|_| vec![0; bind_size].into_boxed_slice())
                .collect(),
            lens: vec![0; columns],
        }
    }

    pub(super) unsafe fn bind_all(&mut self, table: *mut MdbTableDef) -> Result<(), i32> {
        for (idx, (value, len)) in self.values.iter_mut().zip(&mut self.lens).enumerate() {
            let ret = mdb_bind_column(
                table,
                idx as i32 + 1,
                value.as_mut_ptr().cast::<c_void>(),
                std::ptr::from_mut(len),
            );
            if ret == -1 {
                return Err(idx as i32 + 1);
            }
        }
        Ok(())
    }

    pub(super) unsafe fn bind_all_values_only(
        &mut self,
        table: *mut MdbTableDef,
    ) -> Result<(), i32> {
        for (idx, value) in self.values.iter_mut().enumerate() {
            let ret = mdb_bind_column(
                table,
                idx as i32 + 1,
                value.as_mut_ptr().cast::<c_void>(),
                std::ptr::null_mut(),
            );
            if ret == -1 {
                return Err(idx as i32 + 1);
            }
        }
        Ok(())
    }

    pub(super) fn len(&self, idx: usize) -> i32 {
        self.lens[idx]
    }

    pub(super) fn is_null(&self, idx: usize) -> bool {
        self.len(idx) == 0
    }

    pub(super) fn value_as_c_char_mut(&mut self, idx: usize) -> *mut c_char {
        self.values[idx].as_mut_ptr().cast::<c_char>()
    }

    pub(super) fn value_as_c_char(&self, idx: usize) -> *const c_char {
        self.values[idx].as_ptr().cast::<c_char>()
    }
}

pub(super) struct OutputColumn {
    raw: *mut crate::mdbtools::MdbColumn,
    name: CString,
    col_type: i32,
}

impl OutputColumn {
    pub(super) fn from_column(col: &Column<'_>) -> Self {
        Self {
            raw: col.as_raw(),
            name: CString::new(col.name()).unwrap(),
            col_type: col.col_type(),
        }
    }

    pub(super) fn raw(&self) -> *mut crate::mdbtools::MdbColumn {
        self.raw
    }

    pub(super) fn name_ptr(&self) -> *mut c_char {
        self.name.as_ptr().cast_mut()
    }

    pub(super) fn col_type(&self) -> i32 {
        self.col_type
    }
}

pub(super) struct RawBuffer {
    data: Box<[u8]>,
}

impl RawBuffer {
    pub(super) fn new(size: usize) -> Self {
        Self {
            data: vec![0; size].into_boxed_slice(),
        }
    }

    pub(super) fn as_mut_c_char(&mut self) -> *mut c_char {
        self.data.as_mut_ptr().cast::<c_char>()
    }

    pub(super) fn as_c_char(&self) -> *const c_char {
        self.data.as_ptr().cast::<c_char>()
    }

    pub(super) fn as_mut_c_void(&mut self) -> *mut c_void {
        self.data.as_mut_ptr().cast::<c_void>()
    }

    pub(super) unsafe fn bind_by_name(
        &mut self,
        table: *mut MdbTableDef,
        name: *mut c_char,
        len: Option<&mut i32>,
    ) -> i32 {
        let len_ptr = len.map_or(std::ptr::null_mut(), std::ptr::from_mut);
        mdb_bind_column_by_name(table, name, self.as_mut_c_void(), len_ptr)
    }

    pub(super) unsafe fn bind_by_cstr(
        &mut self,
        table: *mut MdbTableDef,
        name: &CStr,
        len: Option<&mut i32>,
    ) -> i32 {
        self.bind_by_name(table, name.as_ptr().cast_mut(), len)
    }

    pub(super) fn as_c_void(&self) -> *const c_void {
        self.data.as_ptr().cast::<c_void>()
    }

    pub(super) fn as_mut_bytes(&mut self) -> &mut [u8] {
        &mut self.data
    }

    pub(super) fn is_empty_cstr(&self) -> bool {
        self.data.first().copied().unwrap_or(0) == 0
    }
}

pub(super) struct MutCString {
    bytes: Vec<u8>,
}

impl MutCString {
    pub(super) fn new(s: &str) -> Self {
        let mut bytes = Vec::with_capacity(s.len() + 1);
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
        Self { bytes }
    }

    pub(super) fn as_mut_c_char(&mut self) -> *mut c_char {
        self.bytes.as_mut_ptr().cast::<c_char>()
    }
}

pub(super) fn cstring_ptr_or_null(value: &Option<CString>) -> *mut c_char {
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), |s| s.as_ptr().cast_mut())
}

pub(super) trait CStrByte: Copy {
    fn nul() -> Self;
    fn from_byte(b: u8) -> Self;
    fn is_nul(self) -> bool;
}

impl CStrByte for u8 {
    fn nul() -> Self {
        0
    }

    fn from_byte(b: u8) -> Self {
        b
    }

    fn is_nul(self) -> bool {
        self == 0
    }
}

impl CStrByte for c_char {
    fn nul() -> Self {
        0
    }

    fn from_byte(b: u8) -> Self {
        b as c_char
    }

    fn is_nul(self) -> bool {
        self == 0
    }
}

pub(super) fn cstr_copy<T: CStrByte>(dst: &mut [T], src: &[u8]) {
    for (i, &b) in src.iter().enumerate() {
        dst[i] = T::from_byte(b);
    }
    dst[src.len()] = T::nul();
}

pub(super) fn cstr_append<T: CStrByte>(dst: &mut [T], src: &[u8]) {
    let dlen = dst.iter().position(|&b| b.is_nul()).unwrap_or(dst.len());
    for (i, &b) in src.iter().enumerate() {
        dst[dlen + i] = T::from_byte(b);
    }
    dst[dlen + src.len()] = T::nul();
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
