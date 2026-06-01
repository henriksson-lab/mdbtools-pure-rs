#![cfg(feature = "cli")]

//! Subprocess tests for the `mdb-schema` binary.
//!
//! These exercise the schema-generation options against the Northwind fixture
//! (`tests/data/nwind.mdb`). Flag spellings and default-on/off behaviour were
//! verified against `mdbtools/src/util/mdb-schema.c` (the GOptionEntry table)
//! and `mdbtools/src/libmdb/backend.c` (`mdb_print_schema`,
//! `generate_table_schema`, `mdb_get_relationships`, and the per-backend
//! capability masks in `mdb_init_backends`).
//!
//! Key facts confirmed from the C sources:
//!   * MDB_SHEXP_DEFAULT = CST_NOTNULL | COMMENTS | INDEXES | RELATIONS.
//!     So by default: NOT NULL, indexes, relations and comments are ON;
//!     DROP TABLE, NOT EMPTY and DEFAULT VALUES are OFF.
//!   * `mdb_print_schema` masks the requested options against the chosen
//!     backend's `capabilities` (`export_options &= capabilities`). Therefore a
//!     flag only takes effect if the backend supports it:
//!       - postgres: DROPTABLE|NOTNULL|NOTEMPTY|COMMENTS|INDEXES|RELATIONS|DEFVALUES|BULK
//!       - mysql:    DROPTABLE|NOTNULL|NOTEMPTY|INDEXES|RELATIONS|DEFVALUES|BULK  (no COMMENTS proper)
//!       - sqlite:   DROPTABLE|DEFVALUES|BULK|INDEXES|NOTNULL                    (no RELATIONS, no COMMENTS)
//!       - access:   DROPTABLE|NOTNULL|DEFVALUES                                 (no INDEXES/RELATIONS/COMMENTS)
//!   * Only postgres uses `mdbi_register_backend2` with the
//!     "CREATE TABLE IF NOT EXISTS %s" template; every other backend uses the
//!     plain "CREATE TABLE %s" template.
//!     NOTE: the task hint suggested sqlite emits "CREATE TABLE IF NOT EXISTS",
//!     but per backend.c sqlite uses the plain "CREATE TABLE" template and
//!     places PRIMARY KEY inline in the table body; the tests assert the real
//!     (C-matching) behaviour.
//!   * postgres lower-cases identifiers in CREATE/COLUMN/INDEX contexts via the
//!     `to_lower_case` normaliser, but FK relation ALTER statements preserve the
//!     original object names ("Orders", "Customers", ...).

use std::process::Command;

const MDB: &str = "tests/data/nwind.mdb";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mdbtools")
}

/// Run `mdbtools schema` with the given args, return (stdout, stderr, exit_code).
fn run(args: &[&str]) -> (String, String, i32) {
    let mut full: Vec<&str> = Vec::with_capacity(args.len() + 1);
    full.push("schema"); // mdbtools subcommand
    full.extend_from_slice(args);
    let out = Command::new(bin())
        .args(&full)
        .output()
        .expect("failed to spawn mdbtools schema");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code().unwrap_or(-1),
    )
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

// ---------------------------------------------------------------------------
// 1. Default schema: a CREATE TABLE per user table plus column definitions.
// ---------------------------------------------------------------------------

#[test]
fn default_schema_has_tables_and_columns() {
    // Use postgres so we get a deterministic, fully-featured dialect.
    let (out, err, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0, "mdb-schema exited nonzero; stderr=\n{err}");

    // Each Northwind user table should produce a CREATE TABLE.
    // postgres lower-cases identifiers, so match lower-cased names.
    for tbl in [
        "order details",
        "orders",
        "products",
        "shippers",
        "categories",
        "customers",
        "employees",
        "suppliers",
    ] {
        let needle = format!("CREATE TABLE IF NOT EXISTS \"{tbl}\"");
        assert!(
            out.contains(&needle),
            "missing `{needle}` in default schema output:\n{out}"
        );
    }

    // Column definitions present (CustomerID etc., lower-cased for postgres).
    assert!(out.contains("\"customerid\""), "missing customerid column");
    assert!(out.contains("\"orderid\""), "missing orderid column");
    assert!(out.contains("\"productid\""), "missing productid column");
    assert!(
        out.contains("\"companyname\""),
        "missing companyname column"
    );

    // Sanity: at least the 8 main user tables (there may be more, e.g. Umsätze).
    assert!(
        count(&out, "CREATE TABLE") >= 8,
        "expected >=8 CREATE TABLE statements, got {}",
        count(&out, "CREATE TABLE")
    );
}

