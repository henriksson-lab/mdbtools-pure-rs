//! `include/mdbfakeglib.h` + `src/libmdb/fakeglib.c`
//!
//! A shim for the subset of GLib used by mdbtools. The original is a thin,
//! type-erased (`void*`-based) reimplementation of GLib containers. The Rust
//! translation keeps that type-erased shape (raw pointers) so that every
//! downstream signature matches the C one exactly.
//!
//! NOTE on "templates -> traits": GLib's generic containers (`GPtrArray`,
//! `GHashTable`, `GList`) are the closest thing C has to templates. They are
//! parameterised at runtime through the function-pointer fields
//! (`GHashFunc`, `GEqualFunc`, `GCompareFunc`, ...). Those callback "type
//! parameters" are represented here as Rust function-pointer type aliases;
//! callers that want trait-based dispatch can wrap them.

use std::os::raw::{c_char, c_int, c_void};

/// C library symbols the `libc` crate does not re-export on this target.
pub type wint_t = u32;
extern "C" {
    pub static mut optarg: *mut c_char;
    pub static mut optind: c_int;
    pub static mut optopt: c_int;
    pub static mut opterr: c_int;
    pub fn mbstowcs(dest: *mut libc::wchar_t, src: *const c_char, n: usize) -> usize;
    pub fn towlower(c: wint_t) -> wint_t;
}

/* shared GLib-allocator shims (mdbfakeglib.h #defines these to libc calls).
 * Defined here `pub` so every module gets them via the fakeglib glob import;
 * a module-local definition of the same name simply shadows these. */
#[inline]
pub unsafe fn g_malloc(len: usize) -> *mut c_void { libc::malloc(len) }
#[inline]
pub unsafe fn g_malloc0(len: usize) -> *mut c_void { libc::calloc(1, len) }
#[inline]
pub unsafe fn g_free(mem: *mut c_void) { libc::free(mem) }
#[inline]
pub unsafe fn g_realloc(mem: *mut c_void, len: usize) -> *mut c_void { libc::realloc(mem, len) }
#[inline]
pub unsafe fn g_memdup2(src: *const c_void, len: usize) -> *mut c_void { g_memdup(src, len) }
#[inline]
pub unsafe fn g_ascii_strcasecmp(a: *const c_char, b: *const c_char) -> c_int { libc::strcasecmp(a, b) }

/// The flag value for `G_OPTION_FLAG_REVERSE` (used as `entry->flags & G_OPTION_FLAG_REVERSE`).
const G_OPTION_FLAG_REVERSE: gint = GOptionFlags::G_OPTION_FLAG_REVERSE as gint;

/* ------------------------------------------------------------------ */
/* scalar typedefs (mdbfakeglib.h)                                     */
/* ------------------------------------------------------------------ */
pub type guint16 = u16;
pub type guint32 = u32;
pub type guint64 = u64;
pub type gint32 = i32;
pub type gchar = c_char;
pub type gboolean = c_int;
pub type gint = c_int;
pub type guint = std::os::raw::c_uint;
pub type gpointer = *mut c_void;
pub type gconstpointer = *const c_void;
pub type guint8 = u8;
pub type GQuark = guint32;
pub type gunichar = guint32;
pub type gssize = isize;

pub const TRUE: gboolean = 1;
pub const FALSE: gboolean = 0;

pub const G_STR_DELIMITERS: &str = "_-|> <.";

/* ------------------------------------------------------------------ */
/* callback ("template parameter") function-pointer typedefs           */
/* ------------------------------------------------------------------ */
pub type GHashFunc = Option<unsafe extern "C" fn(gconstpointer) -> guint>;
pub type GCompareFunc = Option<unsafe extern "C" fn(gconstpointer, gconstpointer) -> c_int>;
pub type GEqualFunc = Option<unsafe extern "C" fn(gconstpointer, gconstpointer) -> gboolean>;
pub type GFunc = Option<unsafe extern "C" fn(gpointer, gpointer)>;
pub type GHFunc = Option<unsafe extern "C" fn(gpointer, gpointer, gpointer)>;
pub type GHRFunc = Option<unsafe extern "C" fn(gpointer, gpointer, gpointer) -> gboolean>;

