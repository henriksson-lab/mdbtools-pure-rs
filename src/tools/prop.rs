//! `prop` subcommand (original `mdb-prop`).
//!
//! Displays the properties of an object in an Access database.
//!
//! Ported from `mdbtools/src/util/mdb-prop.c` (orphaned reference:
//! `src/util/mdb-prop.rs`).
//! Positionals: `<database> <object name> [<prop col>]` (propcol default "LvProp").

use std::os::raw::c_char;

use crate::libmdb::data::*;
use crate::libmdb::props::*;
use crate::mdbtools::*;
use crate::safe::Db;
use crate::tools::util::RawBuffer;

/// `#define MDB_FULL_VERSION "@PACKAGE@ v@VERSION@"` -> "mdbtools v1.0.1"
const MDB_FULL_VERSION: &str = "mdbtools v1.0.1";

#[derive(clap::Args, Debug)]
// clap's `propagate_version` would inject a `--version` here that prints the
// crate version; the original tool's `--version` prints MDB_FULL_VERSION with
// custom argc logic, so we disable clap's flag and define our own below.
#[command(disable_version_flag = true)]
pub struct Args {
    /// Show mdbtools version and exit
    #[arg(long = "version")]
    version: bool,

    /// `<file> <object name> [<prop col>]`
    #[arg(value_name = "args", num_args = 0..)]
    args: Vec<String>,
}

/// The original GOption help text, written to stderr on usage errors.
const HELP_TEXT: &str = "Usage:\n  mdbtools prop [OPTION\u{2026}] <file> <object name> [<prop col>] - display properties of an object in an Access database\n\nHelp Options:\n  -h, --help        Show help options\n\nApplication Options:\n  --version         Show mdbtools version and exit\n\n";

pub fn run(args: Args) -> i32 {
    {
        let print_mdbver = args.version;
        // The original counts argc (program name + remaining args). With clap,
        // the program name is dropped, so argc == positional count + 1.
        let argc: i32 = args.args.len() as i32 + 1;

        if print_mdbver {
            if argc > 1 {
                eprint!("{}", HELP_TEXT);
            }
            outputln!("{}", MDB_FULL_VERSION);
            return (argc > 1) as i32;
        }
        if argc != 3 && argc != 4 {
            eprint!("Wrong number of arguments.\n\n");
            eprint!("{}", HELP_TEXT);
            return 1;
        }

        let object_name: &[u8] = args.args[1].as_bytes();
        let prop_col_name = args.args.get(2).map_or("LvProp", String::as_str);
        let mut db = match Db::open(&args.args[0]) {
            Ok(db) => db,
            Err(e) => return super::util::report_error(e),
        };

        let Some(mut table_owner) = db.read_table("MSysObjects") else {
            return 1;
        };
        let (mdb, table) = table_owner.handle_and_def();
        mdb_rewind_table(table);

        let bind_size = mdb.bind_size;
        let mut name = RawBuffer::new(bind_size);
        let mut prop = RawBuffer::new(bind_size);
        name.bind_by_cstr(table, c"Name", None);
        let col_num: i32 = prop.bind_by_bytes(table, prop_col_name.as_bytes(), None);
        if col_num < 1 {
            // "Column %s not found in MSysObjects!\n"
            let s = prop_col_name;
            outputln!("Column {} not found in MSysObjects!", s);
            return 1;
        }
        let Some(prop_col_idx) = table
            .columns
            .iter()
            .position(|col| col.name().to_bytes() == prop_col_name.as_bytes())
        else {
            let s = prop_col_name;
            outputln!("Column {} not found in MSysObjects!", s);
            return 1;
        };

        let mut found = 0;
        while mdb_fetch_row(mdb, table) != 0 {
            if name.cstr_slice(table) == object_name {
                found = 1;
                break;
            }
        }

        if found != 0 {
            let kkd = mdb_ole_read_full(mdb, &mut table.columns[prop_col_idx]);
            let size = kkd.len();
            if mdb.read_error.is_some() {
                return 1;
            }
            if size != 0 {
                if let Err(err) = dump_kkd(mdb, &kkd, size) {
                    eprintln!("Cannot write properties: {err}");
                    return 1;
                }
            } else {
                outputln!("No properties.");
            }
        }

        if found == 0 {
            let s = String::from_utf8_lossy(object_name);
            outputln!("Object {} not found in database file!", s);
        }

        (found == 0) as i32
    }
}

/// void dump_kkd(MdbHandle *mdb, void *kkd, size_t len)
fn dump_kkd(mdb: &mut MdbHandle, kkd: &[u8], len: usize) -> std::io::Result<()> {
    let aprops = mdb_kkd_to_props(mdb, &kkd[..len.min(kkd.len())]);
    if aprops.is_empty() {
        return Ok(());
    }
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    for props in &aprops {
        mdb_dump_props(props, &mut lock, true)?;
    }
    std::io::Write::flush(&mut lock)
}
