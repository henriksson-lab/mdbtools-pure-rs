//! Translation of `src/libmdb/money.c`

use crate::libmdb::data::{take_cstr_to_string, take_cstr_to_vec};
use crate::libmdb::fakeglib::g_malloc;
use crate::mdbtools::*;
use std::os::raw::c_char;

pub const MAX_MONEY_PRECISION: usize = 20;
pub const MAX_NUMERIC_PRECISION: usize = 40;

/*
** these routines are copied from the freetds project which does something
** very similiar
*/

/// char *mdb_money_to_string(MdbHandle *mdb, int start)
///
/// Returns: the allocated string that has received the value.
pub unsafe fn mdb_money_to_string(mdb: *mut MdbHandle, start: i32) -> Vec<u8> {
    let mdb = &*mdb;
    let num_bytes: usize = 8;
    let scale = 4;
    let mut neg = false;
    let mut multiplier: [u8; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    multiplier[0] = 1;
    let mut temp: [u8; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut product: [u8; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut bytes: [u8; 8] = [0; 8];

    let src = &mdb.pg_buf[start as usize..start as usize + num_bytes];
    bytes[..num_bytes].copy_from_slice(src);

    /* Perform two's complement for negative numbers */
    if bytes[num_bytes - 1] & 0x80 != 0 {
        neg = true;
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
        multiply_byte(&mut product, bytes[i] as i32, &multiplier);

        /* multiplier = multiplier * 256 */
        temp = multiplier;
        multiplier = [0; MAX_MONEY_PRECISION];
        multiply_byte(&mut multiplier, 256, &temp);
    }
    take_cstr_to_vec(array_to_string(&product, product.len(), scale, neg))
}

/// char *mdb_numeric_to_string(MdbHandle *mdb, int start, int scale, int prec)
pub unsafe fn mdb_numeric_to_string(
    mdb: *mut MdbHandle,
    start: i32,
    _scale: i32,
    prec: i32,
) -> Vec<u8> {
    let mdb = &*mdb;
    let num_bytes: usize = 16;
    let mut neg = false;
    let mut multiplier: [u8; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    multiplier[0] = 1;
    let mut temp: [u8; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut product: [u8; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut bytes: [u8; 16] = [0; 16];

    let src = &mdb.pg_buf[start as usize + 1..start as usize + 1 + num_bytes];
    bytes[..num_bytes].copy_from_slice(src);

    /* Negative bit is stored in first byte */
    if mdb.pg_buf[start as usize] & 0x80 != 0 {
        neg = true;
    }
    for i in 0..num_bytes as i32 {
        /* product += multiplier * current byte */
        let idx = 12 - 4 * (i / 4) + i % 4;
        multiply_byte(&mut product, bytes[idx as usize] as i32, &multiplier);

        /* multiplier = multiplier * 256 */
        temp = multiplier;
        multiplier = [0; MAX_NUMERIC_PRECISION];
        multiply_byte(&mut multiplier, 256, &temp);
    }
    take_cstr_to_vec(array_to_string(&product, product.len(), prec as u32, neg))
}

/// static int multiply_byte(unsigned char *product, int num, unsigned char *multiplier, size_t len)
fn multiply_byte(product: &mut [u8], num: i32, multiplier: &[u8]) {
    let len = multiplier.len();
    let number: [u8; 3] = [
        (num % 10) as u8,
        ((num / 10) % 10) as u8,
        ((num / 100) % 10) as u8,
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
}

/// static int do_carry(unsigned char *product, size_t len)
fn do_carry(product: &mut [u8], len: usize) {
    for j in 0..len - 1 {
        if product[j] > 9 {
            product[j + 1] = product[j + 1].wrapping_add(product[j] / 10);
            product[j] %= 10;
        }
    }
    if product[len - 1] > 9 {
        product[len - 1] %= 10;
    }
}

/// static char *array_to_string(unsigned char *array, size_t len, unsigned int scale, int neg)
unsafe fn array_to_string(array: &[u8], len: usize, scale: u32, neg: bool) -> *mut c_char {
    let mut j: usize = 0;

    let mut top: usize = len;
    while top > 0 && (top - 1) as u32 > scale && array[top - 1] == 0 {
        top -= 1;
    }

    /* allocate enough space for all digits + minus sign + decimal point + trailing NULL byte */
    let buf_len = len + 3;
    let s = g_malloc(buf_len) as *mut c_char;
    let out: &mut [c_char] = std::slice::from_raw_parts_mut(s, buf_len);

    if neg {
        out[j] = b'-' as c_char;
        j += 1;
    }

    if top == 0 {
        out[j] = b'0' as c_char;
        j += 1;
    } else {
        let mut i: usize = top;
        while i > 0 {
            if i as u32 == scale {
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
pub unsafe fn mdb_money_string(mdb: *mut MdbHandle, start: i32) -> String {
    String::from_utf8_lossy(&mdb_money_to_string(mdb, start)).into_owned()
}

/// Like `mdb_numeric_to_string`, but returns the formatted text as an owned
/// Rust `String`. No `g_free` needed.
pub unsafe fn mdb_numeric_string(mdb: *mut MdbHandle, start: i32, scale: i32, prec: i32) -> String {
    String::from_utf8_lossy(&mdb_numeric_to_string(mdb, start, scale, prec)).into_owned()
}
