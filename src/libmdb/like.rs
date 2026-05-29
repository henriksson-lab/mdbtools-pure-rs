//! Translation of `src/libmdb/like.c`

use crate::libmdb::fakeglib::c_str_bytes;
use crate::libmdb::options::*;
use crate::mdb_debug;
use crate::mdbtools::MDB_DEBUG_LIKE;
use std::ffi::CStr;
use std::os::raw::c_char;

/// strncmp-like compare over byte slices: stops at first NUL or after `n`
/// bytes, returning a C-`strncmp`-shaped int (`0` on equal-prefix).
#[inline]
fn r_strncmp_bytes(a: &[u8], b: &[u8], n: usize) -> i32 {
    for i in 0..n {
        let ca = *a.get(i).unwrap_or(&0);
        let cb = *b.get(i).unwrap_or(&0);
        if ca != cb {
            return ca as i32 - cb as i32;
        }
        if ca == 0 {
            return 0;
        }
    }
    0
}

#[inline]
unsafe fn cstr_bytes<'a>(p: *const c_char) -> &'a [u8] {
    c_str_bytes(p)
}

/// int mdb_like_cmp(char *s, char *r)
///
/// Tests the string @s to see if it matches the search pattern @r.  In the
/// search pattern, a percent sign indicates matching on any number of
/// characters, and an underscore indicates matching any single character.
///
/// Returns: 1 if the string matches, 0 if the string does not match.
pub unsafe fn mdb_like_cmp(s: *mut c_char, r: *mut c_char) -> i32 {
    mdb_like_cmp_bytes(cstr_bytes(s), cstr_bytes(r))
}

pub fn mdb_like_cmp_bytes(s: &[u8], r: &[u8]) -> i32 {
    unsafe {
        mdb_debug!(
            MDB_DEBUG_LIKE,
            "comparing {} and {}",
            String::from_utf8_lossy(s),
            String::from_utf8_lossy(r)
        );
    }
    match r.first().copied().unwrap_or(0) {
        b'\0' => s.is_empty() as i32,
        b'_' => {
            /* skip one character */
            if s.is_empty() {
                0
            } else {
                mdb_like_cmp_bytes(&s[1..], &r[1..])
            }
        }
        b'%' => {
            /* skip any number of characters */
            /* the strlen(s)+1 is important so the next call can */
            /* if there are trailing characters */
            for i in 0..=s.len() {
                if mdb_like_cmp_bytes(&s[i..], &r[1..]) != 0 {
                    return 1;
                }
            }
            0
        }
        _ => {
            let i = r
                .iter()
                .position(|&c| c == b'_' || c == b'%')
                .unwrap_or(r.len());
            if r_strncmp_bytes(s, r, i) != 0 {
                0
            } else {
                unsafe {
                    mdb_debug!(
                        MDB_DEBUG_LIKE,
                        "at pos {} comparing {} and {}",
                        i,
                        String::from_utf8_lossy(&s[i..]),
                        String::from_utf8_lossy(&r[i..])
                    );
                }
                let ret = mdb_like_cmp_bytes(&s[i..], &r[i..]);
                unsafe {
                    mdb_debug!(
                        MDB_DEBUG_LIKE,
                        "returning {} ({} and {})",
                        ret,
                        String::from_utf8_lossy(&s[i..]),
                        String::from_utf8_lossy(&r[i..])
                    );
                }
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
pub unsafe fn mdb_ilike_cmp(s: *mut c_char, r: *mut c_char) -> i32 {
    mdb_ilike_cmp_bytes(cstr_bytes(s), cstr_bytes(r))
}

pub fn mdb_ilike_cmp_bytes(s: &[u8], r: &[u8]) -> i32 {
    let s = s.to_ascii_lowercase();
    let r = r.to_ascii_lowercase();
    mdb_like_cmp_bytes(&s, &r)
}
