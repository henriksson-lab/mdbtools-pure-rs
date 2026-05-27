//! Hand-written port of `src/sql/parser.y` (the bison grammar).
//!
//! This is a recursive-descent parser that drives exactly the same
//! `mdb_sql_*` builder calls, in the same order, as the bison semantic
//! actions, producing identical effects on the `MdbSQL` object.
//!
//! The bison grammar (reproduced for reference):
//!
//! ```text
//! stmt:        query | error
//! query:       SELECT top_clause column_list FROM table where_clause limit_clause
//!            | CONNECT TO database
//!            | DISCONNECT
//!            | DESCRIBE TABLE table
//!            | LIST TABLES
//! top_clause:  /empty/ | TOP NUMBER | TOP NUMBER PERCENT
//! where_clause:/empty/ | WHERE sarg_list
//! limit_clause:/empty/ | LIMIT NUMBER
//! sarg_list:   sarg | OPENING sarg_list CLOSING | NOT sarg_list
//!            | sarg_list OR sarg_list | sarg_list AND sarg_list
//! sarg:        identifier operator constant
//!            | constant operator identifier
//!            | constant operator constant
//!            | identifier nulloperator
//! identifier:  NAME | IDENT
//! operator:    EQ|GT|LT|LTEQ|GTEQ|NEQ|LIKE|ILIKE
//! nulloperator:IS NUL | IS NOT NUL
//! constant:    STRPTIME constant ',' constant CLOSING | NUMBER | STRING
//! database:    PATH | NAME | IDENT
//! table:       identifier
//! column_list: COUNT '*' CLOSING | '*' | column | column ',' column_list
//! column:      identifier
//! ```

use crate::sql::lexer::*;
use crate::sql::mdbsql::*;
use crate::mdbtools::*;
use std::os::raw::{c_char, c_int, c_void};

/// Operator-precedence sentinels matching bison `%left`/`%right`.
/// (only used internally for the sarg_list expression parser)

/// Parser state, equivalent to the bison `sql_context` plus the lookahead.
struct Parser {
    lexer: Lexer,
    mdb: *mut MdbSQL,
    /// one-token lookahead
    tok: c_int,
    lval: YYSTYPE,
    /// set to true on a syntax error (mirrors bison returning non-zero)
    error: bool,
}

impl Parser {
    unsafe fn new(mdb: *mut MdbSQL, lexer: Lexer) -> Parser {
        let mut p = Parser {
            lexer,
            mdb,
            tok: 0,
            lval: YYSTYPE::default(),
            error: false,
        };
        p.advance();
        p
    }

    /// Pull the next token into the lookahead.
    unsafe fn advance(&mut self) {
        let mut lval = YYSTYPE::default();
        self.tok = self.lexer.yylex(&mut lval);
        self.lval = lval;
    }

    /// Report a parse error: this mirrors the bison `error` production, which
    /// runs `mdb_sql_reset` and makes yyparse return non-zero.
    unsafe fn fail(&mut self) {
        if !self.error {
            self.error = true;
            mdb_sql_reset(self.mdb);
        }
    }

    /// Consume a token of the given type, or fail.  Returns the semantic value
    /// captured at the moment of consumption.
    unsafe fn expect(&mut self, t: c_int) -> YYSTYPE {
        if self.tok == t {
            let v = self.lval;
            self.advance();
            v
        } else {
            self.fail();
            YYSTYPE::default()
        }
    }

    /// `yyerror` equivalent for explicit semantic errors (TOP/LIMIT conflicts).
    unsafe fn yyerror(&mut self, msg: *const c_char) {
        mdb_sql_error(self.mdb, c"%s".as_ptr(), &[msg as *const c_void]);
    }

    /* -------------------------------------------------------------- */
    /* Grammar productions                                            */
    /* -------------------------------------------------------------- */