/* ------------------------------------------------------------------ */
/* container structs                                                   */
/* ------------------------------------------------------------------ */
#[repr(C)]
pub struct GString {
    pub str_: *mut gchar,
    pub len: usize,
    pub allocated_len: usize,
}

#[repr(C)]
pub struct GPtrArray {
    pub pdata: *mut gpointer,
    pub len: guint,
}

#[repr(C)]
pub struct GList {
    pub data: gpointer,
    pub next: *mut GList,
    pub prev: *mut GList,
}

#[repr(C)]
pub struct GHashTable {
    pub compare: GEqualFunc,
    pub array: *mut GPtrArray,
}

#[repr(C)]
pub struct GError {
    pub domain: GQuark,
    pub code: gint,
    pub message: *mut gchar,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GOptionArg {
    G_OPTION_ARG_NONE,
    G_OPTION_ARG_STRING,
    G_OPTION_ARG_INT,
    G_OPTION_ARG_CALLBACK,
    G_OPTION_ARG_FILENAME,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GOptionFlags {
    G_OPTION_FLAG_NONE,
    G_OPTION_FLAG_REVERSE,
}

#[repr(C)]
pub struct GOptionEntry {
    pub long_name: *const gchar,
    pub short_name: gchar,
    pub flags: gint,
    pub arg: GOptionArg,
    pub arg_data: gpointer,
    pub description: *const gchar,
    pub arg_description: *const gchar,
}

#[repr(C)]
pub struct GOptionContext {
    pub desc: *const c_char,
    pub entries: *const GOptionEntry,
}

/* ------------------------------------------------------------------ */
/* string functions                                                    */
/* ------------------------------------------------------------------ */
pub unsafe fn g_memdup(src: *const c_void, len: usize) -> *mut c_void {
    let dst = libc::malloc(len);
    libc::memcpy(dst, src, len);
    dst
}
pub unsafe fn g_str_equal(str1: *const c_void, str2: *const c_void) -> c_int {
    (libc::strcmp(str1 as *const c_char, str2 as *const c_char) == 0) as c_int
}
// max_tokens not yet implemented
pub unsafe fn g_strsplit(mut haystack: *const c_char, needle: *const c_char, _max_tokens: c_int) -> *mut *mut c_char {
    let mut found: *mut c_char;
    let mut components: usize = 2; // last component + terminating NULL

    let needle_len = libc::strlen(needle);

    // Remember the start: the counting loop below advances `haystack`, and the
    // second (splitting) loop must restart from the beginning.
    let start = haystack;

    loop {
        found = libc::strstr(haystack, needle);
        if found.is_null() {
            break;
        }
        components += 1;
        haystack = found.add(needle_len);
    }

    let ret = libc::calloc(components, std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;

    haystack = start;

    let mut i: isize = 0;
    loop {
        found = libc::strstr(haystack, needle);
        if found.is_null() {
            break;
        }
        *ret.offset(i) = g_strndup(haystack, found.offset_from(haystack) as usize);
        i += 1;
        haystack = found.add(needle_len);
    }
    *ret.offset(i) = libc::strdup(haystack);

    ret
}
pub unsafe fn g_strfreev(dir: *mut *mut c_char) {
    let mut i: isize = 0;
    while !(*dir.offset(i)).is_null() {
        libc::free(*dir.offset(i) as *mut c_void);
        i += 1;
    }
    libc::free(dir as *mut c_void);
}
/// Variadic in C (`g_strconcat(first, ...)`, NULL-terminated). The variadic
/// tail is not representable on stable Rust; callers should pass the remaining
/// strings via `varargs` (NULL-terminated slice of C string pointers).
pub unsafe fn g_strconcat(first: *const c_char, varargs: &[*const c_char]) -> *mut c_char {
    let mut len = libc::strlen(first);

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        len += libc::strlen(arg);
    }

    let ret = libc::malloc(len + 1) as *mut c_char;

    let mut pos = libc::strcpy(ret, first).add(libc::strlen(first));

    for &arg in varargs.iter().take_while(|a| !a.is_null()) {
        pos = libc::strcpy(pos, arg).add(libc::strlen(arg));
    }

    *ret.add(len) = 0;

    ret
}
pub unsafe fn g_strdup(src: *const c_char) -> *mut c_char {
    let len = libc::strlen(src);
    g_memdup(src as *const c_void, len + 1) as *mut c_char
}
pub unsafe fn g_strndup(src: *const c_char, len: usize) -> *mut c_char {
    if src.is_null() {
        return std::ptr::null_mut();
    }
    let result = libc::malloc(len + 1) as *mut c_char;
    let mut i: usize = 0;
    let mut s = src;
    while *s != 0 && i < len {
        *result.add(i) = *s;
        i += 1;
        s = s.add(1);
    }
    *result.add(i) = 0;
    result
}
/// Variadic in C (`printf`-style). See note on [`g_strconcat`].
///
/// Best-effort translation: in C this used `vasprintf`. Here we render the
/// format with the provided varargs via `snprintf` (computing the needed
/// length first), then allocate and fill the result buffer.
pub unsafe fn g_strdup_printf(format: *const c_char, varargs: &[*const c_void]) -> *mut c_char {
    // Determine required length. snprintf with a NULL/zero buffer returns the
    // number of bytes (excluding NUL) that would have been written.
    let len = snprintf_va(std::ptr::null_mut(), 0, format, varargs);
    if len < 0 {
        return std::ptr::null_mut();
    }
    let size = len as usize + 1;
    let ret = libc::malloc(size) as *mut c_char;
    if ret.is_null() {
        return std::ptr::null_mut();
    }
    snprintf_va(ret, size, format, varargs);
    ret
}
pub unsafe fn g_strdelimit(string: *mut gchar, mut delimiters: *const gchar, new_delimiter: gchar) -> *mut gchar {
    let orig = string;
    // G_STR_DELIMITERS as a NUL-terminated C constant
    const DELIMS: &[u8] = b"_-|> <.\0";
    if delimiters.is_null() {
        delimiters = DELIMS.as_ptr() as *const gchar;
    }
    let n = libc::strlen(delimiters);
    let delims = std::slice::from_raw_parts(delimiters, n);
    let mut p = string;
    while *p != 0 {
        if delims.contains(&*p) {
            *p = new_delimiter;
        }
        p = p.add(1);
    }

    orig
}
/// Variadic in C (`printf`-style). See note on [`g_strconcat`].
pub unsafe fn g_printerr(format: *const gchar, varargs: &[*const c_void]) {
    // Render the formatted string then write it to stderr.
    let s = g_strdup_printf(format, varargs);
    if !s.is_null() {
        libc::fputs(s, stderr_file());
        libc::free(s as *mut c_void);
    }
}

/// Obtain the `stderr` `FILE*`. libc on Linux exposes `stderr` indirectly.
#[inline]
unsafe fn stderr_file() -> *mut libc::FILE {
    extern "C" {
        // glibc/musl wrapper: `fdopen`-free way to get stderr is not portable;
        // use the standard symbol via libc.
        static mut stderr: *mut libc::FILE;
    }
    stderr
}

/// Best-effort `snprintf` wrapper for the variadic shim. We can only forward a
/// small, fixed number of pointer-sized arguments to the real C `snprintf`.
/// This faithfully covers the format strings used by mdbtools (which take at
/// most a couple of `%s`/`%c`/`%d` arguments).
unsafe fn snprintf_va(buf: *mut c_char, size: usize, format: *const c_char, varargs: &[*const c_void]) -> c_int {
    // Pad/truncate to a fixed arity that covers all callers in the crate.
    let a = |n: usize| -> *const c_void { varargs.get(n).copied().unwrap_or(std::ptr::null()) };
    libc::snprintf(
        buf,
        size,
        format,
        a(0),
        a(1),
        a(2),
        a(3),
        a(4),
        a(5),
    )
}

/* ------------------------------------------------------------------ */
/* conversion                                                          */
/* ------------------------------------------------------------------ */
pub unsafe fn g_unichar_to_utf8(u: gunichar, dst: *mut gchar) -> gint {
    let mut d = dst;
    if u >= 0x0800 {
        *d = (0xE0 | ((u & 0xF000) >> 12)) as gchar;
        d = d.add(1);
        *d = (0x80 | ((u & 0x0FC0) >> 6)) as gchar;
        d = d.add(1);
        *d = (0x80 | (u & 0x003F)) as gchar;
        return 3;
    }
    if u >= 0x0080 {
        *d = (0xC0 | ((u & 0x07C0) >> 6)) as gchar;
        d = d.add(1);
        *d = (0x80 | (u & 0x003F)) as gchar;
        return 2;
    }
    *d = (u & 0x7F) as gchar;
    1
}
pub unsafe fn g_locale_to_utf8(
    opsysstring: *const gchar,
    mut len: usize,
    _bytes_read: *mut usize,
    _bytes_written: *mut usize,
    error: *mut *mut GError,
) -> *mut gchar {
    if len == usize::MAX {
        len = libc::strlen(opsysstring);
    }
    let wlen = mbstowcs(std::ptr::null_mut(), opsysstring, 0);
    if wlen == usize::MAX {
        if !error.is_null() {
            *error = libc::malloc(std::mem::size_of::<GError>()) as *mut GError;
            (**error).message = g_strdup_printf(
                b"Invalid multibyte string: %s\n\0".as_ptr() as *const c_char,
                &[opsysstring as *const c_void],
            );
        }
        return std::ptr::null_mut();
    }
    let utf16 = libc::malloc(std::mem::size_of::<libc::wchar_t>() * (wlen + 1)) as *mut libc::wchar_t;
    mbstowcs(utf16, opsysstring, wlen + 1);
    let utf8 = libc::malloc(3 * len + 1) as *mut gchar;
    let mut dst = utf8;
    for i in 0..len {
        // u >= 0x10000 requires surrogate pairs, ignore
        dst = dst.add(g_unichar_to_utf8(*utf16.add(i) as gunichar, dst) as usize);
    }
    *dst = 0;
    libc::free(utf16 as *mut c_void);
    utf8
}
pub unsafe fn g_utf8_casefold(str_: *const gchar, len: gssize) -> *mut gchar {
    g_utf8_strdown(str_, len)
}
pub unsafe fn g_utf8_strdown(str_: *const gchar, mut len: gssize) -> *mut gchar {
    let mut i: gssize = 0;
    if len == -1 {
        len = libc::strlen(str_) as gssize;
    }
    let lower = libc::malloc(len as usize + 1) as *mut gchar;
    while i < len {
        let mut u: libc::wchar_t = 0;
        let c = *str_.offset(i) as u8;
        if (c & 0xF0) == 0xE0 {
            u = ((c & 0x0F) as libc::wchar_t) << 12;
            u += ((*str_.offset(i + 1) as u8 & 0x3F) as libc::wchar_t) << 6;
            u += (*str_.offset(i + 2) as u8 & 0x3F) as libc::wchar_t;
        } else if (c & 0xE0) == 0xC0 {
            u = ((c & 0x1F) as libc::wchar_t) << 6;
            u += (*str_.offset(i + 1) as u8 & 0x3F) as libc::wchar_t;
        } else {
            u = (c & 0x7F) as libc::wchar_t;
        }
        i += g_unichar_to_utf8(towlower(u as wint_t) as gunichar, lower.offset(i)) as gssize;
    }
    *lower.offset(len) = 0;
    lower
}

/* ------------------------------------------------------------------ */
/* GString                                                             */
/* ------------------------------------------------------------------ */
pub unsafe fn g_string_new(init: *const gchar) -> *mut GString {
    let str_ = libc::calloc(1, std::mem::size_of::<GString>()) as *mut GString;
    (*str_).str_ = libc::strdup(if init.is_null() {
        b"\0".as_ptr() as *const c_char
    } else {
        init
    });
    (*str_).len = libc::strlen((*str_).str_);
    (*str_).allocated_len = (*str_).len + 1;
    str_
}
pub unsafe fn g_string_assign(string: *mut GString, rval: *const gchar) -> *mut GString {
    let len = libc::strlen(rval);
    (*string).str_ = libc::realloc((*string).str_ as *mut c_void, len + 1) as *mut gchar;
    libc::strncpy((*string).str_, rval, len + 1);
    (*string).len = len;
    (*string).allocated_len = len + 1;
    string
}
pub unsafe fn g_string_append(string: *mut GString, val: *const gchar) -> *mut GString {
    let len = libc::strlen(val);
    (*string).str_ = libc::realloc((*string).str_ as *mut c_void, (*string).len + len + 1) as *mut gchar;
    libc::strncpy((*string).str_.add((*string).len), val, len + 1);
    (*string).len += len;
    (*string).allocated_len = (*string).len + len + 1;
    string
}
pub unsafe fn g_string_free(string: *mut GString, free_segment: gboolean) -> *mut gchar {
    let data = (*string).str_;
    libc::free(string as *mut c_void);
    if free_segment != 0 {
        libc::free(data as *mut c_void);
        std::ptr::null_mut()
    } else {
        data
    }
}

/* ------------------------------------------------------------------ */
/* GHashTable                                                          */
/* ------------------------------------------------------------------ */
#[repr(C)]
struct MyNode {
    key: *mut c_char,
    value: *mut c_void,
}

pub unsafe fn g_hash_table_lookup(table: *mut GHashTable, key: *const c_void) -> *mut c_void {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        if ((*table).compare.unwrap())(key, (*node).key as *const c_void) != 0 {
            return (*node).value;
        }
    }
    std::ptr::null_mut()
}
pub unsafe fn g_hash_table_lookup_extended(
    table: *mut GHashTable,
    lookup_key: *const c_void,
    orig_key: *mut *mut c_void,
    value: *mut *mut c_void,
) -> gboolean {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        if ((*table).compare.unwrap())(lookup_key, (*node).key as *const c_void) != 0 {
            *orig_key = (*node).key as *mut c_void;
            *value = (*node).value;
            return TRUE;
        }
    }
    FALSE
}
pub unsafe fn g_hash_table_insert(table: *mut GHashTable, key: *mut c_void, value: *mut c_void) {
    let node = libc::calloc(1, std::mem::size_of::<MyNode>()) as *mut MyNode;
    (*node).value = value;
    (*node).key = key as *mut c_char;
    g_ptr_array_add((*table).array, node as *mut c_void);
}
pub unsafe fn g_hash_table_remove(table: *mut GHashTable, key: *const c_void) -> gboolean {
    let mut found = 0;
    let array = (*table).array;
    for i in 0..(*array).len {
        let node = g_ptr_array_index(array, i as usize) as *mut MyNode;
        if found != 0 {
            *(*array).pdata.add((i - 1) as usize) = *(*array).pdata.add(i as usize);
        } else if ((*table).compare.unwrap())(key, (*node).key as *const c_void) != 0 {
            found = 1;
        }
    }
    if found != 0 {
        (*array).len -= 1;
    }
    found
}
pub unsafe fn g_hash_table_new(_hashes: GHashFunc, equals: GEqualFunc) -> *mut GHashTable {
    let table = libc::calloc(1, std::mem::size_of::<GHashTable>()) as *mut GHashTable;
    (*table).array = g_ptr_array_new();
    (*table).compare = equals;
    table
}
pub unsafe fn g_hash_table_foreach(table: *mut GHashTable, function: GHFunc, data: *mut c_void) {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        (function.unwrap())((*node).key as *mut c_void, (*node).value, data);
    }
}
/// Not present in the original fakeglib.c; provided for callers expecting the
/// standard GLib API. Iterates and removes nodes for which `function` returns
/// TRUE, mirroring the in-place compaction used by `g_hash_table_remove`.
pub unsafe fn g_hash_table_foreach_remove(table: *mut GHashTable, function: GHRFunc, data: *mut c_void) {
    let array = (*table).array;
    let mut out: guint = 0;
    for i in 0..(*array).len {
        let node = g_ptr_array_index(array, i as usize) as *mut MyNode;
        if (function.unwrap())((*node).key as *mut c_void, (*node).value, data) != 0 {
            libc::free(node as *mut c_void);
        } else {
            *(*array).pdata.add(out as usize) = node as *mut c_void;
            out += 1;
        }
    }
    (*array).len = out;
}
pub unsafe fn g_hash_table_destroy(table: *mut GHashTable) {
    for i in 0..(*(*table).array).len {
        let node = g_ptr_array_index((*table).array, i as usize) as *mut MyNode;
        libc::free(node as *mut c_void);
    }
    g_ptr_array_free((*table).array, TRUE);
    libc::free(table as *mut c_void);
}

