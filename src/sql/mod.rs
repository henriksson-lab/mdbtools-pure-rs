//! `src/sql/*.c` - the SQL engine.

pub mod mdbsql; // include/mdbsql.h + src/sql/mdbsql.c
pub mod lexer; // src/sql/lexer.l  (flex scanner, hand-ported)
pub mod parser; // src/sql/parser.y (bison grammar, hand-ported)