    /// stmt: query | error
    unsafe fn stmt(&mut self) {
        self.query();
        if self.error {
            return;
        }
        // bison's start symbol consumes the whole input; anything left over is
        // a syntax error.
        if self.tok != YYEOF {
            self.fail();
        }
    }

    /// query: the five top-level statement forms, dispatched by first token.
    unsafe fn query(&mut self) {
        match self.tok {
            t if t == SELECT => {
                self.advance();
                self.top_clause();
                if self.error {
                    return;
                }
                self.column_list();
                if self.error {
                    return;
                }
                self.expect(FROM);
                if self.error {
                    return;
                }
                self.table();
                if self.error {
                    return;
                }
                self.where_clause();
                if self.error {
                    return;
                }
                self.limit_clause();
                if self.error {
                    return;
                }
                mdb_sql_select(self.mdb);
            }
            t if t == CONNECT => {
                self.advance();
                self.expect(TO);
                if self.error {
                    return;
                }
                let db = self.database();
                if self.error {
                    return;
                }
                mdb_sql_open(self.mdb, db);
                libc::free(db as *mut c_void);
            }
            t if t == DISCONNECT => {
                self.advance();
                mdb_sql_close(self.mdb);
            }
            t if t == DESCRIBE => {
                self.advance();
                self.expect(TABLE);
                if self.error {
                    return;
                }
                self.table();
                if self.error {
                    return;
                }
                mdb_sql_describe_table(self.mdb);
            }
            t if t == LIST => {
                self.advance();
                self.expect(TABLES);
                if self.error {
                    return;
                }
                mdb_sql_listtables(self.mdb);
            }
            _ => {
                self.fail();
            }
        }
    }

    /// top_clause: /empty/ | TOP NUMBER | TOP NUMBER PERCENT
    unsafe fn top_clause(&mut self) {
        if self.tok != TOP {
            return;
        }
        self.advance();
        let num = self.expect(NUMBER);
        if self.error {
            return;
        }
        if self.tok == PERCENT {
            self.advance();
            if mdb_sql_add_limit(self.mdb, num.name, 1) != 0 {
                self.yyerror(c"Percent values must be between 0 and 100".as_ptr());
            }
            libc::free(num.name as *mut c_void);
        } else {
            mdb_sql_add_limit(self.mdb, num.name, 0);
            libc::free(num.name as *mut c_void);
        }
    }

    /// where_clause: /empty/ | WHERE sarg_list
    unsafe fn where_clause(&mut self) {
        if self.tok != WHERE {
            return;
        }
        self.advance();
        self.sarg_list(0);
    }

    /// limit_clause: /empty/ | LIMIT NUMBER
    unsafe fn limit_clause(&mut self) {
        if self.tok != LIMIT {
            return;
        }
        self.advance();
        let num = self.expect(NUMBER);
        if self.error {
            return;
        }
        if mdb_sql_get_limit(self.mdb) != -1 {
            self.yyerror(c"Can not have TOP and LIMIT clauses".as_ptr());
        } else {
            mdb_sql_add_limit(self.mdb, num.name, 0);
        }
        libc::free(num.name as *mut c_void);
    }

    /// sarg_list with operator precedence (bison: `%left OR`, `%left AND`,
    /// `%right NOT`, and parenthesised `OPENING sarg_list CLOSING`).
    ///
    /// `min_bp` is the minimum binding power this call will accept, used for
    /// precedence climbing.  Binding powers: OR=1, AND=2.  NOT is a prefix
    /// operator that is higher than AND/OR (right associative).
    ///
    /// The semantic actions (`mdb_sql_add_or/and/not`) run after both operands
    /// are parsed, matching the bottom-up tree construction in the C builders.
    unsafe fn sarg_list(&mut self, min_bp: c_int) {
        // --- prefix / primary ---
        self.sarg_prefix();
        if self.error {
            return;
        }

        // --- infix OR / AND with precedence climbing ---
        loop {
            let (lbp, is_and) = match self.tok {
                t if t == OR => (1, false),
                t if t == AND => (2, true),
                _ => break,
            };
            if lbp < min_bp {
                break;
            }
            self.advance();
            // left-associative: parse the right side with strictly higher bp
            self.sarg_list(lbp + 1);
            if self.error {
                return;
            }
            if is_and {
                mdb_sql_add_and(self.mdb);
            } else {
                mdb_sql_add_or(self.mdb);
            }
        }
    }