/* ------------------------------------------------------------------ */
/* GPtrArray                                                           */
/* ------------------------------------------------------------------ */
pub unsafe fn g_ptr_array_sort(array: *mut GPtrArray, func: GCompareFunc) {
    let cmp: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int =
        std::mem::transmute(func.unwrap());
    libc::qsort(
        (*array).pdata as *mut c_void,
        (*array).len as usize,
        std::mem::size_of::<*mut c_void>(),
        Some(cmp),
    );
}
pub unsafe fn g_ptr_array_foreach(array: *mut GPtrArray, function: GFunc, user_data: gpointer) {
    for i in 0..(*array).len {
        (function.unwrap())(g_ptr_array_index(array, i as usize), user_data);
    }
}
pub unsafe fn g_ptr_array_new() -> *mut GPtrArray {
    let array = libc::malloc(std::mem::size_of::<GPtrArray>()) as *mut GPtrArray;
    (*array).len = 0;
    (*array).pdata = std::ptr::null_mut();
    array
}
pub unsafe fn g_ptr_array_add(array: *mut GPtrArray, entry: *mut c_void) {
    (*array).pdata = libc::realloc(
        (*array).pdata as *mut c_void,
        ((*array).len as usize + 1) * std::mem::size_of::<*mut c_void>(),
    ) as *mut gpointer;
    *(*array).pdata.add((*array).len as usize) = entry;
    (*array).len += 1;
}
pub unsafe fn g_ptr_array_remove(array: *mut GPtrArray, data: gpointer) -> gboolean {
    let mut found = 0;
    for i in 0..(*array).len {
        if found != 0 {
            *(*array).pdata.add((i - 1) as usize) = *(*array).pdata.add(i as usize);
        } else if *(*array).pdata.add(i as usize) == data {
            found = 1;
        }
    }
    if found != 0 {
        (*array).len -= 1;
    }
    found
}
pub unsafe fn g_ptr_array_free(array: *mut GPtrArray, _something: gboolean) {
    libc::free((*array).pdata as *mut c_void);
    libc::free(array as *mut c_void);
}

