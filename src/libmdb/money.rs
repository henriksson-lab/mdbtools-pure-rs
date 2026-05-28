//! Translation of `src/libmdb/money.c`

use crate::libmdb::data::take_cstr_to_string;
use crate::libmdb::fakeglib::g_malloc;
use crate::mdbtools::*;
use std::os::raw::{c_char, c_int, c_uchar, c_uint};

pub const MAX_MONEY_PRECISION: usize = 20;
pub const MAX_NUMERIC_PRECISION: usize = 40;

/*
** these routines are copied from the freetds project which does something
** very similiar
*/

/// char *mdb_money_to_string(MdbHandle *mdb, int start)
///
/// Returns: the allocated string that has received the value.
pub unsafe fn mdb_money_to_string(mdb: *mut MdbHandle, start: c_int) -> *mut c_char {
    let mdb = &*mdb;
    let num_bytes: usize = 8;
    let scale: c_int = 4;
    let mut neg: c_int = 0;
    let mut multiplier: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    multiplier[0] = 1;
    let mut temp: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut product: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut bytes: [c_uchar; 8] = [0; 8];

    let src = &mdb.pg_buf[start as usize..start as usize + num_bytes];
    bytes[..num_bytes].copy_from_slice(src);

    /* Perform two's complement for negative numbers */
    if bytes[num_bytes - 1] & 0x80 != 0 {
        neg = 1;
        for b in &mut bytes[..num_bytes] {
            *b = !*b;
        }
        for b in &mut bytes[..num_bytes] {
            *b = b.wrapping_add(1);
            if *b != 0 {
                break;
            }
        }
    }

    for i in 0..num_bytes {
        /* product += multiplier * current byte */
        multiply_byte(&mut product, bytes[i] as c_int, &multiplier);

        /* multiplier = multiplier * 256 */
        temp = multiplier;
        multiplier = [0; MAX_MONEY_PRECISION];
        multiply_byte(&mut multiplier, 256, &temp);
    }
    array_to_string(&product, product.len(), scale as c_uint, neg)
}

/// char *mdb_numeric_to_string(MdbHandle *mdb, int start, int scale, int prec)
pub unsafe fn mdb_numeric_to_string(
    mdb: *mut MdbHandle,
    start: c_int,
    _scale: c_int,
    prec: c_int,
) -> *mut c_char {
    let mdb = &*mdb;
    let num_bytes: usize = 16;
    let mut neg: c_int = 0;
    let mut multiplier: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    multiplier[0] = 1;
    let mut temp: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut product: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut bytes: [c_uchar; 16] = [0; 16];

    let src = &mdb.pg_buf[start as usize + 1..start as usize + 1 + num_bytes];
    bytes[..num_bytes].copy_from_slice(src);

    /* Negative bit is stored in first byte */
    if mdb.pg_buf[start as usize] & 0x80 != 0 {
        neg = 1;
    }
    for i in 0..num_bytes as c_int {
        /* product += multiplier * current byte */
        let idx = 12 - 4 * (i / 4) + i % 4;
        multiply_byte(&mut product, bytes[idx as usize] as c_int, &multiplier);

        /* multiplier = multiplier * 256 */
        temp = multiplier;
        multiplier = [0; MAX_NUMERIC_PRECISION];
        multiply_byte(&mut multiplier, 256, &temp);
    }
    array_to_string(&product, product.len(), prec as c_uint, neg)
}

/// static int multiply_byte(unsigned char *product, int num, unsigned char *multiplier, size_t len)
fn multiply_byte(product: &mut [c_uchar], num: c_int, multiplier: &[c_uchar]) -> c_int {
    let len = multiplier.len();
    let number: [c_uchar; 3] = [
        (num % 10) as c_uchar,
        ((num / 10) % 10) as c_uchar,
        ((num / 100) % 10) as c_uchar,
    ];

    for i in 0..len {
        if multiplier[i] == 0 {
            continue;
        }
        let mut j: usize = 0;
        while j < 3 && i + j < len {
            if number[j] == 0 {
                j += 1;
                continue;
            }
            product[i + j] = product[i + j].wrapping_add(multiplier[i].wrapping_mul(number[j]));
            j += 1;
        }
        do_carry(product, len);
    }
    0
}

/// static int do_carry(unsigned char *product, size_t len)
fn do_carry(product: &mut [c_uchar], len: usize) -> c_int {
    for j in 0..len - 1 {
        if product[j] > 9 {
            product[j + 1] = product[j + 1].wrapping_add(product[j] / 10);
            product[j] %= 10;
        }
    }
    if product[len - 1] > 9 {
        product[len - 1] %= 10;
    }
    0
}

/// static char *array_to_string(unsigned char *array, size_t len, unsigned int scale, int neg)
unsafe fn array_to_string(array: &[c_uchar], len: usize, scale: c_uint, neg: c_int) -> *mut c_char {
    let mut j: usize = 0;

    let mut top: usize = len;
    while top > 0 && (top - 1) as c_uint > scale && array[top - 1] == 0 {
        top -= 1;
    }

    /* allocate enough space for all digits + minus sign + decimal point + trailing NULL byte */
    let buf_len = len + 3;
    let s = g_malloc(buf_len) as *mut c_char;
    let out: &mut [c_char] = std::slice::from_raw_parts_mut(s, buf_len);

    if neg != 0 {
        out[j] = b'-' as c_char;
        j += 1;
    }

    if top == 0 {
        out[j] = b'0' as c_char;
        j += 1;
    } else {
        let mut i: usize = top;
        while i > 0 {
            if i as c_uint == scale {
                out[j] = b'.' as c_char;
                j += 1;
            }
            out[j] = (array[i - 1] + b'0') as c_char;
            j += 1;
            i -= 1;
        }
    }
    out[j] = b'\0' as c_char;

    s
}

/// Like `mdb_money_to_string`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub unsafe fn mdb_money_string(mdb: *mut MdbHandle, start: c_int) -> String {
    take_cstr_to_string(mdb_money_to_string(mdb, start))
}

/// Like `mdb_numeric_to_string`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub unsafe fn mdb_numeric_string(
    mdb: *mut MdbHandle,
    start: c_int,
    scale: c_int,
    prec: c_int,
) -> String {
    take_cstr_to_string(mdb_numeric_to_string(mdb, start, scale, prec))
}
