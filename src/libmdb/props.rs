//! Translation of `src/libmdb/props.c`

use crate::libmdb::data::mdb_col_to_string;
use crate::libmdb::dump::mdb_buffer_dump;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_int16, mdb_get_int32};
use crate::libmdb::iconv::mdb_unicode2ascii;
use crate::libmdb::options::mdb_get_option;
use crate::mdb_debug;
use crate::mdbtools::*;
use std::ffi::CStr;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};

/// `strcmp(a, b)` — byte-wise NUL-terminated C string compare.
fn cstr_eq(a: &CStr, b: &CStr) -> bool {
    a == b
}

/// g_str_hash callback (matches GHashFunc)
unsafe extern "C" fn g_str_hash(v: gconstpointer) -> guint {
    /* glib's djb2-ish hash */
    let mut p = v as *const std::os::raw::c_uchar;
    let mut h: u32 = 5381;
    while *p != 0 {
        h = h.wrapping_mul(33).wrapping_add(*p as u32);
        p = p.add(1);
    }
    h
}

/// g_str_equal wrapped to match GEqualFunc
unsafe extern "C" fn g_str_equal_g(a: gconstpointer, b: gconstpointer) -> gboolean {
    g_str_equal(a as *const c_void, b as *const c_void) as gboolean
}

/// static GPtrArray *mdb_read_props_list(MdbHandle *mdb, gchar *kkd, int len)
unsafe fn mdb_read_props_list(mdb: *mut MdbHandle, kkd: *mut gchar, len: c_int) -> *mut GPtrArray {
    let mut i: c_int = 0;

    let names: *mut GPtrArray = g_ptr_array_new();
    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: c_int = 0;
    while pos < len {
        let record_len: guint32 = mdb_get_int16(kkd as *mut c_void, pos) as guint32;
        pos += 2;
        if mdb_get_option(MDB_DEBUG_PROPS as std::os::raw::c_ulong) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(
                &mut lock,
                kkd as *const c_void,
                (pos - 2) as std::os::raw::c_long,
                (record_len + 2) as usize,
            );
        }
        /* worst case scenario is 3 bytes out per byte in */
        let name = g_malloc((3 * record_len + 1) as usize) as *mut gchar;
        mdb_unicode2ascii(
            mdb,
            kkd.add(pos as usize) as *const c_char,
            record_len as usize,
            name,
            (3 * record_len + 1) as usize,
        );

        pos += record_len as c_int;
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

    if !p.name.is_null() {
        g_free(p.name as *mut c_void);
    }
    if !p.hash.is_null() {
        g_hash_table_foreach(p.hash, Some(free_hash_entry), std::ptr::null_mut());
        g_hash_table_destroy(p.hash);
    }
    g_free(props as *mut c_void);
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
    g_malloc0(std::mem::size_of::<MdbProperties>()) as *mut MdbProperties
}

/// static MdbProperties *mdb_read_props(MdbHandle *mdb, GPtrArray *names, gchar *kkd, int len)
unsafe fn mdb_read_props(
    mdb: *mut MdbHandle,
    names: *mut GPtrArray,
    kkd: *mut gchar,
    len: c_int,
) -> *mut MdbProperties {
    let mut i: c_int = 0;

    // #if MDB_DEBUG: mdb_buffer_dump(kkd, 0, len);
    let mut pos: c_int = 0;

    pos += 4;
    let name_len: guint32 = mdb_get_int16(kkd as *mut c_void, pos) as guint32;
    pos += 2;
    let props: *mut MdbProperties = mdb_alloc_props();
    if name_len != 0 {
        (*props).name = g_malloc((3 * name_len + 1) as usize) as *mut gchar;
        mdb_unicode2ascii(
            mdb,
            kkd.add(pos as usize) as *const c_char,
            name_len as usize,
            (*props).name,
            (3 * name_len + 1) as usize,
        );
        mdb_debug!(
            MDB_DEBUG_PROPS,
            "prop block named: {}",
            CStr::from_ptr((*props).name as *const c_char).to_string_lossy()
        );
    }
    pos += name_len as c_int;

    (*props).hash = g_hash_table_new(Some(g_str_hash), Some(g_str_equal_g));

    while pos < len {
        let record_len: guint32 = mdb_get_int16(kkd as *mut c_void, pos) as guint32;
        let mut dtype: c_int = *kkd.add((pos + 3) as usize) as c_int;
        let elem: guint = mdb_get_int16(kkd as *mut c_void, pos + 4) as guint;
        if elem >= (*names).len {
            break;
        }
        let dsize: c_int = mdb_get_int16(kkd as *mut c_void, pos + 6);
        if dsize < 0 || pos + 8 + dsize > len {
            break;
        }
        // Mirror C's `%.*s`: copy up to `dsize` bytes, but stop early at a
        // NUL terminator if one occurs before that count is reached.
        let value = {
            let src = kkd.add((pos + 8) as usize) as *const u8;
            let mut n = 0usize;
            while n < dsize as usize && *src.add(n) != 0 {
                n += 1;
            }
            let slice = std::slice::from_raw_parts(src, n);
            rust_string_to_c(&String::from_utf8_lossy(slice))
        };
        let name = g_ptr_array_index(names, elem as usize) as *mut gchar;
        if mdb_get_option(MDB_DEBUG_PROPS as std::os::raw::c_ulong) != 0 {
            eprint!("{:02} ", i);
            i += 1;
            mdb_debug!(
                MDB_DEBUG_PROPS,
                "elem {} ({}) dsize {} dtype {}",
                elem,
                CStr::from_ptr(name as *const c_char).to_string_lossy(),
                dsize,
                dtype
            );
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            mdb_buffer_dump(&mut lock, value as *const c_void, 0, dsize as usize);
        }
        if dtype == MDB_MEMO {
            dtype = MDB_TEXT;
        } else if dtype == MDB_BINARY
            && dsize == 16
            && cstr_eq(
                CStr::from_ptr(name),
                CStr::from_bytes_with_nul_unchecked(b"GUID\0"),
            )
        {
            dtype = MDB_REPID;
        }
        if dtype == MDB_BOOL {
            g_hash_table_insert(
                (*props).hash,
                g_strdup(name) as *mut c_void,
                g_strdup(if *kkd.add((pos + 8) as usize) != 0 {
                    b"yes\0".as_ptr() as *const c_char
                } else {
                    b"no\0".as_ptr() as *const c_char
                }) as *mut c_void,
            );
        } else if dtype == MDB_BINARY || dtype == MDB_OLE {
            g_hash_table_insert(
                (*props).hash,
                g_strdup(name) as *mut c_void,
                rust_string_to_c(&format!("(binary data of length {})", dsize)) as *mut c_void,
            );
        } else {
            g_hash_table_insert(
                (*props).hash,
                g_strdup(name) as *mut c_void,
                mdb_col_to_string(mdb, kkd as *mut c_void, pos + 8, dtype, dsize) as *mut c_void,
            );
        }
        g_free(value as *mut c_void);
        pos += record_len as c_int;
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
        CStr::from_ptr(key as *const c_char)
            .to_string_lossy()
            .into_owned()
    };
    let v = if value.is_null() {
        String::new()
    } else {
        CStr::from_ptr(value as *const c_char)
            .to_string_lossy()
            .into_owned()
    };
    let _ = writeln!(outfile, "\t{}: {}", k, v);
}