// ---------------------------------------------------------------------------
// 2. DROP TABLE: off by default, --drop-table turns it on, --no-drop-table off.
// ---------------------------------------------------------------------------

#[test]
fn drop_table_flag() {
    // Default: MDB_SHEXP_DEFAULT does NOT include DROPTABLE -> no DROP TABLE.
    let (def, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&def, "DROP TABLE"),
        0,
        "DROP TABLE should be absent by default"
    );

    // --drop-table -> one DROP TABLE per table.
    let (drop, _, code) = run(&["--drop-table", MDB, "postgres"]);
    assert_eq!(code, 0);
    let n = count(&drop, "DROP TABLE");
    assert!(n >= 8, "expected >=8 DROP TABLE statements, got {n}");
    // postgres template is "DROP TABLE IF EXISTS %s;".
    assert!(
        drop.contains("DROP TABLE IF EXISTS \"orders\";"),
        "missing postgres DROP TABLE IF EXISTS for orders"
    );

    // --no-drop-table -> explicitly off.
    let (nodrop, _, code) = run(&["--no-drop-table", MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&nodrop, "DROP TABLE"),
        0,
        "--no-drop-table should suppress DROP TABLE"
    );
}

// ---------------------------------------------------------------------------
// 3. Indexes: on by default (CREATE INDEX / PRIMARY KEY), --no-indexes off.
// ---------------------------------------------------------------------------

#[test]
fn index_flag() {
    let (def, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);

    // Default emits CREATE INDEX and PRIMARY KEY constraints.
    let def_indexes = count(&def, "CREATE INDEX");
    let def_pkeys = count(&def, "PRIMARY KEY");
    assert!(def_indexes > 0, "expected CREATE INDEX by default");
    assert!(def_pkeys > 0, "expected PRIMARY KEY by default");
    // Concrete example: order details composite primary key.
    assert!(
        def.contains("PRIMARY KEY (\"orderid\", \"productid\")"),
        "missing composite PK for order details"
    );

    // --no-indexes removes them all.
    let (noidx, _, code) = run(&["--no-indexes", MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&noidx, "CREATE INDEX"),
        0,
        "--no-indexes left indexes"
    );
    assert_eq!(
        count(&noidx, "PRIMARY KEY"),
        0,
        "--no-indexes left primary keys"
    );

    // Count difference between default and --no-indexes.
    let def_total = def_indexes + def_pkeys;
    assert!(
        def_total > 0,
        "expected a positive index count difference, got default={def_total}, no-indexes=0"
    );
}

// ---------------------------------------------------------------------------
// 4. Relations (foreign keys): on by default for postgres, --no-relations off.
// ---------------------------------------------------------------------------

#[test]
fn relations_flag_postgres() {
    let (def, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);

    // Default emits FK ALTER TABLE ... ADD CONSTRAINT ... FOREIGN KEY ... REFERENCES.
    let fks = count(&def, "FOREIGN KEY");
    assert!(fks >= 7, "expected >=7 Northwind FKs, got {fks}");
    assert!(def.contains("-- CREATE Relationships ..."));
    assert!(def.contains("ADD CONSTRAINT"));

    // Northwind: Orders references Customers / Employees / Shippers.
    assert!(
        def.contains("ALTER TABLE \"Orders\" ADD CONSTRAINT")
            && def.contains("FOREIGN KEY (\"customerid\") REFERENCES \"Customers\""),
        "missing Orders -> Customers FK"
    );
    assert!(
        def.contains("REFERENCES \"Employees\""),
        "missing Orders -> Employees FK"
    );
    assert!(
        def.contains("REFERENCES \"Shippers\""),
        "missing Orders -> Shippers FK"
    );
    // Order Details references Orders and Products.
    assert!(
        def.contains("ALTER TABLE \"Order Details\" ADD CONSTRAINT")
            && def.contains("REFERENCES \"Orders\""),
        "missing Order Details -> Orders FK"
    );
    assert!(
        def.contains("REFERENCES \"Products\""),
        "missing Order Details -> Products FK"
    );
    // Products references Categories and Suppliers.
    assert!(
        def.contains("REFERENCES \"Categories\""),
        "missing Products -> Categories FK"
    );
    assert!(
        def.contains("REFERENCES \"Suppliers\""),
        "missing Products -> Suppliers FK"
    );

    // --no-relations suppresses the FK statements; the section header is then
    // also gone because RELATIONS is masked off.
    let (norel, _, code) = run(&["--no-relations", MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&norel, "FOREIGN KEY"),
        0,
        "--no-relations should drop FK constraints"
    );
    assert!(
        !norel.contains("-- CREATE Relationships ..."),
        "--no-relations should drop the relations section entirely"
    );
}

