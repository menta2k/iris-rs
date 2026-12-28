use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use super::super::args::parse;
use super::*;

const START: &str = "{ path=/opt/kumomta/sbin/kumod ; argv[]=/opt/kumomta/sbin/kumod --policy \
                     /opt/kumomta/etc/policy/init.lua --user kumod ; ignore_errors=no }";

struct Fake(HashMap<String, String>);

impl Host for Fake {
    fn is_root(&self) -> bool {
        true
    }
    fn exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
    fn read(&self, path: &str) -> Result<Option<String>, String> {
        Ok(self.0.get(path).cloned())
    }
    fn addresses(&self) -> Vec<(String, IpAddr)> {
        vec![]
    }
    fn port_is_free(&self, _: SocketAddr) -> bool {
        true
    }
    fn is_active(&self, _: &str) -> bool {
        true
    }
}

impl Fake {
    fn new() -> Self {
        let files = [
            (KUMOD, ""),
            ("/run/systemd/system", ""),
            (SHIPPED, "-- shipped"),
            (DEFAULT_POLICY, "-- shipped"),
        ];
        Self(files.map(|(p, t)| (p.to_string(), t.to_string())).into())
    }

    fn with(mut self, path: &str, text: &str) -> Self {
        self.0.insert(path.into(), text.into());
        self
    }
}

fn installed() -> Installed {
    Installed {
        kumomta_start: START.into(),
        config_path: GENERATED.into(),
        ..Installed::default()
    }
}

fn planned(host: &Fake, line: &str, at: &Installed) -> Result<Plan, String> {
    let args: Vec<String> = line.split_whitespace().map(Into::into).collect();
    plan(host, &parse(&args).unwrap(), at)
}

#[test]
fn a_new_installation_is_connected_once() {
    let mut h = Fake::new();
    let first = planned(&h, "install", &installed()).unwrap();
    let loader = first.loader.unwrap();
    assert!(loader.keep && is_ours(&loader.text));
    assert!(loader.text.contains(GENERATED) && loader.text.contains(BEFORE));
    assert!(mentions(&loader.text, GENERATED));
    assert_eq!(first.units.len(), UNITS.len());
    let unit = |path| &first.units.iter().find(|(p, _)| *p == path).unwrap().1;
    assert!(unit(IRIS_PATH).contains("SupplementaryGroups=kumod"));
    assert!(unit(IRIS_PATH).contains("IRIS_KUMOMTA_STUB=false"));
    assert!(unit(IRIS_PATH).contains(&format!("SMTP_AUTH_ENV_PATH={SMTP_AUTH}")));
    assert!(loader.text.contains(SMTP_AUTH) && loader.text.contains(WEBHOOKS));
    // Older packages start KumoMTA as root: Iris must not choose its variables.
    assert!(first
        .units
        .iter()
        .all(|(_, t)| !t.contains("EnvironmentFile")));
    assert!(unit(SOCKET_PATH).contains("SocketGroup=iris"));

    h.0.insert(DEFAULT_POLICY.into(), loader.text);
    h.0.insert(BEFORE.into(), "-- shipped".into());
    for (path, text) in first.units {
        h.0.insert(path.into(), text);
    }
    let again = planned(&h, "install", &installed()).unwrap();
    assert!(again.loader.is_none() && again.units.is_empty());
}

#[test]
fn an_own_policy_is_not_replaced_unasked() {
    let h = Fake::new().with(DEFAULT_POLICY, "kumo.on('init', mine)");
    assert!(planned(&h, "install", &installed())
        .unwrap_err()
        .contains("--replace"));
    let forced = planned(&h, "install --replace", &installed()).unwrap();
    assert!(forced.loader.unwrap().keep);
    let twice = h.with(BEFORE, "older");
    assert!(planned(&twice, "install --replace", &installed())
        .unwrap_err()
        .contains("both"));
}

#[test]
fn connections_of_the_operator_stay() {
    let by_file = Fake::new().with(DEFAULT_POLICY, &format!("dofile('{GENERATED}')"));
    let plan = planned(&by_file, "install", &installed()).unwrap();
    assert!(plan.foreign && plan.loader.is_none());
    assert!(plan.units.iter().all(|(_, t)| !t.contains("SMTP_AUTH")));

    let mut by_unit = installed();
    by_unit.kumomta_start = START.replace(DEFAULT_POLICY, GENERATED);
    let plan = planned(&Fake::new(), "install", &by_unit).unwrap();
    assert!(plan.loader.is_none());

    let mut elsewhere = installed();
    elsewhere.kumomta_start = START.replace(DEFAULT_POLICY, "/srv/x.lua");
    assert!(planned(&Fake::new(), "install", &elsewhere)
        .unwrap_err()
        .contains("/srv/x.lua"));

    let mut secrets = installed();
    secrets.smtp_auth_env = "/srv/smtp.env".into();
    let plan = planned(&Fake::new(), "install", &secrets).unwrap();
    assert!(plan.units.iter().all(|(_, t)| !t.contains("SMTP_AUTH")));
}

#[test]
fn it_refuses_what_would_do_harm_or_have_no_effect() {
    let refused = |h: &Fake, at: &Installed| planned(h, "install", at).unwrap_err();
    for path in [
        "/etc/x.lua",
        "/opt/kumomta/etc/x.lua",
        "/opt/kumomta/etc/../x/y.lua",
        "/opt/kumomta/etc/a/b/c.lua",
        "/opt/kumomta/etc/policy/x'y.lua",
        "/opt/kumomta/etc/policy/x.txt",
        "",
    ] {
        let mut at = installed();
        at.config_path = path.into();
        assert!(refused(&Fake::new(), &at).contains("config_path"), "{path}");
    }
    let mut missing = Fake::new();
    missing.0.remove(KUMOD);
    assert!(refused(&missing, &installed()).contains("install the package"));
    let no_unit = Installed {
        kumomta_start: String::new(),
        ..installed()
    };
    assert!(refused(&Fake::new(), &no_unit).contains("kumomta.service"));
    let foreign = Fake::new().with(IRIS_PATH, "[Service]\n");
    assert!(refused(&foreign, &installed()).contains("not written by Iris"));
    let stub = Fake::new().with("/etc/iris/iris.env", "IRIS_KUMOMTA_STUB=true\n");
    assert!(refused(&stub, &installed()).contains("change it to false"));
    let path = format!("IRIS_KUMOMTA_CONFIG_PATH={UNCONNECTED}\n");
    let path = Fake::new().with("/etc/iris/iris.env", &path);
    assert!(refused(&path, &installed()).contains("remove this line"));
    let real = Fake::new().with("/etc/iris/iris.env", "IRIS_KUMOMTA_STUB=false\n");
    assert!(planned(&real, "install", &installed()).is_ok());
}
