//! Messages built from their parts (spec 035).

use iris_mta::mime::{address, build, complete, header_of, Attachment, Parts, Person};

fn person(email: &str, name: &str) -> Person {
    Person {
        email: email.into(),
        name: (!name.is_empty()).then(|| name.into()),
    }
}

fn parts() -> Parts {
    Parts {
        from: person("news@example.com", "Your Company"),
        to: vec![person("john@example.net", "John Doe")],
        subject: "this is the subject".into(),
        text: Some("text content".into()),
        html: Some("html <b>content</b>".into()),
        ..Parts::default()
    }
}

fn with_header(name: &str, value: &str) -> Parts {
    Parts {
        headers: vec![(name.into(), value.into())],
        ..parts()
    }
}

#[test]
fn an_ordinary_message() {
    let built = build(&parts()).unwrap();
    let m = &built.message;
    let is =
        |name: &str, value: &str| assert_eq!(header_of(m, name).as_deref(), Some(value), "{m}");
    is("From", "\"Your Company\" <news@example.com>");
    is("To", "\"John Doe\" <john@example.net>");
    is("Subject", "this is the subject");
    let id = built.message_id.unwrap();
    assert!(id.ends_with("@example.com"));
    is("Message-ID", &format!("<{id}>"));
    assert!(header_of(m, "Date").is_some());
    assert!(header_of(m, "Content-Type")
        .unwrap()
        .starts_with("multipart/alternative"));
    let (text, html) = (m.find("text/plain").unwrap(), m.find("text/html").unwrap());
    assert!(text < html, "the preferred version is last");
}

#[test]
fn only_one_version_needs_no_multipart() {
    let only = Parts {
        html: None,
        ..parts()
    };
    let m = build(&only).unwrap().message;
    assert!(header_of(&m, "Content-Type")
        .unwrap()
        .starts_with("text/plain"));
}

#[test]
fn names_and_texts_in_other_alphabets() {
    let p = Parts {
        from: person("news@example.com", "Новини"),
        subject: "Здравей".into(),
        text: Some("Здравей, свят".into()),
        html: None,
        ..parts()
    };
    let m = build(&p).unwrap().message;
    let headers = m.split("\r\n\r\n").next().unwrap();
    assert!(headers.is_ascii(), "{headers}");
    assert!(header_of(&m, "Subject").unwrap().starts_with("=?utf-8?b?"));
}

#[test]
fn headers_of_the_sender() {
    let built = build(&with_header("Message-ID", "<my@id>")).unwrap();
    assert_eq!(built.message_id.as_deref(), Some("<my@id>"));
    assert_eq!(built.message.matches("Message-ID").count(), 1);

    let m = build(&with_header("date", "Mon, 01 Jan 2024 10:00:00 +0000")).unwrap();
    assert_eq!(m.message.to_lowercase().matches("\r\ndate:").count(), 1);
    assert!(m.message.contains("2024"));

    let raw = "=?UTF-8?B?0Zc=?= a:b,\r\n\tc";
    let m = build(&with_header("X-Raw", raw)).unwrap().message;
    assert!(m.contains(&format!("X-Raw: {raw}\r\n")), "as given: {m}");

    let long = "words ".repeat(300);
    let m = build(&with_header("X-Long", &long)).unwrap().message;
    assert!(m.lines().all(|l| l.len() <= 998));
    assert!(build(&with_header("X-Long", &"x".repeat(1_200))).is_err());
}

#[test]
fn nothing_can_add_a_header() {
    let evil = "a\r\nBcc: victim@example.org";
    let mut all = vec![
        with_header("X-A", evil),
        with_header("X-A", "a\nBcc: victim@example.org"),
        with_header("X-A", "a\rBcc: victim@example.org"),
        with_header("X-A", "a\n \n b"),
        with_header("X-A\r\nBcc", "victim@example.org"),
        with_header("X A", "b"),
        with_header("", "b"),
    ];
    for name in [
        "From",
        "to",
        "CC",
        "Bcc",
        "Subject",
        "Content-Type",
        "MIME-Version",
    ] {
        all.push(with_header(name, "x"));
    }
    all.extend([
        Parts {
            subject: evil.into(),
            ..parts()
        },
        Parts {
            from: person("news@example.com", evil),
            ..parts()
        },
        Parts {
            to: vec![person("john@example.net", evil)],
            ..parts()
        },
        Parts {
            cc: vec![person("john@example.net\r\nBcc: v@example.org", "")],
            ..parts()
        },
        Parts {
            mailclass: Some(evil.into()),
            ..parts()
        },
        Parts {
            message_id_domain: Some("a.example>\r\nBcc: v@b".into()),
            ..parts()
        },
    ]);
    for (i, p) in all.iter().enumerate() {
        assert!(build(p).is_err(), "case {i}");
    }
}

#[test]
fn what_is_missing_is_named() {
    for (p, word) in [
        (
            Parts {
                subject: " ".into(),
                ..parts()
            },
            "subject",
        ),
        (
            Parts {
                to: vec![],
                ..parts()
            },
            "to",
        ),
        (
            Parts {
                text: None,
                html: Some(" ".into()),
                ..parts()
            },
            "html or text",
        ),
        (
            Parts {
                from: person("", ""),
                ..parts()
            },
            "email address",
        ),
        (
            Parts {
                text: None,
                html: None,
                amp_html: Some("x".into()),
                ..parts()
            },
            "html or text",
        ),
    ] {
        let error = build(&p).err().unwrap();
        assert!(error.message.contains(word), "{}", error.message);
    }
}