    /// Handles the prefix `NOT`, parenthesised groups, and a bare `sarg`.
    unsafe fn sarg_prefix(&mut self) {
        match self.tok {
            t if t == NOT => {
                self.advance();
                // NOT is %right and binds tighter than AND/OR; parse a full
                // sarg_list at NOT's level (3) so `NOT a AND b` => (NOT a) AND b.
                self.sarg_list(3);
                if self.error {
                    return;
                }
                mdb_sql_add_not(self.mdb);
            }
            t if t == OPENING => {
                self.advance();
                self.sarg_list(0);
                if self.error {
                    return;
                }
                self.expect(CLOSING);
            }
            _ => {
                self.sarg();
            }
        }
    }

    /// sarg: the four comparison forms.
    ///   identifier operator constant
    /// | constant operator identifier
    /// | constant operator constant
    /// | identifier nulloperator
    unsafe fn sarg(&mut self) {
        if self.tok == NAME || self.tok == IDENT {
            // identifier ...
            let id = self.lval;
            self.advance();

            // nulloperator?  IS NUL | IS NOT NUL
            if self.tok == IS {
                let op = self.nulloperator();
                if self.error {
                    return;
                }
                mdb_sql_add_sarg(self.mdb, id.name, op, std::ptr::null_mut());
                libc::free(id.name as *mut c_void);
                return;
            }

            // identifier operator constant
            let op = self.operator();
            if self.error {
                return;
            }
            let cst = self.constant();
            if self.error {
                return;
            }
            mdb_sql_add_sarg(self.mdb, id.name, op, cst);
            libc::free(id.name as *mut c_void);
            libc::free(cst as *mut c_void);
        } else if is_constant_start(self.tok) {
            // constant operator (identifier | constant)
            let c1 = self.constant();
            if self.error {
                return;
            }
            let mut op = self.operator();
            if self.error {
                return;
            }
            if self.tok == NAME || self.tok == IDENT {
                // constant operator identifier  -> reverse the operator
                let id = self.lval;
                self.advance();
                op = match op {
                    MDB_GT => MDB_LT,
                    MDB_LT => MDB_GT,
                    MDB_GTEQ => MDB_LTEQ,
                    MDB_LTEQ => MDB_GTEQ,
                    other => other,
                };
                mdb_sql_add_sarg(self.mdb, id.name, op, c1);
                libc::free(c1 as *mut c_void);
                libc::free(id.name as *mut c_void);
            } else {
                // constant operator constant
                let c2 = self.constant();
                if self.error {
                    return;
                }
                mdb_sql_eval_expr(self.mdb, c1, op, c2);
                libc::free(c1 as *mut c_void);
                libc::free(c2 as *mut c_void);
            }
        } else {
            self.fail();
        }
    }

    /// operator: EQ|GT|LT|LTEQ|GTEQ|NEQ|LIKE|ILIKE  -> MDB_* code
    unsafe fn operator(&mut self) -> c_int {
        let r = match self.tok {
            t if t == EQ => MDB_EQUAL,
            t if t == GT => MDB_GT,
            t if t == LT => MDB_LT,
            t if t == LTEQ => MDB_LTEQ,
            t if t == GTEQ => MDB_GTEQ,
            t if t == NEQ => MDB_NEQ,
            t if t == LIKE => MDB_LIKE,
            t if t == ILIKE => MDB_ILIKE,
            _ => {
                self.fail();
                return 0;
            }
        };
        self.advance();
        r
    }

