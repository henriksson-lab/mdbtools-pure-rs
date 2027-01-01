# Upstream findings

- Format: 1
- Upstream: mdbtools v1.0.1-92-ga01d32d, commit a01d32d5347e8b246563109a65de376bfac9f117
- Audited: 2027-01-01, 2 rounds
- Not covered: upstream build scripts, packaging, native ODBC driver manager integration and optional libmswstr

### MDBTOOLS-B001: WHERE interprets negative 16-bit integers as positive
- Type: integer
- Effect: wrong-result
- Trigger: default
- Input: database
- Severity: high
- Security: no
- Evidence: read
- Location: src/libmdb/sargs.c:279, mdb_test_sarg
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The MDB_INT branch compares an unsigned mdb_get_int16 result. A stored -1 compares as 65535. Sign-extend the value before the comparison, as ORDER BY already does.

### MDBTOOLS-B002: Each DESCRIBE retains the original table definition
- Type: resource
- Effect: resource-exhaustion
- Trigger: default
- Input: user
- Severity: medium
- Security: possible
- Evidence: read
- Location: src/sql/mdbsql.c:1036, mdb_sql_describe_table
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The function allocates a source table, then stores only the temporary result table in the statement. Repeated DESCRIBE queries retain each source definition and its columns. Release the source table on every exit path.

### MDBTOOLS-B003: Column numbering mismatch lets updates invalidate indexes
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/write.c:115 and 852, mdb_is_col_indexed and mdb_update_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The guard compares one-based index column numbers against a zero-based loop counter. It can allow a primary key to change without updating the index, or reject an unrelated column. Compare against the counter plus one.

### MDBTOOLS-B004: Inserting an indexed row reports success without maintaining the index
- Type: error-handling
- Effect: false-success
- Trigger: default
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/write.c:666 and 723, mdb_update_index and mdb_insert_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The index code searches for the new row in the old index. The caller has already written the data page and ignores the index failure. Prepare the index and metadata changes before writing any page. Reject unsupported layouts before modifying the file.

### MDBTOOLS-B005: Replacing a NULL value silently keeps the field NULL
- Type: logic
- Effect: false-success
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/write.c:886, mdb_update_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The bound update replaces the field bytes and size while retaining the original null bit. The packer then skips the replacement. Clear the null flag when assigning a non-NULL value.

### MDBTOOLS-B006: A nonmatching index key can hide later matches
- Type: logic
- Effect: wrong-result
- Trigger: option
- Input: database
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/index.c:975, mdb_index_find_next
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The optional index scan stops after a match followed by a nonmatch. A not-equal predicate can match records on both sides of the excluded key. Continue scanning and recheck the full row predicate.

### MDBTOOLS-B007: Row lookup skips subsequent index leaves
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: database
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/index.c:1017, mdb_index_find_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The traversal keeps unwinding even after finding another leaf. It can discard that leaf before comparing its rows. Resume comparisons on the first populated leaf found.

### MDBTOOLS-B008: Jet 3 packed offsets lose repeated 256-byte boundaries
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/write.c:483, mdb_pack_row3
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The writer emits at most one jump per variable field and omits boundaries before the first variable field. The reader consumes one jump per 256-byte boundary. Emit all required jumps to preserve the offsets of wide fields and later columns.

### MDBTOOLS-B009: Empty text is returned as SQL NULL
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: database
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:1957, SQLGetData
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The ODBC driver infers NULL from cur_value_len == 0. An empty string has the same length and gets SQL_NULL_DATA or an indicator-required error. Check cur_value_is_null instead and report a zero byte count for empty text.

### MDBTOOLS-B010: Boolean output ignores the destination width
- Type: memory
- Effect: memory-write
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:1938-1955, SQLGetData
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

Boolean conversion unconditionally writes a digit and terminator to character buffers even when the caller supplied less space. It also stores a BOOL for a one-byte SQL_C_BIT destination. On unixODBC BOOL is an int. Write according to the requested C type and handle character truncation using the supplied capacity.

### MDBTOOLS-B011: ODBC 3 capability array is only half initialized
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:2417, SQLGetFunctions
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The driver clears SQL_API_ODBC3_ALL_FUNCTIONS_SIZE bytes. The constant counts SQLUSMALLINT elements, leaving half of the array unchanged. Clear the entire array before setting supported function bits.

### MDBTOOLS-B012: SQLPrepare silently shortens statements below the advertised limit
- Type: validation
- Effect: wrong-result
- Trigger: api
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:1710 and 2593, SQLPrepare and SQLGetInfo, src/odbc/mdbodbc.h:61
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

SQLGetInfo advertises 65000 bytes. SQLPrepare copies text into a 4096-byte array with snprintf and unconditionally returns success. A statement can lose its trailing filter and still parse. Store the complete accepted statement and reject lengths beyond the supported maximum.

### MDBTOOLS-B013: DSN and DBQ are matched inside unrelated connection values
- Type: logic
- Effect: rejects-valid
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/connectparams.c:216 and 248, ExtractDSN and ExtractDBQ
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The parser searches the entire connection string for the key substring and then takes the next equals sign. In DBQ=/a/dsn.mdb;UID=x the DSN test can select x and skip the actual database path. Compare the whole key in each semicolon-separated attribute.

### MDBTOOLS-B014: SQL_SCHEMA_USAGE is returned as a 16-bit value
- Type: integer
- Effect: wrong-result
- Trigger: api
- Input: option
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:2599, SQLGetInfo
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

SQL_SCHEMA_USAGE requires a SQLUINTEGER mask. Writing and reporting sizeof(SQLSMALLINT) can leave stale high bits in the caller's mask. Use SQLUINTEGER for both the value and length.