#[test]
fn the_mailclass_is_in_both_headers() {
    let classes = |m: &str| {
        ["X-Mail-Class", "X-GreenArrow-MailClass"].map(|h| {
            assert!(
                m.to_lowercase()
                    .matches(&format!("{}:", h.to_lowercase()))
                    .count()
                    <= 1
            );
            header_of(m, h)
        })
    };
    let both = [Some("trans".to_string()), Some("trans".to_string())];
    let field = Parts {
        mailclass: Some(" trans ".into()),
        ..with_header("x-mail-class", "other")
    };
    assert_eq!(classes(&build(&field).unwrap().message), both);
    let header = with_header("X-GreenArrow-MailClass", "trans");
    assert_eq!(classes(&build(&header).unwrap().message), both);
    assert_eq!(classes(&build(&parts()).unwrap().message), [None, None]);

    let mime =
        "From: a@example.com\r\nX-GreenArrow-MailClass: old\r\n folded\r\n\r\nx-mail-class: text";
    let m = complete(mime, Some("trans")).unwrap().message;
    assert_eq!(
        header_of(&m, "X-GreenArrow-MailClass").as_deref(),
        Some("trans")
    );
    assert!(!m.contains("old") && !m.contains("folded") && m.contains("x-mail-class: text"));
    let m = complete("X-GreenArrow-MailClass: trans\n\nhi", None)
        .unwrap()
        .message;
    assert_eq!(classes(&m), both);
    assert!(complete(mime, Some("a\nBcc: v@example.org")).is_err());
}

#[test]
fn a_complete_message_stays_as_it_is() {
    let built = complete(
        "From: a@example.com\r\nMessage-ID:\r\n <1@x>\r\n\r\nhi",
        None,
    )
    .unwrap();
    assert_eq!(
        built.message,
        "From: a@example.com\nMessage-ID:\n <1@x>\n\nhi\n"
    );
    assert_eq!(built.message_id.as_deref(), Some("1@x"));
    for no_id in [
        "From: a@example.com\n\nMessage-ID: <1@x>",
        "Message-ID: 1@x\n\n",
    ] {
        assert!(complete(no_id, None).unwrap().message_id.is_none());
    }
    assert!(complete(" \r\n", None).is_err());
}

fn picture() -> Attachment {
    Attachment {
        filename: "лого.png".into(),
        content_type: "image/png".into(),
        content: vec![0, 159, 146, 150],
        content_id: Some("logo@example.com".into()),
        ..Attachment::default()
    }
}

#[test]
fn attachments() {
    let p = Parts {
        amp_html: Some("<html amp4email></html>".into()),
        attachments: vec![
            picture(),
            Attachment {
                filename: "a.pdf".into(),
                content_type: "application/pdf".into(),
                content: b"%PDF".to_vec(),
                separate: true,
                ..Attachment::default()
            },
        ],
        ..parts()
    };
    let m = build(&p).unwrap().message;
    let order: Vec<_> = [
        "multipart/mixed",
        "multipart/related",
        "multipart/alternative",
        "text/plain",
        "text/x-amp-html",
        "text/html",
        "image/png",
        "application/pdf",
    ]
    .iter()
    .map(|kind| m.find(kind).unwrap_or_else(|| panic!("{kind}: {m}")))
    .collect();
    assert!(order.is_sorted(), "{order:?}\n{m}");
    for expected in [
        "Content-ID: <logo@example.com>",
        "AJ+Slg==",
        "JVBERg==",
        "Content-Disposition: inline;",
        "Content-Disposition: attachment; filename=\"a.pdf\"",
    ] {
        assert!(m.contains(expected), "{expected}: {m}");
    }
    assert!(m.is_ascii());
}

#[test]
fn attachments_are_checked() {
    let with = |a: Attachment| Parts {
        attachments: vec![a],
        ..parts()
    };
    let id = |id: &str, short_content_id| {
        build(&with(Attachment {
            content_id: Some(id.into()),
            short_content_id,
            ..picture()
        }))
    };
    assert!(id("<logo@example.com>", false).is_ok());
    assert!(id("logo", true).is_ok());
    for bad in ["logo", "", "a b@x", "a@", "a>\r\nX: y@b"] {
        assert!(id(bad, false).is_err(), "{bad:?}");
    }
    for bad in [
        Attachment {
            filename: " ".into(),
            ..picture()
        },
        Attachment {
            filename: "a\r\nX: y".into(),
            ..picture()
        },
        Attachment {
            content_type: "nonsense".into(),
            ..picture()
        },
        Attachment {
            content_type: "a/b\r\nX: y".into(),
            ..picture()
        },
    ] {
        assert!(build(&with(bad)).is_err());
    }
}

#[test]
fn empty_and_doubtful_values() {
    for name in ["Message-ID", "Date"] {
        let m = build(&with_header(name, " ")).unwrap().message;
        assert!(!header_of(&m, name).unwrap().trim().is_empty(), "{name}");
    }
    let tab = Parts {
        subject: "Invoice\t42".into(),
        ..parts()
    };
    let m = build(&tab).unwrap().message;
    assert_eq!(header_of(&m, "Subject").as_deref(), Some("Invoice 42"));
    assert!(complete("From: a@x.com\nfrom : b@y.com\n\nhi", None).is_err());
    assert!(complete("From: a@x.com\n\nFrom: b@y.com\n", None).is_ok());
}

#[test]
fn needless_quotes_do_not_hide_an_address() {
    for (given, shown) in [
        ("\"stop\"@example.net", "stop@example.net"),
        ("\"a.b\"@example.net", "a.b@example.net"),
        ("\"a b\"@example.net", "\"a b\"@example.net"),
        ("a@example.net", "a@example.net"),
    ] {
        assert_eq!(address(given).unwrap().to_string(), shown);
    }
}