// ---------------------------------------------------------------------------
// 5. Constraints: NOT NULL (default on), --no-not-null off, --not-empty CHECK.
// ---------------------------------------------------------------------------

#[test]
fn not_null_constraint_flag() {
    // NOT NULL is in MDB_SHEXP_DEFAULT, so present by default.
    let (def, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);
    let def_nn = count(&def, "NOT NULL");
    assert!(def_nn > 0, "expected NOT NULL constraints by default");
    // Order Details columns are required.
    assert!(
        def.contains("\"productid\"") && def.contains("NOT NULL"),
        "expected NOT NULL on required column"
    );

    // --no-not-null removes them.
    let (nonn, _, code) = run(&["--no-not-null", MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&nonn, "NOT NULL"),
        0,
        "--no-not-null should remove NOT NULL constraints"
    );
}

#[test]
fn not_empty_constraint_flag() {
    // NOT EMPTY is OFF by default; --not-empty enables CHECK (col <>'').
    // postgres supports CST_NOTEMPTY.
    let (def, _, _) = run(&[MDB, "postgres"]);
    assert_eq!(count(&def, "<>''"), 0, "NOT EMPTY off by default");

    let (ne, _, code) = run(&["--not-empty", MDB, "postgres"]);
    assert_eq!(code, 0);
    let checks = count(&ne, "<>''");
    assert!(
        checks > 0,
        "--not-empty should emit CHECK (... <>'') constraints"
    );
    assert!(
        ne.contains("ADD CHECK (") && ne.contains("<>'')"),
        "missing ADD CHECK (... <>'') syntax"
    );
}

// ---------------------------------------------------------------------------
// 6. Comments: COMMENT ON ... (postgres), default on, --no-comments off.
// ---------------------------------------------------------------------------

#[test]
fn comments_flag_postgres() {
    // COMMENTS is in MDB_SHEXP_DEFAULT and postgres supports it.
    let (def, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);
    let def_comments = count(&def, "COMMENT ON");
    assert!(
        def_comments > 0,
        "expected COMMENT ON by default for postgres"
    );
    // Northwind tables/columns carry descriptions.
    assert!(def.contains("COMMENT ON TABLE"), "missing COMMENT ON TABLE");
    assert!(
        def.contains("COMMENT ON COLUMN"),
        "missing COMMENT ON COLUMN"
    );

    // --no-comments drops them.
    let (noc, _, code) = run(&["--no-comments", MDB, "postgres"]);
    assert_eq!(code, 0);
    assert_eq!(
        count(&noc, "COMMENT ON"),
        0,
        "--no-comments should drop COMMENT ON statements"
    );
}

// ---------------------------------------------------------------------------
// 7. Per-backend dialect differences + -T single-table restriction.
// ---------------------------------------------------------------------------

#[test]
fn postgres_dialect() {
    let (out, _, code) = run(&[MDB, "postgres"]);
    assert_eq!(code, 0);
    // Double-quoted identifiers.
    assert!(
        out.contains("\"orders\""),
        "postgres should use \"quoted\" idents"
    );
    // VARCHAR type and IF NOT EXISTS table template.
    assert!(out.contains("VARCHAR"), "postgres should use VARCHAR");
    assert!(
        out.contains("CREATE TABLE IF NOT EXISTS"),
        "postgres should use CREATE TABLE IF NOT EXISTS"
    );
    // Postgres-specific encoding statement.
    assert!(
        out.contains("SET client_encoding"),
        "postgres should emit SET client_encoding"
    );
    // No backticks.
    assert!(!out.contains('`'), "postgres should not use backticks");
}

