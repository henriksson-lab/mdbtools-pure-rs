//! Translation of `src/libmdb/props.c`

use crate::libmdb::data::mdb_col_to_string;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::fakeglib::c_str_bytes;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::collections::HashMap;
use std::io::Write;
use std::os::raw::{c_char, c_void};

/// `strcmp(a, b)` — byte-wise NUL-terminated C string compare.
fn cstr_eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

/// Read the property-name list from a KKD/MR2 block.
unsafe fn mdb_read_props_list(
    mdb: &mut MdbHandle,
    kkd: *mut c_char,
    len: usize,
) -> Vec<Vec<u8>> {
    let mut i: usize = 0;

    let mut names = Vec::new();
    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;
    while pos < len {
        let record_len = mdb_get_int16(std::slice::from_raw_parts(kkd as *const u8, len as usize), pos as i32) as usize;
        pos += 2;
        if mdb_get_option(MDB_DEBUG_PROPS as u64) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(
                &mut lock,
                std::slice::from_raw_parts(kkd as *const u8, len as usize),
                (pos - 2) as usize,
                (record_len + 2) as usize,
            );
        }
        /* worst case scenario is 3 bytes out per byte in */
        let mut name = vec![0u8; 3 * record_len + 1];
        let n = mdb_unicode2ascii(
            mdb,
            kkd.add(pos) as *const c_char,
            record_len,
            name.as_mut_ptr() as *mut c_char,
            name.len(),
        );
        // Keep the decoded name bytes only (drop the scratch buffer's trailing
        // NUL padding); these are codepage-encoded raw bytes, not UTF-8.
        name.truncate(n as usize);

        pos += record_len;
        names.push(name);
        // #if MDB_DEBUG: printf("new len = %d\n", names->len);
    }
    names
}

/// void mdb_free_props(MdbProperties *props)
pub unsafe fn mdb_free_props(props: MdbProperties) {
    // `name` is an owned `Option<Vec<u8>>` that frees itself on drop — no manual
    // free needed.
    // The `hash` field (a `HashMap` owning `Vec<u8>` keys/values) is dropped
    // along with `props` when it falls out of scope — no manual entry freeing
    // needed.
}

/// MdbProperties *mdb_alloc_props(void)
pub unsafe fn mdb_alloc_props() -> *mut MdbProperties {
    Box::into_raw(Box::new(MdbProperties::default()))
}

/// Insert a (name, value) pair into a property hash. Values are stored with a
/// trailing NUL because existing property consumers expose them as C strings.
unsafe fn props_hash_insert_bytes(
    hash: &mut HashMap<Vec<u8>, Vec<u8>>,
    name: &[u8],
    value: &[u8],
) {
    let key = name.to_vec();
    let mut owned = Vec::with_capacity(value.len() + 1);
    owned.extend_from_slice(value);
    owned.push(0);
    hash.insert(key, owned);
}

/// Read one property block using the previously decoded property-name list.
unsafe fn mdb_read_props(
    mdb: &mut MdbHandle,
    names: &[Vec<u8>],
    kkd: *mut c_char,
    len: usize,
) -> *mut MdbProperties {
    let mut i: usize = 0;

    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;

    pos += 4;
    let name_len = mdb_get_int16(std::slice::from_raw_parts(kkd as *const u8, len as usize), pos as i32) as usize;
    pos += 2;
    let props: *mut MdbProperties = mdb_alloc_props();
    if name_len != 0 {
        let mut buf = vec![0u8; 3 * name_len + 1];
        let n = mdb_unicode2ascii(
            mdb,
            kkd.add(pos) as *const c_char,
            name_len,
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
        );
        buf.truncate(n as usize);
        mdb_debug!(
            MDB_DEBUG_PROPS,
            "prop block named: {}",
            String::from_utf8_lossy(&buf)
        );
        (*props).name = Some(buf);
    }
    pos += name_len;

    // `(*props).hash` defaults to an empty `HashMap` (see `MdbProperties::default`).

    while pos < len {
        let record_len = mdb_get_int16(std::slice::from_raw_parts(kkd as *const u8, len as usize), pos as i32) as usize;
        let mut dtype = *kkd.add(pos + 3) as i32;
        let elem = mdb_get_int16(std::slice::from_raw_parts(kkd as *const u8, len as usize), (pos + 4) as i32) as usize;
        if elem >= names.len() {
            break;
        }
        let dsize_i32 = mdb_get_int16(std::slice::from_raw_parts(kkd as *const u8, len as usize), (pos + 6) as i32);
        let Ok(dsize) = usize::try_from(dsize_i32) else {
            break;
        };
        if pos + 8 + dsize > len {
            break;
        }
        let raw_value = std::slice::from_raw_parts(kkd.add(pos + 8) as *const u8, dsize);
        let name: &[u8] = &names[elem];
        if mdb_get_option(MDB_DEBUG_PROPS as u64) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            mdb_debug!(
                MDB_DEBUG_PROPS,
                "elem {} ({}) dsize {} dtype {}",
                elem,
                String::from_utf8_lossy(name),
                dsize_i32,
                dtype
            );
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, raw_value, 0, dsize);
        }
        if dtype == MDB_MEMO {
            dtype = MDB_TEXT;
        } else if dtype == MDB_BINARY && dsize_i32 == 16 && cstr_eq(name, b"GUID") {
            dtype = MDB_REPID;
        }
        if dtype == MDB_BOOL {
            let v = if raw_value.first().copied().unwrap_or(0) != 0 {
                b"yes".as_slice()
            } else {
                b"no".as_slice()
            };
            props_hash_insert_bytes(&mut (*props).hash, name, v);
        } else if dtype == MDB_BINARY || dtype == MDB_OLE {
            let v = format!("(binary data of length {})", dsize_i32);
            props_hash_insert_bytes(&mut (*props).hash, name, v.as_bytes());
        } else {
            let mut v = mdb_col_to_string(
                mdb,
                std::slice::from_raw_parts(kkd as *const u8, len),
                (pos + 8) as i32,
                dtype,
                dsize_i32,
            );
            v.push(0); // store NUL-terminated, matching props_hash_insert's value contract
            (&mut (*props).hash).insert(name.to_vec(), v);
        }
        pos += record_len;
    }
    props
}

