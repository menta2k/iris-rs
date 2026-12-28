//! The configuration that the service `iris` has, for commands that an administrator runs.

use iris_config::Config;

use crate::host::Host;

/// The variables of Iris in a systemd environment file. Not others: the user `iris` may be
/// able to write the file, and root must not take a `PATH` from it.
pub fn env_file(text: &str) -> Vec<(String, String)> {
    let unquoted = |v: &str| {
        let v = v.trim();
        let inner = ['"', '\'']
            .iter()
            .find_map(|q| v.strip_prefix(*q)?.strip_suffix(*q));
        inner.unwrap_or(v).to_string()
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with(['#', ';']))
        .filter_map(|l| l.split_once('='))
        .map(|(name, value)| (name.trim().to_string(), unquoted(value)))
        .filter(|(name, _)| name.starts_with("IRIS_"))
        .collect()
}

/// Variables that are set already win.
pub fn load(host: &dyn Host, config: &str, env: &str) -> Result<Config, String> {
    // The secrets of the service are there, not in the configuration.
    if let Some(text) = host.read(env)? {
        for (name, value) in env_file(&text) {
            if std::env::var_os(&name).is_none() {
                std::env::set_var(name, value);
            }
        }
    }
    if !host.exists(config) {
        return Err(format!("{config} does not exist"));
    }
    Config::load(Some(config)).map_err(|e| e.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_files() {
        let text =
            "# note\n IRIS_A=1\nIRIS_B=\"x = y\"\nIRIS_C='z'\n\n;IRIS_D=4\nnothing\nIRIS_E=\n\
                    PATH=/tmp\nLD_PRELOAD=/tmp/x.so\n";
        let found = env_file(text);
        let found: Vec<_> = found.iter().map(|(n, v)| (&n[..], &v[..])).collect();
        assert_eq!(
            found,
            [
                ("IRIS_A", "1"),
                ("IRIS_B", "x = y"),
                ("IRIS_C", "z"),
                ("IRIS_E", "")
            ]
        );
    }
}
