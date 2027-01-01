//! Catalog rows are packed as Access temp-table records. Fixed fields are
//! little-endian bytes and text is encoded using the connected database.
use super::*;

pub(super) fn column_nullability(col: &MdbColumn) -> SQLSMALLINT {
    if mdb_col_get_prop(col, b"Required").is_some_and(|s| s.starts_with(b"y")) {
        SQL_NO_NULLS
    } else {
        SQL_NULLABLE
    }
}

pub(super) fn exact_info(col: &MdbColumn) -> Option<(i32, i32)> {
    match col.col_type {
        MDB_MONEY => Some((19, 4)),
        // libmdb historically stores these two fields in reverse order.
        MDB_NUMERIC => Some((col.col_scale, col.col_prec)),
        _ => None,
    }
}

pub(super) fn result_index(sql: &MdbSQL, n: u16) -> Option<usize> {
    let out = sql.columns.get(n.checked_sub(1)? as usize)?;
    let table = sql.cur_table.as_ref()?;
    let i = out.col.or_else(|| {
        table
            .columns
            .iter()
            .position(|c| c.name_bytes().eq_ignore_ascii_case(out.name_bytes()))
    })?;
    (i < table.columns.len()).then_some(i)
}
pub(super) fn result_column(
    sql: &MdbSQL,
    n: u16,
) -> Option<(&MdbColumn, &MdbSQLColumn, &MdbTableDef)> {
    let idx = result_index(sql, n)?;
    let t = sql.cur_table.as_deref()?;
    Some((&t.columns[idx], &sql.columns[n as usize - 1], t))
}

pub(super) unsafe fn copy_attr(
    stmt: &mut _hstmt,
    value: &[u8],
    buf: SQLPOINTER,
    capacity: i16,
    len: *mut i16,
) -> SQLRETURN {
    if capacity < 0 {
        return statement_error(stmt, "HY090", "Invalid buffer length");
    }
    if !len.is_null() {
        *len = value.len().min(i16::MAX as usize) as i16
    }
    if !buf.is_null() {
        r_snprintf_raw_bytes(buf.cast(), capacity as usize, value);
        if value.len() >= capacity as usize {
            statement_error(stmt, "01004", "String data, right truncated");
            return SQL_SUCCESS_WITH_INFO;
        }
    }
    SQL_SUCCESS
}

pub(super) unsafe fn name_arg<'a>(p: *mut u8, len: i16) -> Result<Option<&'a [u8]>, &'static str> {
    if p.is_null() {
        return Ok(None);
    }
    if i32::from(len) == SQL_NTS {
        return Ok(Some(c_str_bytes(p.cast())));
    }
    if len < 0 {
        return Err("Invalid name length");
    }
    Ok(Some(cstr_prefix(std::slice::from_raw_parts(
        p,
        len as usize,
    ))))
}

fn binary(value: &[u8]) -> MdbField {
    let mut field = MdbField::default();
    mdb_fill_temp_field(&mut field, value, value.len() as i32, false, false, 0, 0);
    field
}
fn text(mdb: &mut MdbHandle, value: &[u8]) -> MdbField {
    let mut buf = [0; MDB_BIND_SIZE];
    let len = mdb_ascii2unicode(mdb, cstr_prefix(value), &mut buf);
    binary(&buf[..len.max(0) as usize])
}

fn append(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    fields: &[MdbField],
) -> Result<(), &'static str> {
    let mut row = [0; MDB_PGSIZE];
    let len = mdb_pack_row(mdb, table, &mut row, fields.len() as u32, fields);
    let Some(bytes) = row.get(..len as usize) else {
        return Err("Invalid catalog row");
    };
    if bytes.is_empty()
        || bytes.len() + mdb.fmt.row_count_offset as usize + 4 > mdb.fmt.pg_size as usize
    {
        return Err("Catalog row too large");
    }
    mdb_add_row_to_pg(mdb, table, bytes, len);
    table.num_rows += 1;
    Ok(())
}

