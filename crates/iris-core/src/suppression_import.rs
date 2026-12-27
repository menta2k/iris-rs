//! Lists of addresses as CSV, from other systems and for them (spec 018).
//!
//! Lists come from spreadsheets and other mail systems, so the separator, the order of the
//! columns and the end of lines may be anything usual. A bad line is refused and named, and
//! does not stop the rest.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::Serialize;

use crate::{is_valid_domain, DomainError, DomainResult, SuppressionEntry};

pub const MAX_IMPORT_LINES: usize = 200_000;
/// Bad lines that are named; all are counted.
pub const MAX_IMPORT_ERRORS: usize = 100;
const MAX_ADDRESS_BYTES: usize = 254;
const MAX_LOCAL_BYTES: usize = 64;
const MAX_REASON_CHARS: usize = 500;
const MAX_MAILCLASS_CHARS: usize = 100;
pub const EXPORT_HEADER: [&str; 6] = [
    "address",
    "mailclass",
    "reason",
    "source",
    "expires_at",
    "created_at",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRow {
    pub address: String,
    pub mailclass: String,
    pub reason: String,
    /// `None`: never.
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineError {
    pub line: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedImport {
    /// Each address and mail class once, the one that lasts longest.
    pub rows: Vec<ImportRow>,
    pub repeated: u64,
    pub refused: u64,
    pub errors: Vec<LineError>,
}

impl ParsedImport {
    fn refuse(&mut self, line: u64, reason: &str) {
        self.refused += 1;
        if self.errors.len() < MAX_IMPORT_ERRORS {
            self.errors.push(LineError {
                line,
                reason: reason.into(),
            });
        }
    }
}

/// Where the values are in a line.
struct Columns {
    address: usize,
    mailclass: Option<usize>,
    reason: Option<usize>,
    expires_at: Option<usize>,
}

impl Columns {
    /// `None` if this is no header.
    fn from_header(record: &csv::ByteRecord) -> Option<Self> {
        let names: Vec<String> = record
            .iter()
            .map(|c| String::from_utf8_lossy(c).trim().to_ascii_lowercase())
            .collect();
        let find = |wanted: &[&str]| names.iter().position(|n| wanted.contains(&n.as_str()));
        Some(Self {
            address: find(&["address", "email", "e-mail", "recipient"])?,
            mailclass: find(&["mailclass", "mail_class"]),
            reason: find(&["reason"]),
            expires_at: find(&["expires_at", "expires"]),
        })
    }

    const ONLY_ADDRESS: Self = Self {
        address: 0,
        mailclass: None,
        reason: None,
        expires_at: None,
    };
}

/// The address without spaces around it, or what is wrong with it. Letter case stays:
/// KumoMTA looks up what the client wrote.
///
/// # Errors
/// What is wrong, for people.
pub fn check_address(address: &str) -> Result<&str, &'static str> {
    let address = address.trim();
    let Some((local, domain)) = address.rsplit_once('@') else {
        return Err("no address");
    };
    if address.len() > MAX_ADDRESS_BYTES || local.len() > MAX_LOCAL_BYTES {
        return Err("the address is too long");
    }
    if local.is_empty() || local.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err("no valid address");
    }
    if !is_valid_domain(domain) {
        return Err("the domain is not valid");
    }
    Ok(address)
}

/// Read a list. `now` decides which entries have expired already.
///
/// # Errors
/// Validation if this is no such list, or too long.
pub fn parse_import(data: &[u8], now: DateTime<Utc>) -> DomainResult<ParsedImport> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(separator(data))
        .from_reader(data);
    let mut found = ParsedImport::default();
    let mut places: HashMap<(String, String), usize> = HashMap::new();
    let mut columns = None;
    let mut record = csv::ByteRecord::new();
    let mut lines = 0;
    while reader
        .read_byte_record(&mut record)
        .map_err(|e| DomainError::validation(format!("no usable CSV: {e}")))?
    {
        if record.iter().all(|cell| cell.trim_ascii().is_empty()) {
            continue;
        }
        let columns = match &columns {
            Some(columns) => columns,
            None => {
                let header = Columns::from_header(&record);
                if header.is_none() && record.len() > 1 {
                    return Err(DomainError::validation(
                        "the first line must name the columns, among them \"address\"",
                    ));
                }
                let is_header = header.is_some();
                let columns = columns.insert(header.unwrap_or(Columns::ONLY_ADDRESS));
                if is_header {
                    continue;
                }
                columns
            }
        };
        lines += 1;
        if lines > MAX_IMPORT_LINES {
            return Err(DomainError::validation(format!(
                "more than {MAX_IMPORT_LINES} addresses; split the list"
            )));
        }
        let line = record.position().map_or(0, csv::Position::line);
        match row(&record, columns, now) {
            Ok(row) => keep(&mut found, &mut places, row),
            Err(reason) => found.refuse(line, reason),
        }
    }
    if lines == 0 {
        return Err(DomainError::validation("the list has no addresses"));
    }
    Ok(found)
}

