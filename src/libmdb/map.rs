//! Translation of `src/libmdb/map.c`

use std::os::raw::{c_int, c_uchar, c_uint};
use crate::mdbtools::*;
use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_int32, mdb_read_alt_pg, mdb_read_pg};
use crate::libmdb::write::mdb_pg_get_freespace;

/// static gint32 mdb_map_find_next0(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, guint32 start_pg)
unsafe fn mdb_map_find_next0(_mdb: *mut MdbHandle, map: *mut c_uchar, map_sz: c_uint, start_pg: guint32) -> gint32 {
    let pgnum: guint32;
    let mut i: guint32;
    let usage_bitlen: guint32;
    let usage_bitmap: *mut c_uchar;

    if map_sz < 5 {
        return 0;
    }

    pgnum = mdb_get_int32(map as *mut _, 1) as guint32;
    usage_bitmap = map.add(5);
    usage_bitlen = (map_sz - 5) * 8;

    i = if start_pg >= pgnum { start_pg - pgnum + 1 } else { 0 };
    while i < usage_bitlen {
        if *usage_bitmap.add((i / 8) as usize) & (1 << (i % 8)) != 0 {
            return (pgnum + i) as gint32;
        }
        i += 1;
    }
    /* didn't find anything */
    0
}

/// static gint32 mdb_map_find_next1(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, guint32 start_pg)
unsafe fn mdb_map_find_next1(mdb: *mut MdbHandle, map: *mut c_uchar, map_sz: c_uint, start_pg: guint32) -> gint32 {
    let mut map_ind: guint32;
    let max_map_pgs: guint32;
    let mut offset: guint32;
    let usage_bitlen: guint32;

    /*
    * start_pg will tell us where to (re)start the scan
    * for the next data page.  each usage_map entry points to a
    * 0x05 page which bitmaps (mdb->fmt->pg_size - 4) * 8 pages.
    *
    * map_ind gives us the starting usage_map entry
    * offset gives us a page offset into the bitmap
    */
    usage_bitlen = (((*(*mdb).fmt).pg_size - 4) * 8) as guint32;
    max_map_pgs = (map_sz - 1) / 4;
    map_ind = (start_pg + 1) / usage_bitlen;
    offset = (start_pg + 1) % usage_bitlen;

    while map_ind < max_map_pgs {
        let usage_bitmap: *mut c_uchar;
        let mut i: guint32;
        let map_pg: guint32;

        map_pg = mdb_get_int32(map as *mut _, ((map_ind * 4) + 1) as c_int) as guint32;
        if map_pg == 0 {
            map_ind += 1;
            continue;
        }
        if mdb_read_alt_pg(mdb, map_pg as std::os::raw::c_ulong) != (*(*mdb).fmt).pg_size {
            eprintln!("Oops! didn't get a full page at {}", map_pg);
            return -1;
        }

        usage_bitmap = (*mdb).alt_pg_buf.as_mut_ptr().add(4);
        i = offset;
        while i < usage_bitlen {
            if *usage_bitmap.add((i / 8) as usize) & (1 << (i % 8)) != 0 {
                return (map_ind * usage_bitlen + i) as gint32;
            }
            i += 1;
        }
        offset = 0;

        map_ind += 1;
    }
    /* didn't find anything */
    0
}

/* returns 0 on EOF */
/* returns -1 on error (unsupported map type) */
/// gint32 mdb_map_find_next(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, guint32 start_pg)
pub unsafe fn mdb_map_find_next(mdb: *mut MdbHandle, map: *mut c_uchar, map_sz: c_uint, start_pg: guint32) -> gint32 {
    if *map.add(0) == 0 {
        return mdb_map_find_next0(mdb, map, map_sz, start_pg);
    } else if *map.add(0) == 1 {
        return mdb_map_find_next1(mdb, map, map_sz, start_pg);
    }

    eprintln!("Warning: unrecognized usage map type: {}", *map.add(0));
    -1
}

/// gint32 mdb_alloc_page(MdbTableDef *table)
pub unsafe fn mdb_alloc_page(_table: *mut MdbTableDef) -> gint32 {
    println!("Allocating new page");
    0
}

/// gint32 mdb_map_find_next_freepage(MdbTableDef *table, int row_size)
pub unsafe fn mdb_map_find_next_freepage(table: *mut MdbTableDef, row_size: c_int) -> gint32 {
    let entry: *mut MdbCatalogEntry = (*table).entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let mut pgnum: gint32;
    let mut cur_pg: guint32 = 0;
    let mut free_space: c_int;

    loop {
        pgnum = mdb_map_find_next(mdb,
                (*table).free_usage_map,
                (*table).freemap_sz as c_uint, cur_pg);
        //printf("looking at page %d\n", pgnum);
        if pgnum == 0 {
            /* allocate new page */
            return mdb_alloc_page(table);
        } else if pgnum == -1 {
            eprintln!("Error: mdb_map_find_next_freepage error while reading maps.");
            return -1;
        }
        cur_pg = pgnum as guint32;

        mdb_read_pg(mdb, pgnum as std::os::raw::c_ulong);
        free_space = mdb_pg_get_freespace(mdb);

        if free_space >= row_size {
            break;
        }
    }

    //printf("page %d has %d bytes left\n", pgnum, free_space);

    pgnum
}
