//! Translation of `src/odbc/connectparams.h` + `connectparams.c`.

use std::os::raw::{c_char, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;

// ------------------------------------------------------------------
// local glib-ish helpers not present in fakeglib
// ------------------------------------------------------------------
unsafe fn g_malloc(size: usize) -> *mut c_void {
    libc::malloc(size)
}
unsafe fn g_free(ptr: *mut c_void) {
    libc::free(ptr)
}

// ------------------------------------------------------------------
// odbcinst SQLGetPrivateProfileString (from <odbcinst.h>).
//
// The C version calls into libodbcinst, which is part of the unixODBC driver
// manager. This crate does not link a driver manager (the driver is meant to be
// self-contained), so we provide a faithful minimal implementation that parses
// the requested INI file directly: it looks up `entry` under `[section]` in
// `filename`, copying the value (or `default`) into `ret_buffer` and returning
// the number of bytes written.
//
// `filename` is searched relative to $ODBCINI, $HOME/.odbc.ini, then /etc.
unsafe fn SQLGetPrivateProfileString(
    lpszSection: *const c_char,
    lpszEntry: *const c_char,
    lpszDefault: *const c_char,
    lpszRetBuffer: *mut c_char,
    cbRetBuffer: c_int,
    lpszFilename: *const c_char,
) -> c_int {
    use std::ffi::CStr;

    fn to_str<'a>(p: *const c_char) -> &'a str {
        if p.is_null() {
            return "";
        }
        unsafe { CStr::from_ptr(p).to_str().unwrap_or("") }
    }

    let section = to_str(lpszSection);
    let entry = to_str(lpszEntry);
    let default = to_str(lpszDefault);
    let filename = to_str(lpszFilename);

    // Resolve a value out of the INI file, if it can be found/read.
    let value: Option<String> = (|| {
        if section.is_empty() || entry.is_empty() {
            return None;
        }
        // Candidate paths, in the order unixODBC roughly searches.
        let mut candidates: Vec<String> = Vec::new();
        if filename.starts_with('/') {
            candidates.push(filename.to_string());
        } else {
            if let Ok(ini) = std::env::var("ODBCINI") {
                candidates.push(ini);
            }
            if let Ok(home) = std::env::var("HOME") {
                candidates.push(format!("{home}/.{filename}"));
            }
            candidates.push(format!("/etc/{filename}"));
        }

        for path in candidates {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let mut in_section = false;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                    continue;
                }
                if line.starts_with('[') && line.ends_with(']') {
                    in_section = line[1..line.len() - 1].trim().eq_ignore_ascii_case(section);
                    continue;
                }
                if in_section {
                    if let Some((k, v)) = line.split_once('=') {
                        if k.trim().eq_ignore_ascii_case(entry) {
                            return Some(v.trim().to_string());
                        }
                    }
                }
            }
        }
        None
    })();

    let out = value.unwrap_or_else(|| default.to_string());
    if lpszRetBuffer.is_null() || cbRetBuffer <= 0 {
        return 0;
    }
    let bytes = out.as_bytes();
    let max = (cbRetBuffer as usize).saturating_sub(1);
    let n = bytes.len().min(max);
    std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, lpszRetBuffer, n);
    *lpszRetBuffer.add(n) = 0;
    n as c_int
}

/// SYS_ODBC_INI default INI path.
pub const SYS_ODBC_INI: &[u8] = b"/etc/odbc.ini\0";

/// FILENAME_MAX override (>= 512) used for the GetConnectParam buffer.
pub const FILENAME_MAX: usize = 512;

/// typedef struct { GString* dsnName; GString* iniFileName; GHashTable* table; } ConnectParams;
#[repr(C)]
pub struct ConnectParams {
    pub dsnName: *mut GString,
    pub iniFileName: *mut GString,
    pub table: *mut GHashTable,
}

/// static guint HashFunction (gconstpointer key);
///
/// Make a hash from all the characters
unsafe extern "C" fn HashFunction(key: gconstpointer) -> guint {
    let mut value: guint = 0;
    let mut s = key as *const c_char;

    while *s != 0 {
        value += *s as guint;
        s = s.add(1);
    }

    value
}

