# mdbtools-pure-rs

A pure-Rust translation of [mdbtools](https://github.com/mdbtools/mdbtools), for
reading Microsoft Access `.mdb` and `.accdb` database files.

* 2027-01-01 — 0.2.0 tracks [upstream a01d32d](https://github.com/mdbtools/mdbtools/commit/a01d32d5347e8b246563109a65de376bfac9f117).
  Added fallible row and OLE reads, expanded SQL and ODBC support, and improved
  export performance and error reporting.
* 2026-06-01: Feature complete, ready for testing. Be vigilant to early bugs. A full C ODBC-implementation is not yet exposed; contact if this is of interest
* 2026-05-28: Near completion

The crate currently contains two layers:

- `mdbtools::safe`: the preferred Rust API with owned database handles,
  borrowed catalog/table views, row iterators, and automatic cleanup.
- `mdbtools::libmdb`, `mdbtools::sql`, `mdbtools::odbc`, and related modules:
  the lower-level C-shaped compatibility layer translated from upstream
  mdbtools.

The command-line interface is a single `mdbtools` binary with subcommands for
the original tools.

## This is an LLM-mediated faithful translation, not the original code

* You can [see how we approach translations here](https://github.com/henriksson-lab/rustification)
* In short, we mostly agree with [this manifesto](https://rewrites.bio/)
* **Check the original GitHub pages for information about the package**. This README is kept sparse on purpose. It is not meant to be the primary source of information.
* Translations are not endorsed by the original authors unless otherwise noted. **Do not send bug
  reports to the original developers**. Use the Rust translation GitHub issues page instead.
* If this is scientific code and you use it for your research:
  * Please cite the original authors
  * Behavior is not guaranteed to be the same as the original version. Be sure to specify the git commit hash of the Rust translation
  * If you like our translations, feel free to also cite [our preprint](https://doi.org/10.48550/arXiv.2608.13029)

## Build

```sh
cargo build                 # the library (default)
cargo build --features cli  # also build the `mdbtools` CLI binary
```

The integration tests and example use two external fixtures. From a fresh
checkout on Linux or macOS, fetch them once and run the suites with

```sh
git clone https://github.com/mdbtools/mdbtestdata.git mdbtestdata
git -C mdbtestdata checkout --detach 5ebf2d685ec628df72f4774b78abee96a866b837
ln -s "$PWD/mdbtestdata/data" tests/data
cargo test
cargo test --all-features
```

## Benchmarks

On 2027-01-01, the release CLI matched C byte for byte for all ten table
exports. Each timed run launched one process per user table and discarded
stdout. The [benchmark script](tests/bench_export.py) alternates C and Rust
for 30 runs each. It reports median wall time and median peak RSS using
a monotonic clock and GNU `time -v`. The ratios are Rust divided by C.

| Fixture | Tables | Exact exports | C median | Rust median | Time ratio | C RSS | Rust RSS | RSS ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `nwind.mdb` | 9 | 9/9 | 159.55 ms | 175.42 ms | 1.10 | 6720 KiB | 6720 KiB | 1.00 |
| `ASampleDatabase.accdb` | 1 | 1/1 | 18.17 ms | 19.99 ms | 1.10 | 5440 KiB | 5760 KiB | 1.06 |

Both Rust runs took about 10% longer. The previous Rust medians were 310 ms
and 30 ms. The current comparison uses upstream `v1.0.1-92-ga01d32d`.

To reproduce on Linux with the fixtures above and the upstream build dependencies installed, run

```sh
git clone https://github.com/mdbtools/mdbtools.git upstream-c
git -C upstream-c checkout --detach a01d32d5347e8b246563109a65de376bfac9f117
(cd upstream-c && autoreconf -fi && ./configure --disable-man --disable-odbc && make)
cargo build --release --features cli
python3 tests/bench_export.py upstream-c "${CARGO_TARGET_DIR:-target}/release/mdbtools"
```

## CLI

The `mdbtools` binary is gated behind the `cli` feature (default off). Install
or run it with `--features cli`. It exposes the original tools as subcommands:

```sh
cargo install --path . --features cli

cargo run --features cli -- tables tests/data/nwind.mdb
cargo run --features cli -- count tests/data/nwind.mdb Customers
cargo run --features cli -- export tests/data/nwind.mdb Customers
cargo run --features cli -- schema tests/data/nwind.mdb postgres
cargo run --features cli -- sql tests/data/nwind.mdb
```

Debug and compatibility tools are also available:

```sh
cargo run --features cli -- prcat tests/data/nwind.mdb
cargo run --features cli -- prtable tests/data/nwind.mdb Customers
cargo run --features cli -- prdata tests/data/nwind.mdb Customers
cargo run --features cli -- prdump tests/data/nwind.mdb 0 0 64
```

Use `cargo run --features cli -- help` or `... <subcommand> --help` for the full
command list and options.

## Library Usage

Add the dependency (the package is `mdbtools-pure-rs`; the library is imported
as `mdbtools`):

```toml
[dependencies]
mdbtools = { package = "mdbtools-pure-rs", git = "https://github.com/henriksson-lab/mdbtools-pure-rs.git" }
```

Prefer the `mdbtools::safe` module for new Rust code. It gives you owned
database handles (closed automatically on drop), borrowed catalog/table views,
and row iterators:

```rust
use mdbtools::safe::Db;

fn main() -> std::io::Result<()> {
    let mut db = Db::open("tests/data/nwind.mdb")?;

    // List the user (non-system) tables.
    for table in db.user_tables()? {
        println!("{}", table.name);
    }

    let mut table = db.try_read_table("Customers")?;
    let mut rows = table.rows();
    while let Some(row) = rows.try_next_row()? {
        println!("{:?}", row.to_strings());
    }
    Ok(())
}
```

Use `try_next_row()?` for table and SQL scans. It returns `Ok(None)` at
end of input and an error for a failed read. The compatibility iterators and
`next_row()` stop on either condition. For an owned snapshot, use
`Db::try_table_data` or `Table::try_read_all` to avoid accepting partial results.
Use `Sql::try_query` for SQL diagnostics.

`get_bytes` exposes formatted binding bytes up to the first NUL. Text has
already been decoded, and memo text is limited by the 16 KiB binding buffer.
Use `row.try_ole(index)?` on a mutable table row to read a complete binary object.

See [the runnable example](examples/library_usage.rs) or run
`cargo run --example library_usage`.

### Migrating from 0.1

- Use `Db::from_box(handle)?` to reject a handle without an open file.
- The low-level `mdb_column_ref`, `mdb_catalog_entry_ref` and `mdb_index_ref`
  accessors return `Option`. Raw accessors return null for missing elements.
- `mdb_col_bind` returns a success flag. Catalog, table, index and property
  dump functions return `io::Result`. ODBC operations that dereference caller
  pointers require `unsafe`. Statement storage now uses owned buffers.

Inserts support unindexed tables and a single ascending integer primary key
in one uncompressed leaf with free space. Unsupported layouts and updates
to indexed columns fail. Multi-page writes have best-effort rollback and
can leave partial changes after a crash. See [deviations](DEVIATIONS.md)
and [upstream findings](UPSTREAM_BUGS.md).

## ODBC

> **Note:** `mdbtools::odbc` is **not yet a real, loadable ODBC driver.**

The `mdbtools::odbc` module is a faithful translation of mdbtools' ODBC driver
(the `SQLConnect`/`SQLExecDirect`/`SQLFetch`/`SQLGetData`/… entry points, layered
over this crate's SQL engine). However, those functions are exposed as ordinary
**Rust** functions (Rust ABI), not as C-ABI exports from a shared library, and
the crate builds as an `rlib`, not a `cdylib`. So:

- You can call the ODBC API **from Rust** (this is how the `tests/odbc*.rs`
  suites exercise it), and it stays pure Rust with no link against
  `odbc32`/unixODBC.
- A **Driver Manager** (unixODBC, iODBC, the Windows ODBC Driver Manager)
  **cannot load it** as a `.so`/`.dll` driver — that requires `#[no_mangle]
  extern "system"` exports and a `cdylib` build, which are not yet provided.

The module supports input parameters. Output-only parameters and
data-at-execution remain unsupported.

## Repository Layout

- `src/safe.rs`: safe Rust wrapper API.
- `src/libmdb/`: translated core MDB parser and data access routines.
- `src/sql/`: translated SQL engine.
- `src/odbc/`: translated ODBC layer, callable from Rust (not yet a loadable driver — see [ODBC](#odbc)).
- `src/tools/`: CLI subcommand implementations.
- `examples/`: runnable library-usage examples (`cargo run --example library_usage`).
- `tests/`: integration and compatibility tests.
- `tests/data/`: MDB/ACCDB fixtures used by integration tests.

## License

As in the original MDB Tools: the library is licensed under LGPL-2.0-or-later ([COPYING.LIB](COPYING.LIB)), and the command line programs under GPL-2.0-or-later ([LICENSE](LICENSE)).
