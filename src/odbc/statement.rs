//! ODBC statement attributes and by-reference parameter bindings.
use super::*;

pub(crate) fn statement_error(stmt: &mut _hstmt, state: &str, msg: &str) -> SQLRETURN {
    stmt.sqlState.fill(0);
    for (d, b) in stmt.sqlState.iter_mut().zip(state.bytes()) {
        *d = b as c_char
    }
    write_last_error(&mut stmt.lastError, msg);
    SQL_ERROR
}

fn attr_value(stmt: &_hstmt, attr: i32) -> Option<(usize, bool)> {
    Some(match attr {
        SQL_ATTR_CURSOR_TYPE => (SQL_CURSOR_FORWARD_ONLY, false),
        SQL_ATTR_CONCURRENCY => (SQL_CONCUR_READ_ONLY, false),
        SQL_ATTR_CURSOR_SCROLLABLE => (SQL_NONSCROLLABLE, false),
        SQL_ATTR_CURSOR_SENSITIVITY => (SQL_INSENSITIVE, false),
        SQL_ATTR_ROW_ARRAY_SIZE | SQL_ROWSET_SIZE => (1, true),
        SQL_ATTR_QUERY_TIMEOUT | SQL_ATTR_ASYNC_ENABLE | SQL_ATTR_USE_BOOKMARKS => (0, false),
        SQL_ATTR_MAX_ROWS | SQL_ATTR_MAX_LENGTH | SQL_ATTR_KEYSET_SIZE => (0, true),
        SQL_ATTR_RETRIEVE_DATA => (SQL_RD_ON, false),
        SQL_ATTR_NOSCAN => (stmt.noscan, false),
        SQL_ATTR_ROW_BIND_TYPE => (stmt.row_bind_type, true),
        SQL_ATTR_METADATA_ID => (stmt.metadata_id, false),
        SQL_ATTR_ROW_NUMBER => (stmt.rows_affected as usize, true),
        _ => return None,
    })
}

/// # Safety
/// The statement must be live and exclusively accessible.
pub unsafe fn SQLSetStmtAttr(
    handle: SQLHSTMT,
    attr: SQLINTEGER,
    value: SQLPOINTER,
    _len: SQLINTEGER,
) -> SQLRETURN {
    let Some(stmt) = handle.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    let value = value as usize;
    match attr {
        SQL_ATTR_NOSCAN => stmt.noscan = value,
        SQL_ATTR_ROW_BIND_TYPE => stmt.row_bind_type = value,
        SQL_ATTR_METADATA_ID => stmt.metadata_id = value,
        SQL_ATTR_CURSOR_SENSITIVITY if value == SQL_UNSPECIFIED => {}
        SQL_ATTR_ROW_NUMBER => return statement_error(stmt, "HYC00", "Row number is read-only"),
        _ => {
            let Some((actual, _)) = attr_value(stmt, attr) else {
                return statement_error(stmt, "HYC00", "Unsupported statement attribute");
            };
            if actual != value {
                if matches!(attr, SQL_ATTR_ASYNC_ENABLE | SQL_ATTR_USE_BOOKMARKS) {
                    return statement_error(stmt, "HYC00", "Unsupported statement attribute");
                }
                statement_error(
                    stmt,
                    "01S02",
                    &format!("Option value changed: {attr} set to {actual}"),
                );
                return SQL_SUCCESS_WITH_INFO;
            }
        }
    }
    SQL_SUCCESS
}

/// # Safety
/// The statement must be live. Non-null outputs must be writable and sized
/// for the attribute (SQLULEN for sizes and row numbers, SQLUINTEGER otherwise).
pub unsafe fn SQLGetStmtAttr(
    handle: SQLHSTMT,
    attr: SQLINTEGER,
    value: SQLPOINTER,
    _len: SQLINTEGER,
    len: *mut SQLINTEGER,
) -> SQLRETURN {
    let Some(stmt) = handle.cast::<_hstmt>().as_mut() else {
        return SQL_INVALID_HANDLE;
    };
    if matches!(
        attr,
        SQL_ATTR_APP_ROW_DESC
            | SQL_ATTR_APP_PARAM_DESC
            | SQL_ATTR_IMP_ROW_DESC
            | SQL_ATTR_IMP_PARAM_DESC
    ) {
        return SQL_ERROR;
    }
    let Some((actual, is_len)) = attr_value(stmt, attr) else {
        return statement_error(stmt, "HYC00", "Unsupported statement attribute");
    };
    if !value.is_null() {
        if is_len {
            value.cast::<usize>().write_unaligned(actual);
        } else {
            value.cast::<u32>().write_unaligned(actual as u32);
        }
    }
    if !len.is_null() {
        *len = if is_len {
            size_of::<SQLULEN>()
        } else {
            size_of::<SQLUINTEGER>()
        } as i32;
    }
    SQL_SUCCESS
}