/// The most frequent usual separator in the first line.
fn separator(data: &[u8]) -> u8 {
    let first = data.split(|b| *b == b'\n').next().unwrap_or_default();
    let count = |s: u8| first.iter().filter(|b| **b == s).count();
    // The last of equals wins, so a comma if there is none at all.
    (*b"\t;,")
        .into_iter()
        .max_by_key(|s| count(*s))
        .unwrap_or(b',')
}

fn keep(found: &mut ParsedImport, places: &mut HashMap<(String, String), usize>, row: ImportRow) {
    match places.entry((row.address.to_lowercase(), row.mailclass.clone())) {
        Entry::Vacant(place) => {
            place.insert(found.rows.len());
            found.rows.push(row);
        }
        Entry::Occupied(place) => {
            found.repeated += 1;
            let known = &mut found.rows[*place.get()];
            let longer = match (row.expires_at, known.expires_at) {
                (_, None) => false,
                (None, Some(_)) => true,
                (Some(new), Some(old)) => new > old,
            };
            if longer {
                *known = row;
            }
        }
    }
}

fn row(
    record: &csv::ByteRecord,
    columns: &Columns,
    now: DateTime<Utc>,
) -> Result<ImportRow, &'static str> {
    let cell = |column: Option<usize>| -> Result<&str, &'static str> {
        let cell = column.and_then(|c| record.get(c)).unwrap_or_default();
        let text = std::str::from_utf8(cell).map_err(|_| "not written in UTF-8")?;
        let text = plain(text.trim());
        if text.contains(char::is_control) {
            return Err("has a control character");
        }
        Ok(text)
    };
    let address = check_address(cell(Some(columns.address))?)?;
    let mailclass = cell(columns.mailclass)?;
    let reason = cell(columns.reason)?;
    if mailclass.chars().count() > MAX_MAILCLASS_CHARS {
        return Err("the mail class is too long");
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err("the reason is too long");
    }
    let expires_at = match cell(columns.expires_at)? {
        "" => None,
        text => Some(moment(text).ok_or("expires_at is no date")?),
    };
    if expires_at.is_some_and(|t| t <= now) {
        return Err("has expired already");
    }
    Ok(ImportRow {
        address: address.into(),
        mailclass: mailclass.into(),
        reason: if reason.is_empty() { "import" } else { reason }.into(),
        expires_at,
    })
}

/// RFC 3339, or a date with or without time, in UTC.
fn moment(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Some(t.with_timezone(&Utc));
    }
    for format in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(text, format) {
            return Some(t.and_utc());
        }
    }
    let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    Some(day.and_hms_opt(0, 0, 0)?.and_utc())
}

/// Characters that make a spreadsheet run a cell as a formula.
const FORMULA: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// Undoes [`guarded`].
fn plain(cell: &str) -> &str {
    match cell.strip_prefix('\'') {
        Some(rest) if rest.starts_with(FORMULA) => rest,
        _ => cell,
    }
}

fn guarded(cell: &str) -> String {
    if cell.starts_with(FORMULA) {
        format!("'{cell}")
    } else {
        cell.to_string()
    }
}

