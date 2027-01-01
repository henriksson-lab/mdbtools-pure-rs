# Intentional differences from mdbtools

- Format: 1
- Upstream: mdbtools v1.0.1-92-ga01d32d, commit a01d32d5347e8b246563109a65de376bfac9f117
- Audited: 2027-01-01, 2 rounds
- Not covered: upstream build scripts, packaging, native ODBC driver manager integration and optional libmswstr

### MDBTOOLS-D001: Indexed writes support a limited set of layouts
- Reason: safety
- Output: content
- Upstream: attempts inserts even when it cannot maintain indexes
- Here: accepts an unindexed table or one ascending integer primary key in a single uncompressed leaf with free space

Page allocation, page splitting, branch updates, secondary indexes and noninteger index collation are unsupported for inserts. Updates to indexed columns are rejected. Multi-page writes use best-effort rollback on I/O errors and provide no crash atomicity.

### MDBTOOLS-D002: SQL uses Rust text and date handling
- Reason: portability
- Output: content
- Upstream: uses GLib and platform date parsing
- Here: uses Unicode lowercase matching and supports a numeric subset of strptime formats

Unicode lowercase matching can differ from full case folding. Nested SQL expressions have a depth limit of 64.

### MDBTOOLS-D003: Fallible Rust readers
- Reason: api
- Output: none
- Upstream: uses sentinel return values and writes diagnostics
- Here: the safe try_* APIs return io::Result and distinguish missing rows from failed reads

The compatibility iterators stop on error. Use try_next_row to receive diagnostics.
Catalog and table views borrow the database handle. Column bindings own their buffers.

### MDBTOOLS-D004: ODBC is a Rust module
- Reason: api
- Output: none
- Upstream: provides a shared library for a driver manager
- Here: exposes Rust functions using owned statement storage and unsafe calls for caller-provided pointers

Input parameters are supported. Output-only parameters and data-at-execution are unsupported.

### MDBTOOLS-D005: Encoding and formatting
- Reason: portability
- Output: content
- Upstream: delegates to platform iconv and locale functions
- Here: uses built-in text conversion and a subset of date formatting directives

Character sets outside the built-in conversions can produce different text.
The low-level case-insensitive byte matcher folds ASCII characters.
Rows expose formatted bindings. Use Row::try_ole for complete binary objects.

### MDBTOOLS-D006: Tool invocation
- Reason: feature
- Output: formatting
- Upstream: provides separate command-line binaries
- Here: one optional mdbtools CLI exposes subcommands with clap help and diagnostics

### MDBTOOLS-D007: Optional index selection
- Reason: unsupported
- Output: none
- Upstream: can use libmswstr for optional indexed text comparisons
- Here: no libmswstr linkage and no automatic use_index mode via MDBOPTS
