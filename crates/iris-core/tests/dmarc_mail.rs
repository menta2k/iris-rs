//! A DMARC aggregate report arrives as mail with a packed attachment.

use std::io::Write;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::dmarc_mail::{dmarc_report_xml, inflate_report, MAX_REPORT_BYTES};

const XML: &str = "<?xml version=\"1.0\"?><feedback><report_metadata><org_name>example.net</org_name>\
<report_id>r-1</report_id></report_metadata><policy_published><domain>example.com</domain>\
</policy_published><record><row><source_ip>192.0.2.1</source_ip><count>3</count></row></record></feedback>";

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// A zip archive with one member, as report senders make it.
fn zip(data: &[u8], stored: bool) -> Vec<u8> {
    let body = if stored {
        data.to_vec()
    } else {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    };
    let name = b"report.xml";
    let mut out = b"PK\x03\x04".to_vec();
    out.extend([20, 0, 0, 0]);
    out.extend(if stored { [0u8, 0] } else { [8u8, 0] });
    out.extend([0; 8]);
    out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
    out.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
    out.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
    out.extend([0, 0]);
    out.extend(name);
    out.extend(body);
    out
}

fn wrapped(bytes: &[u8]) -> String {
    let b64 = B64.encode(bytes);
    b64.as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn multipart(attachment: &[u8], kind: &str) -> String {
    format!(
        "From: noreply-dmarc-support@example.net\r\nTo: dmarc@bounce.example.com\r\n\
Subject: Report domain: example.com\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\npreamble\r\n--b1\r\n\
Content-Type: text/plain\r\n\r\nThis is an aggregate report.\r\n--b1\r\n\
Content-Type: {kind}; name=\"report\"\r\nContent-Transfer-Encoding: BASE64\r\n\
Content-Disposition: attachment\r\n\r\n{}\r\n--b1--\r\n",
        wrapped(attachment)
    )
}

#[test]
fn a_gzip_attachment_is_unpacked() {
    let mail = multipart(&gzip(XML.as_bytes()), "application/gzip");
    assert_eq!(dmarc_report_xml(&mail).as_deref(), Some(XML));
}

#[test]
fn a_zip_attachment_is_unpacked() {
    for stored in [false, true] {
        let mail = multipart(&zip(XML.as_bytes(), stored), "application/zip");
        assert_eq!(
            dmarc_report_xml(&mail).as_deref(),
            Some(XML),
            "stored={stored}"
        );
    }
}

#[test]
fn a_message_that_is_only_the_attachment_is_unpacked() {
    let mail = format!(
        "From: a@example.net\r\nContent-Type: application/gzip\r\n\
Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        wrapped(&gzip(XML.as_bytes()))
    );
    assert_eq!(dmarc_report_xml(&mail).as_deref(), Some(XML));
}

#[test]
fn a_report_as_plain_text_is_found() {
    let mail = format!("From: a@example.net\r\nContent-Type: text/xml\r\n\r\n{XML}\r\n");
    assert_eq!(dmarc_report_xml(&mail).as_deref(), Some(XML));
}

#[test]
fn other_mail_is_not_a_report() {
    let bounce = "From: MAILER-DAEMON@example.net\r\nContent-Type: multipart/report; boundary=\"x\"\r\n\r\n\
--x\r\nContent-Type: message/delivery-status\r\n\r\nFinal-Recipient: rfc822; a@example.com\r\nStatus: 5.1.1\r\n--x--\r\n";
    assert_eq!(dmarc_report_xml(bounce), None);
    let other = multipart(&gzip(b"just some text"), "application/gzip");
    assert_eq!(dmarc_report_xml(&other), None);
    let broken = multipart(b"\x1f\x8bnot really gzip", "application/gzip");
    assert_eq!(dmarc_report_xml(&broken), None);
    assert_eq!(dmarc_report_xml(""), None);
}

#[test]
fn an_attachment_that_unpacks_too_large_is_refused() {
    let huge = vec![b' '; MAX_REPORT_BYTES + 1];
    assert!(inflate_report(&gzip(&huge)).is_err());
    assert!(inflate_report(&zip(&huge, false)).is_err());
    let mail = multipart(&gzip(&huge), "application/gzip");
    assert_eq!(dmarc_report_xml(&mail), None);
}

#[test]
fn a_cut_off_zip_is_refused() {
    assert!(inflate_report(b"PK\x03\x04short").is_err());
    let mut z = zip(XML.as_bytes(), true);
    z.truncate(z.len() - 5);
    assert!(inflate_report(&z).is_err());
}

#[test]
fn only_the_first_parts_of_a_message_are_unpacked() {
    let filler = "--b1\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n".repeat(4);
    let mail =
        multipart(&gzip(XML.as_bytes()), "application/gzip").replacen("--b1\r\n", &filler, 1);
    assert_eq!(dmarc_report_xml(&mail), None);
}

#[test]
fn a_complaint_is_recognised_and_names_its_return_addresses() {
    let arf = "Content-Type: multipart/report; report-type=feedback-report; boundary=\"x\"\r\n\r\n--x\r\n\
Content-Type: message/feedback-report\r\n\r\nFeedback-Type: abuse\r\nUser-Agent: Example/1\r\n\
Original-Mail-From: <b+aa.m1@bounce.example.com>\r\n--x\r\nContent-Type: message/rfc822\r\n\r\n\
Return-Path: <b+bb.m2@bounce.example.com>\r\nSubject: hi\r\n--x--\r\n";
    assert!(iris_core::is_complaint(arf));
    assert_eq!(
        iris_core::complaint_return_paths(arf),
        vec!["b+aa.m1@bounce.example.com", "b+bb.m2@bounce.example.com"]
    );
    assert!(!iris_core::is_complaint(
        "Final-Recipient: rfc822; a@b.example\r\nStatus: 5.1.1\r\n"
    ));
    assert!(!iris_core::is_complaint(
        "Subject: Feedback-Type: abuse\r\n\r\nhello feedback-report\r\n"
    ));
}