    /// nulloperator: IS NUL -> MDB_ISNULL | IS NOT NUL -> MDB_NOTNULL
    unsafe fn nulloperator(&mut self) -> c_int {
        self.expect(IS);
        if self.error {
            return 0;
        }
        if self.tok == NOT {
            self.advance();
            self.expect(NUL);
            MDB_NOTNULL
        } else {
            self.expect(NUL);
            MDB_ISNULL
        }
    }

    /// constant: STRPTIME constant ',' constant CLOSING | NUMBER | STRING
    /// Returns a heap (malloc/g_strdup) string the caller must free.
    unsafe fn constant(&mut self) -> *mut c_char {
        match self.tok {
            t if t == STRPTIME => {
                self.advance();
                let c1 = self.constant();
                if self.error {
                    return std::ptr::null_mut();
                }
                self.expect(b',' as c_int);
                if self.error {
                    return std::ptr::null_mut();
                }
                let c2 = self.constant();
                if self.error {
                    return std::ptr::null_mut();
                }
                self.expect(CLOSING);
                if self.error {
                    return std::ptr::null_mut();
                }
                let r = mdb_sql_strptime(self.mdb, c1, c2);
                libc::free(c1 as *mut c_void);
                libc::free(c2 as *mut c_void);
                r
            }
            t if t == NUMBER => {
                let v = self.lval;
                self.advance();
                v.name
            }
            t if t == STRING => {
                let v = self.lval;
                self.advance();
                v.name
            }
            _ => {
                self.fail();
                std::ptr::null_mut()
            }
        }
    }

    /// database: PATH | NAME | IDENT
    unsafe fn database(&mut self) -> *mut c_char {
        if self.tok == PATH || self.tok == NAME || self.tok == IDENT {
            let v = self.lval;
            self.advance();
            v.name
        } else {
            self.fail();
            std::ptr::null_mut()
        }
    }

    /// table: identifier
    unsafe fn table(&mut self) {
        if self.tok == NAME || self.tok == IDENT {
            let v = self.lval;
            self.advance();
            mdb_sql_add_table(self.mdb, v.name);
            libc::free(v.name as *mut c_void);
        } else {
            self.fail();
        }
    }

    /// column_list:
    ///     COUNT '*' CLOSING | '*' | column | column ',' column_list
    unsafe fn column_list(&mut self) {
        if self.tok == COUNT {
            self.advance();
            self.expect(b'*' as c_int);
            if self.error {
                return;
            }
            self.expect(CLOSING);
            if self.error {
                return;
            }
            mdb_sql_sel_count(self.mdb);
            return;
        }
        if self.tok == b'*' as c_int {
            self.advance();
            mdb_sql_all_columns(self.mdb);
            return;
        }
        // column (',' column)*
        loop {
            self.column();
            if self.error {
                return;
            }
            if self.tok == b',' as c_int {
                self.advance();
                continue;
            }
            break;
        }
    }

    /// column: identifier
    unsafe fn column(&mut self) {
        if self.tok == NAME || self.tok == IDENT {
            let v = self.lval;
            self.advance();
            mdb_sql_add_column(self.mdb, v.name);
            libc::free(v.name as *mut c_void);
        } else {
            self.fail();
        }
    }
}

/// True if `tok` can begin a `constant` production.
fn is_constant_start(tok: c_int) -> bool {
    tok == NUMBER || tok == STRING || tok == STRPTIME
}

/// `int yyparse(struct sql_context*)`.
///
/// Entry point that drives the recursive-descent parser.  Returns 0 on
/// success and 1 on a parse error, matching bison's convention.
pub unsafe fn yyparse(mdb: *mut MdbSQL, lexer: Lexer) -> c_int {
    let mut parser = Parser::new(mdb, lexer);
    parser.stmt();
    if parser.error {
        1
    } else {
        0
    }
}
