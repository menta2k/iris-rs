//! Mailbox providers: companies that run mailboxes for many domains (spec 013).

/// One row of [`PROVIDERS`].
#[derive(Debug)]
struct Entry {
    key: &'static str,
    name: &'static str,
    /// Ends of the names of its mail servers.
    servers: &'static [&'static str],
    /// Its own mail domains. `yahoo.*` stands for `yahoo.com`, `yahoo.de`, `yahoo.co.uk`…
    domains: &'static [&'static str],
}

const fn entry(
    key: &'static str,
    name: &'static str,
    servers: &'static [&'static str],
    domains: &'static [&'static str],
) -> Entry {
    Entry {
        key,
        name,
        servers,
        domains,
    }
}

/// Mail that is not sent to a mail server: own inbound routes and bounce handling.
const INTERNAL: usize = 0;
const OTHER: usize = 1;

/// Maintained by hand. The keys are stored, so they must not change.
#[rustfmt::skip]
static PROVIDERS: &[Entry] = &[
    entry("internal", "Own routes", &[], &[]),
    entry("other", "Other", &[], &[]),
    entry("google", "Google", &["google.com", "googlemail.com"], &["gmail.com", "googlemail.com"]),
    entry("microsoft", "Microsoft",
        &["protection.outlook.com", "mx.microsoft", "hotmail.com", "outlook.com"],
        &["outlook.*", "hotmail.*", "live.*", "msn.com"]),
    entry("yahoo", "Yahoo and AOL", &["yahoodns.net"],
        &["yahoo.*", "ymail.com", "rocketmail.com", "aol.*", "aim.com", "verizon.net", "att.net",
          "sbcglobal.net", "bellsouth.net", "sky.com"]),
    entry("apple", "Apple", &["mail.icloud.com"], &["icloud.com", "me.com", "mac.com"]),
    entry("united-internet", "GMX and WEB.DE", &["gmx.net", "web.de", "mx00.mail.com", "mx01.mail.com"],
        &["gmx.*", "web.de", "mail.com", "caramail.com"]),
    entry("ionos", "IONOS", &["kundenserver.de", "ionos.com", "1and1.com"], &[]),
    entry("telekom", "Telekom", &["t-online.de"], &["t-online.de", "magenta.de"]),
    entry("mail-ru", "Mail.ru", &["mail.ru"], &["mail.ru", "inbox.ru", "list.ru", "bk.ru"]),
    entry("yandex", "Yandex", &["yandex.ru", "yandex.net"], &["yandex.*", "ya.ru"]),
    entry("rambler", "Rambler", &["rambler.ru"], &["rambler.ru", "lenta.ru"]),
    entry("proton", "Proton", &["protonmail.ch"], &["protonmail.com", "protonmail.ch", "proton.me", "pm.me"]),
    entry("zoho", "Zoho", &["zoho.com", "zoho.eu", "zoho.in"], &["zoho.*", "zohomail.*"]),
    entry("fastmail", "Fastmail", &["messagingengine.com"], &["fastmail.com", "fastmail.fm"]),
    entry("comcast", "Comcast", &["comcast.net"], &["comcast.net", "xfinity.com"]),
    entry("charter", "Charter", &["charter.net", "rr.com"], &["charter.net", "spectrum.net", "rr.com"]),
    entry("cox", "Cox", &["cox.net"], &["cox.net"]),
    entry("orange", "Orange", &["orange.fr"], &["orange.fr", "wanadoo.fr"]),
    entry("free", "Free", &["free.fr"], &["free.fr"]),
    entry("sfr", "SFR", &["sfr.fr"], &["sfr.fr", "neuf.fr"]),
    entry("laposte", "La Poste", &["laposte.net"], &["laposte.net"]),
    entry("libero", "Libero", &["libero.it", "italiaonline.it"], &["libero.it", "virgilio.it", "iol.it"]),
    entry("aruba", "Aruba", &["aruba.it"], &["aruba.it"]),
    entry("seznam", "Seznam", &["seznam.cz"], &["seznam.cz", "email.cz", "post.cz"]),
    entry("wp", "WP and o2", &["wp.pl", "o2.pl", "tlen.pl"], &["wp.pl", "o2.pl", "tlen.pl"]),
    entry("onet", "Onet", &["onet.pl", "onet.eu"], &["onet.pl", "op.pl", "onet.eu", "poczta.onet.pl"]),
    entry("interia", "Interia", &["interia.pl"], &["interia.pl", "interia.eu"]),
    entry("abv", "ABV", &["abv.bg"], &["abv.bg", "gyuvetch.bg"]),
    entry("mail-bg", "Mail.bg", &["mail.bg"], &["mail.bg"]),
    entry("dir-bg", "Dir.bg", &["dir.bg"], &["dir.bg"]),
    entry("tencent", "Tencent", &["qq.com"], &["qq.com", "foxmail.com"]),
    entry("netease", "NetEase", &["netease.com"], &["163.com", "126.com", "yeah.net"]),
    entry("naver", "Naver", &["naver.com"], &["naver.com"]),
    entry("rackspace", "Rackspace", &["emailsrvr.com"], &[]),
    entry("godaddy", "GoDaddy", &["secureserver.net"], &[]),
    entry("ovh", "OVH", &["ovh.net", "ovh.ca"], &[]),
    entry("amazon", "Amazon", &["amazonaws.com", "awsapps.com"], &[]),
    entry("mimecast", "Mimecast", &["mimecast.com", "mimecast.co.za"], &[]),
    entry("proofpoint", "Proofpoint", &["pphosted.com", "ppe-hosted.com"], &[]),
    entry("barracuda", "Barracuda", &["barracudanetworks.com"], &[]),
    entry("cisco", "Cisco", &["iphmx.com"], &[]),
    entry("hornetsecurity", "Hornetsecurity", &["hornetsecurity.com", "antispameurope.com"], &[]),
];

