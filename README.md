# mdbtools-pure-rs

A pure-Rust translation of [mdbtools](https://github.com/mdbtools/mdbtools), for
reading Microsoft Access `.mdb` and `.accdb` database files.

This translation is based on upstream mdbtools at commit
[`cc4aa5d953900073d3ba99cf6a3739721e37831f`](https://github.com/mdbtools/mdbtools/commit/cc4aa5d953900073d3ba99cf6a3739721e37831f)
("Fix issue #458").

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

## This is an LLM-mediated faithful (hopefully) translation, not the original code! 

Most users should probably first see if the existing original code works for them, unless they have reason otherwise. The original source
may have newer features and it has had more love in terms of fixing bugs. In fact, we aim to replicate bugs if they are present, for the
sake of reproducibility! (but then we might have added a few more in the process)

There are however cases when you might prefer this Rust version. We generally agree with [this manifesto](https://rewrites.bio/) but more specifically:
* We have had many issues with ensuring that our software works using existing containers (Docker, PodMan, Singularity). One size does not fit all and it eats our resources trying to keep up with every way of delivering software
* Common package managers do not work well. It was great when we had a few Linux distributions with stable procedures, but now there are just too many ecosystems (Homebrew, Conda). Conda has an NP-complete resolver which does not scale. Homebrew is only so-stable. And our dependencies in Python still break. These can no longer be considered professional serious options. Meanwhile, Cargo enables multiple versions of packages to be available, even within the same program(!)
* The future is the web. We deploy software in the web browser, and until now that has meant Javascript. This is a language where even the == operator is broken. Typescript is one step up, but a game changer is the ability to compile Rust code into webassembly, enabling performance and sharing of code with the backend. Translating code to Rust enables new ways of deployment and running code in the browser has especial benefits for science - researchers do not have deep pockets to run servers, so pushing compute to the user enables deployment that otherwise would be impossible
* Old CLI-based utilities are bad for the environment(!). A large amount of compute resources are spent creating and communicating via small files, which we can bypass by using code as libraries. Even better, we can avoid frequent reloading of databases by hoisting this stage, with up to 100x speedups in some cases. Less compute means faster compute and less electricity wasted
* LLM-mediated translations may actually be safer to use than the original code. This article shows that [running the same code on different operating systems can give somewhat different answers](https://doi.org/10.1038/nbt.3820). This is a gap that Rust+Cargo can reduce. Typesafe interfaces also reduce coding mistakes and error handling, as opposed to typical command-line scripting

But:

* **This approach should still be considered experimental**. The LLM technology is immature and has sharp corners. But there are opportunities to reap, and the genie is not going back into the bottle. This translation is as much aimed to learn how to improve the technology and get feedback on the results.
* Translations are not endorsed by the original authors unless otherwise noted. **Do not send bug reports to the original developers**. Use our Github issues page instead.
* **Do not trust the benchmarks on this page**. They are used to help evaluate the translation. If you want improved performance, you generally have to use this code as a library, and use the additional tricks it offers. We generally accept performance losses in order to reduce our dependency issues
* **Check the original Github pages for information about the package**. This README is kept sparse on purpose. It is not meant to be the primary source of information
* **If you are the author of the original code and wish to move to Rust, you can obtain ownership of this repository and crate**. Until then, our commitment is to offer an as-faithful-as-possible translation of a snapshot of your code. If we find serious bugs, we will report them to you. Otherwise we will just replicate them, to ensure comparability across studies that claim to use package XYZ v.666. Think of this like a fancy Ubuntu .deb-package of your software - that is how we treat it

This blurb might be out of date. Go to [this page](https://github.com/henriksson-lab/rustification) for the latest information and further information about how we approach translation

## Build

```sh
cargo build                 # the library (default)
cargo build --features cli  # also build the `mdbtools` CLI binary
```

Run the library test suite, or the full suite including the CLI/subprocess
tests:

```sh
cargo test                  # library tests
cargo test --features cli   # full suite (adds the CLI integration tests)
```

## Benchmarks

Original benchmark baseline: the vendored mdbtools source is commit
`cc4aa5d953900073d3ba99cf6a3739721e37831f` (`git describe`:
`v1.0.1-5-gcc4aa5d`).

These numbers compare the release Rust CLI with the vendored C mdbtools snapshot
from this repository. Each repeat exports every user table in the fixture once,
discards stdout, and is measured with `/usr/bin/time -v`. The 2026-07-14 run
used 30 repeats per implementation. Ratios are `Rust / C`, so lower is better
for elapsed time and RSS.

```sh
cargo build --release --features cli
# then, for each fixture and implementation, run every table export under
# /usr/bin/time -v; C uses mdbtools/src/util/.libs/mdb-export with the vendored
# libmdb/libmdbsql directories in LD_LIBRARY_PATH.
```

| Fixture | Tables | Parity | C median | Rust median | Speed ratio | C RSS | Rust RSS | RSS ratio |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `tests/data/nwind.mdb` | 9 | 8/9 byte-identical; `Order Details` differs only in float text formatting (`0.15000001` vs `0.15`) | 0.16 s | 0.31 s | 1.94 | 7040 KiB | 5760 KiB | 0.82 |
| `tests/data/ASampleDatabase.accdb` | 1 | byte-identical | 0.02 s | 0.03 s | 1.50 | 5440 KiB | 5120 KiB | 0.94 |

Across these two fixture-level medians, the arithmetic mean original/Rust
wall-time speedup is 0.59x and the mean Rust/C peak-RSS ratio is 0.88x.

## CLI

The `mdbtools` binary is gated behind the `cli` feature (default off). Install
or run it with `--features cli`. It exposes the original tools as subcommands:

```sh
cargo install mdbtools-pure-rs --features cli   # install the `mdbtools` binary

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
mdbtools-pure-rs = "0.1"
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

    // Read a table's rows (each row is a `Vec<String>`, lossy-UTF-8).
    let mut table = db.read_table("Customers").expect("no Customers table");
    for row in table.rows() {
        println!("{:?}", row);
    }
    Ok(())
}
```

A complete, runnable program covering table listing, column/row reading,
byte-faithful access (Access stores text in a codepage, not necessarily UTF-8 —
use the `*_bytes` accessors for exact bytes), and SQL queries lives in
[`examples/library_usage.rs`](examples/library_usage.rs):

```sh
cargo run --example library_usage
```

The raw translated API (`mdbtools::libmdb`, `mdbtools::sql`, `mdbtools::odbc`)
remains available for compatibility and for code that needs exact mdbtools
behavior — e.g. `mdb_open` returns an owned `Box<MdbHandle>` you pass to the
`mdb_*` functions — but it mirrors the original C function names and ownership
model rather than offering idiomatic ergonomics.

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

The driver *logic* is fully translated; turning it into an installable driver
would mean adding a thin C-ABI export shim and a `cdylib` crate type.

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

LGPL-2.0-or-later.
