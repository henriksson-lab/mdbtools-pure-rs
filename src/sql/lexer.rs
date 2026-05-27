//! Hand-written port of `src/sql/lexer.l` (the flex scanner).
//!
//! The original is a flex scanner with the options:
//!   `case-insensitive`, `8bit`, `noyywrap`, `reentrant`, `bison-bridge`.
//!
//! It returns the same token codes the bison grammar expects, and sets the
//! semantic value (`yylval.name`) for the value-bearing tokens.  We reproduce
//! the flex "longest match, earliest rule on tie" semantics by hand.

use crate::libmdb::fakeglib::*;
use std::os::raw::{c_char, c_int};

/* ------------------------------------------------------------------ */
/* Token codes.                                                        */
/*                                                                     */
/* In the C build these come from bison-generated `parser.h`.  The     */
/* exact numeric values do not matter as long as the lexer and parser  */
/* agree, so we assign them here.  Single-character tokens (`*`, `,`,   */
/* etc.) are returned as their byte value (matching flex's             */
/* `return yytext[0];`), so we start named tokens at 256 to avoid       */
/* colliding with any single byte.                                     */
/* ------------------------------------------------------------------ */

pub const YYEOF: c_int = 0;

pub const IDENT: c_int = 256;
pub const NAME: c_int = 257;
pub const PATH: c_int = 258;
pub const STRING: c_int = 259;
pub const NUMBER: c_int = 260;
pub const OPENING: c_int = 261;
pub const CLOSING: c_int = 262;

pub const SELECT: c_int = 263;
pub const FROM: c_int = 264;
pub const WHERE: c_int = 265;
pub const CONNECT: c_int = 266;
pub const DISCONNECT: c_int = 267;
pub const TO: c_int = 268;
pub const LIST: c_int = 269;
pub const TABLES: c_int = 270;
pub const AND: c_int = 271;
pub const OR: c_int = 272;
pub const NOT: c_int = 273;
pub const LIMIT: c_int = 274;
pub const COUNT: c_int = 275;
pub const STRPTIME: c_int = 276;
pub const DESCRIBE: c_int = 277;
pub const TABLE: c_int = 278;
pub const TOP: c_int = 279;
pub const PERCENT: c_int = 280;

pub const LTEQ: c_int = 281;
pub const GTEQ: c_int = 282;
pub const NEQ: c_int = 283;
pub const LIKE: c_int = 284;
pub const ILIKE: c_int = 285;
pub const IS: c_int = 286;
pub const NUL: c_int = 287;

pub const EQ: c_int = 288;
pub const LT: c_int = 289;
pub const GT: c_int = 290;

/// Semantic value of a token, mirroring the bison `%union`.  Only `name` is
/// ever set by the scanner.  It is a heap allocation (via `g_strdup`/`malloc`)
/// owned by the parser, which frees it (matching the C `free($n)` calls).
#[derive(Clone, Copy)]
pub struct YYSTYPE {
    pub name: *mut c_char,
}

impl Default for YYSTYPE {
    fn default() -> Self {
        YYSTYPE {
            name: std::ptr::null_mut(),
        }
    }
}

/// Reentrant scanner state, equivalent to the flex `yyscan_t` buffer.
///
/// Holds the input bytes (NUL-terminated copy of the query) and the current
/// scan position.
pub struct Lexer {
    /// Owned, NUL-terminated copy of the input string.
    buf: Vec<u8>,
    /// Current scan offset into `buf`.
    pos: usize,
}

#[inline]
fn to_lower(b: u8) -> u8 {
    b.to_ascii_lowercase()
}

/// flex `[a-z]` (after case-folding) for the NAME first char,
/// plus the 8-bit range `\xa0-\xff`.
#[inline]
fn is_name_start(b: u8) -> bool {
    let c = to_lower(b);
    (c >= b'a' && c <= b'z') || (b >= 0xa0)
}

/// flex `[a-z0-9_#@\xa0-\xff]` (case-folded) for subsequent NAME chars.
#[inline]
fn is_name_char(b: u8) -> bool {
    let c = to_lower(b);
    (c >= b'a' && c <= b'z')
        || (b >= b'0' && b <= b'9')
        || b == b'_'
        || b == b'#'
        || b == b'@'
        || b >= 0xa0
}

/// flex PATH char class: `[a-z0-9\.\-\_\!\~\'\(\)\%\xa0-\xff]`
/// (the rule is case-insensitive so uppercase letters match too).
#[inline]
fn is_path_char(b: u8) -> bool {
    let c = to_lower(b);
    (c >= b'a' && c <= b'z')
        || (b >= b'0' && b <= b'9')
        || b == b'.'
        || b == b'-'
        || b == b'_'
        || b == b'!'
        || b == b'~'
        || b == b'\''
        || b == b'('
        || b == b')'
        || b == b'%'
        || b >= 0xa0
}