/// `g_ptr_array_index(array, i)` macro.
#[inline]
pub unsafe fn g_ptr_array_index(array: *const GPtrArray, i: usize) -> gpointer {
    *(*array).pdata.add(i)
}

/* ------------------------------------------------------------------ */
/* GList                                                               */
/* ------------------------------------------------------------------ */
pub unsafe fn g_list_append(list: *mut GList, data: *mut c_void) -> *mut GList {
    let new_list = libc::calloc(1, std::mem::size_of::<GList>()) as *mut GList;
    (*new_list).data = data;
    (*new_list).next = list;
    if !list.is_null() {
        (*list).prev = new_list;
    }
    new_list
}
pub unsafe fn g_list_last(mut list: *mut GList) -> *mut GList {
    while !list.is_null() && !(*list).next.is_null() {
        list = (*list).next;
    }
    list
}
pub unsafe fn g_list_remove(list: *mut GList, data: *mut c_void) -> *mut GList {
    let mut link = list;
    while !link.is_null() {
        if (*link).data == data {
            let mut return_list = list;
            if !(*link).prev.is_null() {
                (*(*link).prev).next = (*link).next;
            }
            if !(*link).next.is_null() {
                (*(*link).next).prev = (*link).prev;
            }
            if link == list {
                return_list = (*link).next;
            }
            libc::free(link as *mut c_void);
            return return_list;
        }
        link = (*link).next;
    }
    list
}
pub unsafe fn g_list_free(mut list: *mut GList) {
    let mut next;
    while !list.is_null() {
        next = (*list).next;
        libc::free(list as *mut c_void);
        list = next;
    }
}