/// g_str_equal callback wrapper matching GEqualFunc signature
unsafe extern "C" fn g_str_equal_g(a: gconstpointer, b: gconstpointer) -> gboolean {
    g_str_equal(a, b)
}

/// static void visit (gpointer key, gpointer value, gpointer user_data);
unsafe extern "C" fn visit(key: gpointer, value: gpointer, user_data: gpointer) {
    let output = user_data as *mut libc_FILE;
    libc::fprintf(
        output,
        c"Parameter: %s, Value: %s\n".as_ptr(),
        key as *const c_char,
        value as *const c_char,
    );
}

/// static void cleanup (gpointer key, gpointer value, gpointer user_data);
unsafe extern "C" fn cleanup(key: gpointer, value: gpointer, _user_data: gpointer) {
    g_free(key);
    g_free(value);
}

/// ConnectParams* NewConnectParams (void);
///
/// Allocate create a ConnectParams object
pub unsafe fn NewConnectParams() -> *mut ConnectParams {
    let params = g_malloc(std::mem::size_of::<ConnectParams>()) as *mut ConnectParams;
    if params.is_null() {
        return params;
    }

    (*params).dsnName = g_string_new(c"".as_ptr());
    (*params).iniFileName = std::ptr::null_mut();
    (*params).table = g_hash_table_new(Some(HashFunction), Some(g_str_equal_g));

    params
}

/// void FreeConnectParams (ConnectParams* params);
///
/// Destroy a ConnectParams object
pub unsafe fn FreeConnectParams(params: *mut ConnectParams) {
    if !params.is_null() {
        if !(*params).dsnName.is_null() {
            g_string_free((*params).dsnName, TRUE);
        }
        if !(*params).iniFileName.is_null() {
            g_string_free((*params).iniFileName, TRUE);
        }
        if !(*params).table.is_null() {
            g_hash_table_foreach((*params).table, Some(cleanup), std::ptr::null_mut());
            g_hash_table_destroy((*params).table);
        }
        g_free(params as *mut c_void);
    }
}

/// gchar* GetConnectParam (ConnectParams* params, const gchar* paramName);
pub unsafe fn GetConnectParam(params: *mut ConnectParams, paramName: *const gchar) -> *mut gchar {
    /* use old servername */
    /* static TLS char tmp[FILENAME_MAX]; */
    thread_local! {
        static TMP: std::cell::UnsafeCell<[c_char; FILENAME_MAX]> =
            const { std::cell::UnsafeCell::new([0; FILENAME_MAX]) };
    }

    TMP.with(|cell| {
        let tmp = (*cell).get() as *mut c_char;
        *tmp = b'\0' as c_char;
        if SQLGetPrivateProfileString(
            (*(*params).dsnName).str_,
            paramName,
            c"".as_ptr(),
            tmp,
            FILENAME_MAX as c_int,
            c"odbc.ini".as_ptr(),
        ) > 0
        {
            return tmp;
        }
        std::ptr::null_mut()
    })
}

/// void SetConnectString (ConnectParams* params, const gchar* connectString);
///
/// Apply a connection string to the ODBC Parameter Settings
pub unsafe fn SetConnectString(params: *mut ConnectParams, connectString: *const gchar) {
    let cs: *mut c_char;
    let mut s: *mut c_char;
    let mut p: *mut c_char;
    let mut name: *mut c_char;
    let mut value: *mut c_char;
    let mut key: gpointer = std::ptr::null_mut();
    let mut oldvalue: gpointer = std::ptr::null_mut();

    if params.is_null() {
        return;
    }
    /*
     * Make a copy of the connection string so we can modify it
     */
    cs = g_strdup(connectString) as *mut c_char;
    s = cs;
    /*
     * Loop over ';' seperated name=value pairs
     */
    p = libc::strchr(s, b'=' as c_int);
    while !p.is_null() {
        if !p.is_null() {
            *p = b'\0' as c_char;
        }
        /*
         * Extract name
         */
        name = s;
        if !p.is_null() {
            s = p.add(1);
        }
        /*
         * Extract value
         */
        p = libc::strchr(s, b';' as c_int);
        if !p.is_null() {
            *p = b'\0' as c_char;
        }
        value = s;
        if !p.is_null() {
            s = p.add(1);
        }
        /*
         * remove trailing spaces from name
         */
        let mut end: c_int = libc::strlen(name) as c_int - 1;
        while end > 0 && libc::isspace(*name.add(end as usize) as c_int) != 0 {
            *name.add(end as usize) = b'\0' as c_char;
            end -= 1;
        }
        /*
         * remove leading spaces from value
         */
        while libc::isspace(*value as c_int) != 0 {
            value = value.add(1);
        }

        if g_hash_table_lookup_extended(
            (*params).table,
            name as *const c_void,
            &mut key,
            &mut oldvalue,
        ) != 0
        {
            /*
             * remove previous value
             */
            g_hash_table_remove((*params).table, key);
            /*
             * cleanup strings
             */
            g_free(key);
            g_free(oldvalue);
        }
        /*
         * Insert the name/value pair into the hash table.
         *
         * Note that these g_strdup allocations are freed in cleanup,
         * which is called by FreeConnectParams.
         */
        g_hash_table_insert(
            (*params).table,
            g_strdup(name) as *mut c_void,
            g_strdup(value) as *mut c_void,
        );

        p = libc::strchr(s, b'=' as c_int);
    }

    g_free(cs as *mut c_void);
}

