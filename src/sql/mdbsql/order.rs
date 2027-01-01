//! ORDER BY stores just the sort keys and the row's page/slot. A row-list
//! scan reads the result in sorted order with the usual binding machinery.
use super::*;
use std::cmp::Ordering;

pub(crate) struct OrderColumn {
    pub(crate) qualifier: Option<Vec<u8>>,
    pub(crate) name: Vec<u8>,
    pub(crate) descending: bool,
}

pub(super) fn resolve_order(
    sql: &MdbSQL,
    table: &MdbTableDef,
) -> Result<Vec<(usize, bool)>, String> {
    sql.order_by
        .iter()
        .map(|order| {
            check_qualifier(sql, order.qualifier.as_deref())?;
            let alias = if order.qualifier.is_none() {
                sql.columns
                    .iter()
                    .find(|c| {
                        !c.name.eq_ignore_ascii_case(&c.col_name)
                            && order.name.eq_ignore_ascii_case(&c.name)
                    })
                    .and_then(|c| c.col)
            } else {
                None
            };
            let ci = alias
                .or_else(|| mdb_sql_find_colbyname_bytes(table, &order.name))
                .ok_or_else(|| format!("Column {} not found", bytes_lossy(&order.name)))?;
            let col = &table.columns[ci];
            if col.col_type == MDB_OLE {
                return Err(format!(
                    "Can not sort by OLE column {}",
                    bytes_lossy(col.name_bytes())
                ));
            }
            Ok((ci, order.descending))
        })
        .collect()
}

enum Key {
    Null,
    Number(f64),
    Bytes(Vec<u8>),
}

impl Key {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Null, _) => Ordering::Less,
            (_, Self::Null) => Ordering::Greater,
            (Self::Number(a), Self::Number(b)) => {
                if a == b {
                    Ordering::Equal
                } else {
                    a.total_cmp(b)
                }
            }
            (Self::Bytes(a), Self::Bytes(b)) => a.cmp(b),
            (Self::Number(_), Self::Bytes(_)) => Ordering::Less,
            (Self::Bytes(_), Self::Number(_)) => Ordering::Greater,
        }
    }

    fn from_column(mdb: &mut MdbHandle, col: &MdbColumn) -> Self {
        let start = col.cur_value_start;
        let size = col.cur_value_len;
        if col.col_type == MDB_BOOL {
            return Self::Number(if size == 0 { -1. } else { 0. });
        }
        if col.cur_value_is_null != 0
            || size <= 0
            || start < 0
            || size < mdb_fixed_value_size(col.col_type)
        {
            return Self::Null;
        }
        let Some(raw) = mdb
            .pg_buf
            .get(start as usize..start as usize + size as usize)
        else {
            return Self::Null;
        };
        let number = match col.col_type {
            MDB_BYTE => f64::from(raw[0]),
            MDB_INT => f64::from(mdb_get_int16(raw, 0) as i16),
            MDB_LONGINT | MDB_COMPLEX => f64::from(mdb_get_int32(raw, 0) as i32),
            MDB_FLOAT => f64::from(mdb_get_single(raw, 0)),
            MDB_DOUBLE | MDB_DATETIME => mdb_get_double(raw, 0),
            MDB_MONEY => {
                let Some(b) = raw.first_chunk::<8>() else {
                    return Self::Null;
                };
                // Flip the sign bit for a lexicographic signed-integer key.
                return Self::Bytes((u64::from_le_bytes(*b) ^ (1 << 63)).to_be_bytes().to_vec());
            }
            MDB_NUMERIC => {
                return numeric_value(raw, col.col_prec).map_or(Self::Null, Self::Number)
            }
            MDB_BINARY => return Self::Bytes(raw.to_vec()),
            _ => {
                let page = mdb.pg_buf;
                let bytes = mdb_col_to_string(mdb, &page, start, col.col_type, size);
                return Self::Bytes(if matches!(col.col_type, MDB_TEXT | MDB_MEMO) {
                    String::from_utf8_lossy(&bytes).to_lowercase().into_bytes()
                } else {
                    bytes
                });
            }
        };
        Self::Number(number)
    }
}

pub(super) fn sort_rows(mdb: &mut MdbHandle, table: &mut MdbTableDef, order: &[(usize, bool)]) {
    let mut rows = Vec::new();
    while mdb_fetch_row(mdb, table) != 0 {
        let row = mdb_fetched_pg_row(table);
        let keys: Vec<_> = order
            .iter()
            .map(|&(i, _)| Key::from_column(mdb, &table.columns[i]))
            .collect();
        rows.push((row, keys));
    }
    // Stable sort preserves scan order among ties, including equal NULLs.
    rows.sort_by(|(_, a), (_, b)| {
        for (i, &(_, desc)) in order.iter().enumerate() {
            let cmp = a[i].cmp(&b[i]);
            if cmp != Ordering::Equal {
                return if desc { cmp.reverse() } else { cmp };
            }
        }
        Ordering::Equal
    });
    mdb_rowlist_scan_init(table, rows.into_iter().map(|(row, _)| row).collect());
}
