//! SQLGetData conversions. Decode exact values before choosing the destination
//! type so decimal-to-integer conversions never go through floating point.
use super::*;

struct Exact {
    magnitude: u128,
    negative: bool,
    precision: u8,
    scale: u8,
}

impl Exact {
    fn read(col: &MdbColumn, raw: &[u8]) -> Option<Self> {
        let (precision, scale) = exact_info(col)?;
        let (negative, magnitude) = match col.col_type {
            MDB_MONEY => {
                let v = i64::from_le_bytes(raw.get(..8)?.try_into().ok()?);
                (v < 0, u128::from(v.unsigned_abs()))
            }
            MDB_NUMERIC => {
                let mut n = 0u128;
                for chunk in raw.get(1..17)?.as_chunks::<4>().0 {
                    n = (n << 32) | u128::from(u32::from_le_bytes(*chunk));
                }
                (raw[0] & 128 != 0, n)
            }
            _ => return None,
        };
        if !(0..=38).contains(&scale) {
            return None;
        }
        Some(Self {
            magnitude,
            negative,
            precision: precision.try_into().ok()?,
            scale: scale as u8,
        })
    }

    fn text(&self) -> Vec<u8> {
        let mut s = format!(
            "{:0width$}",
            self.magnitude,
            width = self.scale as usize + 1
        );
        if self.scale > 0 {
            s.insert(s.len() - self.scale as usize, '.')
        }
        if self.negative {
            s.insert(0, '-')
        }
        s.into_bytes()
    }

    unsafe fn write(
        &self,
        stmt: &mut _hstmt,
        kind: i16,
        out: SQLPOINTER,
        cap: isize,
        len: *mut isize,
    ) -> SQLRETURN {
        match kind {
            SQL_C_CHAR | SQL_C_WCHAR => copy_text(stmt, &self.text(), kind, out, cap, len),
            SQL_C_NUMERIC => write_scalar(
                out,
                len,
                SQL_NUMERIC_STRUCT {
                    precision: self.precision,
                    scale: self.scale as i8,
                    sign: u8::from(!self.negative),
                    val: self.magnitude.to_le_bytes(),
                },
            ),
            SQL_C_FLOAT | SQL_C_DOUBLE => {
                let f = self.magnitude as f64 / 10f64.powi(i32::from(self.scale));
                let f = if self.negative { -f } else { f };
                if kind == SQL_C_FLOAT {
                    write_scalar(out, len, f as f32)
                } else {
                    write_scalar(out, len, f)
                }
            }
            SQL_C_BINARY | SQL_C_BIT => statement_error(stmt, "HYC00", "Conversion not supported"),
            _ => {
                let divisor = 10u128.pow(u32::from(self.scale));
                let Ok(integer) = i128::try_from(self.magnitude / divisor) else {
                    return statement_error(stmt, "22003", "Numeric value out of range");
                };
                let ret = write_integer(
                    stmt,
                    if self.negative { -integer } else { integer },
                    kind,
                    out,
                    len,
                );
                if ret == SQL_SUCCESS && !self.magnitude.is_multiple_of(divisor) {
                    statement_error(stmt, "01S07", "Fractional truncation");
                    SQL_SUCCESS_WITH_INFO
                } else {
                    ret
                }
            }
        }
    }
}

unsafe fn write_scalar<T>(out: SQLPOINTER, len: *mut isize, value: T) -> SQLRETURN {
    out.cast::<T>().write_unaligned(value);
    if !len.is_null() {
        len.write_unaligned(size_of::<T>() as isize)
    }
    SQL_SUCCESS
}

unsafe fn write_integer(
    stmt: &mut _hstmt,
    v: i128,
    kind: i16,
    out: SQLPOINTER,
    len: *mut isize,
) -> SQLRETURN {
    macro_rules! put {
        ($t:ty) => {
            match <$t>::try_from(v) {
                Ok(n) => write_scalar(out, len, n),
                Err(_) => statement_error(stmt, "22003", "Numeric value out of range"),
            }
        };
    }
    match kind {
        SQL_C_TINYINT | SQL_C_STINYINT => put!(i8),
        SQL_C_BIT if v == 0 || v == 1 => put!(u8),
        SQL_C_UTINYINT => put!(u8),
        SQL_C_SHORT | SQL_C_SSHORT => put!(i16),
        SQL_C_USHORT => put!(u16),
        SQL_C_LONG | SQL_C_SLONG => put!(i32),
        SQL_C_ULONG => put!(u32),
        SQL_C_SBIGINT => put!(i64),
        SQL_C_UBIGINT => put!(u64),
        _ => statement_error(stmt, "07006", "Restricted data type attribute violation"),
    }
}