/* ------------------------------------------------------------------ */
/* GOption                                                             */
/* ------------------------------------------------------------------ */
pub unsafe fn g_option_context_new(description: *const c_char) -> *mut GOptionContext {
    let ctx = libc::calloc(1, std::mem::size_of::<GOptionContext>()) as *mut GOptionContext;
    (*ctx).desc = description;
    ctx
}
pub unsafe fn g_option_context_add_main_entries(
    context: *mut GOptionContext,
    entries: *const GOptionEntry,
    _translation_domain: *const gchar,
) {
    (*context).entries = entries;
}
pub unsafe fn g_option_context_get_help(context: *mut GOptionContext, _main_help: gboolean, _group: *mut c_void) -> *mut gchar {
    let appname = b"mdb-util\0".as_ptr() as *const c_char;

    let help = libc::malloc(4096) as *mut c_char;
    let end = help.add(4096);
    let mut p = help;
    p = p.offset(libc::snprintf(
        p,
        end.offset_from(p) as usize,
        b"Usage:\n  %s [OPTION\xE2\x80\xA6] %s\n\n\0".as_ptr() as *const c_char,
        appname,
        (*context).desc,
    ) as isize);
    p = p.offset(libc::snprintf(
        p,
        end.offset_from(p) as usize,
        b"Help Options:\n  -h, --%-20s%s\n\n\0".as_ptr() as *const c_char,
        b"help\0".as_ptr() as *const c_char,
        b"Show help options\0".as_ptr() as *const c_char,
    ) as isize);
    p = p.offset(libc::snprintf(
        p,
        end.offset_from(p) as usize,
        b"Application Options:\n\0".as_ptr() as *const c_char,
    ) as isize);
    let mut i: isize = 0;
    while !(*(*context).entries.offset(i)).long_name.is_null() {
        let entry = &*(*context).entries.offset(i);
        p = p.offset(libc::snprintf(p, end.offset_from(p) as usize, b"  \0".as_ptr() as *const c_char) as isize);
        if entry.short_name != 0 {
            p = p.offset(libc::snprintf(
                p,
                end.offset_from(p) as usize,
                b"-%c, \0".as_ptr() as *const c_char,
                entry.short_name as c_int,
            ) as isize);
        }
        p = p.offset(libc::snprintf(p, end.offset_from(p) as usize, b"--\0".as_ptr() as *const c_char) as isize);
        if !entry.arg_description.is_null() {
            let long_name = g_strconcat(
                entry.long_name,
                &[
                    b"=\0".as_ptr() as *const c_char,
                    entry.arg_description,
                    std::ptr::null(),
                ],
            );
            p = p.offset(libc::snprintf(
                p,
                end.offset_from(p) as usize,
                b"%-20s\0".as_ptr() as *const c_char,
                long_name,
            ) as isize);
            libc::free(long_name as *mut c_void);
        } else {
            p = p.offset(libc::snprintf(
                p,
                end.offset_from(p) as usize,
                b"%-20s\0".as_ptr() as *const c_char,
                entry.long_name,
            ) as isize);
        }
        if entry.short_name == 0 {
            p = p.offset(libc::snprintf(p, end.offset_from(p) as usize, b"    \0".as_ptr() as *const c_char) as isize);
        }
        p = p.offset(libc::snprintf(
            p,
            end.offset_from(p) as usize,
            b"%s\n\0".as_ptr() as *const c_char,
            entry.description,
        ) as isize);
        i += 1;
    }
    let _ = p.offset(libc::snprintf(p, end.offset_from(p) as usize, b"\n\0".as_ptr() as *const c_char) as isize);
    help
}
pub unsafe fn g_option_context_parse(
    context: *mut GOptionContext,
    argc: *mut gint,
    argv: *mut *mut *mut gchar,
    error: *mut *mut GError,
) -> gboolean {
    let mut count = 0;
    let mut len = 0;
    if *argc == 2
        && (libc::strcmp(*(*argv).add(1), b"-h\0".as_ptr() as *const c_char) == 0
            || libc::strcmp(*(*argv).add(1), b"--help\0".as_ptr() as *const c_char) == 0)
    {
        libc::fprintf(
            stderr_file(),
            b"%s\0".as_ptr() as *const c_char,
            g_option_context_get_help(context, TRUE, std::ptr::null_mut()),
        );
        libc::exit(0);
    }
    {
        let mut i: isize = 0;
        while !(*(*context).entries.offset(i)).long_name.is_null() {
            let arg = (*(*context).entries.offset(i)).arg;
            count += 1;
            len += 1;
            if arg != GOptionArg::G_OPTION_ARG_NONE {
                len += 1;
            }
            i += 1;
        }
    }
    let long_opts =
        libc::calloc((count + 1) as usize, std::mem::size_of::<libc::option>()) as *mut libc::option;
    let short_opts = libc::calloc(1, (len + 1) as usize) as *mut c_char;
    let mut j = 0;
    for i in 0..count {
        let entry = &*(*context).entries.offset(i as isize);
        let arg = entry.arg;
        *short_opts.add(j) = entry.short_name;
        j += 1;
        if arg != GOptionArg::G_OPTION_ARG_NONE {
            *short_opts.add(j) = b':' as c_char;
            j += 1;
        }
        (*long_opts.add(i as usize)).name = entry.long_name;
        (*long_opts.add(i as usize)).has_arg = if entry.arg == GOptionArg::G_OPTION_ARG_NONE {
            0 // no_argument
        } else {
            1 // required_argument
        };
    }
    let mut longindex: c_int = 0;
    opterr = 0;
    loop {
        let c = libc::getopt_long(*argc, *argv, short_opts, long_opts, &mut longindex);
        if c == -1 {
            break;
        }
        if c == '?' as c_int {
            *error = libc::malloc(std::mem::size_of::<GError>()) as *mut GError;
            if optopt != 0 {
                (**error).message = g_strdup_printf(
                    b"Unrecognized option: -%c\0".as_ptr() as *const c_char,
                    &[optopt as *const c_void],
                );
            } else {
                (**error).message = g_strdup_printf(
                    b"Unrecognized option: %s\0".as_ptr() as *const c_char,
                    &[*(*argv).offset((optind - 1) as isize) as *const c_void],
                );
            }
            libc::free(short_opts as *mut c_void);
            libc::free(long_opts as *mut c_void);
            return FALSE;
        }
        let mut entry: *const GOptionEntry = std::ptr::null();
        if c == 0 {
            entry = (*context).entries.offset(longindex as isize);
        } else {
            for i in 0..count {
                if (*(*context).entries.offset(i as isize)).short_name as c_int == c {
                    entry = (*context).entries.offset(i as isize);
                    break;
                }
            }
        }
        match (*entry).arg {
            GOptionArg::G_OPTION_ARG_NONE => {
                *((*entry).arg_data as *mut c_int) = ((*entry).flags & G_OPTION_FLAG_REVERSE == 0) as c_int;
            }
            GOptionArg::G_OPTION_ARG_INT => {
                let mut endptr: *mut c_char = std::ptr::null_mut();
                *((*entry).arg_data as *mut c_int) = libc::strtol(optarg, &mut endptr, 10) as c_int;
                if *endptr != 0 {
                    *error = libc::malloc(std::mem::size_of::<GError>()) as *mut GError;
                    (**error).message = libc::malloc(100) as *mut c_char;
                    libc::snprintf(
                        (**error).message,
                        100,
                        b"Argument to --%s must be an integer\0".as_ptr() as *const c_char,
                        (*entry).long_name,
                    );
                    libc::free(short_opts as *mut c_void);
                    libc::free(long_opts as *mut c_void);
                    return FALSE;
                }
            }
            GOptionArg::G_OPTION_ARG_FILENAME => {
                *((*entry).arg_data as *mut *mut c_char) = libc::strdup(optarg);
            }
            GOptionArg::G_OPTION_ARG_STRING => {
                let result = g_locale_to_utf8(optarg, usize::MAX, std::ptr::null_mut(), std::ptr::null_mut(), error);
                if result.is_null() {
                    libc::free(short_opts as *mut c_void);
                    libc::free(long_opts as *mut c_void);
                    return FALSE;
                }
                *((*entry).arg_data as *mut *mut c_char) = result;
            }
            GOptionArg::G_OPTION_ARG_CALLBACK => {}
        }
    }
    *argc -= optind - 1;
    *argv = (*argv).offset((optind - 1) as isize);
    libc::free(short_opts as *mut c_void);
    libc::free(long_opts as *mut c_void);

    TRUE
}
pub unsafe fn g_option_context_free(context: *mut GOptionContext) {
    libc::free(context as *mut c_void);
}