/// A known provider, "Other" or this installation itself.
#[derive(Clone, Copy)]
pub struct Provider(&'static Entry);

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.key)
    }
}

impl PartialEq for Provider {
    fn eq(&self, other: &Self) -> bool {
        self.0.key == other.0.key
    }
}
impl Eq for Provider {}

impl Provider {
    /// From the name of the server that was connected to, else KumoMTA's `site`, which
    /// lists the mail servers of the domain, else the domain of the recipient.
    #[must_use]
    pub fn of(server: Option<&str>, site: Option<&str>, domain: Option<&str>) -> Self {
        let site = site.filter(|s| !s.is_empty()).map(site_servers);
        if let Some(None) = site {
            return Self(&PROVIDERS[INTERNAL]);
        }
        let by_server = |names: &str| {
            let names = names.trim_end_matches('.').to_ascii_lowercase();
            Self::find(|e| names.split('|').any(|n| has_end(n, e.servers)))
        };
        if let Some(server) = server.filter(|s| !s.is_empty()) {
            return by_server(server);
        }
        match site.flatten() {
            Some(servers) => by_server(&servers),
            None => Self::of_domain(domain.unwrap_or_default()),
        }
    }

    /// Mail that was not sent to a mail server of the internet.
    #[must_use]
    pub fn internal() -> Self {
        Self(&PROVIDERS[INTERNAL])
    }

    /// Only from the domain, so company domains are "Other".
    #[must_use]
    pub fn of_domain(domain: &str) -> Self {
        let domain = domain.trim_end_matches('.').to_ascii_lowercase();
        Self::find(|e| e.domains.iter().any(|d| is_domain(&domain, d)))
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        PROVIDERS.iter().find(|e| e.key == key).map(Self)
    }

    /// All but [`Self::is_internal`].
    pub fn all() -> impl Iterator<Item = Self> {
        PROVIDERS.iter().skip(INTERNAL + 1).map(Self)
    }

    /// Stored in the database and used in the API.
    #[must_use]
    pub fn key(self) -> &'static str {
        self.0.key
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.name
    }

    /// Whether the mail stayed here instead of being sent to a mail server.
    #[must_use]
    pub fn is_internal(self) -> bool {
        self.0.key == PROVIDERS[INTERNAL].key
    }

    fn find(matches: impl Fn(&Entry) -> bool) -> Self {
        let found = PROVIDERS.iter().find(|e| matches(e));
        Self(found.unwrap_or(&PROVIDERS[OTHER]))
    }
}

/// The server names in `source->servers@protocol`, separated by `|`. Common parts are
/// moved out by KumoMTA: `(alt1|alt2).aspmx.l.google.com`. `None` if it is not SMTP.
fn site_servers(site: &str) -> Option<String> {
    let (servers, protocol) = site.rsplit_once('@').unwrap_or((site, "smtp_client"));
    if protocol != "smtp_client" {
        return None;
    }
    let servers = servers.split_once("->").map_or(servers, |(_, s)| s);
    Some(servers.replace(['(', ')'], ""))
}

fn has_end(name: &str, ends: &[&str]) -> bool {
    ends.iter().any(|end| {
        name.strip_suffix(end)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

fn is_domain(domain: &str, pattern: &str) -> bool {
    let Some(name) = pattern.strip_suffix(".*") else {
        return domain == pattern;
    };
    let country = |s: &str| s.len() == 2;
    let rest = domain
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'));
    match rest
        .map(|rest| rest.split('.').collect::<Vec<_>>())
        .as_deref()
    {
        Some([one]) => *one == "com" || country(one),
        Some([first, second]) => ["co", "com"].contains(first) && country(second),
        _ => false,
    }
}