unsafe fn copy_text(
    stmt: &mut _hstmt,
    v: &[u8],
    kind: i16,
    out: SQLPOINTER,
    cap: isize,
    len: *mut isize,
) -> SQLRETURN {
    let start = stmt.pos as usize;
    let (total, copied, width) = if kind == SQL_C_WCHAR {
        let units: Vec<u16> = String::from_utf8_lossy(v).encode_utf16().collect();
        let Some(rest) = units.get(start..) else {
            return SQL_NO_DATA;
        };
        (
            rest.len(),
            write_wide(out.cast(), cap as usize / 2, rest),
            2,
        )
    } else {
        let Some(rest) = v.get(start..) else {
            return SQL_NO_DATA;
        };
        let n = rest.len().min((cap as usize).saturating_sub(1));
        if cap > 0 {
            std::ptr::copy_nonoverlapping(rest.as_ptr(), out.cast(), n);
            *out.cast::<u8>().add(n) = 0;
        }
        (rest.len(), n, 1)
    };
    if !len.is_null() {
        len.write_unaligned((total * width) as isize)
    }
    if copied < total || (cap as usize) < width {
        stmt.pos += copied as i32;
        statement_error(stmt, "01004", "String data, right truncated");
        SQL_SUCCESS_WITH_INFO
    } else {
        stmt.pos = -1;
        SQL_SUCCESS
    }
}

