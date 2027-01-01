//! `queries` subcommand — port of `mdb-queries` (mdbtools/src/util/mdb-queries.c).
//!
//! Lists the queries stored in a database, or dumps the SQL for a named query.

use std::io::Write;

use crate::libmdb::data::*;
use crate::mdbtools::*;
use crate::safe::{Catalog, Db};
use crate::tools::util::{CheckedWriter, RawBuffer};

const QUERY_BIND_SIZE: usize = 200000;

/// MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

const USAGE_LINE: &str = "Usage:\n  mdbtools queries [OPTION...] <file> <query name> - list or export queries from an Access database";

/// lenient atoi: parse optional sign, leading decimal digits.
fn catoi(s: &[u8]) -> i32 {
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && s[i] == b'-' {
        neg = true;
        i += 1;
    } else if i < s.len() && s[i] == b'+' {
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[i] - b'0') as i64);
        i += 1;
    }
    let v = if neg { -v } else { v };
    v as i32
}

struct QueryFields {
    attribute: RawBuffer,
    expression: RawBuffer,
    flag: RawBuffer,
    name1: RawBuffer,
    name2: RawBuffer,
    objectid: RawBuffer,
    order: RawBuffer,
}

impl QueryFields {
    fn new(size: usize) -> Self {
        Self {
            attribute: RawBuffer::new(size),
            expression: RawBuffer::new(size),
            flag: RawBuffer::new(size),
            name1: RawBuffer::new(size),
            name2: RawBuffer::new(size),
            objectid: RawBuffer::new(size),
            order: RawBuffer::new(size),
        }
    }
}

fn ident(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}
fn parameter(name: &str, ty: i32) -> String {
    let ty = match ty {
        MDB_BOOL => "Bit",
        MDB_BYTE => "Byte",
        MDB_INT => "Short",
        MDB_LONGINT => "Long",
        MDB_MONEY => "Currency",
        MDB_FLOAT => "IEEESingle",
        MDB_DOUBLE => "IEEEDouble",
        MDB_DATETIME => "DateTime",
        MDB_BINARY => "Binary",
        MDB_TEXT => "Text",
        MDB_OLE => "LongBinary",
        MDB_MEMO => "LongText",
        MDB_REPID => "Guid",
        MDB_NUMERIC => "Decimal",
        _ => "Value",
    };
    let name = if name.contains('[') {
        name.to_owned()
    } else {
        name.split('!').map(ident).collect::<Vec<_>>().join("!")
    };
    format!("{name} {ty}")
}

struct Source {
    names: Vec<String>,
    sql: String,
    conditions: Vec<String>,
}
impl Source {
    fn table(name: &str, alias: &str) -> Self {
        let mut sql = ident(name);
        let key = if alias.is_empty() {
            name
        } else {
            sql.push_str(" AS ");
            sql.push_str(&ident(alias));
            alias
        };
        Self {
            names: vec![key.to_owned()],
            sql,
            conditions: Vec::new(),
        }
    }
    fn contains(&self, name: &str) -> bool {
        self.names.iter().any(|key| key.eq_ignore_ascii_case(name))
    }
    fn render(&self, nested: bool) -> String {
        if self.conditions.is_empty() {
            return self.sql.clone();
        }
        let on = if self.conditions.len() == 1 {
            self.conditions[0].clone()
        } else {
            format!("({})", self.conditions.join(") AND ("))
        };
        let sql = format!("{} ON {on}", self.sql);
        if nested {
            format!("({sql})")
        } else {
            sql
        }
    }
}
#[derive(Default)]
struct SqlParts {
    kind: i32,
    flags: i32,
    target: String,
    predicate: String,
    filter: String,
    having: String,
    sources: Vec<Source>,
    joins: Vec<(String, String, String, i32)>,
    columns: Vec<String>,
    targets: Vec<String>,
    parameters: Vec<String>,
    grouping: Vec<String>,
    sorting: Vec<String>,
    unions: Vec<String>,
    rows: Vec<String>,
    pivot: Vec<String>,
    values: Vec<String>,
    row_groups: Vec<String>,
}
impl SqlParts {
    fn add(&mut self, attribute: i32, flag: i32, a: &str, b: &str, expr: &str) {
        match attribute {
            1 => {
                self.kind = flag;
                self.target = ident(a);
            }
            2 => self.parameters.push(parameter(a, flag)),
            3 => {
                self.flags = flag;
                self.predicate = if flag & 8 != 0 {
                    " DISTINCTROW"
                } else if flag & 2 != 0 {
                    " DISTINCT"
                } else {
                    ""
                }
                .to_owned();
                if flag & 0x30 != 0 {
                    self.predicate.push_str(" TOP ");
                    self.predicate.push_str(a);
                    if flag & 0x20 != 0 {
                        self.predicate.push_str(" PERCENT");
                    }
                }
            }
            5 if a.is_empty() && !expr.is_empty() => {
                self.unions.push(expr.trim_ascii_end().to_owned())
            }
            5 => self.sources.push(Source::table(a, b)),
            6 => {
                let column = if a.is_empty() || a == expr {
                    expr.to_owned()
                } else {
                    format!("{expr} AS {}", ident(a))
                };
                self.columns.push(column.clone());
                match flag {
                    1 => self.pivot.push(expr.to_owned()),
                    2 => self.rows.push(column),
                    _ => self.values.push(column),
                }
                if !b.is_empty() {
                    self.targets.push(ident(b));
                }
            }
            7 => self
                .joins
                .push((a.to_owned(), b.to_owned(), expr.to_owned(), flag)),
            8 => self.filter = format!(" WHERE {expr}"),
            9 => {
                self.grouping.push(expr.to_owned());
                if flag != 1 {
                    self.row_groups.push(expr.to_owned());
                }
            }
            10 => self.having = format!(" HAVING {expr}"),
            11 => self.sorting.push(if a == "D" {
                format!("{expr} DESC")
            } else {
                expr.to_owned()
            }),
            _ => {}
        }
    }

