//! Regression coverage for the ODBC catalog, parameter and conversion APIs.
use mdbtools::odbc::{mdbodbc::*, odbc::*, odbcw::*};
use std::ptr::null_mut;

struct TestStmt {
    env: SQLHENV,
    dbc: SQLHDBC,
    stmt: SQLHSTMT,
}
impl Drop for TestStmt {
    fn drop(&mut self) {
        unsafe {
            SQLDisconnect(self.dbc);
            SQLFreeConnect(self.dbc);
            SQLFreeEnv(self.env);
        }
    }
}

impl TestStmt {
    unsafe fn open() -> Self {
        let mut env = null_mut();
        let mut dbc = null_mut();
        let mut stmt = null_mut();
        assert_eq!(SQLAllocEnv(&mut env), SQL_SUCCESS);
        assert_eq!(SQLAllocConnect(env, &mut dbc), SQL_SUCCESS);
        let mut conn =
            format!("DBQ={}/tests/data/nwind.mdb", env!("CARGO_MANIFEST_DIR")).into_bytes();
        conn.push(0);
        assert_eq!(
            SQLDriverConnect(
                dbc,
                null_mut(),
                conn.as_mut_ptr(),
                SQL_NTS as i16,
                null_mut(),
                0,
                null_mut(),
                0
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLAllocStmt(dbc, &mut stmt), SQL_SUCCESS);
        Self { env, dbc, stmt }
    }
    unsafe fn prepare(&self, sql: &str) {
        assert_eq!(
            SQLPrepare(self.stmt, sql.as_ptr().cast_mut(), sql.len() as i32),
            SQL_SUCCESS
        );
    }
    unsafe fn query(&self, sql: &str) {
        self.prepare(sql);
        assert_eq!(SQLExecute(self.stmt), SQL_SUCCESS);
    }
    unsafe fn state(&self, expected: &str) {
        let mut state = [0; 6];
        let mut len = 0;
        assert_eq!(
            SQLError(
                null_mut(),
                null_mut(),
                self.stmt,
                state.as_mut_ptr(),
                null_mut(),
                null_mut(),
                0,
                &mut len
            ),
            SQL_SUCCESS
        );
        assert_eq!(&state[..5], expected.as_bytes());
        assert!(len > 0);
        assert_eq!(
            SQLError(
                null_mut(),
                null_mut(),
                self.stmt,
                null_mut(),
                null_mut(),
                null_mut(),
                0,
                null_mut()
            ),
            SQL_NO_DATA
        );
    }
    unsafe fn text(&self, n: u16) -> String {
        let mut b = [0u8; 256];
        let mut len = -1;
        assert_eq!(
            SQLGetData(
                self.stmt,
                n,
                SQL_C_CHAR,
                b.as_mut_ptr().cast(),
                256,
                &mut len
            ),
            SQL_SUCCESS
        );
        assert!(len >= 0);
        String::from_utf8_lossy(&b[..len as usize]).into_owned()
    }
    unsafe fn small(&self, n: u16) -> i16 {
        let mut x = 0i16;
        let mut len = 0;
        assert_eq!(
            SQLGetData(self.stmt, n, SQL_C_SSHORT, (&raw mut x).cast(), 2, &mut len),
            SQL_SUCCESS
        );
        assert_eq!(len, 2);
        x
    }
}
#[test]
fn attributes_and_capabilities() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        let mut flags = [99u16; 100];
        assert_eq!(
            SQLGetFunctions(t.dbc, SQL_API_ALL_FUNCTIONS, flags.as_mut_ptr()),
            SQL_SUCCESS
        );
        let mut bits = [u16::MAX; SQL_API_ODBC3_ALL_FUNCTIONS_SIZE];
        assert_eq!(
            SQLGetFunctions(t.dbc, SQL_API_ODBC3_ALL_FUNCTIONS, bits.as_mut_ptr()),
            SQL_SUCCESS
        );
        assert_eq!(flags[99], 0);
        assert_eq!(bits[249], 0);
        for id in [
            SQL_API_SQLBINDPARAMETER,
            SQL_API_SQLPRIMARYKEYS,
            SQL_API_SQLNUMPARAMS,
            SQL_API_SQLDESCRIBEPARAM,
            SQL_API_SQLSETSTMTATTR,
        ] {
            let mut yes = 0;
            assert_eq!(SQLGetFunctions(t.dbc, id, &mut yes), SQL_SUCCESS);
            assert_eq!(yes, 1);
            assert_ne!(bits[id as usize / 16] & (1 << (id % 16)), 0);
            if id < 100 {
                assert_eq!(flags[id as usize], 1)
            }
        }
        assert_eq!(
            SQLSetStmtAttr(s, SQL_ATTR_CURSOR_TYPE, SQL_CURSOR_STATIC as SQLPOINTER, 0),
            SQL_SUCCESS_WITH_INFO
        );
        t.state("01S02");
        let mut val = u32::MAX;
        let mut len = 0;
        assert_eq!(
            SQLGetStmtAttr(s, SQL_ATTR_CURSOR_TYPE, (&raw mut val).cast(), 0, &mut len),
            SQL_SUCCESS
        );
        assert_eq!((val, len), (0, 4));
        assert_eq!(
            SQLSetStmtAttr(s, SQL_ATTR_ROWS_FETCHED_PTR, null_mut(), 0),
            SQL_ERROR
        );
        t.state("HYC00");
        assert_eq!(SQLFetch(s), SQL_ERROR);
        t.state("24000");
        assert_eq!(SQLSetStmtOption(s, SQL_NOSCAN, SQL_NOSCAN_ON), SQL_SUCCESS);
        assert_eq!(
            SQLGetStmtOption(s, SQL_NOSCAN, (&raw mut val).cast()),
            SQL_SUCCESS
        );
        assert_eq!(val, 1);
    }
}
#[test]
fn parameters_and_aliases() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        t.prepare("SELECT [CompanyName] FROM Shippers WHERE CompanyName = '?' AND ShipperID = ?");
        let mut n = 0;
        assert_eq!(SQLNumParams(s, &mut n), SQL_SUCCESS);
        assert_eq!(n, 1);
        assert_eq!(
            SQLDescribeParam(s, 2, null_mut(), null_mut(), null_mut(), null_mut()),
            SQL_ERROR
        );
        t.state("07009");
        let mut q:Vec<_>="SELECT s.CompanyName AS [label], s.CompanyName FROM Shippers AS s WHERE s.ShipperID = ?".encode_utf16().collect();
        assert_eq!(SQLPrepareW(s, q.as_mut_ptr(), q.len() as i32), SQL_SUCCESS);
        let mut id = 2i32;
        assert_eq!(
            SQLBindParameter(
                s,
                1,
                SQL_PARAM_INPUT,
                SQL_C_DEFAULT,
                SQL_INTEGER,
                10,
                0,
                (&raw mut id).cast(),
                0,
                null_mut()
            ),
            SQL_SUCCESS
        );
        let mut ty = 0;
        assert_eq!(
            SQLDescribeParam(s, 1, &mut ty, null_mut(), null_mut(), null_mut()),
            SQL_SUCCESS
        );
        assert_eq!(ty, SQL_INTEGER);
        for (number, expected) in [(2, "United Package"), (3, "Federal Shipping")] {
            id = number;
            assert_eq!(SQLExecute(s), SQL_SUCCESS);
            assert_eq!(SQLFetch(s), SQL_SUCCESS);
            assert_eq!(t.text(1), expected);
            assert_eq!(t.text(2), expected);
            let mut length = 0;
            assert_eq!(
                SQLDescribeColW(
                    s,
                    1,
                    null_mut(),
                    0,
                    &mut length,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut()
                ),
                SQL_SUCCESS
            );
            assert_eq!(length, 5);
            let mut name = [0u16; 13];
            assert_eq!(
                SQLColAttributesW(
                    s,
                    1,
                    SQL_DESC_BASE_COLUMN_NAME,
                    name.as_mut_ptr().cast(),
                    26,
                    &mut length,
                    null_mut()
                ),
                SQL_SUCCESS
            );
            assert_eq!(length, 22);
            assert_eq!(String::from_utf16_lossy(&name[..11]), "CompanyName");
            assert_eq!(SQLFetch(s), SQL_NO_DATA);
            assert_eq!(SQLFreeStmt(s, SQL_CLOSE), SQL_SUCCESS);
        }
        assert_eq!(SQLFreeStmt(s, SQL_RESET_PARAMS), SQL_SUCCESS);
        assert_eq!(SQLExecute(s), SQL_ERROR);
        t.state("07002");
    }
}
#[test]
fn catalog_primary_keys() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        t.query("SELECT * FROM Shippers");
        let mut name: Vec<_> = "Order Details".encode_utf16().collect();
        assert_eq!(
            SQLPrimaryKeysW(
                s,
                null_mut(),
                0,
                null_mut(),
                0,
                name.as_mut_ptr(),
                name.len() as i16
            ),
            SQL_SUCCESS
        );
        let mut n = 0;
        assert_eq!(SQLNumResultCols(s, &mut n), SQL_SUCCESS);
        assert_eq!(n, 6);
        for (k, col) in [(1, "OrderID"), (2, "ProductID")] {
            assert_eq!(SQLFetch(s), SQL_SUCCESS);
            assert_eq!(t.text(3), "Order Details");
            assert_eq!(t.text(4), col);
            assert_eq!(t.small(5), k);
            assert!(!t.text(6).is_empty());
        }
        assert_eq!(SQLFetch(s), SQL_NO_DATA);
        assert_eq!(
            SQLPrimaryKeys(
                s,
                null_mut(),
                0,
                null_mut(),
                0,
                b"missing".as_ptr().cast_mut(),
                7
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLFetch(s), SQL_NO_DATA);
    }
}
#[test]
fn exact_values_and_metadata() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        t.query("SELECT UnitPrice FROM Products WHERE ProductID = 5");
        let (mut ty, mut size, mut scale, mut nullable) = (0, 0, 0, 0);
        assert_eq!(
            SQLDescribeCol(
                s,
                1,
                null_mut(),
                0,
                null_mut(),
                &mut ty,
                &mut size,
                &mut scale,
                &mut nullable
            ),
            SQL_SUCCESS
        );
        assert_eq!(
            (ty, size, scale, nullable),
            (SQL_DECIMAL, 19, 4, SQL_NULLABLE)
        );
        assert_eq!(SQLFetch(s), SQL_SUCCESS);
        let mut len = 0;
        let mut ns = SQL_NUMERIC_STRUCT::default();
        assert_eq!(
            SQLGetData(s, 1, SQL_C_NUMERIC, (&raw mut ns).cast(), 0, &mut len),
            SQL_SUCCESS
        );
        assert_eq!((ns.sign, ns.scale, ns.precision, len), (1, 4, 19, 19));
        assert_eq!(u128::from_le_bytes(ns.val), 213500);
        let mut f = 0f64;
        assert_eq!(
            SQLGetData(s, 1, SQL_C_DOUBLE, (&raw mut f).cast(), 0, &mut len),
            SQL_SUCCESS
        );
        assert_eq!(f, 21.35);
        let mut v = 0i64;
        assert_eq!(
            SQLGetData(s, 1, SQL_C_SBIGINT, (&raw mut v).cast(), 8, &mut len),
            SQL_SUCCESS_WITH_INFO
        );
        assert_eq!(v, 21);
        t.state("01S07");
        assert_eq!(
            SQLColumns(
                s,
                null_mut(),
                0,
                null_mut(),
                0,
                b"Products".as_ptr().cast_mut(),
                8,
                null_mut(),
                0
            ),
            SQL_SUCCESS
        );
        let mut found = false;
        while SQLFetch(s) == SQL_SUCCESS {
            if t.text(4) == "UnitPrice" {
                assert_eq!(t.small(5), SQL_DECIMAL);
                assert_eq!(t.small(7), 19);
                assert_eq!(t.small(9), 4);
                assert_eq!(t.small(10), 10);
                assert_eq!(t.small(11), SQL_NULLABLE);
                assert_eq!(t.text(18), "YES");
                found = true;
            }
        }
        assert!(found);
    }
}

