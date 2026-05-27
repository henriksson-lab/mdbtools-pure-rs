//! Translation of `src/libmdb/iconv.c`
//!
//! Both the `HAVE_ICONV` and non-iconv code paths are translated. The crate's
//! `MdbHandle` carries `iconv_in`/`iconv_out` descriptors, so the iconv branch
//! is the one wired into `mdb_unicode2ascii`/`mdb_ascii2unicode`/init/close.

use std::os::raw::{c_char, c_int, c_void};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;

// `iconv` family is not always re-exported by the libc crate version in use;
// declare the prototypes directly so the iconv branch can be built.
extern "C" {
    fn iconv(
        cd: iconv_t,
        inbuf: *mut *mut c_char,
        inbytesleft: *mut usize,
        outbuf: *mut *mut c_char,
        outbytesleft: *mut usize,
    ) -> usize;
    fn iconv_open(tocode: *const c_char, fromcode: *const c_char) -> iconv_t;
    fn iconv_close(cd: iconv_t) -> c_int;

    // errno location (glibc).
    fn __errno_location() -> *mut c_int;
}

/// E2BIG from <errno.h> (Linux).
const E2BIG: c_int = 7;

#[inline]
unsafe fn errno() -> c_int {
    *__errno_location()
}

/// `IS_JET3(mdb)` macro: `mdb->f->jet_version==MDB_VER_JET3`
#[inline]
unsafe fn IS_JET3(mdb: *mut MdbHandle) -> bool {
    (*(*mdb).f).jet_version == MDB_VER_JET3 as guint32
}

/// static size_t decompress_unicode(const char *src, size_t slen, char *dst, size_t dlen)
unsafe fn decompress_unicode(mut src: *const c_char, mut slen: usize, dst: *mut c_char, dlen: usize) -> usize {
    let mut compress: c_int = 1;
    let mut tlen: usize = 0;
    while slen > 0 && tlen < dlen {
        if *src == 0 {
            compress = if compress != 0 { 0 } else { 1 };
            src = src.add(1);
            slen -= 1;
        } else if compress != 0 {
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            *dst.add(tlen) = 0;
            tlen += 1;
            slen -= 1;
        } else if slen >= 2 {
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            *dst.add(tlen) = *src;
            tlen += 1;
            src = src.add(1);
            slen -= 2;
        } else {
            // Odd # of bytes
            break;
        }
    }
    tlen
}

/* ---- HAVE_ICONV branch ---- */

/// static size_t decompressed_to_utf8_with_iconv(MdbHandle *mdb, const char *in_ptr, size_t len_in, char *dest, size_t dlen)
unsafe fn decompressed_to_utf8_with_iconv(mdb: *mut MdbHandle, mut in_ptr: *const c_char, mut len_in: usize, dest: *mut c_char, mut dlen: usize) -> usize {
    let mut out_ptr: *mut c_char = dest;
    let mut len_out: usize = dlen - 1;

    while len_out != 0 {
        let mut in_p = in_ptr as *mut c_char;
        iconv(
            (*mdb).iconv_in,
            &mut in_p,
            &mut len_in,
            &mut out_ptr,
            &mut len_out,
        );
        in_ptr = in_p;
        /*
         * Have seen database with odd number of bytes in UCS-2, shouldn't
         * happen but protect against it
         */
        if !IS_JET3(mdb) && len_in <= 1 {
            //fprintf(stderr, "Detected invalid number of UCS-2 bytes\n");
            break;
        }
        if len_in == 0 || len_out == 0 || errno() == E2BIG {
            break;
        }
        /* Don't bail if impossible conversion is encountered */
        in_ptr = in_ptr.add(if IS_JET3(mdb) { 1 } else { 2 });
        len_in -= if IS_JET3(mdb) { 1 } else { 2 };
        *out_ptr = b'?' as c_char;
        out_ptr = out_ptr.add(1);
        len_out -= 1;
    }
    dlen -= len_out + 1;
    *dest.add(dlen) = b'\0' as c_char;
    dlen
}

/* ---- non-iconv branch ---- */

/// static size_t latin1_to_utf8_without_iconv(const char *in_ptr, size_t len_in, char *dest, size_t dlen)
unsafe fn latin1_to_utf8_without_iconv(in_ptr: *const c_char, len_in: usize, dest: *mut c_char, dlen: usize) -> usize {
    let mut out: *mut c_char = dest;
    let mut i: usize = 0;
    while i < len_in
        && out < dest.add(dlen - 1 - ((*(in_ptr.add(i)) as std::os::raw::c_uchar) >> 7) as usize)
    {
        let c: std::os::raw::c_uchar = *(in_ptr.add(i)) as std::os::raw::c_uchar;
        if c & 0x80 != 0 {
            *out = (0xC0 | (c >> 6)) as c_char;
            out = out.add(1);
            *out = (0x80 | (c & 0x3F)) as c_char;
            out = out.add(1);
        } else {
            *out = c as c_char;
            out = out.add(1);
        }
        i += 1;
    }
    *out = b'\0' as c_char;
    out.offset_from(dest) as usize
}

