//! Translation of `src/libmdb/like.c`

use crate::libmdb::options::*;
use crate::mdb_debug;
use crate::mdbtools::MDB_DEBUG_LIKE;

// Invalid bytes retain byte-wise matching, as in the original byte API.
fn char_width(s: &[u8]) -> usize {
    let n = match s[0] {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return 1,
    };
    if s.get(..n).is_some_and(|c| std::str::from_utf8(c).is_ok()) {
        n
    } else {
        1
    }
}

/// Match one UTF-8 character with '_' and any number with '%'.
pub fn mdb_like_cmp_bytes(s: &[u8], r: &[u8]) -> i32 {
    mdb_debug!(
        MDB_DEBUG_LIKE,
        "comparing {} and {}",
        String::from_utf8_lossy(s),
        String::from_utf8_lossy(r)
    );
    let (mut i, mut j) = (0, 0);
    let mut star = None;
    while i < s.len() {
        match r.get(j) {
            Some(b'_') => {
                i += char_width(&s[i..]);
                j += 1;
            }
            Some(b'%') => {
                j += 1;
                star = Some((i, j));
            }
            Some(&c) if c == s[i] => {
                i += 1;
                j += 1;
            }
            _ => {
                let Some((pos, pattern)) = star else { return 0 };
                i = pos + char_width(&s[pos..]);
                j = pattern;
                star = Some((i, j));
            }
        }
    }
    i32::from(r[j..].iter().all(|&b| b == b'%'))
}

/// Tests the byte string @s to see if it matches the search pattern @r without
/// regard to case; this mimics the behavior of the Access LIKE operator.
///
/// Returns: 1 if the string matches, 0 if the string does not match.
pub fn mdb_ilike_cmp_bytes(s: &[u8], r: &[u8]) -> i32 {
    let s = s.to_ascii_lowercase();
    let r = r.to_ascii_lowercase();
    mdb_like_cmp_bytes(&s, &r)
}