pub(super) enum Catalog<'a> {
    Primary(&'a [u8]),
    Columns(Option<&'a [u8]>),
    Tables,
    Types(i16),
}
type Schema = &'static [(&'static [u8], i32, i32, bool)];
const PRIMARY: Schema = &[
    (b"TABLE_CAT", MDB_TEXT, 128, false),
    (b"TABLE_SCHEM", MDB_TEXT, 128, false),
    (b"TABLE_NAME", MDB_TEXT, 128, false),
    (b"COLUMN_NAME", MDB_TEXT, 128, false),
    (b"KEY_SEQ", MDB_INT, 0, true),
    (b"PK_NAME", MDB_TEXT, 128, false),
];
const COLUMNS: Schema = &[
    (b"TABLE_CAT", MDB_TEXT, 128, false),
    (b"TABLE_SCHEM", MDB_TEXT, 128, false),
    (b"TABLE_NAME", MDB_TEXT, 128, false),
    (b"COLUMN_NAME", MDB_TEXT, 128, false),
    (b"DATA_TYPE", MDB_INT, 0, true),
    (b"TYPE_NAME", MDB_TEXT, 128, false),
    (b"COLUMN_SIZE", MDB_LONGINT, 0, true),
    (b"BUFFER_LENGTH", MDB_LONGINT, 0, true),
    (b"DECIMAL_DIGITS", MDB_INT, 0, true),
    (b"NUM_PREC_RADIX", MDB_INT, 0, true),
    (b"NULLABLE", MDB_INT, 0, true),
    (b"REMARKS", MDB_TEXT, 254, false),
    (b"COLUMN_DEF", MDB_TEXT, 254, false),
    (b"SQL_DATA_TYPE", MDB_INT, 0, true),
    (b"SQL_DATETIME_SUB", MDB_INT, 0, true),
    (b"CHAR_OCTET_LENGTH", MDB_LONGINT, 0, true),
    (b"ORDINAL_POSITION", MDB_LONGINT, 0, true),
    (b"IS_NULLABLE", MDB_TEXT, 254, false),
];
const TABLES: Schema = &[
    (b"TABLE_CAT", MDB_TEXT, 128, false),
    (b"TABLE_SCHEM", MDB_TEXT, 128, false),
    (b"TABLE_NAME", MDB_TEXT, 128, false),
    (b"TABLE_TYPE", MDB_TEXT, 128, false),
    (b"REMARKS", MDB_TEXT, 254, false),
];
const TYPES: Schema = &[
    (b"TYPE_NAME", MDB_TEXT, 30, false),
    (b"DATA_TYPE", MDB_INT, 0, true),
    (b"COLUMN_SIZE", MDB_LONGINT, 0, true),
    (b"LITERAL_PREFIX", MDB_TEXT, 30, false),
    (b"LITERAL_SUFFIX", MDB_TEXT, 30, false),
    (b"CREATE_PARAMS", MDB_TEXT, 30, false),
    (b"NULLABLE", MDB_INT, 0, true),
    (b"CASE_SENSITIVE", MDB_INT, 0, true),
    (b"SEARCHABLE", MDB_INT, 0, true),
    (b"UNSIGNED_ATTRIBUTE", MDB_INT, 0, true),
    (b"FIXED_PREC_SCALE", MDB_INT, 0, true),
    (b"AUTO_UNIQUE_VALUE", MDB_INT, 0, true),
    (b"LOCAL_TYPE_NAME", MDB_TEXT, 30, false),
    (b"MINIMUM_SCALE", MDB_INT, 0, true),
    (b"MAXIMUM_SCALE", MDB_INT, 0, true),
    (b"SQL_DATA_TYPE", MDB_INT, 0, true),
    (b"SQL_DATETIME_SUB", MDB_INT, 0, true),
    (b"NUM_PREC_RADIX", MDB_INT, 0, true),
    (b"INTERVAL_PRECISION", MDB_INT, 0, true),
];