impl Lexer {
    /// Equivalent to `yylex_init` + `yy_scan_string`: build a scanner over a
    /// copy of `str` (a C string).
    pub unsafe fn new(str: *const c_char) -> Lexer {
        let mut buf: Vec<u8> = Vec::new();
        if !str.is_null() {
            let mut p = str;
            while *p != 0 {
                buf.push(*p as u8);
                p = p.add(1);
            }
        }
        buf.push(0); // keep a NUL sentinel
        Lexer { buf, pos: 0 }
    }

    #[inline]
    fn remaining(&self) -> &[u8] {
        // everything from pos up to (but not including) the NUL sentinel
        &self.buf[self.pos..self.buf.len() - 1]
    }

    /// Case-insensitive match of a keyword `kw` at the current position,
    /// returning its length on success.  flex keyword rules have no word
    /// boundary requirement on their own; longest-match handles the rest.
    fn match_kw(&self, kw: &[u8]) -> bool {
        let rem = self.remaining();
        if rem.len() < kw.len() {
            return false;
        }
        for (i, &k) in kw.iter().enumerate() {
            if to_lower(rem[i]) != to_lower(k) {
                return false;
            }
        }
        true
    }

    /// The scanner entry point.  Mirrors flex `yylex`: returns the next token
    /// code (0 at end of input) and, for value-bearing tokens, stores the
    /// semantic value into `*yylval`.
    pub unsafe fn yylex(&mut self, yylval: &mut YYSTYPE) -> c_int {
        loop {
            let rem = self.remaining();
            if rem.is_empty() {
                return YYEOF;
            }
            let first = rem[0];

            // --- whitespace: [ \t\r] is skipped (no token) ---
            if first == b' ' || first == b'\t' || first == b'\r' {
                self.pos += 1;
                continue;
            }
            // flex's %option yylineno tracks newlines but they fall through to
            // the catch-all `.` in the grammar (newline is not in [ \t\r]).
            // However `.` in flex does NOT match newline; an unmatched newline
            // is echoed/ignored by the default rule. To stay robust we skip it.
            if first == b'\n' {
                self.pos += 1;
                continue;
            }

            // We compute the best (longest) match among all rules, using
            // earliest-rule-wins on ties, exactly like flex.
            //
            // Strategy: try the rules in source order, but only commit to a
            // keyword/operator rule if a longer NAME/PATH/STRING/NUMBER match
            // does not start at the same position. flex resolves this purely
            // by match length; the implementation below mirrors that.

            // First, compute the candidate "long" lexemes that could shadow
            // keywords (NAME / PATH / NUMBER / STRING / IDENT / bracketed).
            let long_len = self.longest_value_len();

            // --- keyword & operator rules (source order) ---
            // Each returns (token, match_len). A keyword only wins if its
            // length is strictly greater than any value lexeme, OR ties go to
            // the earlier rule (the keyword rules come before NAME/PATH).
            if let Some((tok, len)) = self.try_fixed_rules() {
                if len >= long_len {
                    self.pos += len;
                    return tok;
                }
            }

            // --- value rules ---
            if let Some(tok) = self.try_value_rules(yylval) {
                return tok;
            }

            // --- catch-all: `.` returns yytext[0] ---
            self.pos += 1;
            return first as c_int;
        }
    }

    /// Length of the longest lexeme that one of the value rules (NAME, PATH,
    /// IDENT, STRING, NUMBER, bracketed-NAME) would match at the current
    /// position.  Used to implement flex longest-match against keywords.
    fn longest_value_len(&self) -> usize {
        let rem = self.remaining();
        let mut best = 0usize;

        // bracketed NAME:  \[[^\]]+\]
        if !rem.is_empty() && rem[0] == b'[' {
            let mut i = 1;
            while i < rem.len() && rem[i] != b']' {
                i += 1;
            }
            if i > 1 && i < rem.len() && rem[i] == b']' {
                best = best.max(i + 1);
            }
        }

        // NAME:  [a-z\xa0-\xff][a-z0-9_#@\xa0-\xff]*
        if !rem.is_empty() && is_name_start(rem[0]) {
            let mut i = 1;
            while i < rem.len() && is_name_char(rem[i]) {
                i += 1;
            }
            best = best.max(i);
        }

        // IDENT / STRING handled separately (quoted) — compute their lengths
        if !rem.is_empty() && rem[0] == b'"' {
            if let Some(l) = quoted_len(rem, b'"') {
                best = best.max(l);
            }
        }
        if !rem.is_empty() && rem[0] == b'\'' {
            if let Some(l) = quoted_len(rem, b'\'') {
                best = best.max(l);
            }
        }

        // NUMBER:  -?[0-9]+ | (-?[0-9]*\.[0-9]*)(e[-+]?[0-9]+)?
        best = best.max(number_len(rem));

        // PATH:  ~?(\/?[a-z0-9.\-_!~'()%\xa0-\xff]+)+
        best = best.max(path_len(rem));

        best
    }

