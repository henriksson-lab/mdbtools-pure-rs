//! Translation of `src/libmdb/like.c`

use crate::libmdb::fakeglib::*;
use crate::libmdb::options::*;
use crate::mdb_debug;
use crate::mdbtools::MDB_DEBUG_LIKE;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

/// strncmp-like compare over byte slices: stops at first NUL or after `n`
/// bytes, returning a C-`strncmp`-shaped int (`0` on equal-prefix).
#[inline]
fn r_strncmp_bytes(a: &[u8], b: &[u8], n: usize) -> c_int {
    for i in 0..n {
        let ca = *a.get(i).unwrap_or(&0);
        let cb = *b.get(i).unwrap_or(&0);
        if ca != cb {
            return ca as c_int - cb as c_int;
        }
        if ca == 0 {
            return 0;
        }
    }
    0
}

#[inline]
unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    CStr::from_ptr(p).to_bytes()
}

/// int mdb_like_cmp(char *s, char *r)
///
/// Tests the string @s to see if it matches the search pattern @r.  In the
/// search pattern, a percent sign indicates matching on any number of
/// characters, and an underscore indicates matching any single character.
///
/// Returns: 1 if the string matches, 0 if the string does not match.
pub unsafe fn mdb_like_cmp(s: *mut c_char, r: *mut c_char) -> c_int {
    mdb_debug!(
        MDB_DEBUG_LIKE,
        "comparing {} and {}",
        CStr::from_ptr(s).to_string_lossy(),
        CStr::from_ptr(r).to_string_lossy()
    );
    match *r.add(0) as u8 {
        b'\0' => (*s.add(0) == 0) as c_int,
        b'_' => {
            /* skip one character */
            mdb_like_cmp(s.add(1), r.add(1))
        }
        b'%' => {
            /* skip any number of characters */
            /* the strlen(s)+1 is important so the next call can */
            /* if there are trailing characters */
            let slen = cstr_bytes(s).len();
            for i in 0..slen + 1 {
                if mdb_like_cmp(s.add(i), r.add(1)) != 0 {
                    return 1;
                }
            }
            0
        }
        _ => {
            let rslice = cstr_bytes(r);
            let rlen = rslice.len();
            let i = rslice
                .iter()
                .position(|&c| c == b'_' || c == b'%')
                .unwrap_or(rlen);
            let sslice = cstr_bytes(s);
            if r_strncmp_bytes(sslice, rslice, i) != 0 {
                0
            } else {
                mdb_debug!(
                    MDB_DEBUG_LIKE,
                    "at pos {} comparing {} and {}",
                    i,
                    CStr::from_ptr(s.add(i)).to_string_lossy(),
                    CStr::from_ptr(r.add(i)).to_string_lossy()
                );
                let ret = mdb_like_cmp(s.add(i), r.add(i));
                mdb_debug!(
                    MDB_DEBUG_LIKE,
                    "returning {} ({} and {})",
                    ret,
                    CStr::from_ptr(s.add(i)).to_string_lossy(),
                    CStr::from_ptr(r.add(i)).to_string_lossy()
                );
                ret
            }
        }
    }
}

/// int mdb_ilike_cmp(char *s, char *r)
///
/// Tests the string @s to see if it matches the search pattern @r without
/// regard to case; this mimics the behavior of the Access LIKE operator.
///
/// Returns: 1 if the string matches, 0 if the string does not match.
pub unsafe fn mdb_ilike_cmp(s: *mut c_char, r: *mut c_char) -> c_int {
    let s1 = g_utf8_casefold(s, -1);
    let r1 = g_utf8_casefold(r, -1);
    let result = mdb_like_cmp(s1, r1);
    g_free(s1 as *mut c_void);
    g_free(r1 as *mut c_void);
    result
}
