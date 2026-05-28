//! Translation of `src/libmdb/map.c`

use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_int32, mdb_read_alt_pg, mdb_read_pg};
use crate::libmdb::write::mdb_pg_get_freespace;
use crate::mdbtools::*;
use std::os::raw::{c_int, c_uchar, c_uint};

/// static gint32 mdb_map_find_next0(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, guint32 start_pg)
unsafe fn mdb_map_find_next0(
    _mdb: *mut MdbHandle,
    map: *mut c_uchar,
    map_sz: c_uint,
    start_pg: guint32,
) -> gint32 {
    if map_sz < 5 {
        return 0;
    }

    let pgnum = mdb_get_int32(map as *mut _, 1) as guint32;
    let usage_bitmap: *mut c_uchar = map.add(5);
    let usage_bitlen = (map_sz - 5) * 8;

    let start = if start_pg >= pgnum {
        start_pg - pgnum + 1
    } else {
        0
    };
    for i in start..usage_bitlen {
        if *usage_bitmap.add((i / 8) as usize) & (1 << (i % 8)) != 0 {
            return (pgnum + i) as gint32;
        }
    }
    /* didn't find anything */
    0
}

/// static gint32 mdb_map_find_next1(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, guint32 start_pg)
unsafe fn mdb_map_find_next1(
    mdb: *mut MdbHandle,
    map: *mut c_uchar,
    map_sz: c_uint,
    start_pg: guint32,
) -> gint32 {
    /*
     * start_pg will tell us where to (re)start the scan
     * for the next data page.  each usage_map entry points to a
     * 0x05 page which bitmaps (mdb->fmt->pg_size - 4) * 8 pages.
     *
     * map_ind gives us the starting usage_map entry
     * offset gives us a page offset into the bitmap
     */
    let pg_size = (*(*mdb).fmt).pg_size;
    let usage_bitlen: guint32 = ((pg_size - 4) * 8) as guint32;
    let max_map_pgs: guint32 = (map_sz - 1) / 4;
    let mut map_ind: guint32 = (start_pg + 1) / usage_bitlen;
    let mut offset: guint32 = (start_pg + 1) % usage_bitlen;

    while map_ind < max_map_pgs {
        let map_pg: guint32 = mdb_get_int32(map as *mut _, ((map_ind * 4) + 1) as c_int) as guint32;
        if map_pg == 0 {
            map_ind += 1;
            continue;
        }
        if mdb_read_alt_pg(mdb, map_pg as std::os::raw::c_ulong) != pg_size {
            eprintln!("Oops! didn't get a full page at {}", map_pg);
            return -1;
        }

        let usage_bitmap: *mut c_uchar = (*mdb).alt_pg_buf.as_mut_ptr().add(4);
        for i in offset..usage_bitlen {
            if *usage_bitmap.add((i / 8) as usize) & (1 << (i % 8)) != 0 {
                return (map_ind * usage_bitlen + i) as gint32;
            }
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
pub unsafe fn mdb_map_find_next(
    mdb: *mut MdbHandle,
    map: *mut c_uchar,
    map_sz: c_uint,
    start_pg: guint32,
) -> gint32 {
    match *map.add(0) {
        0 => mdb_map_find_next0(mdb, map, map_sz, start_pg),
        1 => mdb_map_find_next1(mdb, map, map_sz, start_pg),
        other => {
            eprintln!("Warning: unrecognized usage map type: {}", other);
            -1
        }
    }
}

/// gint32 mdb_alloc_page(MdbTableDef *table)
pub unsafe fn mdb_alloc_page(_table: *mut MdbTableDef) -> gint32 {
    println!("Allocating new page");
    0
}

/// gint32 mdb_map_find_next_freepage(MdbTableDef *table, int row_size)
pub unsafe fn mdb_map_find_next_freepage(table: *mut MdbTableDef, row_size: c_int) -> gint32 {
    let table_ref = &*table;
    let entry: *mut MdbCatalogEntry = table_ref.entry;
    let mdb: *mut MdbHandle = (*entry).mdb;
    let mut pgnum: gint32;
    let mut cur_pg: guint32 = 0;

    loop {
        pgnum = mdb_map_find_next(
            mdb,
            table_ref.free_usage_map,
            table_ref.freemap_sz as c_uint,
            cur_pg,
        );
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
        let free_space = mdb_pg_get_freespace(mdb);

        if free_space >= row_size {
            break;
        }
    }

    //printf("page %d has %d bytes left\n", pgnum, free_space);

    pgnum
}