/// static size_t unicode2ascii_locale(mdb_locale_t locale, const char *in_ptr, size_t len_in, char *dest, size_t dlen)
unsafe fn unicode2ascii_locale(locale: mdb_locale_t, in_ptr: *const c_char, len_in: usize, dest: *mut c_char, dlen: usize) -> usize {
    let mut i: usize;
    let count: usize;
    let len_out: usize = dlen - 1;
    let w = libc::malloc((len_in / 2 + 1) * std::mem::size_of::<libc::wchar_t>()) as *mut libc::wchar_t;

    i = 0;
    while i < len_in / 2 {
        *w.add(i) = (*(in_ptr.add(2 * i)) as std::os::raw::c_uchar) as libc::wchar_t
            + (((*(in_ptr.add(2 * i + 1)) as std::os::raw::c_uchar) as libc::wchar_t) << 8);
        i += 1;
    }
    *w.add(len_in / 2) = b'\0' as libc::wchar_t;

    // POSIX path: uselocale()/wcstombs()/uselocale()
    let oldlocale = libc::uselocale(locale as libc::locale_t);
    count = libc::wcstombs(dest, w, len_out);
    libc::uselocale(oldlocale);

    libc::free(w as *mut c_void);
    if count == usize::MAX {
        return 0;
    }

    *dest.add(count) = b'\0' as c_char;
    count
}

/// static size_t decompressed_to_utf8_without_iconv(MdbHandle *mdb, const char *in_ptr, size_t len_in, char *dest, size_t dlen)
unsafe fn decompressed_to_utf8_without_iconv(mdb: *mut MdbHandle, in_ptr: *const c_char, len_in: usize, dest: *mut c_char, dlen: usize) -> usize {
    if IS_JET3(mdb) {
        if (*(*mdb).f).code_page == 1252 {
            return latin1_to_utf8_without_iconv(in_ptr, len_in, dest, dlen);
        }
        let mut count: c_int = 0;
        libc::snprintf(
            dest,
            dlen,
            b"%.*s%n\0".as_ptr() as *const c_char,
            len_in as c_int,
            in_ptr,
            &mut count,
        );
        return count as usize;
    }
    /* C: unicode2ascii_locale(mdb->locale, ...) — this crate's MdbHandle is
     * built for the HAVE_ICONV path and has no `locale` field, so this
     * non-iconv helper (dead code here) passes a null locale handle. */
    unicode2ascii_locale(std::ptr::null_mut(), in_ptr, len_in, dest, dlen)
}

/// int mdb_unicode2ascii(MdbHandle *mdb, const char *src, size_t slen, char *dest, size_t dlen)
///
/// This function is used in reading text data from an MDB table.
/// 'dest' will receive a converted, null-terminated string.
/// dlen is the available size of the destination buffer.
/// Returns the length of the converted string, not including the terminator.
pub unsafe fn mdb_unicode2ascii(mdb: *mut MdbHandle, src: *const c_char, slen: usize, dest: *mut c_char, mut dlen: usize) -> c_int {
    let mut tmp: *mut c_char = std::ptr::null_mut();
    let len_in: usize;
    let in_ptr: *const c_char;

    if src.is_null() || dest.is_null() || dlen == 0 {
        return 0;
    }

    /* Uncompress 'Unicode Compressed' string into tmp */
    if !IS_JET3(mdb)
        && (slen >= 2)
        && ((*src.add(0) as i32 & 0xff) == 0xff)
        && ((*src.add(1) as i32 & 0xff) == 0xfe)
    {
        tmp = libc::malloc(slen * 2) as *mut c_char;
        len_in = decompress_unicode(src.add(2), slen - 2, tmp, slen * 2);
        in_ptr = tmp;
    } else {
        len_in = slen;
        in_ptr = src;
    }

    // HAVE_ICONV branch
    dlen = decompressed_to_utf8_with_iconv(mdb, in_ptr, len_in, dest, dlen);

    if !tmp.is_null() {
        libc::free(tmp as *mut c_void);
    }
    dlen as c_int
}

