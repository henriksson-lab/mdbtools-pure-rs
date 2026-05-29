//! Translation of `src/libmdb/props.c`

use crate::libmdb::data::mdb_col_to_string;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::collections::HashMap;
use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_void};

/// `strcmp(a, b)` — byte-wise NUL-terminated C string compare.
fn cstr_eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

/// g_str_hash callback (matches GHashFunc)
unsafe extern "C" fn g_str_hash(v: gconstpointer) -> u32 {
    /* glib's djb2-ish hash */
    let mut p = v as *const u8;
    let mut h: u32 = 5381;
    while *p != 0 {
        h = h.wrapping_mul(33).wrapping_add(*p as u32);
        p = p.add(1);
    }
    h
}

/// g_str_equal wrapped to match GEqualFunc
unsafe extern "C" fn g_str_equal_g(a: gconstpointer, b: gconstpointer) -> i32 {
    g_str_equal(a as *const c_void, b as *const c_void) as i32
}

/// static GPtrArray *mdb_read_props_list(MdbHandle *mdb, c_char *kkd, int len)
unsafe fn mdb_read_props_list(mdb: *mut MdbHandle, kkd: *mut c_char, len: usize) -> *mut GPtrArray {
    let mut i: usize = 0;

    let names: *mut GPtrArray = g_ptr_array_new();
    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;
    while pos < len {
        let record_len = mdb_get_int16(kkd as *mut c_void, pos as i32) as usize;
        pos += 2;
        if mdb_get_option(MDB_DEBUG_PROPS as u64) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(
                &mut lock,
                kkd as *const c_void,
                (pos - 2) as usize,
                (record_len + 2) as usize,
            );
        }
        /* worst case scenario is 3 bytes out per byte in */
        let name = g_malloc(3 * record_len + 1) as *mut c_char;
        mdb_unicode2ascii(
            mdb,
            kkd.add(pos) as *const c_char,
            record_len,
            name,
            3 * record_len + 1,
        );

        pos += record_len;
        g_ptr_array_add(names, name as *mut c_void);
        // #if MDB_DEBUG: printf("new len = %d\n", names->len);
    }
    names
}

/// static void free_hash_entry(gpointer key, gpointer value, gpointer user_data)
unsafe extern "C" fn free_hash_entry(key: gpointer, value: gpointer, _user_data: gpointer) {
    g_free(key);
    g_free(value);
}

/// void mdb_free_props(MdbProperties *props)
pub unsafe fn mdb_free_props(props: *mut MdbProperties) {
    if props.is_null() {
        return;
    }
    // Bind-once for read access to the fields.
    let p: &MdbProperties = &*props;

    let name = p.name;
    if !name.is_null() {
        g_free(name as *mut c_void);
    }
    // The `hash` field (a `HashMap` owning `Vec<u8>` keys/values) is dropped
    // along with the `Box` below — no manual entry freeing needed.
    drop(Box::from_raw(props));
}

/// static void do_g_free(gpointer ptr, gpointer user_data)
unsafe extern "C" fn do_g_free(ptr: gpointer, _user_data: gpointer) {
    g_free(ptr);
}

/// static void free_names(GPtrArray *names)
unsafe fn free_names(names: *mut GPtrArray) {
    g_ptr_array_foreach(names, Some(do_g_free), std::ptr::null_mut());
    g_ptr_array_free(names, TRUE);
}

/// MdbProperties *mdb_alloc_props(void)
pub unsafe fn mdb_alloc_props() -> *mut MdbProperties {
    Box::into_raw(Box::new(MdbProperties::default()))
}

/// Insert a (name, value) pair into a property hash. `value_cstr` is a
/// `g_malloc`'d NUL-terminated C string (or null) that is consumed (freed)
/// here; its bytes (including the NUL) are copied into the owned `Vec<u8>`.
unsafe fn props_hash_insert(
    hash: &mut HashMap<Vec<u8>, Vec<u8>>,
    name: *const c_char,
    value_cstr: *mut c_char,
) {
    let key = c_str_bytes(name).to_vec();
    let value = if value_cstr.is_null() {
        vec![0u8]
    } else {
        let bytes = c_str_bytes_with_nul(value_cstr).to_vec();
        g_free(value_cstr as *mut c_void);
        bytes
    };
    hash.insert(key, value);
}

