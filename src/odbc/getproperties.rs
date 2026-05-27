//! Translation of `src/odbc/getproperties.c`.

use std::os::raw::{c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::odbc::mdbodbc::*;

/// int ODBCINSTGetProperties(HODBCINSTPROPERTY hLastProperty);
pub unsafe fn ODBCINSTGetProperties(mut hLastProperty: HODBCINSTPROPERTY) -> c_int {
    (*hLastProperty).pNext =
        libc::malloc(std::mem::size_of::<ODBCINSTPROPERTY>()) as *mut ODBCINSTPROPERTY;
    hLastProperty = (*hLastProperty).pNext;
    libc::memset(
        hLastProperty as *mut c_void,
        0,
        std::mem::size_of::<ODBCINSTPROPERTY>(),
    );
    (*hLastProperty).nPromptType = ODBCINST_PROMPTTYPE_FILENAME;
    libc::strncpy(
        (*hLastProperty).szName.as_mut_ptr(),
        c"Database".as_ptr(),
        INI_MAX_PROPERTY_NAME,
    );
    libc::strncpy(
        (*hLastProperty).szValue.as_mut_ptr(),
        c"".as_ptr(),
        INI_MAX_PROPERTY_VALUE,
    );
    (*hLastProperty).pszHelp = libc::strdup(
        c"Filename and Path of MDB file to connect to.\nUse the full path to the database file."
            .as_ptr(),
    );

    1
}
