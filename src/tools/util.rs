use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_void};

use crate::libmdb::data::{
    mdb_bind_column, mdb_bind_column_by_name, mdb_col_bound_len, mdb_col_bound_ptr,
};
use crate::libmdb::fakeglib::{c_str_bytes, c_str_bytes_with_nul};
use crate::libmdb::table::mdb_column;
use crate::mdbtools::{MdbColumn, MdbTableDef};
use crate::safe::Column;

/// View over each column's owned output buffer. Binding a column makes it
/// allocate its own `bind_size` buffer (filled on each fetch); this helper just
/// captures the column pointers and reads them back.
pub(super) struct BindBuffers {
    count: usize,
    bind_size: usize,
    cols: Vec<*mut MdbColumn>,
}

impl BindBuffers {
    pub(super) fn new(columns: usize, bind_size: usize) -> Self {
        Self {
            count: columns,
            bind_size,
            cols: Vec::with_capacity(columns),
        }
    }

    pub(super) unsafe fn bind_all(&mut self, table: &mut MdbTableDef) -> Result<(), i32> {
        self.cols.clear();
        for idx in 0..self.count {
            let ret = mdb_bind_column(table, idx as i32 + 1, self.bind_size);
            if ret == -1 {
                return Err(idx as i32 + 1);
            }
            self.cols.push(mdb_column(&table.columns, idx));
        }
        Ok(())
    }

    pub(super) unsafe fn bind_all_values_only(
        &mut self,
        table: *mut MdbTableDef,
    ) -> Result<(), i32> {
        self.bind_all(&mut *table)
    }

    pub(super) fn len(&self, idx: usize) -> i32 {
        unsafe { mdb_col_bound_len(&*self.cols[idx]) }
    }

    pub(super) fn is_null(&self, idx: usize) -> bool {
        self.len(idx) == 0
    }

    pub(super) fn value_as_c_char(&self, idx: usize) -> *const c_char {
        unsafe { mdb_col_bound_ptr(&*self.cols[idx]) }
    }

    /// The bound column's full owned output buffer (NUL-terminated, filled on
    /// each fetch). Safe-slice equivalent of `value_as_c_char`.
    pub(super) fn value_bytes(&self, idx: usize) -> &[u8] {
        unsafe { &(*self.cols[idx]).bound_value }
    }
}

pub(super) struct OutputColumn {
    raw: *mut crate::mdbtools::MdbColumn,
    /// Owned, NUL-terminated column name, for handing a C pointer to raw calls.
    name: Vec<u8>,
    col_type: i32,
}

impl OutputColumn {
    pub(super) fn from_column(col: &Column<'_>) -> Self {
        let mut name = col.name().as_bytes().to_vec();
        name.push(0);
        Self {
            raw: col.as_raw(),
            name,
            col_type: col.col_type(),
        }
    }

    pub(super) fn raw(&self) -> *mut crate::mdbtools::MdbColumn {
        self.raw
    }

    /// The owned, NUL-terminated column name as a byte slice.
    pub(super) fn name_bytes(&self) -> &[u8] {
        &self.name
    }

    pub(super) fn col_type(&self) -> i32 {
        self.col_type
    }
}

/// Dual-mode byte buffer used by the tools. Two roles:
///  - **scratch builder**: an owned buffer the tool writes into (`cstr_copy`,
///    `cstr_append`); used unbound (e.g. queries.rs SQL assembly).
///  - **bound column**: after `bind_by_*`, all reads/writes delegate to the
///    bound column's owned output buffer (filled per fetch), so the tool sees
///    the current row's value.
pub(super) struct RawBuffer {
    data: Box<[u8]>,
    /// When `Some`, this buffer aliases a bound column's owned storage.
    col: Option<std::ptr::NonNull<MdbColumn>>,
}

impl RawBuffer {
    pub(super) fn new(size: usize) -> Self {
        Self {
            data: vec![0; size].into_boxed_slice(),
            col: None,
        }
    }

    pub(super) fn as_mut_c_char(&mut self) -> *mut c_char {
        self.as_mut_bytes().as_mut_ptr().cast::<c_char>()
    }

