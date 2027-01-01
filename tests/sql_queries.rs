//! SQL regressions against the Northwind fixture. Each test reuses one session.
use mdbtools::mdbtools::*;
use mdbtools::sql::mdbsql::*;

const DB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/nwind.mdb");

fn open() -> Box<MdbSQL> {
    let mut sql = mdb_sql_init();
    mdb_sql_open(&mut sql, DB.as_bytes()).expect("open nwind");
    sql
}

fn rows(sql: &mut MdbSQL, query: &str) -> Vec<String> {
    assert!(
        mdb_sql_run_query(sql, query.as_bytes()),
        "{query}: {}",
        String::from_utf8_lossy(&sql.error_msg)
    );
    let mut result = Vec::new();
    while mdb_sql_fetch_cur_row(sql) != 0 {
        result.push(
            (0..sql.columns.len())
                .map(|i| String::from_utf8_lossy(mdb_sql_bound_value(sql, i)))
                .collect::<Vec<_>>()
                .join("|"),
        );
    }
    assert_eq!(mdb_sql_has_error(sql), 0);
    result
}

#[test]
fn sorted_projection_and_binding() {
    let mut sql = open();
    assert_eq!(rows(&mut sql,"select s.ShipperID as id, s.ShipperID again, s.CompanyName [name] from Shippers AS s order by name desc limit 2"),["2|2|United Package","1|1|Speedy Express"]);
    assert_eq!(sql.columns[0].name, b"id");
    assert_eq!(sql.columns[1].col_name, b"ShipperID");
    assert_eq!(sql.columns[0].col, sql.columns[1].col);
    assert_eq!(
        rows(&mut sql, "select s.* from Shippers s where s.ShipperID=3"),
        ["3|Federal Shipping|(503) 555-9931"]
    );
    assert_eq!(rows(&mut sql,"select top 4 ProductID from Products where ProductID<10 order by Discontinued, ProductID desc"),["9","5","8","7"]);
    assert_eq!(rows(&mut sql,"select top 3 CustomerID from Customers where Country='UK' order by Region desc, CustomerID"),["ISLAT","AROUT","BSBEV"]);
    assert_eq!(
        rows(
            &mut sql,
            "select OrderID from Orders where Freight>800 order by Freight desc"
        ),
        ["10540", "10372", "11030", "10691"]
    );
    assert_eq!(
        rows(
            &mut sql,
            "select ShipperID from Shippers where ShipperID=4 order by Phone"
        ),
        Vec::<String>::new()
    );
}

#[test]
fn typed_filters_and_precedence() {
    let mut sql = open();
    for (q, n) in [
        (
            "Orders where Freight between 10 and 20.5 and ShipVia in(1,2) or OrderID=10248",
            "69",
        ),
        ("Orders where ShipRegion not in('RJ','SP')", "240"),
        ("Orders where NOT(ShipRegion='RJ')", "289"),
        ("Orders where ShippedDate IS NULL", "21"),
        ("Orders where ShipRegion IS NOT NULL", "323"),
        ("Orders where Freight>.5e3", "13"),
        ("Products where Discontinued=-1", "8"),
        ("Products where Discontinued IS NULL", "0"),
        ("[Order Details] od where od.Discount=0.05", "185"),
        ("[Order Details] where Quantity>=2.5", "2086"),
        ("Employees where Notes like '%University%'", "6"),
        ("Customers where CompanyName='Bon app'''", "1"),
        ("Customers where PostalCode=05021", "1"),
        ("Shippers where 1=1 or 1=2 and 2=3", "3"),
        ("Shippers where 1=2 and NOT 2=3", "0"),
        ("Shippers where (1=2 OR 2=3) AND 1=1", "0"),
    ] {
        assert_eq!(
            rows(&mut sql, &format!("select count(*) from {q}")),
            [n],
            "{q}"
        );
    }
}