### MDBTOOLS-B015: SQLColumns truncates the nullable marker on Jet 4 and ACE
- Type: logic
- Effect: wrong-result
- Trigger: api
- Input: database
- Severity: medium
- Security: no
- Evidence: read
- Location: src/odbc/odbc.c:1786 and 1874-1878, SQLColumns
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The t17 buffer for IS_NULLABLE is four bytes. Encoding YES in UTF-16 requires six bytes before compression, so the Unicode conversion can only store YE. Use a sufficiently large conversion buffer and store the resulting byte count.

### MDBTOOLS-B016: Quoted fields acquire extra quote characters during import
- Type: logic
- Effect: wrong-result
- Trigger: default
- Input: user
- Severity: high
- Security: no
- Evidence: read
- Location: src/util/mdb-import.c:144–146, prep_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

After removing the closing quote, the importer shifts the remaining string right, duplicating the opening quote. The Rust importer strips the surrounding pair.

### MDBTOOLS-B017: Import omits the space reserved for fixed-width NULL values
- Type: logic
- Effect: wrong-result
- Trigger: default
- Input: user
- Severity: high
- Security: no
- Evidence: read
- Location: src/util/mdb-import.c:133–140, prep_row and src/libmdb/write.c:380–386, 439–445
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

A NULL field is assigned size zero. The row packer advances by that size, shifting subsequent fixed fields into the wrong slots. The importer must preserve the declared width even when the value is absent.

### MDBTOOLS-B018: Import allocates an invalid size for byte columns
- Type: integer
- Effect: crash
- Trigger: default
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/util/mdb-import.c:50–55, convert_field and src/libmdb/data.c:1336–1337, mdb_col_fixed_size
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The fixed-size helper returns minus one for a byte. Passing this value to g_malloc requests an impossible allocation. The Rust importer stores one byte after checking its range.

### MDBTOOLS-B019: Import rejects Boolean values
- Type: logic
- Effect: rejects-valid
- Trigger: default
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/util/mdb-import.c:71–104, convert_field
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The Boolean branch falls through to the unsupported-type error for both accepted values. Its assignments also invert the sense of the null bit used for Boolean storage. The Rust converter writes true with the bit set and false with the bit clear.

### MDBTOOLS-B020: Import ignores failed insertions
- Type: error-handling
- Effect: false-success
- Trigger: environment
- Input: local
- Severity: medium
- Security: no
- Evidence: read
- Location: src/util/mdb-import.c:259, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The return value of mdb_insert_row is discarded. A write failure can leave rows missing while the tool reports success. The Rust command stops and reports the failed row.

### MDBTOOLS-B021: Export divides by zero with a zero batch size
- Type: validation
- Effect: crash
- Trigger: invalid-option
- Input: option
- Severity: low
- Security: no
- Evidence: read
- Location: src/util/mdb-export.c:272, 321, 327, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

SQL insert formatting computes several remainders using the unchecked batch size. Reject a zero batch size before exporting data.

### MDBTOOLS-B022: SQL output can truncate the database or command file
- Type: validation
- Effect: wrong-result
- Trigger: invalid-option
- Input: option
- Severity: low
- Security: no
- Evidence: read
- Location: src/util/mdb-sql.c:413–430, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

Opening the output for writing truncates its contents before opening the database. The Rust command checks for existing input aliases including files found via MDBPATH before creating the output.

### MDBTOOLS-B023: Long SQL input lines gain extra newlines
- Type: logic
- Effect: wrong-result
- Trigger: rare-valid-input
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/util/mdb-sql.c:446–461, 526–528, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The file reader treats each fixed-size read as a physical line. A split inside a string literal inserts a newline in the value. The Rust reader assembles a complete physical line first.

### MDBTOOLS-B024: The row update tool attempts a write when no row matches
- Type: logic
- Effect: wrong-result
- Trigger: default
- Input: user
- Severity: high
- Security: no
- Evidence: read
- Location: src/util/updrow.c:63–67, main and 103–109, read_to_row
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The scan has no return value distinguishing a match from exhaustion. The caller proceeds to the update even after reaching the end of the table. The Rust tool requires a matching row before binding a replacement.

### MDBTOOLS-B025: Update values bypass column encoding
- Type: logic
- Effect: wrong-result
- Trigger: default
- Input: user
- Severity: high
- Security: no
- Evidence: read
- Location: src/util/updrow.c:65–67, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The tool copies command-line text directly into the buffer used for on-disk bytes. This gives incorrect data for integer columns and Unicode text. The Rust tool encodes supported types and rejects unsupported updates.

### MDBTOOLS-B026: Update failures are reported as success
- Type: error-handling
- Effect: false-success
- Trigger: default
- Input: user
- Severity: medium
- Security: no
- Evidence: read
- Location: src/util/updrow.c:67–72, main
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

The command ignores the result of mdb_update_row and returns success even if an indexed column could not be changed. The Rust command checks the write status.

### MDBTOOLS-B027: Midnight rounding moves pre-epoch dates backward
- Type: logic
- Effect: wrong-result
- Trigger: rare-valid-input
- Input: database
- Severity: medium
- Security: no
- Evidence: read
- Location: src/libmdb/data.c:1108-1112, mdb_date_to_tm
- Upstream: found in a01d32d5347e; latest checked: a01d32d5347e (2027-01-01); reported: unknown
- Port: fixed

A DATE stores signed days from December 30, 1899 with an unsigned time of day. When rounding the clock to whole seconds carries into midnight, a negative DATE causes the function to decrement the day. For example, -1.999999 represents December 29 at 23:59:59.9136. The code rounds this to December 28 instead of December 30. Increment the day on carry for both signs.
