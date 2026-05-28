//! Translation of `src/libmdb/like.c`

use std::os::raw::{c_char, c_int, c_void};
use crate::libmdb::options::*;
use crate::libmdb::fakeglib::*;
use crate::mdbtools::MDB_DEBUG_LIKE;

/// int mdb_like_cmp(char *s, char *r)
///
/// Tests the string @s to see if it matches the search pattern @r.  In the
/// search pattern, a percent sign indicates matching on any number of
/// characters, and an underscore indicates matching any single character.
///
/// Returns: 1 if the string matches, 0 if the string does not match.
pub unsafe fn mdb_like_cmp(s: *mut c_char, r: *mut c_char) -> c_int {
    mdb_debug(
        MDB_DEBUG_LIKE,
        b"comparing %s and %s\0".as_ptr() as *mut c_char,
        &[s as *const c_void, r as *const c_void],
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
            for i in 0..libc::strlen(s) + 1 {
                if mdb_like_cmp(s.add(i), r.add(1)) != 0 {
                    return 1;
                }
            }
            0
        }
        _ => {
            let rlen = libc::strlen(r);
            let rslice = std::slice::from_raw_parts(r as *const u8, rlen);
            let i = rslice
                .iter()
                .position(|&c| c == b'_' || c == b'%')
                .unwrap_or(rlen);
            if libc::strncmp(s, r, i) != 0 {
                0
            } else {
                mdb_debug(
                    MDB_DEBUG_LIKE,
                    b"at pos %d comparing %s and %s\0".as_ptr() as *mut c_char,
                    &[
                        i as *const c_void,
                        s.add(i) as *const c_void,
                        r.add(i) as *const c_void,
                    ],
                );
                let ret = mdb_like_cmp(s.add(i), r.add(i));
                mdb_debug(
                    MDB_DEBUG_LIKE,
                    b"returning %d (%s and %s)\0".as_ptr() as *mut c_char,
                    &[
                        ret as usize as *const c_void,
                        s.add(i) as *const c_void,
                        r.add(i) as *const c_void,
                    ],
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
    libc::free(s1 as *mut c_void);
    libc::free(r1 as *mut c_void);
    result
}
