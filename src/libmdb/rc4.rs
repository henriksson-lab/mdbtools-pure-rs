//! Translation of `src/libmdb/rc4.c`

use std::os::raw::{c_int, c_uchar};
use crate::libmdb::fakeglib::*;

/// typedef struct { unsigned char state[256]; unsigned char x; unsigned char y; } RC4_KEY;
#[repr(C)]
pub struct RC4_KEY {
    pub state: [c_uchar; 256],
    pub x: c_uchar,
    pub y: c_uchar,
}

/// static void RC4_set_key(RC4_KEY *key, int key_data_len, unsigned char *key_data_ptr)
unsafe fn RC4_set_key(key: *mut RC4_KEY, key_data_len: c_int, key_data_ptr: *mut c_uchar) {
    let mut index1: c_uchar;
    let mut index2: c_uchar;
    let state: *mut c_uchar = &mut (*key).state[0];

    let mut counter: i16 = 0;
    while counter < 256 {
        *state.add(counter as usize) = counter as c_uchar;
        counter += 1;
    }
    (*key).x = 0;
    (*key).y = 0;
    index1 = 0;
    index2 = 0;
    counter = 0;
    while counter < 256 {
        index2 = ((*key_data_ptr.add(index1 as usize) as c_int
            + *state.add(counter as usize) as c_int
            + index2 as c_int)
            % 256) as c_uchar;
        // swap_byte(&state[counter], &state[index2])
        let t = *state.add(counter as usize);
        *state.add(counter as usize) = *state.add(index2 as usize);
        *state.add(index2 as usize) = t;
        index1 = ((index1 as c_int + 1) % key_data_len) as c_uchar;
        counter += 1;
    }
}

/// static void RC4(RC4_KEY *key, int buffer_len, unsigned char * buff)
///
/// this algorithm does 'encrypt in place' instead of inbuff/outbuff
/// note also: encryption and decryption use same routine
/// implementation supplied by (Adam Back) at <adam at cypherspace dot org>
unsafe fn RC4(key: *mut RC4_KEY, buffer_len: c_int, buff: *mut c_uchar) {
    let mut x: c_uchar;
    let mut y: c_uchar;

    x = (*key).x;
    y = (*key).y;
    let state: *mut c_uchar = &mut (*key).state[0];
    let mut counter: i16 = 0;
    while (counter as c_int) < buffer_len {
        x = ((x as c_int + 1) % 256) as c_uchar;
        y = ((*state.add(x as usize) as c_int + y as c_int) % 256) as c_uchar;
        // swap_byte(&state[x], &state[y])
        let t = *state.add(x as usize);
        *state.add(x as usize) = *state.add(y as usize);
        *state.add(y as usize) = t;
        let xor_index = ((*state.add(x as usize) as c_int + *state.add(y as usize) as c_int) % 256) as c_uchar;
        *buff.add(counter as usize) ^= *state.add(xor_index as usize);
        counter += 1;
    }
    (*key).x = x;
    (*key).y = y;
}

/// void mdbi_rc4(unsigned char *key, guint32 key_len, unsigned char *buf, guint32 buf_len)
pub unsafe fn mdbi_rc4(key: *mut c_uchar, key_len: guint32, buf: *mut c_uchar, buf_len: guint32) {
    let mut rc4_key: RC4_KEY = std::mem::zeroed();
    RC4_set_key(&mut rc4_key, key_len as c_int, key);
    RC4(&mut rc4_key, buf_len as c_int, buf);
}