    /// Try the fixed keyword/operator rules in source order, returning the
    /// first match with its length (flex earliest-rule-on-tie).
    fn try_fixed_rules(&self) -> Option<(c_int, usize)> {
        // (keyword bytes, token). Order matches lexer.l.
        // Note multi-char operators must be tried; `count(` / `strptime(`
        // include the open paren.
        const KW: &[(&[u8], c_int)] = &[
            (b"select", SELECT),
            (b"from", FROM),
            (b"connect", CONNECT),
            (b"disconnect", DISCONNECT),
            (b"to", TO),
            (b"list", LIST),
            (b"where", WHERE),
            (b"tables", TABLES),
            (b"table", TABLE),
            (b"describe", DESCRIBE),
            (b"and", AND),
            (b"or", OR),
            (b"not", NOT),
            (b"is", IS),
            (b"null", NUL),
            (b"=", EQ),
            (b"<=", LTEQ),
            (b">=", GTEQ),
            (b"<>", NEQ),
            (b"<", LT),
            (b">", GT),
            (b"like", LIKE),
            (b"ilike", ILIKE),
            (b"limit", LIMIT),
            (b"top", TOP),
            (b"percent", PERCENT),
            (b"count(", COUNT),
            (b"strptime(", STRPTIME),
        ];
        // flex picks the longest matching rule; on a length tie the rule that
        // appears earliest in the source wins.  We therefore scan all keyword
        // rules and keep the longest match (first-found wins ties, since the
        // table is in source order and we only replace on a strictly longer
        // match).  Returning the first match in source order would let a short
        // prefix keyword (e.g. `to`) shadow a longer one (`top`).
        let mut best: Option<(c_int, usize)> = None;
        for &(kw, tok) in KW {
            if self.match_kw(kw) {
                match best {
                    Some((_, blen)) if kw.len() <= blen => {}
                    _ => best = Some((tok, kw.len())),
                }
            }
        }
        best
    }

    /// Try the value rules (those that set yylval->name), in source order.
    unsafe fn try_value_rules(&mut self, yylval: &mut YYSTYPE) -> Option<c_int> {
        let rem = self.remaining();
        if rem.is_empty() {
            return None;
        }

        // IDENT:  \"[^"]*\"  (with ""-escapes handled by the yymore rule)
        if rem[0] == b'"' {
            if let Some(len) = quoted_len(rem, b'"') {
                // yytext is rem[0..len]; decode doubled quotes.
                let ilen = len;
                let bytes = &rem[0..len];
                // malloc(ilen-1) per the C code; copy interior, collapsing "".
                let out = libc::malloc(ilen - 1) as *mut c_char;
                let mut op = 0usize;
                let mut ip = 1usize;
                while ip < ilen - 1 {
                    if bytes[ip] != b'"' {
                        *out.add(op) = bytes[ip] as c_char;
                        op += 1;
                        ip += 1;
                    } else if ip + 1 < ilen && bytes[ip + 1] == b'"' {
                        *out.add(op) = bytes[ip] as c_char;
                        op += 1;
                        ip += 2;
                    } else {
                        ip += 1;
                    }
                }
                *out.add(op) = 0;
                yylval.name = out;
                self.pos += len;
                return Some(IDENT);
            }
        }

        // bracketed NAME:  \[[^\]]+\]   ->  g_strndup(yytext+1, yyleng-2)
        if rem[0] == b'[' {
            let mut i = 1;
            while i < rem.len() && rem[i] != b']' {
                i += 1;
            }
            if i > 1 && i < rem.len() && rem[i] == b']' {
                let len = i + 1;
                yylval.name = g_strndup(rem.as_ptr().add(1) as *const c_char, len - 2);
                self.pos += len;
                return Some(NAME);
            }
        }

        // NAME:  [a-z\xa0-\xff][a-z0-9_#@\xa0-\xff]*  -> g_strdup(yytext)
        if is_name_start(rem[0]) {
            let mut i = 1;
            while i < rem.len() && is_name_char(rem[i]) {
                i += 1;
            }
            yylval.name = g_strndup(rem.as_ptr() as *const c_char, i);
            self.pos += i;
            return Some(NAME);
        }

        // STRING:  '[^']*'  (with ''-escapes) -> g_strdup(yytext) (keeps quotes)
        if rem[0] == b'\'' {
            if let Some(len) = quoted_len(rem, b'\'') {
                yylval.name = g_strndup(rem.as_ptr() as *const c_char, len);
                self.pos += len;
                return Some(STRING);
            }
        }

        // NUMBER
        let nlen = number_len(rem);
        let plen = path_len(rem);
        // flex longest match between NUMBER and PATH (PATH comes later, so on a
        // tie NUMBER wins).
        if nlen > 0 && nlen >= plen {
            yylval.name = g_strndup(rem.as_ptr() as *const c_char, nlen);
            self.pos += nlen;
            return Some(NUMBER);
        }

        // PATH:  may collapse to OPENING / CLOSING for a lone '(' / ')'
        if plen > 0 {
            if plen == 1 && rem[0] == b')' {
                self.pos += 1;
                return Some(CLOSING);
            }
            if plen == 1 && rem[0] == b'(' {
                self.pos += 1;
                return Some(OPENING);
            }
            yylval.name = g_strndup(rem.as_ptr() as *const c_char, plen);
            self.pos += plen;
            return Some(PATH);
        }

        None
    }
}