pub(super) unsafe fn get_data(
    stmt: &mut _hstmt,
    n: u16,
    mut kind: i16,
    out: SQLPOINTER,
    cap: isize,
    len: *mut isize,
) -> SQLRETURN {
    if !stmt.positioned {
        return statement_error(stmt, "24000", "Cursor is not positioned on a row");
    }
    let sql = &mut *stmt.sql;
    let Some(idx) = result_index(sql, n) else {
        return statement_error(stmt, "07009", "Invalid descriptor index");
    };
    let (Some(mdb), Some(t)) = (sql.mdb.as_deref_mut(), sql.cur_table.as_deref_mut()) else {
        return statement_error(stmt, "24000", "No result set");
    };
    let col = &mut t.columns[idx];
    if out.is_null() {
        return statement_error(stmt, "HY009", "Missing output buffer");
    }
    if cap < 0 {
        return statement_error(stmt, "HY090", "Invalid buffer length");
    }
    if i32::from(n) != stmt.icol {
        stmt.icol = i32::from(n);
        stmt.pos = 0
    }
    if stmt.pos < 0 {
        return SQL_NO_DATA;
    }
    if col.cur_value_is_null != 0 {
        if len.is_null() {
            return statement_error(
                stmt,
                "22002",
                "Indicator variable required but not supplied",
            );
        }
        len.write_unaligned(SQL_NULL_DATA);
        return SQL_SUCCESS;
    }
    if kind == SQL_ARD_TYPE {
        let Some(c) = stmt
            .bind_columns
            .iter()
            .find(|c| c.column_number == i32::from(n))
        else {
            return statement_error(stmt, "07009", "Invalid descriptor index");
        };
        kind = c.column_bindtype as i16;
    }
    if kind == SQL_C_DEFAULT {
        kind = match col.col_type {
            MDB_BYTE => SQL_C_UTINYINT,
            MDB_OLE | MDB_BINARY => SQL_C_BINARY,
            _ => default_c_type(_odbc_get_client_type(col)),
        };
    }
    if col.col_type == MDB_BOOL {
        let value = col.cur_value_len == 0;
        return if matches!(kind, SQL_C_CHAR | SQL_C_WCHAR) {
            copy_text(stmt, if value { b"1" } else { b"0" }, kind, out, cap, len)
        } else {
            write_integer(stmt, i128::from(value), kind, out, len)
        };
    }
    let off = col.cur_value_start;
    let Some(raw) = mdb
        .pg_buf
        .get(..mdb.fmt.pg_size as usize)
        .and_then(|b| b.get(off as usize..))
        .and_then(|b| b.get(..col.cur_value_len as usize))
    else {
        return statement_error(stmt, "HY000", "Invalid column value");
    };
    if matches!(col.col_type, MDB_NUMERIC | MDB_MONEY) {
        return match Exact::read(col, raw) {
            Some(v) => v.write(stmt, kind, out, cap, len),
            None => statement_error(stmt, "HY000", "Invalid exact numeric value"),
        };
    }
    if matches!(kind, SQL_C_CHAR | SQL_C_WCHAR) {
        let page = mdb.pg_buf;
        let v = mdb_col_to_string(mdb, &page, off, col.col_type, col.cur_value_len);
        if let Some(msg) = &mdb.read_error {
            return statement_error(stmt, "HY000", msg);
        }
        return copy_text(stmt, &v, kind, out, cap, len);
    }
    match col.col_type {
        MDB_BYTE | MDB_INT | MDB_LONGINT => {
            let value = match col.col_type {
                MDB_BYTE => i128::from(mdb_get_byte(&mdb.pg_buf, off)),
                MDB_INT => i128::from(mdb_get_int16(&mdb.pg_buf, off) as i16),
                _ => i128::from(mdb_get_int32(&mdb.pg_buf, off) as i32),
            };
            write_integer(stmt, value, kind, out, len)
        }
        MDB_FLOAT | MDB_DOUBLE => {
            let v = if col.col_type == MDB_FLOAT {
                f64::from(mdb_get_single(&mdb.pg_buf, off))
            } else {
                mdb_get_double(&mdb.pg_buf, off)
            };
            match kind {
                SQL_C_FLOAT => write_scalar(out, len, v as f32),
                SQL_C_DOUBLE => write_scalar(out, len, v),
                _ => statement_error(stmt, "HYC00", "Unsupported floating-point conversion"),
            }
        }
        MDB_DATETIME => {
            let mut tm = Tm::default();
            mdb_date_to_tm(mdb_get_double(&mdb.pg_buf, off), &mut tm);
            let year = (tm.tm_year + 1900) as i16;
            let month = (tm.tm_mon + 1) as u16;
            let day = tm.tm_mday as u16;
            let hour = tm.tm_hour as u16;
            let minute = tm.tm_min as u16;
            let second = tm.tm_sec as u16;
            match kind {
                SQL_C_DATE | SQL_C_TYPE_DATE => {
                    write_scalar(out, len, DATE_STRUCT { year, month, day })
                }
                SQL_C_TIME | SQL_C_TYPE_TIME => write_scalar(
                    out,
                    len,
                    TIME_STRUCT {
                        hour,
                        minute,
                        second,
                    },
                ),
                SQL_C_TIMESTAMP | SQL_C_TYPE_TIMESTAMP => write_scalar(
                    out,
                    len,
                    TIMESTAMP_STRUCT {
                        year,
                        month,
                        day,
                        hour,
                        minute,
                        second,
                        fraction: 0,
                    },
                ),
                _ => statement_error(stmt, "07006", "Unsupported date conversion"),
            }
        }
        MDB_BINARY | MDB_OLE if kind == SQL_C_BINARY => {
            let start = stmt.pos as usize;
            if start == 0 {
                let bytes = if col.col_type == MDB_OLE {
                    if col.bound_value.len() < MDB_MEMO_OVERHEAD as usize {
                        return statement_error(stmt, "HY000", "Missing OLE descriptor");
                    }
                    // The low-level OLE reader uses the bound descriptor as scratch.
                    // Restore it so selecting the same column twice still works.
                    let Some(header) = raw.first_chunk::<{ MDB_MEMO_OVERHEAD as usize }>() else {
                        return statement_error(stmt, "HY000", "Invalid OLE descriptor");
                    };
                    col.bound_value[..header.len()].copy_from_slice(header);
                    let data = mdb_ole_read_full(mdb, col);
                    if let Some(msg) = &mdb.read_error {
                        return statement_error(stmt, "HY000", msg);
                    }
                    data
                } else {
                    raw.to_vec()
                };
                stmt.ole_data = bytes;
            }
            let Some(rest) = stmt.ole_data.get(start..) else {
                return SQL_NO_DATA;
            };
            let remaining = rest.len();
            let count = remaining.min(cap as usize);
            if !len.is_null() {
                len.write_unaligned(remaining as isize)
            }
            std::ptr::copy_nonoverlapping(rest.as_ptr(), out.cast(), count);
            if count < remaining {
                stmt.pos += count as i32;
                statement_error(stmt, "01004", "Binary data, right truncated");
                SQL_SUCCESS_WITH_INFO
            } else {
                stmt.pos = -1;
                stmt.ole_data = Vec::new();
                SQL_SUCCESS
            }
        }
        _ => statement_error(stmt, "07006", "Unsupported conversion"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_numeric_limb_order() {
        let col = MdbColumn {
            col_type: MDB_NUMERIC,
            col_scale: 28,
            col_prec: 3,
            ..Default::default()
        };
        let value = 1234567890123456789012345678u128;
        let mut raw = vec![0x80];
        for i in (0..4).rev() {
            raw.extend(((value >> (i * 32)) as u32).to_le_bytes())
        }
        let n = Exact::read(&col, &raw).unwrap();
        assert_eq!(n.magnitude, value);
        assert_eq!(n.text(), b"-1234567890123456789012345.678");
        assert!(Exact::read(&col, &raw[..16]).is_none());
    }
}