/// void mdb_dump_props(MdbProperties *props, FILE *outfile, int show_name)
pub unsafe fn mdb_dump_props(props: *mut MdbProperties, outfile: &mut dyn Write, show_name: c_int) {
    let p: &MdbProperties = &*props;
    if show_name != 0 {
        let name_s = if !p.name.is_null() {
            CStr::from_ptr(p.name as *const c_char)
                .to_string_lossy()
                .into_owned()
        } else {
            "(none)".to_string()
        };
        let _ = writeln!(outfile, "name: {}", name_s);
    }
    // The hash callback takes a `gpointer` user_data; we pass a pointer to our
    // trait-object reference so the callback can write into the same sink.
    let mut sink: &mut dyn Write = outfile;
    g_hash_table_foreach(
        p.hash,
        Some(print_keyvalue),
        (&mut sink) as *mut &mut dyn Write as *mut c_void,
    );
    if show_name != 0 {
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
) -> *mut GPtrArray {
    let mut names: *mut GPtrArray = std::ptr::null_mut();

    // #if MDB_DEBUG: mdb_buffer_dump(buffer, 0, len);
    mdb_debug!(
        MDB_DEBUG_PROPS,
        "starting prop parsing of type {}",
        CStr::from_ptr(buffer as *const c_char).to_string_lossy()
    );

    if !cstr_eq(
        CStr::from_bytes_with_nul_unchecked(b"KKD\0"),
        CStr::from_ptr(buffer as *const c_char),
    ) && !cstr_eq(
        CStr::from_bytes_with_nul_unchecked(b"MR2\0"),
        CStr::from_ptr(buffer as *const c_char),
    ) {
        eprintln!("Unrecognized format.");
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        mdb_buffer_dump(&mut lock, buffer, 0, len);
        return std::ptr::null_mut();
    }

    let result: *mut GPtrArray = g_ptr_array_new();

    let mut pos: usize = 4;
    while pos < len {
        let record_len: guint32 = mdb_get_int32(buffer, pos as c_int) as guint32;
        let record_type: guint16 = mdb_get_int16(buffer, (pos + 4) as c_int) as guint16;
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
                    (buffer as *mut c_char).add(pos + 6) as *mut gchar,
                    (record_len - 6) as c_int,
                );
            }
            0x00 | 0x01 | 0x02 => {
                if names.is_null() {
                    eprintln!("sequence error!");
                } else {
                    let props = mdb_read_props(
                        mdb,
                        names,
                        (buffer as *mut c_char).add(pos + 6) as *mut gchar,
                        (record_len - 6) as c_int,
                    );
                    g_ptr_array_add(result, props as *mut c_void);
                    //mdb_dump_props(props, stderr, 1);
                }
            }
            _ => {
                eprintln!("Unknown record type {}", record_type as c_int);
            }
        }
        pos += record_len as usize;
    }
    if !names.is_null() {
        free_names(names);
    }
    result
}
