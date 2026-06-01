//! Translation of `src/odbc/connectparams.h` + `connectparams.c`.

use crate::libmdb::fakeglib::*;
use crate::mdbtools::*;
use std::collections::HashMap;
use std::os::raw::c_char;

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
    unsafe fn to_str<'a>(p: *const c_char) -> &'a str {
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
pub fn NewConnectParams() -> *mut ConnectParams {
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
/// Returns the looked-up parameter value bytes (no trailing NUL), or `None` if
/// the parameter was not found (the original returned NULL for "not found").
/// The C original returned a pointer into a thread-local scratch buffer; in
/// Rust we return an owned `Vec<u8>` of the value instead.
pub unsafe fn GetConnectParam(
    params: *mut ConnectParams,
    paramName: *const c_char,
) -> Option<Vec<u8>> {
    /* use old servername */
    let mut tmp = [0u8; FILENAME_MAX];
    let dsn_str = (*params)
        .dsnName
        .as_ref()
        .map_or(std::ptr::null(), |c| c.as_ptr());
    let n = SQLGetPrivateProfileString(
        dsn_str,
        paramName,
        c"".as_ptr(),
        tmp.as_mut_ptr().cast::<c_char>(),
        FILENAME_MAX as i32,
        c"odbc.ini".as_ptr(),
    );
    if n > 0 {
        // `n` is the number of value bytes written (excluding the NUL terminator).
        Some(tmp[..n as usize].to_vec())
    } else {
        None
    }
}

/// void SetConnectString (ConnectParams* params, const c_char* connectString);
///
/// Apply a connection string to the ODBC Parameter Settings
pub unsafe fn SetConnectString(params: *mut ConnectParams, connectString: *const c_char) {
    if params.is_null() {
        return;
    }
    // The connection string is caller-owned; copy the NUL-included content into
    // an owned slice and parse it entirely with safe slice operations (the
    // original walked a mutable copy with raw pointers).
    let cs: Vec<u8> = c_str_bytes_with_nul(connectString).to_vec();
    let table = &mut (*params).table;

    // Working cursor: bytes up to (not including) the trailing NUL.
    let mut s: &[u8] = &cs[..r_strchr_pos(&cs, 0).unwrap_or(cs.len())];

    /*
     * Loop over ';' separated name=value pairs.
     */
    while let Some(eq) = r_strchr_pos(s, b'=') {
        // Extract name (everything before '=').
        let name = &s[..eq];
        s = &s[eq + 1..];
        // Extract value (up to the next ';', if any).
        let value = match r_strchr_pos(s, b';') {
            Some(semi) => {
                let v = &s[..semi];
                s = &s[semi + 1..];
                v
            }
            None => {
                let v = s;
                s = &s[s.len()..];
                v
            }
        };
        // Remove trailing spaces from name. The original only trimmed while
        // `end > 0`, i.e. it never stripped the very first byte.
        let mut name_end = name.len();
        while name_end > 1 && name[name_end - 1].is_ascii_whitespace() {
            name_end -= 1;
        }
        let name = &name[..name_end];
        // Remove leading spaces from value.
        let vstart = value
            .iter()
            .position(|&b| !b.is_ascii_whitespace())
            .unwrap_or(value.len());
        let value = &value[vstart..];

        table.insert(name.to_vec(), value.to_vec());
    }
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
/// Return the value of the DSN from the connection string (value bytes, no
/// trailing NUL), or `None` if absent. The C original returned a pointer to the
/// `params->dsnName` GString; here we still store the value into `dsnName` and
/// return an owned `Vec<u8>` of the same bytes.
pub unsafe fn ExtractDSN(
    params: *mut ConnectParams,
    connectString: *const c_char,
) -> Option<Vec<u8>> {
    if params.is_null() {
        return None;
    }
    let Some(first) = extract_param(c_str_bytes(connectString), b"DSN") else {
        return None;
    };
    let bytes = first.as_bytes().to_vec();
    (*params).dsnName = Some(first);
    Some(bytes)
}

/// Shared core of ExtractDSN/ExtractDBQ: locate `key` case-insensitively in
/// `cs`, skip to past the following '=' and any leading spaces, and return the
/// first ';'-delimited component as an owned `CString`. `None` if `key` is
/// absent or has no '=' after it.
fn extract_param(cs: &[u8], key: &[u8]) -> Option<std::ffi::CString> {
    let start = strcasestr_pos(cs, key)?;
    let rest = &cs[start..];
    let eq = r_strchr_pos(rest, b'=')?;
    let mut q = &rest[eq + 1..];
    let skip = q
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(q.len());
    q = &q[skip..];
    Some(first_component(q))
}

/// Return the prefix of `bytes` up to (but not including) the
/// first ';' as an owned `CString`. Mirrors `g_strsplit(q, ";", 2)[0]`.
fn first_component(bytes: &[u8]) -> std::ffi::CString {
    let end = bytes.iter().position(|&b| b == b';').unwrap_or(bytes.len());
    std::ffi::CString::new(&bytes[..end]).unwrap()
}

/// c_char* ExtractDBQ (ConnectParams* params, const c_char* connectString);
///
/// Returns the DBQ value bytes (no trailing NUL), or `None` if absent; the value
/// is also stored into `params->dsnName` as in the C original (which returned a
/// pointer into that GString).
pub unsafe fn ExtractDBQ(
    params: *mut ConnectParams,
    connectString: *const c_char,
) -> Option<Vec<u8>> {
    if params.is_null() {
        return None;
    }
    let Some(first) = extract_param(c_str_bytes(connectString), b"DBQ") else {
        return None;
    };
    let bytes = first.as_bytes().to_vec();
    (*params).dsnName = Some(first);
    Some(bytes)
}

/// strcasestr() helper - byte offset of the first case-insensitive occurrence
/// of `needle` in `haystack`, or `None`. (POSIX/GNU extension; not exposed by
/// the `libc` crate, so provided here.)
fn strcasestr_pos(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let nlen = needle.len();
    (0..haystack.len()).find(|&i| r_strncasecmp_bytes(&haystack[i..], needle, nlen) == 0)
}