    // Fold joins in catalog order. Earlier joins become parenthesized
    // sources, with no recursive traversal or fixed-size assembly buffer.
    fn build_from_clause(&mut self) -> String {
        for (a, b, expr, flag) in self.joins.drain(..) {
            if let Some(src) = self
                .sources
                .iter_mut()
                .find(|t| t.contains(&a) && t.contains(&b))
            {
                if !src.conditions.is_empty() {
                    src.conditions.push(expr);
                }
                continue;
            }
            let mut take = |name: &str| {
                self.sources
                    .iter()
                    .position(|s| s.contains(name))
                    .map(|i| self.sources.remove(i))
                    .unwrap_or_else(|| Source::table(name, ""))
            };
            let mut left = take(&a);
            let right = take(&b);
            let join = match flag {
                2 => "LEFT",
                3 => "RIGHT",
                _ => "INNER",
            };
            let sql = format!("{} {join} JOIN {}", left.render(true), right.render(true));
            left.names.extend(right.names);
            self.sources.push(Source {
                names: left.names,
                sql,
                conditions: vec![expr],
            });
        }
        self.sources
            .iter()
            .map(|t| t.render(false))
            .collect::<Vec<_>>()
            .join(",")
    }

    fn render(mut self) -> String {
        let clause = |prefix: &str, items: &[String]| {
            if items.is_empty() {
                String::new()
            } else {
                format!("{prefix}{}", items.join(","))
            }
        };
        let tables = self.build_from_clause();
        let mut sql = String::new();
        if !self.parameters.is_empty() {
            sql.push_str(&format!("PARAMETERS {}; ", self.parameters.join(",")));
        }
        let order = clause("ORDER BY ", &self.sorting);
        if self.kind == 9 {
            sql.push_str(&self.unions.join(if self.flags & 2 != 0 {
                " UNION "
            } else {
                " UNION ALL "
            }));
            sql.push(' ');
            sql.push_str(&order);
            return sql;
        }
        if self.kind == 3 {
            sql.push_str(&format!("INSERT INTO {} ", self.target));
            if !self.targets.is_empty() {
                sql.push_str(&format!("({}) ", self.targets.join(",")));
            }
        }
        if self.kind == 6 {
            sql.push_str(&format!("TRANSFORM {} ", self.values.join(",")));
            self.columns = self.rows;
            self.grouping = self.row_groups;
        } else if self.flags & 1 != 0 {
            self.columns.insert(0, "*".to_owned());
        }
        sql.push_str(&format!(
            "SELECT{} {}",
            self.predicate,
            self.columns.join(",")
        ));
        if self.kind == 2 {
            sql.push_str(&format!(" INTO {}", self.target));
        }
        sql.push_str(&format!(
            " FROM {tables}{}{}{}",
            self.filter,
            clause(" GROUP BY ", &self.grouping),
            self.having
        ));
        if self.kind != 6 || !order.is_empty() {
            sql.push(' ');
        }
        sql.push_str(&order);
        if self.kind == 6 {
            sql.push_str(&format!(" PIVOT {}", self.pivot.join(",")));
        } else if self.flags & 4 != 0 {
            sql.push_str(" WITH OWNERACCESS OPTION");
        }
        sql
    }
}

/// `mdb-queries [options] <file> [query name]`
///
/// Original GOption flags (mdb-queries.c):
///   -L/--list, -1/--newline, -d/--delimiter `<delim>`, --version
#[derive(clap::Args, Debug)]
#[command(
    about = "list or export queries from an Access database",
    // mdb-queries.c does not use -h/-V as real flags, but its --version is a
    // plain long-only flag printing the mdbtools version (NOT clap's auto one);
    // disable clap's auto --version so our manual `version` flag matches.
    disable_version_flag = true
)]
pub struct Args {
    /// List queries in the database (default if no query name is passed)
    #[arg(short = 'L', long = "list")]
    list: bool,

    /// Use newline as the delimiter (used in conjunction with listing)
    #[arg(short = '1', long = "newline")]
    newline: bool,