pub(super) fn default_c_type(sql_type: SQLSMALLINT) -> SQLSMALLINT {
    match sql_type {
        SQL_INTEGER => SQL_C_SLONG,
        SQL_SMALLINT => SQL_C_SSHORT,
        SQL_TINYINT => SQL_C_STINYINT,
        SQL_BIGINT => SQL_C_SBIGINT,
        SQL_BIT => SQL_C_BIT,
        SQL_REAL => SQL_C_FLOAT,
        SQL_FLOAT | SQL_DOUBLE => SQL_C_DOUBLE,
        SQL_TYPE_DATE | SQL_DATE => SQL_C_TYPE_DATE,
        SQL_TYPE_TIME | SQL_TIME => SQL_C_TYPE_TIME,
        SQL_TYPE_TIMESTAMP | SQL_TIMESTAMP => SQL_C_TYPE_TIMESTAMP,
        SQL_WCHAR | SQL_WVARCHAR | SQL_WLONGVARCHAR => SQL_C_WCHAR,
        _ => SQL_C_CHAR,
    }
}

pub(super) unsafe fn count_params(stmt: &_hstmt) -> usize {
    mdb_sql_count_params(&stmt.query)
}

type ParamError = (&'static str, &'static str);
unsafe fn set_param(sql: &mut MdbSQL, n: i32, p: _sql_param_info) -> Result<(), ParamError> {
    let ind = if p.len_ind.is_null() {
        SQL_NTS as SQLLEN
    } else {
        p.len_ind.read_unaligned()
    };
    if ind == SQL_DATA_AT_EXEC || ind <= SQL_LEN_DATA_AT_EXEC_OFFSET {
        return Err(("HYC00", "data at execution is not supported"));
    }
    let v = p.value;
    if ind != SQL_NULL_DATA && v.is_null() {
        return Err(("HY009", "no value buffer"));
    }
    macro_rules! read {
        ($t:ty) => {
            v.cast::<$t>().read_unaligned()
        };
    }
    let rc = if ind == SQL_NULL_DATA {
        mdb_sql_set_param_null(sql, n)
    } else {
        match p.c_type {
            SQL_C_CHAR | SQL_C_WCHAR => {
                let invalid = ("HY090", "invalid parameter length");
                let nts = ind == SQL_NTS as SQLLEN;
                if !nts && (ind < 0 || p.buffer_length > 0 && ind > p.buffer_length) {
                    return Err(invalid);
                }
                if p.c_type == SQL_C_CHAR {
                    let b = if nts {
                        c_str_bytes(v.cast())
                    } else {
                        std::slice::from_raw_parts(v.cast::<u8>(), ind as usize)
                    };
                    mdb_sql_set_param_string(sql, n, b)
                } else {
                    if !nts && ind % 2 != 0 {
                        return Err(invalid);
                    }
                    let ptr = v.cast::<u16>();
                    let mut units = Vec::new();
                    while nts || units.len() < ind as usize / 2 {
                        let unit = ptr.add(units.len()).read_unaligned();
                        if nts && unit == 0 {
                            break;
                        }
                        units.push(unit);
                    }
                    mdb_sql_set_param_string(sql, n, String::from_utf16_lossy(&units).as_bytes())
                }
            }
            SQL_C_LONG | SQL_C_SLONG => mdb_sql_set_param_int(sql, n, i64::from(read!(i32))),
            SQL_C_ULONG => mdb_sql_set_param_int(sql, n, i64::from(read!(u32))),
            SQL_C_SHORT | SQL_C_SSHORT => mdb_sql_set_param_int(sql, n, i64::from(read!(i16))),
            SQL_C_USHORT => mdb_sql_set_param_int(sql, n, i64::from(read!(u16))),
            SQL_C_TINYINT | SQL_C_STINYINT => mdb_sql_set_param_int(sql, n, i64::from(read!(i8))),
            SQL_C_UTINYINT => mdb_sql_set_param_int(sql, n, i64::from(read!(u8))),
            SQL_C_BIT => mdb_sql_set_param_int(sql, n, i64::from(read!(u8) != 0)),
            SQL_C_SBIGINT => mdb_sql_set_param_int(sql, n, read!(i64)),
            SQL_C_UBIGINT => {
                let v = read!(u64);
                if let Ok(i) = i64::try_from(v) {
                    mdb_sql_set_param_int(sql, n, i)
                } else {
                    mdb_sql_set_param_double(sql, n, v as f64)
                }
            }
            SQL_C_DOUBLE => mdb_sql_set_param_double(sql, n, read!(f64)),
            SQL_C_FLOAT => mdb_sql_set_param_double(sql, n, f64::from(read!(f32))),
            SQL_C_DATE | SQL_C_TYPE_DATE | SQL_C_TIME | SQL_C_TYPE_TIME | SQL_C_TIMESTAMP
            | SQL_C_TYPE_TIMESTAMP => {
                let (y, m, d, h, mi, s) = match p.c_type {
                    SQL_C_DATE | SQL_C_TYPE_DATE => {
                        let v = read!(DATE_STRUCT);
                        (v.year, v.month, v.day, 0, 0, 0)
                    }
                    SQL_C_TIME | SQL_C_TYPE_TIME => {
                        let v = read!(TIME_STRUCT);
                        (1899, 12, 30, v.hour, v.minute, v.second)
                    }
                    _ => {
                        let v = read!(TIMESTAMP_STRUCT);
                        (v.year, v.month, v.day, v.hour, v.minute, v.second)
                    }
                };
                let days = match m {
                    2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
                    2 => 28,
                    4 | 6 | 9 | 11 => 30,
                    _ => 31,
                };
                if !(1..=9999).contains(&y)
                    || !(1..=12).contains(&m)
                    || !(1..=days).contains(&d)
                    || h > 23
                    || mi > 59
                    || s > 61
                {
                    return Err(("22008", "invalid date or time"));
                }
                let tm = Tm {
                    tm_year: i32::from(y) - 1900,
                    tm_mon: i32::from(m) - 1,
                    tm_mday: d.into(),
                    tm_hour: h.into(),
                    tm_min: mi.into(),
                    tm_sec: s.into(),
                    ..Default::default()
                };
                mdb_sql_set_param_date(sql, n, &tm)
            }
            _ => return Err(("HYC00", "C type not supported")),
        }
    };
    if rc != 0 {
        Err(("22018", "invalid value"))
    } else {
        Ok(())
    }
}

