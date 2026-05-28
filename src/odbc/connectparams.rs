//! Translation of `src/odbc/connectparams.h` + `connectparams.c`.

use std::os::raw::{c_char, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;

// ------------------------------------------------------------------
// Local helpers: small byte-loops standing in for the libc string functions
// the original C code used.
// ------------------------------------------------------------------

/// strlen(s)
#[inline]
unsafe fn r_strlen(p: *const c_char) -> usize {
    let mut n = 0usize;
    while *p.add(n) != 0 {
        n += 1;
    }
    n
}

/// strchr(s, c): pointer to first occurrence of `c` in `s` (NUL-included), or NULL.
#[inline]
unsafe fn r_strchr(mut s: *const c_char, ch: u8) -> *mut c_char {
    loop {
        let v = *s as u8;
        if v == ch {
            return s as *mut c_char;
        }
        if v == 0 {
            return std::ptr::null_mut();
        }
        s = s.add(1);
    }
}

/// strncasecmp(a, b, n): ASCII case-insensitive compare of up to `n` bytes.
#[inline]
unsafe fn r_strncasecmp(a: *const c_char, b: *const c_char, n: usize) -> c_int {
    let mut i = 0usize;
    while i < n {
        let ca = (*a.add(i) as u8).to_ascii_lowercase();
        let cb = (*b.add(i) as u8).to_ascii_lowercase();
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
        i += 1;
    }
    0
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
unsafe extern "C" fn visit(key: gpointer, value: gpointer, _user_data: gpointer) {
    // Original C: fprintf(output, "Parameter: %s, Value: %s\n", key, value);
    // No external FILE* is meaningful here (the only call site passes either
    // stdout or stderr from DumpParams below). Mirror the diagnostic to
    // stderr, matching how the C version was used.
    use std::ffi::CStr;
    let k = if key.is_null() { "" } else { CStr::from_ptr(key as *const c_char).to_str().unwrap_or("") };
    let v = if value.is_null() { "" } else { CStr::from_ptr(value as *const c_char).to_str().unwrap_or("") };
    eprintln!("Parameter: {}, Value: {}", k, v);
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

    {
        let p: &mut ConnectParams = &mut *params;
        p.dsnName = g_string_new(c"".as_ptr());
        p.iniFileName = std::ptr::null_mut();
        p.table = g_hash_table_new(Some(HashFunction), Some(g_str_equal_g));
    }

    params
}

/// void FreeConnectParams (ConnectParams* params);
///
/// Destroy a ConnectParams object
pub unsafe fn FreeConnectParams(params: *mut ConnectParams) {
    if !params.is_null() {
        {
            let p: &ConnectParams = &*params;
            if !p.dsnName.is_null() {
                g_string_free(p.dsnName, TRUE);
            }
            if !p.iniFileName.is_null() {
                g_string_free(p.iniFileName, TRUE);
            }
            if !p.table.is_null() {
                g_hash_table_foreach(p.table, Some(cleanup), std::ptr::null_mut());
                g_hash_table_destroy(p.table);
            }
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
        let dsn_str = (*(*params).dsnName).str_;
        if SQLGetPrivateProfileString(
            dsn_str,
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
    p = r_strchr(s, b'=');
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
        p = r_strchr(s, b';');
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
        let mut end: c_int = r_strlen(name) as c_int - 1;
        while end > 0 && (*name.add(end as usize) as u8).is_ascii_whitespace() {
            *name.add(end as usize) = b'\0' as c_char;
            end -= 1;
        }
        /*
         * remove leading spaces from value
         */
        while (*value as u8).is_ascii_whitespace() {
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

        p = r_strchr(s, b'=');
    }

    g_free(cs as *mut c_void);
}

/// void DumpParams (ConnectParams* params);
///
/// Dump all the ODBC Connection Paramters to stderr. The original C took a
/// `FILE *` for the output destination, but in the Rust port both call sites
/// always wanted stderr-style diagnostics, so the destination argument was
/// dropped along with the libc::FILE alias.
pub unsafe fn DumpParams(params: *mut ConnectParams) {
    if params.is_null() {
        g_printerr(c"NULL ConnectionParams pointer\n".as_ptr(), &[]);
        return;
    }

    let p: &ConnectParams = &*params;
    if !p.dsnName.is_null() {
        g_printerr(
            c"Parameter values for DSN: %s\n".as_ptr(),
            &[(*p.dsnName).str_ as *const c_void],
        );
    }

    if !p.iniFileName.is_null() {
        g_printerr(
            c"Ini File is %s\n".as_ptr(),
            &[(*p.iniFileName).str_ as *const c_void],
        );
    }

    g_hash_table_foreach(p.table, Some(visit), std::ptr::null_mut());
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
    let q = r_strchr(p, b'=');
    if q.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while (*q as u8).is_ascii_whitespace() {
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
    let q = r_strchr(p, b'=');
    if q.is_null() {
        return std::ptr::null_mut();
    }
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while (*q as u8).is_ascii_whitespace() {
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
    let needle_len = r_strlen(needle);
    let mut h = haystack;
    while *h != 0 {
        if r_strncasecmp(h, needle, needle_len) == 0 {
            return h as *mut c_char;
        }
        h = h.add(1);
    }
    std::ptr::null_mut()
}
