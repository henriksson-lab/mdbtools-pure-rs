//! Translation of `src/libmdb/money.c`

use std::os::raw::{c_char, c_int, c_uchar, c_uint};
use crate::mdbtools::*;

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
    let num_bytes: usize = 8;
    let scale: c_int = 4;
    let mut i: c_int;
    let mut neg: c_int = 0;
    let mut multiplier: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    multiplier[0] = 1;
    let mut temp: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut product: [c_uchar; MAX_MONEY_PRECISION] = [0; MAX_MONEY_PRECISION];
    let mut bytes: [c_uchar; 8] = [0; 8];

    libc::memcpy(
        bytes.as_mut_ptr() as *mut libc::c_void,
        (*mdb).pg_buf.as_ptr().add(start as usize) as *const libc::c_void,
        num_bytes,
    );

    /* Perform two's complement for negative numbers */
    if bytes[num_bytes - 1] & 0x80 != 0 {
        neg = 1;
        i = 0;
        while (i as usize) < num_bytes {
            bytes[i as usize] = !bytes[i as usize];
            i += 1;
        }
        i = 0;
        while (i as usize) < num_bytes {
            bytes[i as usize] = bytes[i as usize].wrapping_add(1);
            if bytes[i as usize] != 0 {
                break;
            }
            i += 1;
        }
    }

    i = 0;
    while (i as usize) < num_bytes {
        /* product += multiplier * current byte */
        multiply_byte(
            product.as_mut_ptr(),
            bytes[i as usize] as c_int,
            multiplier.as_mut_ptr(),
            multiplier.len(),
        );

        /* multiplier = multiplier * 256 */
        libc::memcpy(
            temp.as_mut_ptr() as *mut libc::c_void,
            multiplier.as_ptr() as *const libc::c_void,
            std::mem::size_of_val(&multiplier),
        );
        libc::memset(
            multiplier.as_mut_ptr() as *mut libc::c_void,
            0,
            std::mem::size_of_val(&multiplier),
        );
        multiply_byte(multiplier.as_mut_ptr(), 256, temp.as_mut_ptr(), multiplier.len());
        i += 1;
    }
    array_to_string(product.as_mut_ptr(), product.len(), scale as c_uint, neg)
}

/// char *mdb_numeric_to_string(MdbHandle *mdb, int start, int scale, int prec)
pub unsafe fn mdb_numeric_to_string(mdb: *mut MdbHandle, start: c_int, _scale: c_int, prec: c_int) -> *mut c_char {
    let num_bytes: usize = 16;
    let mut i: c_int;
    let mut neg: c_int = 0;
    let mut multiplier: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    multiplier[0] = 1;
    let mut temp: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut product: [c_uchar; MAX_NUMERIC_PRECISION] = [0; MAX_NUMERIC_PRECISION];
    let mut bytes: [c_uchar; 16] = [0; 16];

    libc::memcpy(
        bytes.as_mut_ptr() as *mut libc::c_void,
        (*mdb).pg_buf.as_ptr().add(start as usize + 1) as *const libc::c_void,
        num_bytes,
    );

    /* Negative bit is stored in first byte */
    if (*mdb).pg_buf[start as usize] & 0x80 != 0 {
        neg = 1;
    }
    i = 0;
    while (i as usize) < num_bytes {
        /* product += multiplier * current byte */
        let idx = 12 - 4 * (i / 4) + i % 4;
        multiply_byte(
            product.as_mut_ptr(),
            bytes[idx as usize] as c_int,
            multiplier.as_mut_ptr(),
            multiplier.len(),
        );

        /* multiplier = multiplier * 256 */
        libc::memcpy(
            temp.as_mut_ptr() as *mut libc::c_void,
            multiplier.as_ptr() as *const libc::c_void,
            std::mem::size_of_val(&multiplier),
        );
        libc::memset(
            multiplier.as_mut_ptr() as *mut libc::c_void,
            0,
            std::mem::size_of_val(&multiplier),
        );
        multiply_byte(multiplier.as_mut_ptr(), 256, temp.as_mut_ptr(), multiplier.len());
        i += 1;
    }
    array_to_string(product.as_mut_ptr(), product.len(), prec as c_uint, neg)
}

/// static int multiply_byte(unsigned char *product, int num, unsigned char *multiplier, size_t len)
unsafe fn multiply_byte(product: *mut c_uchar, num: c_int, multiplier: *mut c_uchar, len: usize) -> c_int {
    let number: [c_uchar; 3] = [
        (num % 10) as c_uchar,
        ((num / 10) % 10) as c_uchar,
        ((num / 100) % 10) as c_uchar,
    ];

    let mut i: usize = 0;
    while i < len {
        if *multiplier.add(i) == 0 {
            i += 1;
            continue;
        }
        let mut j: usize = 0;
        while j < 3 && i + j < len {
            if number[j] == 0 {
                j += 1;
                continue;
            }
            *product.add(i + j) =
                (*product.add(i + j)).wrapping_add((*multiplier.add(i)).wrapping_mul(number[j]));
            j += 1;
        }
        do_carry(product, len);
        i += 1;
    }
    0
}

/// static int do_carry(unsigned char *product, size_t len)
unsafe fn do_carry(product: *mut c_uchar, len: usize) -> c_int {
    let mut j: usize = 0;
    while j < len - 1 {
        if *product.add(j) > 9 {
            *product.add(j + 1) = (*product.add(j + 1)).wrapping_add(*product.add(j) / 10);
            *product.add(j) %= 10;
        }
        j += 1;
    }
    if *product.add(j) > 9 {
        *product.add(j) %= 10;
    }
    0
}

/// static char *array_to_string(unsigned char *array, size_t len, unsigned int scale, int neg)
unsafe fn array_to_string(array: *mut c_uchar, len: usize, scale: c_uint, neg: c_int) -> *mut c_char {
    let mut j: usize = 0;

    let mut top: usize = len;
    while top > 0 && (top - 1) as c_uint > scale && *array.add(top - 1) == 0 {
        top -= 1;
    }

    /* allocate enough space for all digits + minus sign + decimal point + trailing NULL byte */
    let s = libc::malloc(len + 3) as *mut c_char;

    if neg != 0 {
        *s.add(j) = b'-' as c_char;
        j += 1;
    }

    if top == 0 {
        *s.add(j) = b'0' as c_char;
        j += 1;
    } else {
        let mut i: usize = top;
        while i > 0 {
            if i as c_uint == scale {
                *s.add(j) = b'.' as c_char;
                j += 1;
            }
            *s.add(j) = (*array.add(i - 1) + b'0') as c_char;
            j += 1;
            i -= 1;
        }
    }
    *s.add(j) = b'\0' as c_char;

    s
}