#[test]
fn mysql_dialect() {
    let (out, _, code) = run(&[MDB, "mysql"]);
    assert_eq!(code, 0);
    // Backtick identifiers, original case preserved.
    assert!(out.contains("`Orders`"), "mysql should use backtick idents");
    assert!(
        out.contains("`Order Details`"),
        "mysql should preserve case"
    );
    // Plain CREATE TABLE (no IF NOT EXISTS for the table template).
    assert!(
        out.contains("CREATE TABLE `"),
        "mysql should use plain CREATE TABLE"
    );
    assert!(
        !out.contains("CREATE TABLE IF NOT EXISTS"),
        "mysql does NOT use CREATE TABLE IF NOT EXISTS"
    );
    // mysql auto-increment for the autonumber primary key.
    assert!(
        out.contains("auto_increment"),
        "mysql should use auto_increment for serial column"
    );
    // mysql supports relations.
    assert!(
        out.contains("FOREIGN KEY"),
        "mysql should emit FK relations"
    );
    // No double-quoted identifiers / postgres encoding line.
    assert!(
        !out.contains("SET client_encoding"),
        "mysql should not emit SET client_encoding"
    );
}

#[test]
fn sqlite_dialect() {
    let (out, _, code) = run(&[MDB, "sqlite"]);
    assert_eq!(code, 0);
    // Backtick identifiers.
    assert!(
        out.contains("`Orders`"),
        "sqlite should use backtick idents"
    );
    // Plain CREATE TABLE; PRIMARY KEY placed inline in the table body
    // (sqlite cannot ALTER TABLE ADD PRIMARY KEY).
    // NOTE: sqlite uses the plain "CREATE TABLE %s" template per backend.c,
    // NOT "CREATE TABLE IF NOT EXISTS" (that template is postgres-only).
    assert!(
        out.contains("CREATE TABLE `"),
        "sqlite should use plain CREATE TABLE"
    );
    assert!(
        !out.contains("CREATE TABLE IF NOT EXISTS"),
        "sqlite does NOT use CREATE TABLE IF NOT EXISTS"
    );
    assert!(
        out.contains(", PRIMARY KEY (`OrderID`, `ProductID`)"),
        "sqlite should place composite PK inline in CREATE TABLE"
    );
    // sqlite capabilities exclude RELATIONS and COMMENTS, so neither appears,
    // even though both are in MDB_SHEXP_DEFAULT (masked off by capabilities).
    assert_eq!(
        count(&out, "FOREIGN KEY"),
        0,
        "sqlite does not support relations"
    );
    assert!(
        !out.contains("-- CREATE Relationships ..."),
        "sqlite should not emit the relations section (capability masked)"
    );
    assert_eq!(
        count(&out, "COMMENT ON"),
        0,
        "sqlite does not support COMMENT ON"
    );
}

#[test]
fn table_restriction_flag() {
    // -T Customers restricts output to a single table.
    let (out, _, code) = run(&["-T", "Customers", MDB, "postgres"]);
    assert_eq!(code, 0, "-T Customers should succeed");
    assert_eq!(
        count(&out, "CREATE TABLE"),
        1,
        "-T Customers should emit exactly one CREATE TABLE"
    );
    assert!(
        out.contains("CREATE TABLE IF NOT EXISTS \"customers\""),
        "expected the Customers table"
    );
    // Other tables must not appear.
    assert!(
        !out.contains("\"orders\""),
        "-T Customers leaked the orders table"
    );
    // Columns of Customers present.
    assert!(out.contains("\"customerid\""), "missing customerid column");

    // Long form --table behaves the same.
    let (out2, _, code2) = run(&["--table", "Customers", MDB, "postgres"]);
    assert_eq!(code2, 0);
    assert_eq!(count(&out2, "CREATE TABLE"), 1);
}

#[test]
fn unknown_table_errors() {
    // A nonexistent table name returns a nonzero exit code and an error msg.
    let (_, err, code) = run(&["-T", "NoSuchTable", MDB, "postgres"]);
    assert_ne!(code, 0, "unknown table should exit nonzero");
    assert!(
        err.contains("No table named") && err.contains("NoSuchTable"),
        "expected 'No table named NoSuchTable' on stderr, got:\n{err}"
    );
}

#[test]
fn access_backend_default() {
    // Default backend (no positional backend arg) is "access": [bracket] idents.
    let (out, _, code) = run(&[MDB]);
    assert_eq!(code, 0);
    assert!(
        out.contains("CREATE TABLE [Orders]"),
        "access uses [bracket] idents"
    );
    assert!(out.contains("[OrderID]"), "access bracket column idents");
    // access supports NOT NULL but not INDEXES/RELATIONS/COMMENTS.
    assert!(out.contains("NOT NULL"), "access supports NOT NULL");
    assert_eq!(count(&out, "FOREIGN KEY"), 0, "access has no relations");
    assert_eq!(count(&out, "CREATE INDEX"), 0, "access has no indexes");
}