/// static MdbProperties *mdb_read_props(MdbHandle *mdb, GPtrArray *names, c_char *kkd, int len)
unsafe fn mdb_read_props(
    mdb: *mut MdbHandle,
    names: *mut GPtrArray,
    kkd: *mut c_char,
    len: usize,
) -> *mut MdbProperties {
    let mut i: usize = 0;

    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: usize = 0;

    pos += 4;
    let name_len = mdb_get_int16(kkd as *mut c_void, pos as i32) as usize;
    pos += 2;
    let props: *mut MdbProperties = mdb_alloc_props();
    if name_len != 0 {
        (*props).name = g_malloc(3 * name_len + 1) as *mut c_char;
        mdb_unicode2ascii(
            mdb,
            kkd.add(pos) as *const c_char,
            name_len,
            (*props).name,
            3 * name_len + 1,
        );
        mdb_debug!(
            MDB_DEBUG_PROPS,
            "prop block named: {}",
            String::from_utf8_lossy(c_str_bytes((*props).name as *const c_char))
        );
    }
    pos += name_len;

    // `(*props).hash` defaults to an empty `HashMap` (see `MdbProperties::default`).

    while pos < len {
        let record_len = mdb_get_int16(kkd as *mut c_void, pos as i32) as usize;
        let mut dtype = *kkd.add(pos + 3) as i32;
        let elem: u32 = mdb_get_int16(kkd as *mut c_void, (pos + 4) as i32) as u32;
        if elem >= (*names).len {
            break;
        }
        let dsize_i32 = mdb_get_int16(kkd as *mut c_void, (pos + 6) as i32);
        let Ok(dsize) = usize::try_from(dsize_i32) else {
            break;
        };
        if pos + 8 + dsize > len {
            break;
        }
        // Mirror C's `%.*s`: copy up to `dsize` bytes, but stop early at a
        // NUL terminator if one occurs before that count is reached.
        let value = {
            let src = kkd.add(pos + 8) as *const u8;
            let mut n = 0usize;
            while n < dsize && *src.add(n) != 0 {
                n += 1;
            }
            let slice = std::slice::from_raw_parts(src, n);
            rust_string_to_c(&String::from_utf8_lossy(slice))
        };
        let name = g_ptr_array_item::<c_char>(names, elem as usize);
        if mdb_get_option(MDB_DEBUG_PROPS as u64) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            mdb_debug!(
                MDB_DEBUG_PROPS,
                "elem {} ({}) dsize {} dtype {}",
                elem,
                String::from_utf8_lossy(c_str_bytes(name as *const c_char)),
                dsize_i32,
                dtype
            );
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, value as *const c_void, 0, dsize);
        }
        if dtype == MDB_MEMO {
            dtype = MDB_TEXT;
        } else if dtype == MDB_BINARY
            && dsize_i32 == 16
            && cstr_eq(c_str_bytes(name), b"GUID")
        {
            dtype = MDB_REPID;
        }
        if dtype == MDB_BOOL {
            let v = g_strdup(if *kkd.add((pos + 8) as usize) != 0 {
                b"yes\0".as_ptr() as *const c_char
            } else {
                b"no\0".as_ptr() as *const c_char
            });
            props_hash_insert(&mut (*props).hash, name, v);
        } else if dtype == MDB_BINARY || dtype == MDB_OLE {
            let v = rust_string_to_c(&format!("(binary data of length {})", dsize_i32));
            props_hash_insert(&mut (*props).hash, name, v);
        } else {
            let v = mdb_col_to_string(mdb, kkd as *mut c_void, (pos + 8) as i32, dtype, dsize_i32)
                as *mut c_char;
            props_hash_insert(&mut (*props).hash, name, v);
        }
        g_free(value as *mut c_void);
        pos += record_len;
    }
    props
}

/// static void print_keyvalue(gpointer key, gpointer value, gpointer outfile)
///
/// `outfile` is a `*mut &mut dyn Write` (a pointer to a trait-object reference).
/// We cast back inside the callback.
unsafe extern "C" fn print_keyvalue(key: gpointer, value: gpointer, outfile: gpointer) {
    let outfile = &mut *(outfile as *mut &mut dyn Write);
    let k = if key.is_null() {
        String::new()
    } else {
        String::from_utf8_lossy(c_str_bytes(key as *const c_char)).into_owned()
    };
    let v = if value.is_null() {
        String::new()
    } else {
        String::from_utf8_lossy(c_str_bytes(value as *const c_char)).into_owned()
    };
    let _ = writeln!(outfile, "\t{}: {}", k, v);
}

/// void mdb_dump_props(MdbProperties *props, FILE *outfile, int show_name)
pub unsafe fn mdb_dump_props(props: *mut MdbProperties, outfile: &mut dyn Write, show_name: bool) {
    let p: &MdbProperties = &*props;
    if show_name {
        let name_s = if !p.name.is_null() {
            String::from_utf8_lossy(c_str_bytes(p.name as *const c_char)).into_owned()
        } else {
            "(none)".to_string()
        };
        let _ = writeln!(outfile, "name: {}", name_s);
    }
    for (k, v) in &p.hash {
        let key_s = String::from_utf8_lossy(k);
        // values carry a trailing NUL byte; drop it for display.
        let vbytes = if v.last() == Some(&0) { &v[..v.len() - 1] } else { &v[..] };
        let val_s = String::from_utf8_lossy(vbytes);
        let _ = writeln!(outfile, "\t{}: {}", key_s, val_s);
    }
    if show_name {
        let _ = writeln!(outfile);
    }
}

/// GPtrArray* mdb_kkd_to_props(MdbHandle *mdb, void *buffer, size_t len)
///
/// That function takes a raw KKD/MR2 binary buffer, typically read from LvProp
/// in table MSysObjects and returns a GPtrArray of MdbProps*
pub unsafe fn mdb_kkd_to_props(
    mdb: *mut MdbHandle,
    buffer: *mut c_void,
    len: usize,
) -> Vec<*mut MdbProperties> {
    let mut names: *mut GPtrArray = std::ptr::null_mut();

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
        mdb_buffer_dump(&mut lock, buffer, 0, len);
        return Vec::new();
    }

    let mut result: Vec<*mut MdbProperties> = Vec::new();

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
                if !names.is_null() {
                    free_names(names);
                }
                names = mdb_read_props_list(
                    mdb,
                    (buffer as *mut c_char).add(pos + 6) as *mut c_char,
                    record_len - 6,
                );
            }
            0x00 | 0x01 | 0x02 => {
                if names.is_null() {
                    eprintln!("sequence error!");
                } else {
                    let props = mdb_read_props(
                        mdb,
                        names,
                        (buffer as *mut c_char).add(pos + 6) as *mut c_char,
                        record_len - 6,
                    );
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
    if !names.is_null() {
        free_names(names);
    }
    result
}
