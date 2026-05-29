//! Translation of `src/odbc/connectparams.h` + `connectparams.c`.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

// ------------------------------------------------------------------
// Local helpers: small byte-loops standing in for the libc string functions
// the original C code used.
// ------------------------------------------------------------------

/// strchr(s, c): pointer to first occurrence of `c` in `s` (NUL-included), or NULL.
/// Internal helper: safe-Rust core takes a CStr; FFI boundary is at the caller.
#[inline]
fn r_strchr_pos(s: &CStr, ch: u8) -> Option<usize> {
    s.to_bytes().iter().position(|&b| b == ch)
}

#[inline]
unsafe fn cstr_len(p: *const c_char) -> usize {
    CStr::from_ptr(p).to_bytes().len()
}

/// strncasecmp over byte slices: ASCII case-insensitive prefix compare. Returns
/// 0 if the first `n` bytes (or until either side has a NUL) compare equal,
/// else a positive/negative discriminator like libc strncasecmp.
fn r_strncasecmp_bytes(a: &[u8], b: &[u8], n: usize) -> c_int {
    let lim = n.min(a.len()).min(b.len());
    for i in 0..lim {
        let ca = a[i].to_ascii_lowercase();
        let cb = b[i].to_ascii_lowercase();
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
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
    CStr::from_ptr(key as *const c_char)
        .to_bytes()
        .iter()
        .map(|&b| b as i8 as guint)
        .fold(0 as guint, |acc, v| acc.wrapping_add(v))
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
    let k = if key.is_null() {
        ""
    } else {
        CStr::from_ptr(key as *const c_char).to_str().unwrap_or("")
    };
    let v = if value.is_null() {
        ""
    } else {
        CStr::from_ptr(value as *const c_char)
            .to_str()
            .unwrap_or("")
    };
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
    let params = g_new::<ConnectParams>();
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

/// c_char* GetConnectParam (ConnectParams* params, const c_char* paramName);
pub unsafe fn GetConnectParam(params: *mut ConnectParams, paramName: *const c_char) -> *mut c_char {
    /* use old servername */
    /* static TLS char tmp[FILENAME_MAX]; */
    thread_local! {
        static TMP: std::cell::UnsafeCell<[u8; FILENAME_MAX]> =
            const { std::cell::UnsafeCell::new([0; FILENAME_MAX]) };
    }

    TMP.with(|cell| {
        let tmp = (*cell).get() as *mut u8;
        *tmp = b'\0';
        let dsn_str = (*(*params).dsnName).str_;
        if SQLGetPrivateProfileString(
            dsn_str,
            paramName,
            c"".as_ptr(),
            tmp.cast::<c_char>(),
            FILENAME_MAX as c_int,
            c"odbc.ini".as_ptr(),
        ) > 0
        {
            return tmp.cast::<c_char>();
        }
        std::ptr::null_mut()
    })
}

/// void SetConnectString (ConnectParams* params, const c_char* connectString);
///
/// Apply a connection string to the ODBC Parameter Settings
pub unsafe fn SetConnectString(params: *mut ConnectParams, connectString: *const c_char) {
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
     * Loop over ';' seperated name=value pairs.
     *
     * Helper: find the first occurrence of byte `ch` in the NUL-terminated
     * string at `p`, returning a *mut c_char (or null). The safe core walks
     * the byte slice via CStr.
     */
    unsafe fn find_byte(p: *mut c_char, ch: u8) -> *mut c_char {
        match r_strchr_pos(CStr::from_ptr(p), ch) {
            Some(off) => p.add(off),
            None => std::ptr::null_mut(),
        }
    }
    p = find_byte(s, b'=');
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
        p = find_byte(s, b';');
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
        let mut end: c_int = cstr_len(name) as c_int - 1;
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

        p = find_byte(s, b'=');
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
        eprintln!("NULL ConnectionParams pointer");
        return;
    }

    let p: &ConnectParams = &*params;
    if !p.dsnName.is_null() {
        eprintln!(
            "Parameter values for DSN: {}",
            CStr::from_ptr((*p.dsnName).str_ as *const c_char).to_string_lossy()
        );
    }

    if !p.iniFileName.is_null() {
        eprintln!(
            "Ini File is {}",
            CStr::from_ptr((*p.iniFileName).str_ as *const c_char).to_string_lossy()
        );
    }

    g_hash_table_foreach(p.table, Some(visit), std::ptr::null_mut());
}

/// c_char* ExtractDSN (ConnectParams* params, const c_char* connectString);
///
/// Return the value of the DSN from the conneciton string
pub unsafe fn ExtractDSN(params: *mut ConnectParams, connectString: *const c_char) -> *mut c_char {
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
    let q = match r_strchr_pos(CStr::from_ptr(p), b'=') {
        Some(off) => p.add(off),
        None => return std::ptr::null_mut(),
    };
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

/// c_char* ExtractDBQ (ConnectParams* params, const c_char* connectString);
pub unsafe fn ExtractDBQ(params: *mut ConnectParams, connectString: *const c_char) -> *mut c_char {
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
    let q = match r_strchr_pos(CStr::from_ptr(p), b'=') {
        Some(off) => p.add(off),
        None => std::ptr::null_mut(),
    };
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
    let needle_bytes = CStr::from_ptr(needle).to_bytes();
    if needle_bytes.is_empty() {
        return haystack as *mut c_char;
    }
    let haystack_bytes = CStr::from_ptr(haystack).to_bytes();
    let nlen = needle_bytes.len();
    for i in 0..haystack_bytes.len() {
        if r_strncasecmp_bytes(&haystack_bytes[i..], needle_bytes, nlen) == 0 {
            return haystack.add(i) as *mut c_char;
        }
    }
    std::ptr::null_mut()
}