    pub(super) fn as_c_char(&self) -> *const c_char {
        self.as_bytes().as_ptr().cast::<c_char>()
    }

    pub(super) fn as_mut_c_void(&mut self) -> *mut c_void {
        self.as_mut_bytes().as_mut_ptr().cast::<c_void>()
    }

    unsafe fn capture(&mut self, table: *mut MdbTableDef, ret: i32) -> i32 {
        self.col = if ret >= 1 {
            std::ptr::NonNull::new(mdb_column(&(*table).columns, (ret - 1) as usize))
        } else {
            None
        };
        ret
    }

    pub(super) unsafe fn bind_by_name(
        &mut self,
        table: *mut MdbTableDef,
        name: &[u8],
        _len: Option<&mut i32>,
    ) -> i32 {
        let ret = mdb_bind_column_by_name(&mut *table, name, self.data.len());
        self.capture(table, ret)
    }

    pub(super) unsafe fn bind_by_cstr(
        &mut self,
        table: *mut MdbTableDef,
        name: &CStr,
        len: Option<&mut i32>,
    ) -> i32 {
        self.bind_by_name(table, name.to_bytes(), len)
    }

    pub(super) unsafe fn bind_by_bytes(
        &mut self,
        table: *mut MdbTableDef,
        name: &[u8],
        len: Option<&mut i32>,
    ) -> i32 {
        self.bind_by_name(table, name, len)
    }

    pub(super) fn as_c_void(&self) -> *const c_void {
        self.as_bytes().as_ptr().cast::<c_void>()
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        match self.col {
            None => &self.data,
            Some(col) => unsafe { &col.as_ref().bound_value },
        }
    }

    pub(super) fn as_mut_bytes(&mut self) -> &mut [u8] {
        match self.col {
            None => &mut self.data,
            Some(mut col) => unsafe { &mut col.as_mut().bound_value },
        }
    }

    /// Number of value bytes the most recent fetch wrote into a bound column.
    pub(super) fn bound_len(&self) -> i32 {
        match self.col {
            None => 0,
            Some(col) => unsafe { mdb_col_bound_len(col.as_ref()) },
        }
    }

    /// Overwrite a bound column's value with `bytes` (NUL-terminated) and set
    /// its length, e.g. before `mdb_update_row`.
    pub(super) fn set_value(&mut self, bytes: &[u8]) {
        let buf = self.as_mut_bytes();
        let n = bytes.len().min(buf.len().saturating_sub(1));
        buf[..n].copy_from_slice(&bytes[..n]);
        buf[n] = 0;
        if let Some(mut col) = self.col {
            unsafe {
                col.as_mut().bound_len = n as i32;
            }
        }
    }

    pub(super) fn is_empty_cstr(&self) -> bool {
        self.as_bytes().first().copied().unwrap_or(0) == 0
    }
}

/// Pointer to an optional owned, NUL-terminated byte buffer (or NULL). The
/// caller must ensure each `Vec<u8>` ends in a `0` so the pointer is a valid
/// C string for the downstream raw call.
pub(super) fn vec_ptr_or_null(value: &Option<Vec<u8>>) -> *mut c_char {
    value
        .as_ref()
        .map_or(std::ptr::null_mut(), |v| v.as_ptr().cast::<c_char>().cast_mut())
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
    c_str_bytes(p)
}

pub(super) unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    c_str_bytes(p)
}

pub(super) unsafe fn cstr_len(p: *const c_char) -> usize {
    cstr_bytes(p).len()
}

pub(super) unsafe fn write_cstr(w: &mut dyn Write, p: *const c_char) {
    if p.is_null() {
        return;
    }
    let _ = w.write_all(c_str_bytes(p));
}

/// Write an owned, NUL-terminated byte buffer up to (but excluding) the first
/// NUL — the safe-slice equivalent of `write_cstr(w, buf.as_ptr())`.
pub(super) fn write_cstr_bytes(w: &mut dyn Write, buf: &[u8]) {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let _ = w.write_all(&buf[..end]);
}
