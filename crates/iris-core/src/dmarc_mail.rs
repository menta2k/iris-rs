//! Find the DMARC aggregate report inside a mail message.
//!
//! Receivers send the report as an attachment: gzip, a zip archive with one member, or
//! plain XML. Anybody can send such mail, so everything that is unpacked has a limit.

use std::io::Read;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;

use crate::error::DomainError;

/// The largest report, unpacked. Real ones stay far below it.
pub const MAX_REPORT_BYTES: usize = 20 * 1024 * 1024;

/// How many encoded parts of one message are unpacked. A report has one attachment, and
/// unpacking costs time that a sender of many parts must not be able to take.
const MAX_PARTS: usize = 4;

const GZIP: &[u8] = &[0x1f, 0x8b];
const ZIP: &[u8] = b"PK\x03\x04";
const ZIP_HEADER: usize = 30;

/// The XML of the aggregate report in a raw message, if it carries one.
#[must_use]
pub fn dmarc_report_xml(raw: &str) -> Option<String> {
    encoded_parts(raw)
        .into_iter()
        .take(MAX_PARTS)
        .filter_map(|part| B64.decode(part).ok())
        .filter_map(|bytes| inflate_report(&bytes).ok())
        .find(|xml| is_report(xml))
        .or_else(|| plain_report(raw))
}

fn is_report(xml: &str) -> bool {
    xml.contains("<feedback") && xml.contains("<report_metadata")
}

/// A report that was sent as text, not as an attachment.
fn plain_report(raw: &str) -> Option<String> {
    let start = raw.find("<?xml").or_else(|| raw.find("<feedback"))?;
    let end = raw[start..].find("</feedback>")? + start + "</feedback>".len();
    let xml = &raw[start..end];
    (xml.len() <= MAX_REPORT_BYTES && is_report(xml)).then(|| xml.to_string())
}

/// The bodies of the parts that say they are base64, without their line breaks.
fn encoded_parts(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut in_headers, mut encoded, mut body) = (true, false, String::new());
    for line in raw.lines() {
        if line.starts_with("--") {
            if encoded && !body.is_empty() {
                parts.push(std::mem::take(&mut body));
            }
            (in_headers, encoded) = (true, false);
            body.clear();
        } else if in_headers {
            if line.trim().is_empty() {
                in_headers = false;
            } else {
                let lower = line.to_ascii_lowercase();
                encoded |=
                    lower.starts_with("content-transfer-encoding:") && lower.contains("base64");
            }
        } else if encoded {
            body.push_str(line.trim());
        }
    }
    if encoded && !body.is_empty() {
        parts.push(body);
    }
    parts
}

/// Unpack a report attachment: gzip, a zip archive (its first member), or already XML.
///
/// # Errors
/// A validation error if it cannot be unpacked or is larger than [`MAX_REPORT_BYTES`].
pub fn inflate_report(bytes: &[u8]) -> Result<String, DomainError> {
    let data = if bytes.starts_with(GZIP) {
        bounded(flate2::read::GzDecoder::new(bytes))?
    } else if bytes.starts_with(ZIP) {
        unzip_first(bytes)?
    } else if bytes.len() > MAX_REPORT_BYTES {
        return Err(too_large());
    } else {
        bytes.to_vec()
    };
    Ok(String::from_utf8_lossy(&data).into_owned())
}

fn too_large() -> DomainError {
    DomainError::validation("report is larger than the limit")
}

fn bounded(reader: impl Read) -> Result<Vec<u8>, DomainError> {
    let mut out = Vec::new();
    let limit = u64::try_from(MAX_REPORT_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| DomainError::validation(format!("unpack report: {e}")))?;
    if out.len() > MAX_REPORT_BYTES {
        return Err(too_large());
    }
    Ok(out)
}

fn le16(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

/// The first member of a zip archive, read from its local header.
fn unzip_first(bytes: &[u8]) -> Result<Vec<u8>, DomainError> {
    let cut = || DomainError::validation("zip archive is cut off");
    if bytes.len() < ZIP_HEADER {
        return Err(cut());
    }
    let start = ZIP_HEADER + le16(bytes, 26) + le16(bytes, 28);
    let data = bytes.get(start..).ok_or_else(cut)?;
    match le16(bytes, 8) {
        // Deflate ends by itself, so the sizes (which may be absent here) are not needed.
        8 => bounded(flate2::read::DeflateDecoder::new(data)),
        0 => {
            let size = u32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
            let size = usize::try_from(size).map_err(|_| too_large())?;
            if size > MAX_REPORT_BYTES {
                return Err(too_large());
            }
            data.get(..size).map(<[u8]>::to_vec).ok_or_else(cut)
        }
        other => Err(DomainError::validation(format!(
            "zip method {other} is not supported"
        ))),
    }
}
