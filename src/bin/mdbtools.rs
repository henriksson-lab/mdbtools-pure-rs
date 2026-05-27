//! Unified `mdbtools` command-line interface.
//!
//! A single clap-based binary that exposes every original mdbtools tool as a
//! subcommand (`mdbtools export ...`, `mdbtools tables ...`, `mdbtools prcat
//! ...`, etc.). Each subcommand's arguments and logic live in
//! `mdbtools::tools::<name>` (`Args` + `run`).

use clap::{Parser, Subcommand};
use mdbtools::tools;

#[derive(Parser)]
#[command(
    name = "mdbtools",
    version,
    about = "MDB Tools - read (and partially write) MS Access database files",
    propagate_version = true,
    subcommand_required = true,
    arg_required_else_help = true
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Export a table to CSV or SQL INSERT statements (mdb-export)
    Export(tools::export::Args),
    /// List tables in a database (mdb-tables)
    Tables(tools::tables::Args),
    /// Generate a CREATE TABLE schema (mdb-schema)
    Schema(tools::schema::Args),
    /// Run an SQL query / interactive SQL shell (mdb-sql)
    Sql(tools::sql::Args),
    /// Export a table as JSON (mdb-json)
    Json(tools::json::Args),
    /// Print the Access/Jet version of a database (mdb-ver)
    Ver(tools::ver::Args),
    /// Count the rows of a table (mdb-count)
    Count(tools::count::Args),
    /// Dump object properties (mdb-prop)
    Prop(tools::prop::Args),
    /// Import a delimited file into a table (mdb-import)
    Import(tools::import::Args),
    /// Generate C header/dump source for a database (mdb-header)
    Header(tools::header::Args),
    /// Dump a table as a C array (mdb-array)
    Array(tools::array::Args),
    /// List stored queries (mdb-queries)
    Queries(tools::queries::Args),
    /// Generate C source from a CSV (mdb-parsecsv)
    Parsecsv(tools::parsecsv::Args),
    /// Hex-dump a database page (mdb-dump)
    Dump(tools::dump::Args),

    /// Dump the object catalog (prcat)
    Prcat(tools::prcat::Args),
    /// Dump a table's row data (prdata)
    Prdata(tools::prdata::Args),
    /// Hex-dump a page (prdump)
    Prdump(tools::prdump::Args),
    /// Dump a table's free-space map (prfreemap)
    Prfreemap(tools::prfreemap::Args),
    /// Walk an index (prindex)
    Prindex(tools::prindex::Args),
    /// KKD dumper (prkkd)
    Prkkd(tools::prkkd::Args),
    /// Dump an OLE column (prole)
    Prole(tools::prole::Args),
    /// Dump a table definition (prtable)
    Prtable(tools::prtable::Args),
    /// Search-argument test harness (sargtest)
    Sargtest(tools::sargtest::Args),
    /// Update-row test harness (updrow)
    Updrow(tools::updrow::Args),
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Commands::Export(a) => tools::export::run(a),
        Commands::Tables(a) => tools::tables::run(a),
        Commands::Schema(a) => tools::schema::run(a),
        Commands::Sql(a) => tools::sql::run(a),
        Commands::Json(a) => tools::json::run(a),
        Commands::Ver(a) => tools::ver::run(a),
        Commands::Count(a) => tools::count::run(a),
        Commands::Prop(a) => tools::prop::run(a),
        Commands::Import(a) => tools::import::run(a),
        Commands::Header(a) => tools::header::run(a),
        Commands::Array(a) => tools::array::run(a),
        Commands::Queries(a) => tools::queries::run(a),
        Commands::Parsecsv(a) => tools::parsecsv::run(a),
        Commands::Dump(a) => tools::dump::run(a),
        Commands::Prcat(a) => tools::prcat::run(a),
        Commands::Prdata(a) => tools::prdata::run(a),
        Commands::Prdump(a) => tools::prdump::run(a),
        Commands::Prfreemap(a) => tools::prfreemap::run(a),
        Commands::Prindex(a) => tools::prindex::run(a),
        Commands::Prkkd(a) => tools::prkkd::run(a),
        Commands::Prole(a) => tools::prole::run(a),
        Commands::Prtable(a) => tools::prtable::run(a),
        Commands::Sargtest(a) => tools::sargtest::run(a),
        Commands::Updrow(a) => tools::updrow::run(a),
    };
    std::process::exit(code);
}