/// void mdb_dump_props(MdbProperties *props, FILE *outfile, int show_name)
pub unsafe fn mdb_dump_props(props: &MdbProperties, outfile: &mut dyn Write, show_name: bool) {
    if show_name {
        let name_s = if let Some(n) = &props.name {
            String::from_utf8_lossy(n).into_owned()
        } else {
            "(none)".to_string()
        };
        let _ = writeln!(outfile, "name: {}", name_s);
    }
    for (k, v) in &props.hash {
        let key_s = String::from_utf8_lossy(k);
        // values carry a trailing NUL byte; drop it for display.
        let vbytes = if v.last() == Some(&0) {
            &v[..v.len() - 1]
        } else {
            &v[..]
        };
        let val_s = String::from_utf8_lossy(vbytes);
        let _ = writeln!(outfile, "\t{}: {}", key_s, val_s);
    }
    if show_name {
        let _ = writeln!(outfile);
    }
}

/// That function takes a raw KKD/MR2 binary buffer, typically read from LvProp
/// in table MSysObjects and returns property blocks.
pub unsafe fn mdb_kkd_to_props(
    mdb: &mut MdbHandle,
    buffer: *mut c_void,
    len: usize,
) -> Vec<MdbProperties> {
    let mut names: Vec<Vec<u8>> = Vec::new();

    // #if MDB_DEBUG: mdb_buffer_dump(buffer, 0, len);
    mdb_debug!(
        MDB_DEBUG_PROPS,
        "starting prop parsing of type {}",
        String::from_utf8_lossy(c_str_bytes(buffer as *const c_char))
    );

    if !cstr_eq(b"KKD", c_str_bytes(buffer as *const c_char))
        && !cstr_eq(b"MR2", c_str_bytes(buffer as *const c_char))
    {
        eprintln!("Unrecognized format.");
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        mdb_buffer_dump(&mut lock, std::slice::from_raw_parts(buffer as *const u8, len as usize), 0, len);
        return Vec::new();
    }

    let mut result: Vec<MdbProperties> = Vec::new();

    let mut pos: usize = 4;
    while pos < len {
        let record_len = mdb_get_int32(std::slice::from_raw_parts(buffer as *const u8, len as usize), pos as i32) as usize;
        let record_type: u16 = mdb_get_int16(std::slice::from_raw_parts(buffer as *const u8, len as usize), (pos + 4) as i32) as u16;
        mdb_debug!(
            MDB_DEBUG_PROPS,
            "prop chunk type:0x{:04x} len:{}",
            record_type,
            record_len
        );
        //mdb_buffer_dump(buffer, pos+4, record_len);
        match record_type {
            0x80 => {
                names.clear();
                names = mdb_read_props_list(
                    mdb,
                    (buffer as *mut c_char).add(pos + 6) as *mut c_char,
                    record_len - 6,
                );
            }
            0x00 | 0x01 | 0x02 => {
                if names.is_empty() {
                    eprintln!("sequence error!");
                } else {
                    let props = mdb_read_props(
                        mdb,
                        &names,
                        (buffer as *mut c_char).add(pos + 6) as *mut c_char,
                        record_len - 6,
                    );
                    // `props` is a `Box::into_raw`'d `mdb_alloc_props`; move the
                    // value out and free the box allocation.
                    result.push(*Box::from_raw(props));
                    //mdb_dump_props(props, stderr, 1);
                }
            }
            _ => {
                eprintln!("Unknown record type {}", record_type as i32);
            }
        }
        pos += record_len;
    }
    // `names` (a `Vec<Vec<u8>>`) drops here — no manual free needed.
    result
}
