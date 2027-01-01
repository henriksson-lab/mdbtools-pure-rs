//! Recursive descent translation of src/sql/parser.y. A statement is fully
//! parsed before execution. In particular a bad suffix cannot change connections.
use crate::mdbtools::*;
use crate::sql::lexer::*;
use crate::sql::mdbsql::*;

type Parsed<T> = Result<T, String>;
type ColumnRef = (Option<Vec<u8>>, Vec<u8>);
const MAX_NESTING: usize = 64;
struct Parser<'a> {
    lexer: Lexer,
    sql: &'a mut MdbSQL,
    tok: i32,
    value: YYSTYPE,
}

impl Parser<'_> {
    fn take(&mut self) -> Vec<u8> {
        let old = std::mem::take(&mut self.value);
        self.tok = self.lexer.yylex(&mut self.value);
        old.name
    }
    fn eat(&mut self, tok: i32) -> bool {
        if self.tok != tok {
            return false;
        }
        self.take();
        true
    }
    fn expect(&mut self, tok: i32) -> Parsed<Vec<u8>> {
        if self.tok == tok {
            Ok(self.take())
        } else {
            Err("syntax error".into())
        }
    }
    fn identifier(&mut self) -> Parsed<Vec<u8>> {
        if matches!(self.tok, NAME | IDENT) {
            Ok(self.take())
        } else {
            Err("Expected identifier".into())
        }
    }
    fn alias(&mut self) -> Parsed<Option<Vec<u8>>> {
        if self.eat(AS) || matches!(self.tok, NAME | IDENT) {
            self.identifier().map(Some)
        } else {
            Ok(None)
        }
    }
    fn column(&mut self, allow_star: bool) -> Parsed<ColumnRef> {
        let first = self.identifier()?;
        if !self.eat('.' as i32) {
            return Ok((None, first));
        }
        let name = if allow_star && self.eat('*' as i32) {
            b"*".to_vec()
        } else {
            self.identifier()?
        };
        Ok((Some(first), name))
    }
    fn table(&mut self) -> Parsed<()> {
        let name = self.identifier()?;
        let alias = self.alias()?;
        self.sql.tables.push(MdbSQLTable { name, alias });
        self.sql.num_tables = self.sql.tables.len() as u32;
        Ok(())
    }
    fn select_list(&mut self) -> Parsed<()> {
        if self.eat(COUNT) {
            self.expect('*' as i32)?;
            self.expect(CLOSING)?;
            mdb_sql_sel_count(self.sql);
        } else if self.eat('*' as i32) {
            mdb_sql_all_columns(self.sql);
        } else {
            loop {
                let (qualifier, name) = self.column(true)?;
                let alias = if name == b"*" { None } else { self.alias()? };
                add_column(self.sql, qualifier, name, alias);
                if !self.eat(',' as i32) {
                    break;
                }
            }
        }
        Ok(())
    }
    fn order(&mut self) -> Parsed<()> {
        self.expect(BY)?;
        loop {
            let (qualifier, name) = self.column(false)?;
            let descending = if self.tok == NAME {
                let dir = self.take();
                if dir.eq_ignore_ascii_case(b"desc") {
                    true
                } else if dir.eq_ignore_ascii_case(b"asc") {
                    false
                } else {
                    return Err(format!(
                        "Expected ASC or DESC after {} in ORDER BY, not {}",
                        String::from_utf8_lossy(&name),
                        String::from_utf8_lossy(&dir)
                    ));
                }
            } else {
                false
            };
            self.sql.order_by.push(OrderColumn {
                qualifier,
                name,
                descending,
            });
            if !self.eat(',' as i32) {
                return Ok(());
            }
        }
    }
    fn query(&mut self) -> Parsed<()> {
        let command = self.tok;
        self.take();
        let mut path = Vec::new();
        match command {
            SELECT => {
                if self.eat(TOP) {
                    let n = self.expect(NUMBER)?;
                    let percent = i32::from(self.eat(PERCENT));
                    if mdb_sql_add_limit_bytes(self.sql, &n, percent) != 0 {
                        return Err(if percent != 0 {
                            "Percent values must be between 0 and 100"
                        } else {
                            "Invalid TOP value"
                        }
                        .into());
                    }
                }
                self.select_list()?;
                self.expect(FROM)?;
                self.table()?;
                if self.eat(WHERE) {
                    self.expression(0, OR)?;
                }
                if self.eat(ORDER) {
                    self.order()?;
                }
                if self.eat(LIMIT) {
                    let n = self.expect(NUMBER)?;
                    if self.sql.limit != -1 {
                        return Err("Can not have TOP and LIMIT clauses".into());
                    }
                    if mdb_sql_add_limit_bytes(self.sql, &n, 0) != 0 {
                        return Err("Invalid LIMIT value".into());
                    }
                }
            }
            CONNECT => {
                self.expect(TO)?;
                path = if self.tok == PATH {
                    self.take()
                } else {
                    self.identifier()?
                };
            }
            DISCONNECT => {}
            DESCRIBE => {
                self.expect(TABLE)?;
                self.table()?;
            }
            LIST => {
                self.expect(TABLES)?;
            }
            _ => return Err("syntax error".into()),
        }
        if self.tok != YYEOF {
            return Err("syntax error".into());
        }
        match command {
            SELECT => mdb_sql_select(self.sql),
            CONNECT => {
                mdb_sql_open(self.sql, &path);
            }
            DISCONNECT => mdb_sql_close(self.sql),
            DESCRIBE => mdb_sql_describe_table(self.sql),
            LIST => mdb_sql_listtables(self.sql),
            _ => return Err("syntax error".into()),
        }
        Ok(())
    }

    // Merge adjacent equal-size subtrees while reading a chain. IN lists and
    // flat runs of AND/OR then require only logarithmic depth to test and drop.
    fn merge(&mut self, op: i32, n: usize) {
        for _ in 0..n {
            if op == AND {
                mdb_sql_add_and(self.sql);
            } else {
                mdb_sql_add_or(self.sql);
            }
        }
    }
    fn expression(&mut self, depth: usize, op: i32) -> Parsed<()> {
        if depth >= MAX_NESTING {
            return Err("SQL expression is too deeply nested".into());
        }
        let mut n = 0usize;
        loop {
            if op == OR {
                self.expression(depth, AND)?;
            } else if self.eat(NOT) {
                let mut neg = true;
                while self.eat(NOT) {
                    neg = !neg;
                }
                self.primary(depth)?;
                if neg {
                    mdb_sql_add_not(self.sql);
                }
            } else {
                self.primary(depth)?;
            }
            n += 1;
            self.merge(op, n.trailing_zeros() as usize);
            if !self.eat(op) {
                break;
            }
        }
        self.merge(op, n.count_ones() as usize - 1);
        Ok(())
    }
    fn primary(&mut self, depth: usize) -> Parsed<()> {
        if self.eat(OPENING) {
            self.expression(depth + 1, OR)?;
            self.expect(CLOSING)?;
            return Ok(());
        }
        if matches!(self.tok, NAME | IDENT) {
            let (qualifier, name) = self.column(false)?;
            check_qualifier(self.sql, qualifier.as_deref())?;
            if self.eat(IS) {
                let op = if self.eat(NOT) {
                    MDB_NOTNULL
                } else {
                    MDB_ISNULL
                };
                self.expect(NUL)?;
                add_predicate(self.sql, &name, op, MdbValue::Null)?;
                return Ok(());
            }
            let neg = self.eat(NOT);
            if self.eat(IN) {
                self.expect(OPENING)?;
                let mut n = 0usize;
                loop {
                    let value = self.constant(0)?;
                    add_predicate(self.sql, &name, MDB_EQUAL, value)?;
                    n += 1;
                    self.merge(OR, n.trailing_zeros() as usize);
                    if !self.eat(',' as i32) {
                        break;
                    }
                }
                self.expect(CLOSING)?;
                self.merge(OR, n.count_ones() as usize - 1);
            } else if self.eat(BETWEEN) {
                let low = self.constant(0)?;
                self.expect(AND)?;
                let high = self.constant(0)?;
                add_predicate(self.sql, &name, MDB_GTEQ, low)?;
                add_predicate(self.sql, &name, MDB_LTEQ, high)?;
                mdb_sql_add_and(self.sql);
            } else {
                if neg {
                    return Err("Expected IN or BETWEEN".into());
                }
                let op = self.operator()?;
                let value = self.constant(0)?;
                add_predicate(self.sql, &name, op, value)?;
            }
            if neg {
                mdb_sql_add_not(self.sql);
            }
        } else {
            let left = self.constant(0)?;
            let op = self.operator()?;
            if matches!(self.tok, NAME | IDENT) {
                let (qualifier, name) = self.column(false)?;
                check_qualifier(self.sql, qualifier.as_deref())?;
                let reversed = match op {
                    MDB_GT => MDB_LT,
                    MDB_LT => MDB_GT,
                    MDB_GTEQ => MDB_LTEQ,
                    MDB_LTEQ => MDB_GTEQ,
                    MDB_LIKE | MDB_ILIKE => {
                        return Err("The pattern of LIKE must be on its right".into())
                    }
                    _ => op,
                };
                add_predicate(self.sql, &name, reversed, left)?;
            } else {
                let right = self.constant(0)?;
                eval_literals(self.sql, left, op, right)?;
            }
        }
        Ok(())
    }
    fn operator(&mut self) -> Parsed<i32> {
        let op = match self.tok {
            EQ => MDB_EQUAL,
            GT => MDB_GT,
            LT => MDB_LT,
            LTEQ => MDB_LTEQ,
            GTEQ => MDB_GTEQ,
            NEQ => MDB_NEQ,
            LIKE => MDB_LIKE,
            ILIKE => MDB_ILIKE,
            _ => return Err("Expected comparison operator".into()),
        };
        self.take();
        Ok(op)
    }
    fn constant(&mut self, depth: usize) -> Parsed<MdbValue> {
        if depth >= MAX_NESTING {
            return Err("SQL expression is too deeply nested".into());
        }
        match self.tok {
            NUMBER | STRING => Ok(literal(&self.take())),
            DATE_LITERAL => date_literal(&self.take()),
            STRPTIME => {
                self.take();
                let data = self.constant(depth + 1)?;
                self.expect(',' as i32)?;
                let format = self.constant(depth + 1)?;
                self.expect(CLOSING)?;
                parse_strptime(data, format)
            }
            63 => {
                self.take();
                next_param(self.sql)
            }
            _ => Err("syntax error".into()),
        }
    }
}

/// Parse and execute a statement. Errors retain the first useful diagnostic.
pub fn yyparse(sql: &mut MdbSQL, lexer: Lexer) -> i32 {
    sql.num_params = 0;
    let mut parser = Parser {
        sql,
        lexer,
        tok: YYEOF,
        value: YYSTYPE::default(),
    };
    parser.take();
    if let Err(message) = parser.query() {
        mdb_sql_reset(sql);
        mdb_sql_set_error(sql, &message);
        return 1;
    }
    0
}
