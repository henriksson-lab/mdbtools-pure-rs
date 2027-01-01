//! Typed SQL constants. Keep numeric spelling until the target is known:
//! the same token can represent text, a timestamp, or a numeric comparison.
use super::*;

pub fn mdb_sql_count_params(query: &[u8]) -> usize {
    use crate::sql::lexer::*;
    let mut lexer = Lexer::new(query);
    let mut val = YYSTYPE::default();
    let mut count = 0;
    loop {
        match lexer.yylex(&mut val) {
            YYEOF => return count,
            63 => count += 1,
            _ => {}
        }
    }
}

pub fn mdb_sql_clear_params(sql: &mut MdbSQL) {
    sql.params.clear();
}
fn set_param(sql: &mut MdbSQL, n: i32, value: MdbValue) -> i32 {
    if n < 1 {
        return -1;
    }
    sql.params.insert(n as u32, value);
    0
}

pub fn mdb_sql_set_param_null(sql: &mut MdbSQL, n: i32) -> i32 {
    set_param(sql, n, MdbValue::Null)
}
pub fn mdb_sql_set_param_string(sql: &mut MdbSQL, n: i32, value: &[u8]) -> i32 {
    set_param(sql, n, MdbValue::Text(value.to_vec()))
}
pub fn mdb_sql_set_param_int(sql: &mut MdbSQL, n: i32, value: i64) -> i32 {
    set_param(sql, n, MdbValue::Numeric(value.to_string().into_bytes()))
}
pub fn mdb_sql_set_param_double(sql: &mut MdbSQL, n: i32, value: f64) -> i32 {
    if !value.is_finite() {
        return -1;
    }
    // C's %.17g switches to exponential notation outside [-4, 17).
    let scientific = format!("{value:.16e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return -1;
    };
    let Ok(exp) = exponent.parse::<i32>() else {
        return -1;
    };
    let number = if !(-4..17).contains(&exp) {
        format!(
            "{}e{exp:+03}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        )
    } else {
        let s = format!("{value:.*}", (16 - exp) as usize);
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    };
    set_param(sql, n, MdbValue::Numeric(number.into_bytes()))
}
pub fn mdb_sql_set_param_date(sql: &mut MdbSQL, n: i32, value: &Tm) -> i32 {
    if !(0..12).contains(&value.tm_mon) || !(-1899..=8099).contains(&value.tm_year) {
        return -1;
    }
    set_param(sql, n, serial(value))
}
pub(crate) fn next_param(sql: &mut MdbSQL) -> Result<MdbValue, String> {
    sql.num_params = sql.num_params.checked_add(1).ok_or("Too many parameters")?;
    sql.params
        .get(&sql.num_params)
        .cloned()
        .ok_or_else(|| format!("No value given for parameter {}", sql.num_params))
}

fn serial(t: &Tm) -> MdbValue {
    let mut value = 0.;
    mdb_tm_to_date(t, &mut value);
    MdbValue::DateTime(value)
}

fn digits(s: &str, n: usize) -> Option<i32> {
    if s.len() > n || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_time(s: &str, t: &mut Tm) -> Option<()> {
    let lower = s.trim().to_ascii_lowercase();
    let (clock, meridiem) = if let Some(clock) = lower.strip_suffix("am") {
        (clock, Some(0))
    } else if let Some(clock) = lower.strip_suffix("pm") {
        (clock, Some(12))
    } else {
        (lower.as_str(), None)
    };
    let mut parts = clock.trim_end().split(':');
    let mut hour = digits(parts.next()?, 2)?;
    let minute = digits(parts.next()?, 2)?;
    let second = if let Some(sec) = parts.next() {
        let whole = if let Some((int, frac)) = sec.split_once('.') {
            if !frac.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            int
        } else {
            sec
        };
        digits(whole, 2)?
    } else {
        0
    };
    if let Some(offset) = meridiem {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + offset;
    }
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    t.tm_hour = hour;
    t.tm_min = minute;
    t.tm_sec = second;
    Some(())
}

fn parse_date(bytes: &[u8], access: bool) -> Option<MdbValue> {
    let s = std::str::from_utf8(bytes).ok()?;
    let mut t = Tm::default();
    let s = if access {
        if parse_time(s, &mut t).is_some() {
            return Some(MdbValue::DateTime(
                f64::from(t.tm_hour * 3600 + t.tm_min * 60 + t.tm_sec) / 86400.,
            ));
        }
        s.trim()
    } else {
        s
    };
    let day = if let Some((day, time)) = s.split_once([' ', 'T']) {
        parse_time(time, &mut t)?;
        day
    } else {
        s
    };
    let us = access && day.contains('/');
    let mut fields = day.split(if us { '/' } else { '-' });
    let (a, b, c) = (fields.next()?, fields.next()?, fields.next()?);
    if fields.next().is_some() {
        return None;
    }
    let (year, month, day) = if us && a.len() <= 2 {
        let mut year = digits(c, 4)?;
        if c.len() <= 2 {
            year += if year < 30 { 2000 } else { 1900 };
        }
        (year, digits(a, 2)?, digits(b, 2)?)
    } else {
        (digits(a, 4)?, digits(b, 2)?, digits(c, 2)?)
    };
    let max_day = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year < 1 || !(1..=max_day).contains(&day) {
        return None;
    }
    t.tm_year = year - 1900;
    t.tm_mon = month - 1;
    t.tm_mday = day;
    Some(serial(&t))
}

pub(crate) fn date_literal(bytes: &[u8]) -> Result<MdbValue, String> {
    parse_date(bytes, true).ok_or_else(|| {
        format!(
            "Invalid date #{}#; use #MM/DD/YYYY [HH:MM:SS]# or #YYYY-MM-DD [HH:MM:SS]#",
            bytes_lossy(bytes)
        )
    })
}

pub(crate) fn parse_strptime(data: MdbValue, format: MdbValue) -> Result<MdbValue, String> {
    let MdbValue::Text(data) = data else {
        return Err("First parameter of strptime (data) must be a string.".into());
    };
    let MdbValue::Text(format) = format else {
        return Err("Second parameter of strptime (format) must be a string.".into());
    };
    let mut tm = Tm::default();
    r_strptime(&data, &format, &mut tm).map_err(|_| {
        format!(
            "strptime('{}','{}') failed.",
            bytes_lossy(&data),
            bytes_lossy(&format)
        )
    })?;
    if tm.tm_mday == 0 && tm.tm_mon == 0 && tm.tm_year == 0 {
        return Ok(MdbValue::DateTime(
            f64::from(tm.tm_hour * 3600 + tm.tm_min * 60 + tm.tm_sec) / 86400.,
        ));
    }
    Ok(serial(&tm))
}

pub(crate) fn literal(bytes: &[u8]) -> MdbValue {
    if let Some(body) = quoted_body(bytes) {
        let mut it = body.iter().copied().peekable();
        let mut text = Vec::with_capacity(body.len());
        while let Some(b) = it.next() {
            text.push(b);
            if b == 39 && it.peek() == Some(&39) {
                it.next();
            }
        }
        MdbValue::Text(text)
    } else {
        MdbValue::Numeric(bytes.to_vec())
    }
}

fn number(value: &MdbValue) -> Option<f64> {
    match value {
        MdbValue::Numeric(text) | MdbValue::Text(text) => std::str::from_utf8(text)
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite()),
        MdbValue::DateTime(d) | MdbValue::Double(d) => Some(*d),
        MdbValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

pub(crate) fn eval_literals(
    sql: &mut MdbSQL,
    left: MdbValue,
    op: i32,
    right: MdbValue,
) -> Result<(), String> {
    let result = match (&left, &right) {
        (MdbValue::Null, _) | (_, MdbValue::Null) => -1,
        (MdbValue::Text(a), MdbValue::Text(_)) => {
            let node = MdbSargNode {
                op,
                value: right,
                ..Default::default()
            };
            mdb_test_string_bytes(&node, a)
        }
        _ => {
            if matches!(op, MDB_LIKE | MDB_ILIKE) {
                return Err("Illegal operator used for comparison of literals.".into());
            }
            let (Some(a), Some(b)) = (number(&left), number(&right)) else {
                return Err("Comparison of strings and numbers not allowed.".into());
            };
            mdb_test_double(op, b, a)
        }
    };
    mdb_sql_push_node(
        sql,
        Box::new(MdbSargNode {
            op: MDB_EQUAL,
            value: MdbValue::Int(result),
            ..Default::default()
        }),
    );
    Ok(())
}

pub(crate) fn add_predicate(
    sql: &mut MdbSQL,
    name: &[u8],
    op: i32,
    value: MdbValue,
) -> Result<(), String> {
    if value.as_bytes().len() >= 256 {
        return Err(format!(
            "Constant '{:.20}...' is too long",
            bytes_lossy(value.as_bytes())
        ));
    }
    mdb_sql_push_node(
        sql,
        Box::new(MdbSargNode {
            op,
            parent: Some(name.to_vec()),
            value,
            ..Default::default()
        }),
    );
    Ok(())
}

pub(super) fn resolve(
    node: &mut MdbSargNode,
    table: &MdbTableDef,
    mdb: Option<&MdbHandle>,
) -> Result<(), String> {
    let Some(name) = node.parent.as_deref() else {
        return Ok(());
    };
    if !mdb_is_relational_op(node.op) {
        return Ok(());
    }
    let ci = mdb_sql_find_colbyname_bytes(table, name)
        .ok_or_else(|| format!("Column {} not found", bytes_lossy(name)))?;
    let col = &table.columns[ci];
    let name = bytes_lossy(name);
    node.col = Some(ci);
    node.parent = None;
    if matches!(node.op, MDB_ISNULL | MDB_NOTNULL) {
        return Ok(());
    }
    let kind = col.col_type;
    let type_name = || {
        mdb.map(|m| bytes_lossy(&mdb_get_colbacktype_string(m, col)))
            .unwrap_or_else(|| kind.to_string())
    };
    let text = matches!(kind, MDB_TEXT | MDB_MEMO | MDB_REPID);
    if !text {
        if !matches!(
            kind,
            MDB_BOOL
                | MDB_BYTE
                | MDB_INT
                | MDB_LONGINT
                | MDB_COMPLEX
                | MDB_MONEY
                | MDB_NUMERIC
                | MDB_FLOAT
                | MDB_DOUBLE
                | MDB_DATETIME
        ) {
            return Err(format!(
                "Can't compare column {name} of type {}",
                type_name()
            ));
        }
        if matches!(node.op, MDB_LIKE | MDB_ILIKE) {
            return Err(format!(
                "Can't use LIKE with column {name} of type {}",
                type_name()
            ));
        }
    }
    if matches!(node.value, MdbValue::Null) {
        node.col = None;
        node.value = MdbValue::Int(-1);
    } else if text {
        match &node.value {
            MdbValue::DateTime(_) => {
                return Err(format!("Can't compare text column {name} with a date"))
            }
            MdbValue::Numeric(v) => node.value = MdbValue::Text(v.clone()),
            MdbValue::Text(_) => {}
            _ => node.value = MdbValue::Text(node.value.as_f64().to_string().into_bytes()),
        }
    } else if kind == MDB_DATETIME {
        node.value = if let MdbValue::Text(bytes) = &node.value {
            parse_date(bytes,false).ok_or_else(||format!("Can't compare date column {name} with '{}'; use a 'YYYY-MM-DD [HH:MM:SS]' date or strptime()",bytes_lossy(bytes)))?
        } else {
            let d = number(&node.value).ok_or("Invalid number")?;
            if (node.value.is_int()
                || matches!(&node.value,MdbValue::Numeric(v) if !v.iter().any(|b|matches!(b,b'.'|b'e'|b'E'))))
                && d.abs() < 1e15
            {
                let mut t = Tm::default();
                unix_to_tm(d as i64, &mut t);
                if !(-1899..=8099).contains(&t.tm_year) {
                    return Err(format!("Invalid timestamp {d}"));
                }
                serial(&t)
            } else {
                MdbValue::DateTime(d)
            }
        };
    } else {
        if matches!(node.value, MdbValue::DateTime(_)) {
            return Err(format!(
                "Can't compare column {name} of type {} with a date",
                type_name()
            ));
        }
        let mut d = number(&node.value).ok_or_else(|| {
            format!(
                "Can't compare column {name} of type {} with '{}'",
                type_name(),
                bytes_lossy(node.value.as_bytes())
            )
        })?;
        if kind == MDB_BOOL && matches!(node.op, MDB_EQUAL | MDB_NEQ) {
            d = f64::from(d != 0.);
        }
        node.value = if d == f64::from(d as i32) {
            MdbValue::Int(d as i32)
        } else {
            MdbValue::Double(d)
        };
    }
    Ok(())
}