/// void DumpParams (ConnectParams* params, FILE* output);
///
/// Dump all the ODBC Connection Paramters to a file (e.g. stdout)
pub unsafe fn DumpParams(params: *mut ConnectParams, output: *mut libc_FILE) {
    if params.is_null() {
        g_printerr(c"NULL ConnectionParams pointer\n".as_ptr(), &[]);
        return;
    }

    if !(*params).dsnName.is_null() {
        g_printerr(
            c"Parameter values for DSN: %s\n".as_ptr(),
            &[(*(*params).dsnName).str_ as *const c_void],
        );
    }

    if !(*params).iniFileName.is_null() {
        g_printerr(
            c"Ini File is %s\n".as_ptr(),
            &[(*(*params).iniFileName).str_ as *const c_void],
        );
    }

    g_hash_table_foreach((*params).table, Some(visit), output as *mut c_void);
}

/// gchar* ExtractDSN (ConnectParams* params, const gchar* connectString);
///
/// Return the value of the DSN from the conneciton string
pub unsafe fn ExtractDSN(params: *mut ConnectParams, connectString: *const gchar) -> *mut gchar {
    if params.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Position ourselves to the beginning of "DSN"
     */
    let p = strcasestr(connectString, c"DSN".as_ptr());
    if p.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Position ourselves to the "="
     */
    let q = libc::strchr(p, b'=' as c_int);
    if q.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while libc::isspace(*q as c_int) != 0 {
        q = q.add(1);
    }
    /*
     * Save it as a string in the params object
     */
    let components = g_strsplit(q, c";".as_ptr(), 2);
    (*params).dsnName = g_string_assign((*params).dsnName, *components);
    g_strfreev(components);

    (*(*params).dsnName).str_
}

/// gchar* ExtractDBQ (ConnectParams* params, const gchar* connectString);
pub unsafe fn ExtractDBQ(params: *mut ConnectParams, connectString: *const gchar) -> *mut gchar {
    if params.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Position ourselves to the beginning of "DBQ"
     */
    let p = strcasestr(connectString, c"DBQ".as_ptr());
    if p.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Position ourselves to the "="
     */
    let q = libc::strchr(p, b'=' as c_int);
    if q.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while libc::isspace(*q as c_int) != 0 {
        q = q.add(1);
    }
    /*
     * Save it as a string in the params object
     */
    let components = g_strsplit(q, c";".as_ptr(), 2);
    (*params).dsnName = g_string_assign((*params).dsnName, *components);
    g_strfreev(components);

    (*(*params).dsnName).str_
}

/// strcasestr() helper - locate case-insensitive substring `needle` in `haystack`.
/// (POSIX/GNU extension; not exposed by the `libc` crate, so provided here.)
unsafe fn strcasestr(haystack: *const c_char, needle: *const c_char) -> *mut c_char {
    if *needle == 0 {
        return haystack as *mut c_char;
    }
    let needle_len = libc::strlen(needle);
    let mut h = haystack;
    while *h != 0 {
        if libc::strncasecmp(h, needle, needle_len) == 0 {
            return h as *mut c_char;
        }
        h = h.add(1);
    }
    std::ptr::null_mut()
}
