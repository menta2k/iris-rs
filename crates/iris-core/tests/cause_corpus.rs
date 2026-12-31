//! Spec 037 SC-003: answers as the large providers and the usual servers give them, with
//! the cause each must get. Those marked `seen` were met on a production installation; the
//! others are the formats these servers use.

use iris_core::cause::{recognise, Cause};
use Cause::{
    Content, DomainMissing, MailboxDisabled, MailboxFull, MailboxMissing, SenderBlocked, Temporary,
    Unknown,
};

const CORPUS: &[(&str, Cause)] = &[
    // Domain does not exist.
    ("451 4.4.4 KumoMTA internal: gone.example error while inserting into ready queue: failed to resolve queue gone.example: MX lookup for gone.example failed after 9.403425ms: NXDOMAIN", DomainMissing), // seen
    ("556 5.1.10 Recipient address has null MX", DomainMissing),
    ("550 5.1.2 Host or domain name not found. Name service error for name=exmaple.com type=A: Host not found", DomainMissing),
    ("550 5.1.2 Bad destination system address", DomainMissing),
    ("554 5.4.4 Unable to route: no mail hosts for domain", DomainMissing),
    ("550 Domain not found", DomainMissing),
    ("550 5.1.2 iris: domain gone.example does not exist", DomainMissing),
    ("556 5.1.10 iris: domain example.com accepts no mail", DomainMissing),
    // Mailbox does not exist.
    ("550-5.1.1 The email account that you tried to reach does not exist. Please try double-checking the recipient's email address for typos or unnecessary spaces. For more information, go to https://support.google.com/mail/?p=NoSuchUser - gsmtp", MailboxMissing),
    ("550 5.1.1 <a@b.test>: Recipient address rejected: User unknown in virtual mailbox table", MailboxMissing),
    ("550 5.5.0 Requested action not taken: mailbox unavailable (S2017062302).", MailboxMissing),
    ("550 5.4.1 Recipient address rejected: Access denied. [AM4PEPF00027A6C.eurprd04.prod.outlook.com]", MailboxMissing),
    ("550 5.1.10 RESOLVER.ADR.RecipientNotFound; Recipient not found by SMTP address lookup", MailboxMissing),
    ("552 1 Requested mail action aborted, mailbox not found", MailboxMissing),
    ("554 delivery error: dd This user doesn't have a yahoo.com account (x@yahoo.com) [0] - mta1.mail.ne1.yahoo.com", MailboxMissing),
    ("550 5.1.1 User unknown", MailboxMissing),
    ("550 No such user here", MailboxMissing),
    ("550 5.1.1 Mailbox does not exist", MailboxMissing),
    ("550 Unknown user a@b.test", MailboxMissing),
    ("551 5.1.6 Recipient has moved", MailboxMissing),
    ("550 5.1.3 Bad destination mailbox address syntax", MailboxMissing),
    ("550 Invalid recipient <a@b.test>", MailboxMissing),
    ("550 Unrouteable address", MailboxMissing),
    ("550 5.7.1 <a@b.test>... No such user", MailboxMissing),
    // Mailbox full.
    ("452 4.2.2 The recipient's inbox is out of storage space. Please direct the recipient to https://support.google.com/mail/?p=OverQuotaTemp - gsmtp", MailboxFull), // seen
    ("552-5.2.2 The recipient's inbox is out of storage space and inactive. Please direct the recipient to https://support.google.com/mail/?p=OverQuotaPerm - gsmtp", MailboxFull),
    ("554 5.2.2 mailbox full; STOREDRV.Deliver.Exception:QuotaExceededException", MailboxFull),
    ("552 5.2.2 Mailbox full", MailboxFull),
    ("552 Mailbox quota exceeded", MailboxFull),
    ("452 4.2.2 Over quota", MailboxFull),
    ("550 5.2.2 User over quota", MailboxFull),
    ("552 Requested mail action aborted: exceeded storage allocation", MailboxFull),
    ("554 5.2.2 The email account that you tried to reach is over quota", MailboxFull),
    ("450 4.2.2 <a@b.test>: Recipient address rejected: Mailbox is full", MailboxFull),
    // Mailbox disabled.
    ("550-5.2.1 The email account that you tried to reach is inactive. For more information, go to https://support.google.com/mail/?p=DisabledUser - gsmtp", MailboxDisabled),
    ("550 5.2.1 The email account that you tried to reach is disabled.", MailboxDisabled),
    ("554 delivery error: dd Sorry your message to a@yahoo.com cannot be delivered. This account has been disabled or discontinued [#102]. - mta.mail.yahoo.com", MailboxDisabled),
    ("554 30 Sorry, your message to a@b.test cannot be delivered. This mailbox is disabled (554.30).", MailboxDisabled),
    ("550 5.2.1 Mailbox disabled, not accepting messages", MailboxDisabled),
    ("550 Account is disabled", MailboxDisabled),
    // A policy code does not say whose account: never the recipient's fault.
    ("550 5.7.1 This account has been suspended", Content),
    // Refused as spam or by policy.
    ("554 5.7.1 This message does not meet our delivery requirements", Content), // seen
    ("550-5.7.1 Our system has detected that this message is likely unsolicited mail. To reduce the amount of spam sent to Gmail, this message has been blocked.", Content),
    ("554 5.7.1 Message rejected as spam by Content Filtering.", Content),
    ("550 5.7.1 Message content rejected", Content),
    ("554 Message refused: virus found", Content),
    ("550 High probability of spam", Content),
    ("550 5.7.1 Relaying denied", Content),
    ("552 5.3.4 Message size exceeds fixed maximum message size", Content),
    // Our IP or domain is blocked.
    ("550 5.7.1 Service unavailable, Client host [203.0.113.5] blocked using Spamhaus. To request removal from this list see https://www.spamhaus.org/query/ip/203.0.113.5 (AS3130).", SenderBlocked),
    ("550 5.7.1 Unfortunately, messages from [203.0.113.5] weren't sent. Please contact your Internet service provider since part of their network is on our block list (S3140).", SenderBlocked),
    ("421 4.7.0 [TSS04] Messages from 203.0.113.5 temporarily deferred due to unexpected volume or user complaints - 4.16.55.1; see https://postmaster.yahooinc.com/error-codes", SenderBlocked),
    ("421-4.7.28 Gmail has detected an unusual rate of unsolicited mail originating from your IP address. To protect our users from spam, mail sent from your IP address has been temporarily rate limited.", SenderBlocked),
    ("550-5.7.26 This mail has been blocked because the sender is unauthenticated. Gmail requires all senders to authenticate with either SPF or DKIM.", SenderBlocked),
    ("550-5.7.25 The IP address sending this message does not have a PTR record setup, or the corresponding forward DNS entry does not point to the sending IP.", SenderBlocked),
    ("554 5.7.1 Service unavailable; Client host [203.0.113.5] blocked using zen.spamhaus.org", SenderBlocked),
    ("550 5.7.1 Email rejected per DMARC policy for example.com", SenderBlocked),
    ("553 5.7.1 Sender address rejected: not owned by user", SenderBlocked),
    ("554 Your IP 203.0.113.5 is blacklisted", SenderBlocked),
    ("550 5.7.509 Access denied, sending domain example.com does not pass DMARC verification and has a DMARC policy of reject.", SenderBlocked),
    // Temporary.
    ("451 4.7.1 Greylisted, please try again later", Temporary), // seen
    ("451 4.4.4 KumoMTA internal: no sources for provider.example pool=`default` are eligible for selection at this time", Temporary), // seen
    ("450 4.2.1 The user you are trying to contact is receiving mail at a rate that prevents additional messages from being delivered.", Temporary),
    ("421 4.3.2 Service not available, closing transmission channel", Temporary),
    ("452 4.5.3 Too many recipients", Temporary),
    ("451 4.3.0 Temporary server error. Please try again later", Temporary),
    ("450 4.1.1 <a@b.test>: Recipient address rejected: User unknown in local recipient table", Temporary),
    ("421 Too many connections from your host", Temporary),
    ("451 4.4.2 Timeout waiting for data", Temporary),
    ("452 4.3.1 Insufficient system storage", Temporary),
    ("551 Next delivery time would be 40s after creation, which exceeds max_age=40s", Temporary),
    // Says nothing.
    ("550 Requested action not taken", Unknown),
    ("554 Transaction failed", Unknown),
    ("550 5.0.0 Rejected", Unknown),
    ("", Unknown),
];