#[test]
fn typed_dates_and_errors() {
    let mut sql = open();
    for date in [
        "#1996-05-02#",
        "#5/2/96 12:00 AM#",
        "#1996/5/2#",
        "'1996-05-02T00:00:00.0'",
        "strptime('1996-05-02','%Y-%m-%d')",
    ] {
        assert_eq!(
            rows(
                &mut sql,
                &format!("select OrderID from Orders where OrderDate={date}")
            ),
            ["10994", "10995", "10996"]
        );
    }
    assert_eq!(
        rows(
            &mut sql,
            "select count(*) from Orders where OrderDate between #1/1/1996# AND #1/31/1996#"
        ),
        ["48"]
    );
    assert_eq!(rows(&mut sql,"select count(*) from Shippers where #12/29/1899 06:00# > #1899-12-29 18:00# and #12:30 PM#=#12:30:00#"),["3"]);
    for (q, msg) in [
        (
            "select * from Orders where Bogus=1",
            "Column Bogus not found",
        ),
        (
            "select * from Orders where OrderDate=#1995-02-29#",
            "Invalid date",
        ),
        (
            "select * from Orders where ShipVia in (1,'two')",
            "Can't compare column",
        ),
        ("select o.* from Orders", "Table o is not"),
        (
            "select * from Orders where 'abc' like ShipName",
            "pattern of LIKE",
        ),
        (
            "select * from Orders order by ShipVia random",
            "Expected ASC or DESC",
        ),
        (
            "select * from Employees order by Photo",
            "Can not sort by OLE",
        ),
    ] {
        assert!(!mdb_sql_run_query(&mut sql, q.as_bytes()));
        assert!(String::from_utf8_lossy(mdb_sql_last_error(&mut sql)).contains(msg));
        assert!(sql.cur_table.is_none());
    }
    assert_eq!(rows(&mut sql, "select count(*) from Shippers"), ["3"]);
}

#[test]
fn parameters_are_values_and_survive_reset() {
    let mut sql = open();
    assert_eq!(
        mdb_sql_count_params(
            b"select [?] from Shippers where CompanyName='?' or ShipperID in(?,?)"
        ),
        2
    );
    assert_eq!(mdb_sql_set_param_int(&mut sql, 1, 1), 0);
    assert_eq!(mdb_sql_set_param_null(&mut sql, 2), 0);
    assert_eq!(
        rows(
            &mut sql,
            "select ShipperID from Shippers where ShipperID in(?,?)"
        ),
        ["1"]
    );
    assert_eq!(sql.num_params, 2);
    mdb_sql_reset(&mut sql);
    assert_eq!(
        rows(
            &mut sql,
            "select count(*) from Shippers where ShipperID not in(?,?)"
        ),
        ["0"]
    );
    assert_eq!(mdb_sql_set_param_string(&mut sql, 1, b"Bon app'"), 0);
    assert_eq!(
        rows(
            &mut sql,
            "select CustomerID from Customers where CompanyName=?"
        ),
        ["BONAP"]
    );
    assert_eq!(mdb_sql_set_param_double(&mut sql, 1, 32.38), 0);
    assert_eq!(
        rows(&mut sql, "select OrderID from Orders where Freight=?"),
        ["10248"]
    );
    let date = Tm {
        tm_year: 96,
        tm_mon: 4,
        tm_mday: 2,
        ..Tm::default()
    };
    assert_eq!(mdb_sql_set_param_date(&mut sql, 1, &date), 0);
    assert_eq!(
        rows(&mut sql, "select count(*) from Orders where OrderDate=?"),
        ["3"]
    );
    mdb_sql_clear_params(&mut sql);
    assert!(!mdb_sql_run_query(
        &mut sql,
        b"select * from Shippers where ShipperID=?"
    ));
    assert_eq!(
        mdb_sql_last_error(&mut sql),
        b"No value given for parameter 1"
    );
}

#[test]
fn connection_commands_without_results() {
    let mut sql = open();
    assert!(mdb_sql_run_query(&mut sql, b"disconnect"));
    assert!(sql.cur_table.is_none());
    assert!(mdb_sql_run_query(
        &mut sql,
        format!("connect to \"{DB}\"").as_bytes()
    ));
    assert_eq!(rows(&mut sql, "select count(*) from Shippers"), ["3"]);
}

#[test]
fn signed_jet_int_filter() {
    let mut db = MdbHandle::default();
    let col = MdbColumn {
        col_type: MDB_INT,
        ..Default::default()
    };
    let mut field = MdbField {
        value: MdbValue::decode(MDB_INT, &(-1i16).to_le_bytes()),
        siz: 2,
        is_fixed: 1,
        ..Default::default()
    };
    let node = MdbSargNode {
        op: MDB_LT,
        value: MdbValue::Int(0),
        ..Default::default()
    };
    assert_eq!(
        mdbtools::libmdb::sargs::mdb_test_sarg(&mut db, &col, &node, &mut field),
        1
    );
}
