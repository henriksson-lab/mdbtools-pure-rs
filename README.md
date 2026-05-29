# mdbtools-rs

A Rust translation of [mdbtools](https://github.com/mdbtools/mdbtools), for
reading Microsoft Access `.mdb` and `.accdb` database files.

**In translation; functional but needs major cleanup**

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
cargo build
```

Run the full test suite:

```sh
cargo test
```

Run focused CLI integration tests:

```sh
cargo test --test binaries
cargo test --test binaries_more
cargo test --test export_opts
cargo test --test schema_opts
```

## CLI

The unified binary exposes the original tools as subcommands:

```sh
cargo run -- tables tests/data/nwind.mdb
cargo run -- count tests/data/nwind.mdb Customers
cargo run -- export tests/data/nwind.mdb Customers
cargo run -- schema tests/data/nwind.mdb postgres
cargo run -- sql tests/data/nwind.mdb
```

Debug and compatibility tools are also available:

```sh
cargo run -- prcat tests/data/nwind.mdb
cargo run -- prtable tests/data/nwind.mdb Customers
cargo run -- prdata tests/data/nwind.mdb Customers
cargo run -- prdump tests/data/nwind.mdb 0 0 64
```

Use `cargo run -- help` or `cargo run -- <subcommand> --help` for the full
command list and options.

## Library Usage

Prefer `mdbtools::safe` for new Rust code:

```rust
use mdbtools::safe::Db;

fn main() -> std::io::Result<()> {
    let mut db = Db::open("tests/data/nwind.mdb")?;

    let catalog = db.read_catalog(mdbtools::MDB_TABLE).expect("catalog");
    for entry in (&catalog).into_iter().filter(|entry| entry.is_user_table()) {
        println!("{}", entry.name());
    }

    let mut table = db.read_table("Customers").expect("Customers table");
    for row in table.rows() {
        println!("{:?}", row);
    }

    Ok(())
}
```

The raw translated API remains available for compatibility and for code that
needs exact mdbtools behavior, but it exposes raw pointers and C-style ownership
rules.

## Repository Layout

- `src/safe.rs`: safe Rust wrapper API.
- `src/libmdb/`: translated core MDB parser and data access routines.
- `src/sql/`: translated SQL engine.
- `src/odbc/`: translated ODBC compatibility layer.
- `src/tools/`: CLI subcommand implementations.
- `tests/`: integration and compatibility tests.
- `tests/data/`: MDB/ACCDB fixtures used by integration tests.

## License

LGPL-2.0-or-later.
