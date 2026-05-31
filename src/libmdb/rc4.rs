//! Translation of `src/libmdb/rc4.c`

use crate::libmdb::fakeglib::*;

/// typedef struct { unsigned char state[256]; unsigned char x; unsigned char y; } RC4_KEY;
#[repr(C)]
pub struct RC4_KEY {
    pub state: [u8; 256],
    pub x: u8,
    pub y: u8,
}

impl Default for RC4_KEY {
    fn default() -> Self {
        Self {
            state: [0; 256],
            x: 0,
            y: 0,
        }
    }
}

/// static void RC4_set_key(RC4_KEY *key, int key_data_len, unsigned char *key_data_ptr)
fn rc4_set_key(key: &mut RC4_KEY, key_data: &[u8]) {
    let mut index1: u8 = 0;
    let mut index2: u8 = 0;
    let key_data_len = key_data.len();
    let state = &mut key.state;

    for (counter, s) in state.iter_mut().enumerate() {
        *s = counter as u8;
    }
    key.x = 0;
    key.y = 0;
    for counter in 0..256usize {
        index2 = key_data[index1 as usize]
            .wrapping_add(state[counter])
            .wrapping_add(index2);
        // swap_byte(&state[counter], &state[index2])
        state.swap(counter, index2 as usize);
        index1 = ((index1 as usize + 1) % key_data_len) as u8;
    }
}

/// static void RC4(RC4_KEY *key, int buffer_len, unsigned char * buff)
///
/// this algorithm does 'encrypt in place' instead of inbuff/outbuff
/// note also: encryption and decryption use same routine
/// implementation supplied by (Adam Back) at <adam at cypherspace dot org>
fn rc4(key: &mut RC4_KEY, buf: &mut [u8]) {
    let mut x = key.x;
    let mut y = key.y;
    let state = &mut key.state;
    for byte in buf {
        x = x.wrapping_add(1);
        y = state[x as usize].wrapping_add(y);
        // swap_byte(&state[x], &state[y])
        state.swap(x as usize, y as usize);
        let xor_index = state[x as usize].wrapping_add(state[y as usize]);
        *byte ^= state[xor_index as usize];
    }
    key.x = x;
    key.y = y;
}

/// void mdbi_rc4(unsigned char *key, guint32 key_len, unsigned char *buf, guint32 buf_len)
pub fn mdbi_rc4(key: &[u8], buf: &mut [u8]) {
    let mut rc4_key = RC4_KEY::default();
    rc4_set_key(&mut rc4_key, key);
    rc4(&mut rc4_key, buf);
}