/// Lines for a spreadsheet or another system. [`parse_import`] reads them again.
///
/// # Errors
/// Internal; cannot really happen, because nothing is written outside memory.
pub fn export_lines(entries: &[SuppressionEntry], with_header: bool) -> DomainResult<Vec<u8>> {
    let failed = |e: &dyn std::fmt::Display| DomainError::internal(format!("csv: {e}"));
    // Quoted, so that `;` starts no new cell where it is the usual separator.
    let mut writer = csv::WriterBuilder::new()
        .quote_style(csv::QuoteStyle::Always)
        .from_writer(Vec::new());
    if with_header {
        writer.write_record(EXPORT_HEADER).map_err(|e| failed(&e))?;
    }
    for e in entries {
        let time = |t: Option<DateTime<Utc>>| t.map(|t| t.to_rfc3339()).unwrap_or_default();
        writer
            .write_record([
                guarded(&e.address),
                guarded(&e.mailclass),
                guarded(&e.reason),
                guarded(&e.source),
                time(e.expires_at),
                time(Some(e.created_at)),
            ])
            .map_err(|e| failed(&e))?;
    }
    writer.into_inner().map_err(|e| failed(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-27T12:00:00Z".parse().unwrap()
    }

    fn parse(text: &str) -> ParsedImport {
        parse_import(text.as_bytes(), now()).unwrap()
    }

    fn addresses(p: &ParsedImport) -> Vec<&str> {
        p.rows.iter().map(|r| r.address.as_str()).collect()
    }

    #[test]
    fn usual_lists_are_understood() {
        for list in [
            "address,reason\na@x.test,left\n",
            "Reason;E-Mail\r\nleft;a@x.test\r\n",
            "\u{feff}EMAIL\treason\n a@x.test \tleft",
            "\"address\",\"reason\"\n\"a@x.test\",\"left\"\n\n",
        ] {
            let p = parse(list);
            assert_eq!(addresses(&p), ["a@x.test"], "{list}");
            assert_eq!((p.rows[0].reason.as_str(), p.refused), ("left", 0));
        }
        let p = parse("a@x.test\nB@x.test\n");
        assert_eq!(addresses(&p), ["a@x.test", "B@x.test"], "no header needed");
        assert_eq!(p.rows[0].reason, "import");
    }

    #[test]
    fn bad_lines_are_named_and_the_rest_is_taken() {
        let p = parse(
            "address,expires_at\n\
             a@x.test,\n\
             nobody,\n\
             b@x,\n\
             c@x.test,soon\n\
             d@x.test,2026-01-01\n\
             e f@x.test,\n\
             g@x.test,2027-01-01\n",
        );
        assert_eq!(addresses(&p), ["a@x.test", "g@x.test"]);
        let errors: Vec<_> = p
            .errors
            .iter()
            .map(|e| (e.line, e.reason.as_str()))
            .collect();
        assert_eq!(
            errors,
            [
                (3, "no address"),
                (4, "the domain is not valid"),
                (5, "expires_at is no date"),
                (6, "has expired already"),
                (7, "no valid address"),
            ]
        );
        assert_eq!(p.refused, 5);
        let p = parse_import(b"address\n\xff@x.test\nz@x.test\n\"a\0b\"@x.test", now()).unwrap();
        assert_eq!((addresses(&p), p.refused), (vec!["z@x.test"], 2));
        let long = format!("address\n{}", "bad\n".repeat(150));
        let p = parse(&long);
        assert_eq!((p.refused, p.errors.len()), (150, MAX_IMPORT_ERRORS));
    }

    #[test]
    fn what_is_no_list_is_refused_as_a_whole() {
        for list in ["", "address\n", "a@x.test,left\n", "name,phone\nx,1\n"] {
            assert!(parse_import(list.as_bytes(), now()).is_err(), "{list}");
        }
        let long = "a@x.test\n".repeat(MAX_IMPORT_LINES + 1);
        assert!(parse_import(long.as_bytes(), now()).is_err());
    }

    #[test]
    fn a_repeated_address_counts_once_and_lasts_longest() {
        let p = parse(
            "address,mailclass,expires_at\n\
             a@x.test,,2027-01-01\nA@x.test,,2028-01-01 10:30\na@x.test,,2027-06-01\n\
             a@x.test,bulk,\na@x.test,bulk,2027-01-01\n",
        );
        assert_eq!((p.rows.len(), p.repeated), (2, 3));
        let until = p.rows[0].expires_at.unwrap().to_rfc3339();
        assert_eq!(until, "2028-01-01T10:30:00+00:00");
        assert_eq!(p.rows[1].expires_at, None);
    }

    #[test]
    fn an_export_runs_no_formula_and_can_be_imported() {
        let entry = |address: &str, reason: &str| SuppressionEntry {
            id: uuid::Uuid::nil(),
            address: address.into(),
            mailclass: String::new(),
            reason: reason.into(),
            source: "manual".into(),
            expires_at: Some("2027-01-01T00:00:00Z".parse().unwrap()),
            created_at: now(),
        };
        let entries = [
            entry("=cmd|' /C calc'!A0@x.test", "a, \"b\"\nc"),
            entry("+tag@x.test", "'quoted"),
            entry("plain@x.test", "@SUM(A1)"),
        ];
        let text = export_lines(&entries, true).unwrap();
        let lines = String::from_utf8(text.clone()).unwrap();
        assert!(
            lines.contains("\n\"'+tag@x.test\",\"\",\"'quoted\","),
            "{lines}"
        );
        assert!(
            lines.contains("\n\"plain@x.test\",\"\",\"'@SUM(A1)\","),
            "{lines}"
        );
        let p = parse_import(&text, now()).unwrap();
        // The first is no usable address and has a line break.
        assert_eq!(addresses(&p), ["+tag@x.test", "plain@x.test"]);
        assert_eq!(p.rows[1].reason, "@SUM(A1)");
        assert_eq!(p.rows[1].expires_at, entries[2].expires_at);
    }
}
