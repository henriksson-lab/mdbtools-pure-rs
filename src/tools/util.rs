use std::ffi::CStr;
use std::io::Write;
use std::os::raw::c_char;

use crate::libmdb::data::{
    mdb_bind_column, mdb_bind_column_by_name, mdb_col_bound_len,
};
use crate::libmdb::fakeglib::c_str_bytes;
use crate::libmdb::table::mdb_column;
use crate::mdbtools::{MdbColumn, MdbTableDef};
use crate::safe::Column;

/// View over each column's owned output buffer. Binding a column makes it
/// allocate its own `bind_size` buffer (filled on each fetch); this helper just
/// captures the column pointers and reads them back.
pub(super) struct BindBuffers {
    count: usize,
    bind_size: usize,
    /// Column indices (into the bound table's `columns`) captured at bind time;
    /// reads resolve the column through the caller-supplied `&MdbTableDef`
    /// (was a `Vec<*mut MdbColumn>` of raw aliases).
    cols: Vec<usize>,
}

impl BindBuffers {
    pub(super) fn new(columns: usize, bind_size: usize) -> Self {
        Self {
            count: columns,
            bind_size,
            cols: Vec::with_capacity(columns),
        }
    }

    pub(super) fn bind_all(&mut self, table: &mut MdbTableDef) -> Result<(), i32> {
        self.cols.clear();
        for idx in 0..self.count {
            let ret = mdb_bind_column(table, idx as i32 + 1, self.bind_size);
            if ret == -1 {
                return Err(idx as i32 + 1);
            }
            self.cols.push(idx);
        }
        Ok(())
    }

    pub(super) fn bind_all_values_only(
        &mut self,
        table: &mut MdbTableDef,
    ) -> Result<(), i32> {
        self.bind_all(table)
    }

    pub(super) fn len(&self, table: &MdbTableDef, idx: usize) -> i32 {
        mdb_col_bound_len(&table.columns[self.cols[idx]])
    }

    pub(super) fn is_null(&self, table: &MdbTableDef, idx: usize) -> bool {
        self.len(table, idx) == 0
    }

    /// The bound column's full owned output buffer (NUL-terminated, filled on
    /// each fetch).
    pub(super) fn value_bytes<'t>(&self, table: &'t MdbTableDef, idx: usize) -> &'t [u8] {
        &table.columns[self.cols[idx]].bound_value
    }
}

pub(super) struct OutputColumn {
    /// Owned, NUL-terminated column name, for handing a C pointer to raw calls.
    name: Vec<u8>,
    col_type: i32,
}

impl OutputColumn {
    pub(super) fn from_column(col: &Column<'_>) -> Self {
        let mut name = col.name().as_bytes().to_vec();
        name.push(0);
        Self {
            name,
            col_type: col.col_type(),
        }
    }

    /// The owned, NUL-terminated column name as a byte slice.
    pub(super) fn name_bytes(&self) -> &[u8] {
        &self.name
    }

    pub(super) fn col_type(&self) -> i32 {
        self.col_type
    }
}

/// Owned scratch byte buffer the tools write into (`cstr_copy`/`cstr_append`),
/// e.g. queries.rs SQL assembly. Was the unbound half of the old dual-mode
/// `RawBuffer`; split out so the bound half (`RawBuffer`) can resolve its column
/// through a table index instead of a raw `NonNull<MdbColumn>`.
pub(super) struct ScratchBuf {
    data: Box<[u8]>,
}

impl ScratchBuf {
    pub(super) fn new(size: usize) -> Self {
        Self {
            data: vec![0; size].into_boxed_slice(),
        }
    }

    pub(super) fn as_mut_bytes(&mut self) -> &mut [u8] {
        &mut self.data
    }

    pub(super) fn is_empty_cstr(&self) -> bool {
        self.data.first().copied().unwrap_or(0) == 0
    }