#[test]
fn every_answer_gets_its_cause() {
    assert!(CORPUS.len() >= 60);
    let wrong: Vec<_> = CORPUS
        .iter()
        .filter(|(answer, cause)| recognise(answer) != *cause)
        .map(|(answer, cause)| {
            format!(
                "{cause:?} expected, {:?} found: {answer}",
                recognise(answer)
            )
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The address the mail went to is not a reason.
#[test]
fn the_address_decides_nothing() {
    for answer in [
        "550 5.1.1 <spam-quota-blocked@disabled.test>: Recipient address rejected: User unknown",
        "550 no such user: blocked.spam@quota.test",
    ] {
        assert_eq!(recognise(answer), MailboxMissing, "{answer}");
    }
}

/// Only what is the recipient's own state may suppress them.
#[test]
fn only_the_recipients_state_can_suppress() {
    let can: Vec<_> = Cause::ALL
        .into_iter()
        .filter(|c| c.can_suppress())
        .collect();
    assert_eq!(
        can,
        [DomainMissing, MailboxMissing, MailboxFull, MailboxDisabled]
    );
    for (answer, cause) in CORPUS {
        if matches!(cause, SenderBlocked | Content) {
            assert!(!recognise(answer).can_suppress(), "{answer}");
        }
    }
}

/// Only our own name lookup proves that a whole domain is gone; another server's word
/// is about the address it was asked for.
#[test]
fn only_our_own_lookup_proves_a_missing_domain() {
    use iris_core::cause::proves_missing_domain;
    for (answer, proven) in [
        ("451 4.4.4 KumoMTA internal: gone.example error while inserting into ready queue: failed to resolve queue gone.example: MX lookup for gone.example failed after 9.4ms: NXDOMAIN", true),
        // Our refusal at submission needs no entry, and another Iris may say the same.
        ("550 5.1.2 iris: domain gone.example does not exist", false),
        ("550 5.1.2 Host or domain name not found", false),
        ("550 Domain not found NXDOMAIN", false),
        ("550 5.1.1 User unknown", false),
        // About another name than the recipient's domain, such as a smart host.
        ("451 4.4.4 failed to resolve queue relay.example: MX lookup for relay.example failed after 1ms: NXDOMAIN", false),
        ("451 4.4.4 MX lookup for notgone.example failed after 1ms: NXDOMAIN", false),
    ] {
        assert_eq!(proves_missing_domain(answer, "Gone.Example"), proven, "{answer}");
    }
}

/// Found in review: a policy code (x.7.y) is about the sender or the message. Words that
/// elsewhere describe a recipient must not turn it into the recipient's fault.
#[test]
fn a_policy_refusal_is_never_taken_for_a_bad_recipient() {
    for (answer, cause) in [
        (
            "550 5.7.1 <mail.us.test>: Helo command rejected: Host not found",
            SenderBlocked,
        ),
        (
            "550 5.7.1 SPF record for us.test does not exist",
            SenderBlocked,
        ),
        ("554 5.7.1 Sending is disabled for your account", Content),
        ("550 5.7.1 Sender domain does not exist", SenderBlocked),
        ("550 5.7.1 Your message was blocked", Content),
        (
            "550 5.7.23 The message was rejected because of Sender Policy Framework violation",
            SenderBlocked,
        ),
        ("550 5.7.20 No passing DKIM signature found", SenderBlocked),
        (
            "451 4.7.0 Sending quota exceeded, try again later",
            Temporary,
        ),
        (
            "452 4.3.1 Insufficient system storage, quota of the server reached",
            Temporary,
        ),
        (
            "550 5.7.1 Access denied, the domain does not exist in our records",
            Content,
        ),
        // What names the recipient plainly is still believed.
        ("550 5.7.1 <a@b.test>... No such user", MailboxMissing),
        ("452 4.2.2 Over quota", MailboxFull),
        ("452 Mailbox full", MailboxFull),
    ] {
        assert_eq!(recognise(answer), cause, "{answer}");
        assert!(!matches!(cause, SenderBlocked | Content | Temporary) || !cause.can_suppress());
    }
}

#[test]
fn a_cause_has_a_stable_name() {
    for cause in Cause::ALL {
        assert_eq!(Cause::parse(cause.as_str()), Some(cause));
        assert!(!cause.label().is_empty());
    }
    assert_eq!(MailboxFull.as_str(), "mailbox_full");
    assert_eq!(Cause::parse("nonsense"), None);
}