/// int mdb_ascii2unicode(MdbHandle *mdb, const char *src, size_t slen, char *dest, size_t dlen)
///
/// This function is used in writing text data to an MDB table.
/// If slen is 0, strlen will be used to calculate src's length.
pub unsafe fn mdb_ascii2unicode(mdb: *mut MdbHandle, src: *const c_char, slen: usize, dest: *mut c_char, mut dlen: usize) -> c_int {
    let mut len_in: usize;
    let mut len_out: usize;
    let mut in_ptr: *const c_char;
    let mut out_ptr: *mut c_char;

    if src.is_null() || dest.is_null() || dlen == 0 {
        return 0;
    }

    in_ptr = src;
    out_ptr = dest;
    len_in = if slen != 0 { slen } else { libc::strlen(in_ptr) };
    len_out = dlen;

    // HAVE_ICONV branch
    {
        let mut in_p = in_ptr as *mut c_char;
        iconv(
            (*mdb).iconv_out,
            &mut in_p,
            &mut len_in,
            &mut out_ptr,
            &mut len_out,
        );
        in_ptr = in_p;
        let _ = in_ptr;
        //printf("len_in %d len_out %d\n", len_in, len_out);
        dlen -= len_out;
    }

    /* Unicode Compression */
    if !IS_JET3(mdb) && (dlen > 4) {
        let tmp = libc::malloc(dlen) as *mut std::os::raw::c_uchar;
        let mut tptr: usize = 0;
        let mut dptr: usize = 0;
        let mut comp: c_int = 1;

        *tmp.add(tptr) = 0xff;
        tptr += 1;
        *tmp.add(tptr) = 0xfe;
        tptr += 1;
        while (dptr < dlen) && (tptr < dlen) {
            if ((*dest.add(dptr + 1) == 0) && (comp == 0))
                || ((*dest.add(dptr + 1) != 0) && (comp == 1))
            {
                /* switch encoding mode */
                *tmp.add(tptr) = 0;
                tptr += 1;
                comp = if comp != 0 { 0 } else { 1 };
            } else if *dest.add(dptr) == 0 {
                /* this string cannot be compressed */
                tptr = dlen;
            } else if comp == 1 {
                /* encode compressed character */
                *tmp.add(tptr) = *dest.add(dptr) as std::os::raw::c_uchar;
                tptr += 1;
                dptr += 2;
            } else if tptr + 1 < dlen {
                /* encode uncompressed character */
                *tmp.add(tptr) = *dest.add(dptr) as std::os::raw::c_uchar;
                tptr += 1;
                *tmp.add(tptr) = *dest.add(dptr + 1) as std::os::raw::c_uchar;
                tptr += 1;
                dptr += 2;
            } else {
                /* could not encode uncompressed character
                 * into single byte */
                tptr = dlen;
            }
        }
        if tptr < dlen {
            libc::memcpy(dest as *mut c_void, tmp as *const c_void, tptr);
            dlen = tptr;
        }
        libc::free(tmp as *mut c_void);
    }

    dlen as c_int
}

/// const char* mdb_target_charset(MdbHandle *mdb)
pub unsafe fn mdb_target_charset(_mdb: *mut MdbHandle) -> *const c_char {
    // HAVE_ICONV branch
    let mut iconv_code = libc::getenv(b"MDBICONV\0".as_ptr() as *const c_char) as *const c_char;
    if iconv_code.is_null() {
        iconv_code = b"UTF-8\0".as_ptr() as *const c_char;
    }
    iconv_code
}