    /// The buffer contents up to (excluding) the first NUL.
    pub(super) fn cstr_slice(&self) -> &[u8] {
        let end = self.data.iter().position(|&b| b == 0).unwrap_or(self.data.len());
        &self.data[..end]
    }
}

/// A buffer bound to a table column: after `bind_by_*`, reads/writes delegate to
/// the bound column's owned per-fetch output buffer (so the tool sees the
/// current row's value). The column is identified by its index into the bound
/// table's `columns` (was a `NonNull<MdbColumn>` alias); every accessor resolves
/// it through a caller-supplied `&MdbTableDef`. `col` is `None` only if binding
/// failed, in which case reads fall back to the owned `data` buffer.
pub(super) struct RawBuffer {
    data: Box<[u8]>,
    col: Option<usize>,
}

impl RawBuffer {
    pub(super) fn new(size: usize) -> Self {
        Self {
            data: vec![0; size].into_boxed_slice(),
            col: None,
        }
    }

    fn capture(&mut self, ret: i32) -> i32 {
        self.col = if ret >= 1 { Some((ret - 1) as usize) } else { None };
        ret
    }

    pub(super) fn bind_by_name(
        &mut self,
        table: &mut MdbTableDef,
        name: &[u8],
        _len: Option<&mut i32>,
    ) -> i32 {
        let ret = mdb_bind_column_by_name(table, name, self.data.len());
        self.capture(ret)
    }

    pub(super) fn bind_by_cstr(
        &mut self,
        table: &mut MdbTableDef,
        name: &CStr,
        len: Option<&mut i32>,
    ) -> i32 {
        self.bind_by_name(table, name.to_bytes(), len)
    }

    pub(super) fn bind_by_bytes(
        &mut self,
        table: &mut MdbTableDef,
        name: &[u8],
        len: Option<&mut i32>,
    ) -> i32 {
        self.bind_by_name(table, name, len)
    }

    pub(super) fn as_bytes<'t>(&'t self, table: &'t MdbTableDef) -> &'t [u8] {
        match self.col {
            None => &self.data,
            Some(idx) => &table.columns[idx].bound_value,
        }
    }

    /// Number of value bytes the most recent fetch wrote into a bound column.
    pub(super) fn bound_len(&self, table: &MdbTableDef) -> i32 {
        match self.col {
            None => 0,
            Some(idx) => mdb_col_bound_len(&table.columns[idx]),
        }
    }

    /// Overwrite a bound column's value with `bytes` (NUL-terminated) and set
    /// its length, e.g. before `mdb_update_row`.
    pub(super) fn set_value(&mut self, table: &mut MdbTableDef, bytes: &[u8]) {
        let buf: &mut [u8] = match self.col {
            None => &mut self.data,
            Some(idx) => &mut table.columns[idx].bound_value,
        };
        let n = bytes.len().min(buf.len().saturating_sub(1));
        buf[..n].copy_from_slice(&bytes[..n]);
        buf[n] = 0;
        if let Some(idx) = self.col {
            table.columns[idx].bound_len = n as i32;
        }
    }

    pub(super) fn is_empty_cstr(&self, table: &MdbTableDef) -> bool {
        self.as_bytes(table).first().copied().unwrap_or(0) == 0
    }

    /// The buffer contents up to (excluding) the first NUL — the safe-slice
    /// equivalent of `c_str_bytes(self.as_c_char())`.
    pub(super) fn cstr_slice<'t>(&'t self, table: &'t MdbTableDef) -> &'t [u8] {
        let bytes = self.as_bytes(table);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        &bytes[..end]
    }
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

pub(super) unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    c_str_bytes(p)
}

pub(super) unsafe fn cstr_len(p: *const c_char) -> usize {
    cstr_bytes(p).len()
}

/// Write an owned, NUL-terminated byte buffer up to (but excluding) the first
/// NUL — the safe-slice equivalent of `write_cstr(w, buf.as_ptr())`.
pub(super) fn write_cstr_bytes(w: &mut dyn Write, buf: &[u8]) {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let _ = w.write_all(&buf[..end]);
}
