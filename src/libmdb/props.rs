//! Translation of `src/libmdb/props.c`

use crate::libmdb::data::mdb_col_to_string;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::collections::HashMap;
use std::io::Write;

/// `strcmp(a, b)` — byte-wise NUL-terminated C string compare.
fn cstr_eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

/// The bytes of `buf` up to (not including) the first NUL, or all of `buf`.
fn nul_terminated_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&byte| byte == 0).unwrap_or(buf.len());
    &buf[..end]
}

/// Read the property-name list from a KKD/MR2 block.
fn mdb_read_props_list(mdb: &mut MdbHandle, kkd: &[u8]) -> Vec<Vec<u8>> {
    let mut i: usize = 0;
    let len = kkd.len();

    let mut names = Vec::new();
    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;
    while pos < len {
        let record_len = mdb_get_int16(kkd, pos as i32) as usize;
        pos += 2;
        if mdb_get_option(MDB_DEBUG_PROPS as u64) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, kkd, pos - 2, record_len + 2);
        }
        /* worst case scenario is 3 bytes out per byte in */
        let mut name = vec![0u8; 3 * record_len + 1];
        let src = &kkd[pos..pos + record_len];
        let n = mdb_unicode2ascii(mdb, src, &mut name);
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
pub fn mdb_free_props(props: MdbProperties) {
    // `name` is an owned `Option<Vec<u8>>` that frees itself on drop — no manual
    // free needed.
    // The `hash` field (a `HashMap` owning `Vec<u8>` keys/values) is dropped
    // along with `props` when it falls out of scope — no manual entry freeing
    // needed.
}

/// MdbProperties *mdb_alloc_props(void)
pub fn mdb_alloc_props() -> *mut MdbProperties {
    Box::into_raw(Box::new(MdbProperties::default()))
}

/// Insert a (name, value) pair into a property hash. Values are stored with a
/// trailing NUL because existing property consumers expose them as C strings.
fn props_hash_insert_bytes(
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
unsafe fn mdb_read_props(mdb: &mut MdbHandle, names: &[Vec<u8>], kkd: &[u8]) -> *mut MdbProperties {
    let mut i: usize = 0;
    let len = kkd.len();

    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;

    pos += 4;
    let name_len = mdb_get_int16(kkd, pos as i32) as usize;
    pos += 2;
    let props: *mut MdbProperties = mdb_alloc_props();
    if name_len != 0 {
        let mut buf = vec![0u8; 3 * name_len + 1];
        let src = &kkd[pos..pos + name_len];
        let n = mdb_unicode2ascii(mdb, src, &mut buf);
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
        let record_len = mdb_get_int16(kkd, pos as i32) as usize;
        let mut dtype = kkd[pos + 3] as i32;
        let elem = mdb_get_int16(kkd, (pos + 4) as i32) as usize;
        if elem >= names.len() {
            break;
        }
        let dsize_i32 = mdb_get_int16(kkd, (pos + 6) as i32);
        let Ok(dsize) = usize::try_from(dsize_i32) else {
            break;
        };
        if pos + 8 + dsize > len {
            break;
        }
        let raw_value = &kkd[pos + 8..pos + 8 + dsize];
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
            let mut v = mdb_col_to_string(mdb, kkd, (pos + 8) as i32, dtype, dsize_i32);
            v.push(0); // store NUL-terminated, matching props_hash_insert's value contract
            (&mut (*props).hash).insert(name.to_vec(), v);
        }
        pos += record_len;
    }
    props
}

/// void mdb_dump_props(MdbProperties *props, FILE *outfile, int show_name)
pub fn mdb_dump_props(props: &MdbProperties, outfile: &mut dyn Write, show_name: bool) {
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
pub fn mdb_kkd_to_props(mdb: &mut MdbHandle, buffer: &[u8]) -> Vec<MdbProperties> {
    let mut names: Vec<Vec<u8>> = Vec::new();
    let len = buffer.len();

    // The leading tag is a NUL-terminated 3-byte signature ("KKD"/"MR2").
    let tag = nul_terminated_bytes(buffer);

    // #if MDB_DEBUG: mdb_buffer_dump(buffer, 0, len);
    mdb_debug!(
        MDB_DEBUG_PROPS,
        "starting prop parsing of type {}",
        String::from_utf8_lossy(tag)
    );

    if !cstr_eq(b"KKD", tag) && !cstr_eq(b"MR2", tag) {
        eprintln!("Unrecognized format.");
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        mdb_buffer_dump(&mut lock, buffer, 0, len);
        return Vec::new();
    }

    let mut result: Vec<MdbProperties> = Vec::new();

    let mut pos: usize = 4;
    while pos < len {
        let record_len = mdb_get_int32(buffer, pos as i32) as usize;
        let record_type: u16 = mdb_get_int16(buffer, (pos + 4) as i32) as u16;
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
                names = mdb_read_props_list(mdb, &buffer[pos + 6..pos + 6 + (record_len - 6)]);
            }
            0x00 | 0x01 | 0x02 => {
                if names.is_empty() {
                    eprintln!("sequence error!");
                } else {
                    // SAFETY: `mdb_read_props` returns a `Box::into_raw`'d
                    // `mdb_alloc_props` pointer; reclaim it to move the value out
                    // and free the box allocation.
                    let props = unsafe {
                        let p = mdb_read_props(mdb, &names, &buffer[pos + 6..pos + 6 + (record_len - 6)]);
                        *Box::from_raw(p)
                    };
                    result.push(props);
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
