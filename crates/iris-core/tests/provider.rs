//! Spec 013: which provider runs a mailbox.

use iris_core::Provider;

/// Server names and domains as seen in DNS.
const KNOWN: &[(&str, &str, &str)] = &[
    ("google", "gmail-smtp-in.l.google.com", "gmail.com"),
    ("google", "alt4.aspmx.l.google.com", "company.example"),
    ("google", "smtp.google.com", "company.example"),
    ("google", "aspmx3.googlemail.com", "company.example"),
    (
        "microsoft",
        "outlook-com.olc.protection.outlook.com",
        "outlook.com",
    ),
    (
        "microsoft",
        "hotmail-com.olc.protection.outlook.com",
        "hotmail.co.uk",
    ),
    (
        "microsoft",
        "company-example.mail.protection.outlook.com",
        "company.example",
    ),
    (
        "microsoft",
        "company-example.a-v1.mx.microsoft",
        "company.example",
    ),
    ("yahoo", "mta7.am0.yahoodns.net", "yahoo.com"),
    ("yahoo", "mx-eu.mail.am0.yahoodns.net", "yahoo.de"),
    ("yahoo", "mx-aol.mail.gm0.yahoodns.net", "aol.com"),
    ("apple", "mx01.mail.icloud.com", "icloud.com"),
    ("apple", "mx02.mail.icloud.com", "me.com"),
    ("united-internet", "mx00.gmx.net", "gmx.de"),
    ("united-internet", "mx-ha02.web.de", "web.de"),
    ("mail-ru", "mxs.mail.ru", "inbox.ru"),
    ("yandex", "mx.yandex.ru", "ya.ru"),
    ("proton", "mailsec.protonmail.ch", "proton.me"),
    ("zoho", "mx2.zoho.eu", "company.example"),
    ("comcast", "mx1.mxge.comcast.net", "comcast.net"),
    ("telekom", "mx00.t-online.de", "t-online.de"),
    ("orange", "smtp-in.orange.fr", "wanadoo.fr"),
    ("abv", "mx1.abv.bg", "abv.bg"),
    ("mail-bg", "mx.mail.bg", "mail.bg"),
    ("seznam", "mx1.seznam.cz", "seznam.cz"),
    ("tencent", "mx3.qq.com", "qq.com"),
    ("netease", "163mx01.mxmail.netease.com", "163.com"),
    (
        "mimecast",
        "eu-smtp-inbound-1.mimecast.com",
        "company.example",
    ),
    ("proofpoint", "mxa-001.pphosted.com", "company.example"),
];

#[test]
fn the_receiving_server_decides() {
    for (want, server, domain) in KNOWN {
        let got = Provider::of(Some(server), None, Some(domain));
        assert_eq!(got.key(), *want, "{server}");
    }
    // The server wins over the domain, and other names do not match by accident.
    let hosted = Provider::of(Some("mx.company.example"), None, Some("gmail.com"));
    assert_eq!(hosted.key(), "other");
    let fake = Provider::of(Some("google.com.evil.example"), None, None);
    assert_eq!(fake.key(), "other");
    assert_eq!(
        Provider::of(Some("notgoogle.com"), None, None).key(),
        "other"
    );
}

#[test]
fn without_a_connection_the_mail_servers_of_the_domain_decide() {
    for (site, want) in [
        (
            "v1->(alt1|alt2|alt3|alt4).aspmx.l.google.com@smtp_client",
            "google",
        ),
        ("v1->(mx1.x.example|mx2.zoho.com)@smtp_client", "zoho"),
        ("v1->mx.sink.test@smtp_client", "other"),
        ("v1->abv.bg@lua:make.iris_route_0", "internal"),
        ("v1->x@maildir:/var/mail", "internal"),
    ] {
        assert_eq!(
            Provider::of(None, Some(site), Some("a.example")).key(),
            want,
            "{site}"
        );
    }
    let lua = Provider::of(
        Some("lua via make.x"),
        Some("v->abv.bg@lua:make.x"),
        Some("abv.bg"),
    );
    assert_eq!(lua.key(), "internal", "not sent to a mailbox provider");
}

#[test]
fn otherwise_the_domain_decides() {
    for (domain, want) in [
        ("GMail.com", "google"),
        ("yahoo.co.uk", "yahoo"),
        ("yahoo.fr", "yahoo"),
        ("hotmail.com.tr", "microsoft"),
        ("live.nl", "microsoft"),
        ("outlook.com.br", "microsoft"),
        ("live.xyz", "other"),
        ("yahoo.shop.example", "other"),
        ("company.example", "other"),
        ("", "other"),
    ] {
        assert_eq!(
            Provider::of(None, None, Some(domain)).key(),
            want,
            "{domain}"
        );
    }
    assert_eq!(Provider::of(None, Some(""), None).key(), "other");
}

#[test]
fn every_key_leads_back_to_its_provider() {
    let mut keys = std::collections::HashSet::new();
    for p in Provider::all() {
        assert_eq!(Provider::from_key(p.key()), Some(p));
        assert!(keys.insert(p.key()) && !p.name().is_empty());
    }
    assert_eq!(Provider::from_key("nobody"), None);
}

#[test]
fn a_log_record_has_its_provider() {
    let record = serde_json::json!({
        "id": "m", "type": "Delivery", "recipient": "a@company.example",
        "site": "v1->(alt1|alt2).aspmx.l.google.com@smtp_client",
        "peer_address": { "name": "alt1.aspmx.l.google.com.", "addr": "192.0.2.1" },
    });
    let provider = iris_core::parse_record(&record).unwrap().provider;
    assert_eq!(provider.as_deref(), Some("google"));
    // On reception the peer is the client that sent it to us.
    let reception = serde_json::json!({
        "id": "m", "type": "Reception", "recipient": "a@gmail.com", "site": "",
        "peer_address": { "name": "mx.zoho.com", "addr": "192.0.2.1" },
    });
    let provider = iris_core::parse_record(&reception).unwrap().provider;
    assert_eq!(provider.as_deref(), Some("google"));
}
