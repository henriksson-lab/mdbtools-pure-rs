//! Translation of `src/odbc/connectparams.h` + `connectparams.c`.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::collections::HashMap;
use std::os::raw::c_char;
use std::ptr::NonNull;

// ------------------------------------------------------------------
// Local helpers: small byte-loops standing in for the libc string functions
// the original C code used.
// ------------------------------------------------------------------

/// strchr(s, c): pointer to first occurrence of `c` in `s` (NUL-included), or NULL.
/// Internal helper: safe-Rust core takes a byte slice; FFI boundary is at the caller.
#[inline]
fn r_strchr_pos(s: &[u8], ch: u8) -> Option<usize> {
    s.iter().position(|&b| b == ch)
}

#[inline]
unsafe fn cstr_len(p: *const c_char) -> usize {
    c_str_bytes(p).len()
}

/// strncasecmp over byte slices: ASCII case-insensitive prefix compare. Returns
/// 0 if the first `n` bytes (or until either side has a NUL) compare equal,
/// else a positive/negative discriminator like libc strncasecmp.
fn r_strncasecmp_bytes(a: &[u8], b: &[u8], n: usize) -> i32 {
    let lim = n.min(a.len()).min(b.len());
    for i in 0..lim {
        let ca = a[i].to_ascii_lowercase();
        let cb = b[i].to_ascii_lowercase();
        if ca != cb {
            return ca as i32 - cb as i32;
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
    cbRetBuffer: i32,
    lpszFilename: *const c_char,
) -> i32 {
    fn to_str<'a>(p: *const c_char) -> &'a str {
        if p.is_null() {
            return "";
        }
        unsafe { std::str::from_utf8(c_str_bytes(p)).unwrap_or("") }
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
    n as i32
}

/// SYS_ODBC_INI default INI path.
pub const SYS_ODBC_INI: &[u8] = b"/etc/odbc.ini\0";

/// FILENAME_MAX override (>= 512) used for the GetConnectParam buffer.
pub const FILENAME_MAX: usize = 512;

/// Parsed connection parameters. `dsnName`/`iniFileName` are owned C strings
/// (was `*mut GString`); they drop with the box.
pub struct ConnectParams {
    pub dsnName: Option<std::ffi::CString>,
    pub iniFileName: Option<std::ffi::CString>,
    pub table: HashMap<Vec<u8>, Vec<u8>>,
}

/// ConnectParams* NewConnectParams (void);
///
/// Allocate create a ConnectParams object
pub unsafe fn NewConnectParams() -> *mut ConnectParams {
    Box::into_raw(Box::new(ConnectParams {
        dsnName: Some(std::ffi::CString::default()),
        iniFileName: None,
        table: HashMap::new(),
    }))
}

/// void FreeConnectParams (ConnectParams* params);
///
/// Destroy a ConnectParams object
pub unsafe fn FreeConnectParams(params: *mut ConnectParams) {
    if !params.is_null() {
        // `dsnName`/`iniFileName` (owned `CString`s) drop with the box.
        drop(Box::from_raw(params));
    }
}

/// c_char* GetConnectParam (ConnectParams* params, const c_char* paramName);
///
/// Returns a pointer into a thread-local scratch buffer, or `None` if the
/// parameter was not found (the original returned NULL for "not found").
pub unsafe fn GetConnectParam(
    params: *mut ConnectParams,
    paramName: *const c_char,
) -> Option<NonNull<c_char>> {
    /* use old servername */
    /* static TLS char tmp[FILENAME_MAX]; */
    thread_local! {
        static TMP: std::cell::UnsafeCell<[u8; FILENAME_MAX]> =
            const { std::cell::UnsafeCell::new([0; FILENAME_MAX]) };
    }

    TMP.with(|cell| {
        let tmp = (*cell).get() as *mut u8;
        *tmp = b'\0';
        let dsn_str = (*params)
            .dsnName
            .as_ref()
            .map_or(std::ptr::null(), |c| c.as_ptr());
        if SQLGetPrivateProfileString(
            dsn_str,
            paramName,
            c"".as_ptr(),
            tmp.cast::<c_char>(),
            FILENAME_MAX as i32,
            c"odbc.ini".as_ptr(),
        ) > 0
        {
            return NonNull::new(tmp.cast::<c_char>());
        }
        None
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
    if params.is_null() {
        return;
    }
    /*
     * Make a (mutable) copy of the connection string so we can modify it
     * in place. Owned by `cs_buf` for the duration of this function.
     */
    let mut cs_buf: Vec<u8> = c_str_bytes_with_nul(connectString).to_vec();
    cs = cs_buf.as_mut_ptr() as *mut c_char;
    s = cs;
    /*
     * Loop over ';' seperated name=value pairs.
     *
     * Helper: find the first occurrence of byte `ch` in the NUL-terminated
     * string at `p`, returning a *mut c_char (or null). The safe core walks
     * the byte slice.
     */
    unsafe fn find_byte(p: *mut c_char, ch: u8) -> *mut c_char {
        match r_strchr_pos(c_str_bytes(p), ch) {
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
        let mut end: i32 = cstr_len(name) as i32 - 1;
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

        (*params)
            .table
            .insert(c_str_bytes(name).to_vec(), c_str_bytes(value).to_vec());

        p = find_byte(s, b'=');
    }

    drop(cs_buf);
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
    if let Some(dsn) = &p.dsnName {
        eprintln!(
            "Parameter values for DSN: {}",
            dsn.to_string_lossy()
        );
    }

    if let Some(ini) = &p.iniFileName {
        eprintln!("Ini File is {}", ini.to_string_lossy());
    }

    for (key, value) in &p.table {
        eprintln!(
            "Parameter: {}, Value: {}",
            String::from_utf8_lossy(key),
            String::from_utf8_lossy(value)
        );
    }
}

/// c_char* ExtractDSN (ConnectParams* params, const c_char* connectString);
///
/// Return the value of the DSN from the conneciton string
pub unsafe fn ExtractDSN(
    params: *mut ConnectParams,
    connectString: *const c_char,
) -> Option<NonNull<c_char>> {
    if params.is_null() {
        return None;
    }
    /*
     * Position ourselves to the beginning of "DSN"
     */
    let p = strcasestr(connectString, c"DSN".as_ptr());
    if p.is_null() {
        return None;
    }
    /*
     * Position ourselves to the "="
     */
    let q = match r_strchr_pos(c_str_bytes(p), b'=') {
        Some(off) => p.add(off),
        None => return None,
    };
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while (*q as u8).is_ascii_whitespace() {
        q = q.add(1);
    }
    /*
     * Save it as a string in the params object. The original split `q` on ';'
     * (max 2 parts) and used only the first part; replicate by taking the
     * substring up to the first ';' (or the whole string) as an owned CString.
     */
    let first = first_component(q);
    (*params).dsnName = Some(first);
    (*params)
        .dsnName
        .as_ref()
        .and_then(|c| NonNull::new(c.as_ptr() as *mut c_char))
}

/// Return the prefix of the NUL-terminated `q` up to (but not including) the
/// first ';' as an owned `CString`. Mirrors `g_strsplit(q, ";", 2)[0]`.
unsafe fn first_component(q: *const c_char) -> std::ffi::CString {
    let bytes = c_str_bytes(q);
    let end = bytes.iter().position(|&b| b == b';').unwrap_or(bytes.len());
    std::ffi::CString::new(&bytes[..end]).unwrap()
}

/// c_char* ExtractDBQ (ConnectParams* params, const c_char* connectString);
pub unsafe fn ExtractDBQ(
    params: *mut ConnectParams,
    connectString: *const c_char,
) -> Option<NonNull<c_char>> {
    if params.is_null() {
        return None;
    }
    /*
     * Position ourselves to the beginning of "DBQ"
     */
    let p = strcasestr(connectString, c"DBQ".as_ptr());
    if p.is_null() {
        return None;
    }
    /*
     * Position ourselves to the "="
     */
    let q = match r_strchr_pos(c_str_bytes(p), b'=') {
        Some(off) => p.add(off),
        None => return None,
    };
    /*
     * Skip over any leading spaces
     */
    let mut q = q.add(1);
    while (*q as u8).is_ascii_whitespace() {
        q = q.add(1);
    }
    /*
     * Save it as a string in the params object (first ';'-delimited component).
     */
    let first = first_component(q);
    (*params).dsnName = Some(first);
    (*params)
        .dsnName
        .as_ref()
        .and_then(|c| NonNull::new(c.as_ptr() as *mut c_char))
}

/// strcasestr() helper - locate case-insensitive substring `needle` in `haystack`.
/// (POSIX/GNU extension; not exposed by the `libc` crate, so provided here.)
unsafe fn strcasestr(haystack: *const c_char, needle: *const c_char) -> *mut c_char {
    let needle_bytes = c_str_bytes(needle);
    if needle_bytes.is_empty() {
        return haystack as *mut c_char;
    }
    let haystack_bytes = c_str_bytes(haystack);
    let nlen = needle_bytes.len();
    for i in 0..haystack_bytes.len() {
        if r_strncasecmp_bytes(&haystack_bytes[i..], needle_bytes, nlen) == 0 {
            return haystack.add(i) as *mut c_char;
        }
    }
    std::ptr::null_mut()
}