/// static const char *mdb_iconv_name_from_code_page(int code_page)
///
/// See: https://docs.microsoft.com/en-us/windows/win32/Intl/code-page-identifiers
unsafe fn mdb_iconv_name_from_code_page(code_page: c_int) -> *const c_char {
    let jet3_iconv_code: *const c_char = match code_page {
        437 => b"IBM437\0".as_ptr() as *const c_char,
        850 => b"IBM850\0".as_ptr() as *const c_char,
        852 => b"IBM852\0".as_ptr() as *const c_char,
        855 => b"IBM855\0".as_ptr() as *const c_char,
        860 => b"IBM860\0".as_ptr() as *const c_char,
        861 => b"IBM861\0".as_ptr() as *const c_char,
        862 => b"IBM862\0".as_ptr() as *const c_char,
        863 => b"IBM863\0".as_ptr() as *const c_char,
        864 => b"IBM864\0".as_ptr() as *const c_char,
        865 => b"IBM865\0".as_ptr() as *const c_char,
        866 => b"IBM866\0".as_ptr() as *const c_char,
        869 => b"IBM869\0".as_ptr() as *const c_char,
        874 => b"WINDOWS-874\0".as_ptr() as *const c_char,
        932 => b"SHIFT-JIS\0".as_ptr() as *const c_char,
        936 => b"WINDOWS-936\0".as_ptr() as *const c_char,
        950 => b"BIG-5\0".as_ptr() as *const c_char,
        951 => b"BIG5-HKSCS\0".as_ptr() as *const c_char,
        1200 => b"UTF-16LE\0".as_ptr() as *const c_char,
        1201 => b"UTF-16BE\0".as_ptr() as *const c_char,
        1250 => b"WINDOWS-1250\0".as_ptr() as *const c_char,
        1251 => b"WINDOWS-1251\0".as_ptr() as *const c_char,
        1252 => b"WINDOWS-1252\0".as_ptr() as *const c_char,
        1253 => b"WINDOWS-1253\0".as_ptr() as *const c_char,
        1254 => b"WINDOWS-1254\0".as_ptr() as *const c_char,
        1255 => b"WINDOWS-1255\0".as_ptr() as *const c_char,
        1256 => b"WINDOWS-1256\0".as_ptr() as *const c_char,
        1257 => b"WINDOWS-1257\0".as_ptr() as *const c_char,
        1258 => b"WINDOWS-1258\0".as_ptr() as *const c_char,
        1361 => b"CP1361\0".as_ptr() as *const c_char,
        12000 => b"UTF-32LE\0".as_ptr() as *const c_char,
        12001 => b"UTF-32BE\0".as_ptr() as *const c_char,
        20866 => b"KOI8-R\0".as_ptr() as *const c_char,
        20932 => b"EUC-JP\0".as_ptr() as *const c_char,
        21866 => b"KOI8-U\0".as_ptr() as *const c_char,
        28591 => b"ISO-8859-1\0".as_ptr() as *const c_char,
        28592 => b"ISO-8859-2\0".as_ptr() as *const c_char,
        28593 => b"ISO-8859-3\0".as_ptr() as *const c_char,
        28594 => b"ISO-8859-4\0".as_ptr() as *const c_char,
        28595 => b"ISO-8859-5\0".as_ptr() as *const c_char,
        28596 => b"ISO-8859-6\0".as_ptr() as *const c_char,
        28597 => b"ISO-8859-7\0".as_ptr() as *const c_char,
        28598 => b"ISO-8859-8\0".as_ptr() as *const c_char,
        28599 => b"ISO-8859-9\0".as_ptr() as *const c_char,
        28503 => b"ISO-8859-13\0".as_ptr() as *const c_char,
        28505 => b"ISO-8859-15\0".as_ptr() as *const c_char,
        51932 => b"EUC-JP\0".as_ptr() as *const c_char,
        51936 => b"EUC-CN\0".as_ptr() as *const c_char,
        51949 => b"EUC-KR\0".as_ptr() as *const c_char,
        65000 => b"UTF-7\0".as_ptr() as *const c_char,
        65001 => b"UTF-8\0".as_ptr() as *const c_char,
        _ => std::ptr::null(),
    };
    jet3_iconv_code
}

/// void mdb_iconv_init(MdbHandle *mdb)
pub unsafe fn mdb_iconv_init(mdb: *mut MdbHandle) {
    let mut iconv_code: *const c_char;

    /* check environment variable */
    iconv_code = libc::getenv(b"MDBICONV\0".as_ptr() as *const c_char) as *const c_char;
    if iconv_code.is_null() {
        iconv_code = b"UTF-8\0".as_ptr() as *const c_char;
    }

    // HAVE_ICONV branch
    if !IS_JET3(mdb) {
        (*mdb).iconv_out = iconv_open(b"UCS-2LE\0".as_ptr() as *const c_char, iconv_code);
        (*mdb).iconv_in = iconv_open(iconv_code, b"UCS-2LE\0".as_ptr() as *const c_char);
    } else {
        /* check environment variable */
        let mut jet3_iconv_code =
            libc::getenv(b"MDB_JET3_CHARSET\0".as_ptr() as *const c_char) as *const c_char;

        if jet3_iconv_code.is_null() {
            /* Use code page embedded in the database */
            /* Note that individual columns can override this value,
             * but per-column code pages are not supported by libmdb */
            jet3_iconv_code = mdb_iconv_name_from_code_page((*(*mdb).f).code_page as c_int);
        }
        if jet3_iconv_code.is_null() {
            jet3_iconv_code = b"CP1252\0".as_ptr() as *const c_char;
        }

        (*mdb).iconv_out = iconv_open(jet3_iconv_code, iconv_code);
        (*mdb).iconv_in = iconv_open(iconv_code, jet3_iconv_code);
    }
}

/// void mdb_iconv_close(MdbHandle *mdb)
pub unsafe fn mdb_iconv_close(mdb: *mut MdbHandle) {
    // HAVE_ICONV branch: iconv_open returns (iconv_t)-1 on failure
    let invalid = (-1isize) as *mut c_void;
    if (*mdb).iconv_out != invalid {
        iconv_close((*mdb).iconv_out);
    }
    if (*mdb).iconv_in != invalid {
        iconv_close((*mdb).iconv_in);
    }
}