#[test]
fn parameter_types_and_errors() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        t.prepare("SELECT ShipperID FROM Shippers WHERE CompanyName LIKE ?");
        let mut name: Vec<_> = "%Express".encode_utf16().collect();
        let mut length = (name.len() * 2) as isize;
        assert_eq!(
            SQLBindParameter(
                s,
                1,
                SQL_PARAM_INPUT,
                SQL_C_WCHAR,
                SQL_WVARCHAR,
                40,
                0,
                name.as_mut_ptr().cast(),
                length,
                &raw mut length
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLExecute(s), SQL_SUCCESS);
        assert_eq!(SQLFetch(s), SQL_SUCCESS);
        assert_eq!(t.text(1), "1");
        assert_eq!(SQLFetch(s), SQL_NO_DATA);

        t.prepare("SELECT OrderID FROM Orders WHERE OrderDate = ?");
        let mut date = DATE_STRUCT {
            year: 1996,
            month: 5,
            day: 2,
        };
        assert_eq!(
            SQLBindParameter(
                s,
                1,
                SQL_PARAM_INPUT,
                SQL_C_TYPE_DATE,
                SQL_TYPE_DATE,
                0,
                0,
                (&raw mut date).cast(),
                0,
                null_mut()
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLExecute(s), SQL_SUCCESS);
        for _ in 0..3 {
            assert_eq!(SQLFetch(s), SQL_SUCCESS)
        }
        assert_eq!(SQLFetch(s), SQL_NO_DATA);

        t.prepare("SELECT CustomerID FROM Customers WHERE CompanyName = ?");
        let mut word = *b"Bon app'XYZ";
        length = 8;
        assert_eq!(
            SQLBindParameter(
                s,
                1,
                SQL_PARAM_INPUT,
                SQL_C_CHAR,
                SQL_VARCHAR,
                40,
                0,
                word.as_mut_ptr().cast(),
                11,
                &raw mut length
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLExecute(s), SQL_SUCCESS);
        assert_eq!(SQLFetch(s), SQL_SUCCESS);
        assert_eq!(t.text(1), "BONAP");
        assert_eq!(SQLFetch(s), SQL_NO_DATA);
        length = SQL_NULL_DATA;
        std::hint::black_box(length);
        assert_eq!(SQLExecute(s), SQL_SUCCESS);
        assert_eq!(SQLFetch(s), SQL_NO_DATA);
        t.prepare("SELECT * FROM Shippers WHERE ShipperID = ?");
        let mut wrong = *b"two\0";
        assert_eq!(
            SQLBindParameter(
                s,
                1,
                SQL_PARAM_INPUT,
                SQL_C_CHAR,
                SQL_VARCHAR,
                40,
                0,
                wrong.as_mut_ptr().cast(),
                4,
                null_mut()
            ),
            SQL_SUCCESS
        );
        assert_eq!(SQLExecute(s), SQL_ERROR);
        t.state("42000");
    }
}

#[test]
fn long_statement_and_wide_buffers() {
    unsafe {
        let t = TestStmt::open();
        let mut query: Vec<u16> = format!(
            "{}SELECT CompanyName FROM Shippers WHERE ShipperID=1",
            " ".repeat(5000)
        )
        .encode_utf16()
        .collect();
        assert_eq!(
            SQLExecDirectW(t.stmt, query.as_mut_ptr(), query.len() as i32),
            SQL_SUCCESS
        );
        let mut label = [0xAAAAu16; 4];
        let mut len = 0;
        assert_eq!(
            SQLDescribeColW(
                t.stmt,
                1,
                label.as_mut_ptr(),
                3,
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut()
            ),
            SQL_SUCCESS_WITH_INFO
        );
        assert_eq!((label, len), ([67, 111, 0, 0xAAAA], 11));
        t.state("01004");
        let mut required = SQL_NULLABLE;
        assert_eq!(
            SQLDescribeCol(
                t.stmt,
                1,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut required
            ),
            SQL_SUCCESS
        );
        assert_eq!(required, SQL_NO_NULLS);
        assert_eq!(SQLFetch(t.stmt), SQL_SUCCESS);
        let mut got = Vec::new();
        loop {
            let mut bytes = 0;
            let rc = SQLGetData(
                t.stmt,
                1,
                SQL_C_WCHAR,
                label.as_mut_ptr().cast(),
                6,
                &mut bytes,
            );
            assert!(rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO);
            assert_eq!(bytes, ("Speedy Express".len() - got.len()) as isize * 2);
            got.extend(label.iter().copied().take_while(|&v| v != 0));
            if rc == SQL_SUCCESS {
                break;
            }
            t.state("01004");
        }
        assert_eq!(String::from_utf16_lossy(&got), "Speedy Express");
    }
}
#[test]
fn cursor_and_duplicate_ole() {
    unsafe {
        let t = TestStmt::open();
        let s = t.stmt;
        t.query("SELECT Picture, Picture FROM Categories WHERE CategoryID = 1");
        let mut b = [0u8; 256];
        let mut len = 0;
        assert_eq!(
            SQLGetData(s, 1, SQL_C_BINARY, b.as_mut_ptr().cast(), 256, &mut len),
            SQL_ERROR
        );
        t.state("24000");
        assert_eq!(SQLFetch(s), SQL_SUCCESS);
        let mut images = vec![];
        for i in [1, 2] {
            let mut bytes = Vec::new();
            loop {
                let rc = SQLGetData(s, i, SQL_C_BINARY, b.as_mut_ptr().cast(), 256, &mut len);
                assert!(matches!(rc, SQL_SUCCESS | SQL_SUCCESS_WITH_INFO));
                assert!(len > 0);
                bytes.extend_from_slice(&b[..256.min(len as usize)]);
                if rc == SQL_SUCCESS {
                    break;
                }
            }
            assert!(bytes.len() > 256);
            images.push(bytes);
        }
        assert_eq!(images[0], images[1]);
        assert_eq!(SQLFetch(s), SQL_NO_DATA);
        assert_eq!(
            SQLGetData(s, 1, SQL_C_BINARY, b.as_mut_ptr().cast(), 256, &mut len),
            SQL_ERROR
        );
        t.state("24000");
    }
}