    /// Specify delimiter to use
    #[arg(short = 'd', long = "delimiter", value_name = "delim")]
    delimiter: Option<String>,

    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// Database file
    #[arg(value_name = "file")]
    file: Option<String>,

    /// Query name to export (omit to list)
    #[arg(value_name = "query name")]
    query_name: Option<String>,
}

pub fn run(args: Args) -> i32 {
    {
        let bind_size = QUERY_BIND_SIZE;
        let mut fields = QueryFields::new(bind_size);
        let mut sql = SqlParts::default();
        let mut out = CheckedWriter::new(std::io::stdout().lock());
        if args.version {
            if args.file.is_some() {
                eprintln!("{USAGE_LINE}");
            }
            let _ = writeln!(out, "{MDB_FULL_VERSION}");
            return out.status().max(args.file.is_some() as i32);
        }
        let Some(file) = args.file.as_ref() else {
            eprintln!("Wrong number of arguments.\n\n{USAGE_LINE}");
            return 1;
        };
        /* open the database */
        let mut db = match Db::open(file) {
            Ok(db) => db,
            Err(_) => {
                eprintln!("Couldn't open database.");
                return 1;
            }
        };
        mdb_set_bind_size(db.handle_mut(), bind_size);

        /* read the catalog */
        let catalog = match db.read_catalog(MDB_ANY) {
            Some(catalog) => catalog,
            None => {
                eprintln!("File does not appear to be an Access database");
                return 1;
            }
        };

        if let Some(query_name) = args.query_name.as_deref().filter(|_| !args.list) {
            /* let's get the entry for the user specified query */
            let query_object_name = catalog
                .iter()
                .find(|entry| {
                    entry.object_type() == MDB_QUERY
                        && entry.name_cstr().to_bytes() == query_name.as_bytes()
                })
                .map(|entry| entry.name_cstr().to_owned());

            let Some(query_object_name) = query_object_name else {
                let qn = query_name;
                eprintln!("Couldn't locate the specified query: {}", qn);
                return 1;
            };

            /* Let's get the id for the query */
            let Some(query_id) = mdb_get_query_id(&mut db, query_object_name.to_bytes()) else {
                return 1;
            };

            let Some(mut table_owner) = db.read_table("MSysQueries") else {
                return 1;
            };
            let (mdb, table) = table_owner.handle_and_def();

            fields.attribute.bind_by_cstr(table, c"Attribute", None);
            fields.expression.bind_by_cstr(table, c"Expression", None);
            fields.flag.bind_by_cstr(table, c"Flag", None);
            fields.name1.bind_by_cstr(table, c"Name1", None);
            fields.name2.bind_by_cstr(table, c"Name2", None);
            fields.objectid.bind_by_cstr(table, c"ObjectId", None);
            fields.order.bind_by_cstr(table, c"Order", None);

            mdb_rewind_table(table);

            while mdb_fetch_row(mdb, table) != 0 {
                if query_id.as_slice() == fields.objectid.cstr_slice(table) {
                    sql.add(
                        catoi(fields.attribute.cstr_slice(table)),
                        catoi(fields.flag.cstr_slice(table)),
                        &String::from_utf8_lossy(fields.name1.cstr_slice(table)),
                        &String::from_utf8_lossy(fields.name2.cstr_slice(table)),
                        &String::from_utf8_lossy(fields.expression.cstr_slice(table)),
                    );
                }
            }
            if let Some(err) = &mdb.read_error {
                eprintln!("{err}");
                return 1;
            }
            let _ = writeln!(out, "{}", sql.render());
        } else {
            let delimiter = if args.newline {
                "\n"
            } else {
                args.delimiter.as_deref().unwrap_or(" ")
            };
            for entry in catalog.iter().filter(|e| e.object_type() == MDB_QUERY) {
                let _ = write!(out, "{}{delimiter}", entry.name());
            }
            if !args.newline {
                let _ = writeln!(out);
            }
        }
        out.status()
    }
}

/// char * mdb_get_query_id(MdbHandle *mdb, char *query)
fn mdb_get_query_id(db: &mut Db, query: &[u8]) -> Option<Vec<u8>> {
    let bind_size = db.handle_mut().bind_size;
    let mut id = RawBuffer::new(bind_size);
    let mut name = RawBuffer::new(bind_size);
    let mut ty = RawBuffer::new(bind_size);

    let mut table_owner = db.read_table("MSysObjects")?;
    let (mdb, table) = table_owner.handle_and_def();

    let mut result = None;
    id.bind_by_cstr(table, c"Id", None);
    name.bind_by_cstr(table, c"Name", None);
    ty.bind_by_cstr(table, c"Type", None);

    mdb_rewind_table(table);

    while mdb_fetch_row(mdb, table) != 0 {
        if query == name.cstr_slice(table) && catoi(ty.cstr_slice(table)) & 0x7f == MDB_QUERY {
            result = Some(id.cstr_slice(table).to_vec());
            break;
        }
    }

    result
}
