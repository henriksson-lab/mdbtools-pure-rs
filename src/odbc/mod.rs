//! `src/odbc/*.c` - the ODBC driver.

pub mod connectparams; // connectparams.h + connectparams.c
pub mod getproperties;
pub mod mdbodbc; // src/odbc/mdbodbc.h (shared ODBC types)
pub mod odbc;
pub mod odbcw;
pub mod unittest;