impl Catalog<'_> {
    pub(super) unsafe fn run(self, stmt: &mut _hstmt) -> SQLRETURN {
        stmt.rows_affected = 0;
        stmt.positioned = false;
        stmt.icol = 0;
        stmt.pos = 0;
        let sql = &mut *stmt.sql;
        mdb_sql_reset(sql);
        sql.error_msg[0] = 0;
        match self.build(sql) {
            Ok(()) => SQL_SUCCESS,
            Err(e) => {
                mdb_sql_reset(sql);
                statement_error(stmt, "HY000", e)
            }
        }
    }

    fn build(self, sql: &mut MdbSQL) -> Result<(), &'static str> {
        let (name, schema): (&[u8], Schema) = match self {
            Self::Primary(_) => (b"#primarykeys", PRIMARY),
            Self::Columns(_) => (b"#columns", COLUMNS),
            Self::Tables => (b"#tables", TABLES),
            Self::Types(_) => (b"#typeinfo", TYPES),
        };
        let mdb = sql.mdb.as_deref_mut().ok_or("Not connected")?;
        let mut result = mdb_create_temp_table(mdb, name);
        for (i, &(label, ty, size, fixed)) in schema.iter().enumerate() {
            mdb_sql_add_temp_col(sql, &mut result, i as i32, label, ty, size, fixed);
        }
        mdb_temp_columns_end(&mut result);
        let mdb = sql.mdb.as_deref_mut().ok_or("Not connected")?;
        if let Self::Types(ty) = self {
            for t in type_info.iter().filter(|t| ty == 0 || ty == t.data_type) {
                let mut row: [MdbField; 19] = std::array::from_fn(|_| MdbField::default());
                row[0] = text(mdb, t.type_name);
                row[1] = binary(&t.data_type.to_le_bytes());
                row[2] = binary(&t.column_size.to_le_bytes());
                for (i, value) in [
                    (6, t.nullable),
                    (7, t.case_sensitive),
                    (8, t.searchable),
                    (10, t.fixed_prec_scale),
                    (11, t.auto_unique_value),
                    (13, t.minimum_scale),
                    (14, t.maximum_scale),
                    (15, t.sql_data_type),
                ] {
                    row[i] = binary(&value.to_le_bytes());
                }
                append(mdb, &mut result, &row)?;
            }
        } else {
            if !mdb_read_catalog(mdb, MDB_ANY) {
                return Err("Could not read catalog");
            }
            for i in 0..mdb.catalog.len() {
                let entry = &mdb.catalog[i];
                let filter = match self {
                    Self::Primary(t) => Some(t),
                    Self::Columns(t) => t,
                    Self::Tables => {
                        let kind: &[u8] = if mdb_is_user_table(entry) != 0 {
                            b"TABLE"
                        } else if mdb_is_system_table(entry) != 0 {
                            b"SYSTEM TABLE"
                        } else if entry.object_type == MDB_QUERY {
                            b"VIEW"
                        } else {
                            continue;
                        };
                        let name = entry.name_bytes().to_vec();
                        let mut row: [MdbField; 5] = std::array::from_fn(|_| MdbField::default());
                        row[2] = text(mdb, &name);
                        row[3] = text(mdb, kind);
                        append(mdb, &mut result, &row)?;
                        continue;
                    }
                    Self::Types(_) => return Err("Unexpected catalog type"),
                };
                if entry.object_type != MDB_TABLE
                    || filter.is_some_and(|s| !s.eq_ignore_ascii_case(entry.name_bytes()))
                {
                    continue;
                }
                let mut copy = entry.clone();
                copy.props.clone_from(&entry.props);
                let mut table = mdb_read_table(mdb, &mut copy).ok_or("Could not read table")?;
                if !mdb_read_columns(mdb, &mut table) {
                    return Err("Could not read table columns");
                }
                if matches!(self, Self::Primary(_)) {
                    if !mdb_read_indices(mdb, &mut table) {
                        return Err("Could not read table indexes");
                    }
                    for index in table.indices.iter().filter(|idx| idx.index_type == 1) {
                        let keys = index
                            .key_col_num
                            .get(..index.num_keys as usize)
                            .ok_or("Invalid key count")?;
                        for (k, key) in keys.iter().enumerate() {
                            let id = usize::try_from(*key)
                                .ok()
                                .and_then(|i| i.checked_sub(1))
                                .ok_or("Invalid key index")?;
                            let col = table.columns.get(id).ok_or("Invalid key column")?;
                            let mut row: [MdbField; 6] =
                                std::array::from_fn(|_| MdbField::default());
                            row[2] = text(mdb, table.name_bytes());
                            row[3] = text(mdb, col.name_bytes());
                            row[4] = binary(&((k + 1) as i16).to_le_bytes());
                            row[5] = text(mdb, index.name_bytes());
                            append(mdb, &mut result, &row)?;
                        }
                    }
                } else {
                    for (j, col) in table.columns.iter().enumerate() {
                        let mut row: [MdbField; 18] = std::array::from_fn(|_| MdbField::default());
                        row[2] = text(mdb, table.name_bytes());
                        row[3] = text(mdb, col.name_bytes());
                        let data_type = _odbc_get_client_type(col);
                        row[4] = binary(&data_type.to_le_bytes());
                        let type_name = _odbc_get_client_type_name(col);
                        if !type_name.is_null() {
                            // SAFETY: the name helper returns only static C strings or null.
                            row[5] = text(mdb, unsafe { CStr::from_ptr(type_name).to_bytes() });
                        }
                        if let Some((precision, scale)) = exact_info(col) {
                            row[6] = binary(&precision.to_le_bytes());
                            row[8] = binary(&(scale as i16).to_le_bytes());
                            row[9] = binary(&10i16.to_le_bytes());
                        }
                        let nullable = column_nullability(col);
                        row[10] = binary(&nullable.to_le_bytes());
                        row[13] = binary(&data_type.to_le_bytes());
                        row[16] = binary(&((j + 1) as i32).to_le_bytes());
                        row[17] = text(
                            mdb,
                            if nullable == SQL_NULLABLE {
                                b"YES"
                            } else {
                                b"NO"
                            },
                        );
                        append(mdb, &mut result, &row)?;
                    }
                }
            }
        }
        sql.cur_table = Some(result);
        Ok(())
    }
}