/// Length (including both quotes) of a quoted lexeme beginning at `rem[0]`,
/// where `q` is the quote char.  Handles the flex `""` / `''` escape rules:
/// a doubled quote does not terminate the string.  Returns None if unterminated.
fn quoted_len(rem: &[u8], q: u8) -> Option<usize> {
    if rem.is_empty() || rem[0] != q {
        return None;
    }
    let mut i = 1;
    loop {
        if i >= rem.len() {
            return None; // unterminated
        }
        if rem[i] == q {
            // doubled quote? then it's an escape, keep scanning
            if i + 1 < rem.len() && rem[i + 1] == q {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
}

/// Length of a NUMBER lexeme at the start of `rem`, or 0 if none.
/// Regex: `-?[0-9]+ | (-?[0-9]*\.[0-9]*)(e[-+]?[0-9]+)?`
fn number_len(rem: &[u8]) -> usize {
    if rem.is_empty() {
        return 0;
    }
    let mut i = 0;
    // optional leading '-'
    if rem[i] == b'-' {
        i += 1;
    }
    let int_start = i;
    while i < rem.len() && rem[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;

    // Alternative 1: -?[0-9]+  (no dot)
    let alt1_len = if int_digits > 0 { i } else { 0 };

    // Alternative 2: (-?[0-9]*\.[0-9]*)(e[-+]?[0-9]+)?
    let mut alt2_len = 0usize;
    if i < rem.len() && rem[i] == b'.' {
        let mut j = i + 1;
        while j < rem.len() && rem[j].is_ascii_digit() {
            j += 1;
        }
        // we matched -?[0-9]*\.[0-9]*  (the sign + leading digits already in i)
        let mut end = j;
        // optional exponent
        if j < rem.len() && (rem[j] == b'e' || rem[j] == b'E') {
            let mut k = j + 1;
            if k < rem.len() && (rem[k] == b'+' || rem[k] == b'-') {
                k += 1;
            }
            let exp_start = k;
            while k < rem.len() && rem[k].is_ascii_digit() {
                k += 1;
            }
            if k > exp_start {
                end = k;
            }
        }
        // the dot alternative is valid even with zero digits on both sides
        // ("." -> matches), matching the flex regex [0-9]*\.[0-9]*
        alt2_len = end;
    }

    alt1_len.max(alt2_len)
}

/// Length of a PATH lexeme at the start of `rem`, or 0 if none.
/// Regex: `~?(\/?[a-z0-9.\-_!~'()%\xa0-\xff]+)+`
fn path_len(rem: &[u8]) -> usize {
    if rem.is_empty() {
        return 0;
    }
    let mut i = 0;
    if rem[i] == b'~' {
        i += 1;
    }
    // one or more groups of: optional '/' then one-or-more path chars
    let mut matched_group = false;
    loop {
        let group_start = i;
        if i < rem.len() && rem[i] == b'/' {
            i += 1;
        }
        let chars_start = i;
        while i < rem.len() && is_path_char(rem[i]) {
            i += 1;
        }
        if i == chars_start {
            // no path chars in this group: roll back the optional '/' and stop
            i = group_start;
            break;
        }
        matched_group = true;
    }
    if !matched_group {
        return 0;
    }
    i
}