pub(super) unsafe fn set_params(stmt: &mut _hstmt) -> SQLRETURN {
    let sql = &mut *stmt.sql;
    mdb_sql_clear_params(sql);
    for i in 0..count_params(stmt) {
        let n = (i + 1) as i32;
        let Some(p) = stmt.params.get(i).copied().flatten() else {
            return statement_error(stmt, "07002", &format!("No value bound for parameter {n}"));
        };
        if let Err((state, msg)) = set_param(sql, n, p) {
            return statement_error(stmt, state, &format!("Parameter {n}: {msg}"));
        }
    }
    SQL_SUCCESS
}

pub(super) fn state_text(state: &[u8]) -> &'static str {
    match state {
        b"01004" => "String data, right truncated",
        b"01S02" => "Option value changed",
        b"01S07" => "Fractional truncation",
        b"07002" => "COUNT field incorrect",
        b"07006" => "Restricted data type attribute violation",
        b"07009" => "Invalid descriptor index",
        b"22002" => "Indicator variable required but not supplied",
        b"22003" => "Numeric value out of range",
        b"24000" => "Invalid cursor state",
        b"42000" => "Syntax error or access violation",
        b"HY009" => "Invalid use of null pointer",
        b"HY010" => "Function sequence error",
        b"HY090" => "Invalid string or buffer length",
        b"HY092" => "Invalid attribute/option identifier",
        b"HYC00" => "Optional feature not implemented",
        _ => "General error",
    }
}
