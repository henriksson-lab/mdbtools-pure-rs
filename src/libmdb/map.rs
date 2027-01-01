//! Translation of `src/libmdb/map.c`

use crate::libmdb::fakeglib::*;
use crate::libmdb::file::{mdb_get_int32, mdb_read_alt_pg, mdb_read_pg};
use crate::libmdb::write::mdb_pg_get_freespace;
use crate::mdbtools::*;

/// static i32 mdb_map_find_next0(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, u32 start_pg)
fn mdb_map_find_next0(_mdb: &mut MdbHandle, map: &[u8], map_sz: u32, start_pg: u32) -> i32 {
    if map_sz < 5 {
        return 0;
    }

    let pgnum = mdb_get_int32(map, 1) as u32;
    let usage_bitmap: &[u8] = &map[5..];
    let usage_bitlen = (map_sz - 5) * 8;

    let start = if start_pg >= pgnum {
        start_pg - pgnum + 1
    } else {
        0
    };
    for i in start..usage_bitlen {
        if usage_bitmap[(i / 8) as usize] & (1 << (i % 8)) != 0 {
            return pgnum
                .checked_add(i)
                .and_then(|p| i32::try_from(p).ok())
                .unwrap_or(0);
        }
    }
    /* didn't find anything */
    0
}

/// static i32 mdb_map_find_next1(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, u32 start_pg)
fn mdb_map_find_next1(mdb: &mut MdbHandle, map: &[u8], map_sz: u32, start_pg: u32) -> i32 {
    /*
     * start_pg will tell us where to (re)start the scan
     * for the next data page.  each usage_map entry points to a
     * 0x05 page which bitmaps (mdb->fmt->pg_size - 4) * 8 pages.
     *
     * map_ind gives us the starting usage_map entry
     * offset gives us a page offset into the bitmap
     */
    let pg_size = mdb.fmt.pg_size;
    if !(5..=MDB_PGSIZE as isize).contains(&pg_size) {
        return -1;
    }
    let usage_bitlen: u32 = ((pg_size - 4) * 8) as u32;
    let max_map_pgs: u32 = (map_sz - 1) / 4;
    let mut map_ind: u32 = (start_pg + 1) / usage_bitlen;
    let mut offset: u32 = (start_pg + 1) % usage_bitlen;

    while map_ind < max_map_pgs {
        let map_pg: u32 = mdb_get_int32(map, ((map_ind * 4) + 1) as i32) as u32;
        if map_pg == 0 {
            offset = 0;
            map_ind += 1;
            continue;
        }
        if mdb_read_alt_pg(mdb, map_pg as u64) != pg_size {
            eprintln!("Oops! didn't get a full page at {}", map_pg);
            return -1;
        }

        let usage_bitmap: &[u8] = &mdb.alt_pg_buf[4..];
        for i in offset..usage_bitlen {
            if usage_bitmap[(i / 8) as usize] & (1 << (i % 8)) != 0 {
                return i32::try_from(u64::from(map_ind) * u64::from(usage_bitlen) + u64::from(i))
                    .unwrap_or(0);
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
/// i32 mdb_map_find_next(MdbHandle *mdb, unsigned char *map, unsigned int map_sz, u32 start_pg)
pub fn mdb_map_find_next(mdb: &mut MdbHandle, map: &[u8], map_sz: u32, start_pg: u32) -> i32 {
    if map_sz == 0 || map_sz as usize > map.len() {
        return -1;
    }
    if start_pg >= i32::MAX as u32 || map_sz > u32::MAX / 8 {
        return 0;
    }
    match map[0] {
        0 => mdb_map_find_next0(mdb, map, map_sz, start_pg),
        1 => mdb_map_find_next1(mdb, map, map_sz, start_pg),
        other => {
            eprintln!("Warning: unrecognized usage map type: {}", other);
            -1
        }
    }
}

/// i32 mdb_alloc_page(MdbTableDef *table)
pub fn mdb_alloc_page(_table: &mut MdbTableDef) -> i32 {
    println!("Allocating new page");
    0
}

/// i32 mdb_map_find_next_freepage(MdbTableDef *table, int row_size)
pub fn mdb_map_find_next_freepage(
    mdb: &mut MdbHandle,
    table: &mut MdbTableDef,
    row_size: i32,
) -> i32 {
    let mut pgnum: i32;
    let mut cur_pg: u32 = 0;

    loop {
        pgnum = mdb_map_find_next(
            &mut *mdb,
            &table.free_usage_map,
            table.freemap_sz as u32,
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
        cur_pg = pgnum as u32;

        if mdb_read_pg(mdb, pgnum as u64) == 0 {
            return -1;
        }
        let free_space = mdb_pg_get_freespace(&mut *mdb);

        if free_space >= row_size {
            break;
        }
    }

    //printf("page %d has %d bytes left\n", pgnum, free_space);

    pgnum
}
