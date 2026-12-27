//! Functions that the prelude cannot do in Lua. None of them has side effects.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ipnet::IpNet;
use mlua::{Lua, LuaSerdeExt, Table};

/// An address, with or without a port.
fn ip_of(text: &str) -> Option<IpAddr> {
    let bare = text.trim_matches(['[', ']']);
    bare.parse()
        .ok()
        .or_else(|| text.parse::<SocketAddr>().ok().map(|a| a.ip()))
}

fn in_cidr(cidr: &str, ip: &str) -> bool {
    let Some(ip) = ip_of(ip) else { return false };
    match cidr.parse::<IpNet>() {
        Ok(net) => net.contains(&ip),
        Err(_) => cidr.parse() == Ok(ip),
    }
}

/// `user` and `domain` of a header with one address. kumod fails for several.
fn parse_from(value: &str) -> Option<(String, String)> {
    let (mut quoted, mut outside, mut inside) = (false, String::new(), None::<String>);
    let mut open = false;
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            ',' | ';' => return None,
            '<' if inside.is_none() => (open, inside) = (true, Some(String::new())),
            '>' => open = false,
            _ if open => inside.as_mut()?.push(c),
            _ => outside.push(c),
        }
    }
    let address = inside.unwrap_or(outside);
    let (user, domain) = address.trim().rsplit_once('@')?;
    let valid = |s: &str| !s.is_empty() && !s.contains(char::is_whitespace);
    (valid(user) && valid(domain)).then(|| (user.into(), domain.into()))
}

pub(crate) fn functions(lua: &Lua, policy: &str, expired: &Arc<AtomicBool>) -> mlua::Result<Table> {
    let host = lua.create_table()?;
    let expired = Arc::clone(expired);
    host.set(
        "expired",
        lua.create_function(move |_, ()| Ok(expired.load(Ordering::Relaxed)))?,
    )?;
    let lines: Vec<String> = policy.lines().map(str::to_string).collect();
    host.set(
        "policy_line",
        lua.create_function(move |_, n: usize| {
            Ok(n.checked_sub(1)
                .and_then(|n| lines.get(n))
                .cloned()
                .unwrap_or_default())
        })?,
    )?;
    // The line of the policy that is running now.
    host.set(
        "line",
        lua.create_function(|lua, ()| {
            let of_policy = |level| {
                lua.inspect_stack(level, |d| {
                    let ours = d.source().short_src.as_deref() == Some("policy");
                    ours.then(|| d.current_line()).flatten()
                })
                .flatten()
            };
            Ok((1..8).find_map(of_policy).unwrap_or(0))
        })?,
    )?;
    host.set(
        "json_parse",
        lua.create_function(|lua, text: String| {
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(mlua::Error::external)?;
            lua.to_value(&value)
        })?,
    )?;
    host.set(
        "in_cidr",
        lua.create_function(|_, (cidr, ip): (String, String)| Ok(in_cidr(&cidr, &ip)))?,
    )?;
    host.set(
        "peer",
        lua.create_function(|_, ip: String| {
            Ok(ip_of(&ip).map_or(ip, |ip| SocketAddr::new(ip, 50000).to_string()))
        })?,
    )?;
    host.set(
        "parse_from",
        lua.create_function(|lua, value: String| {
            let (user, domain) = parse_from(&value)
                .ok_or_else(|| mlua::Error::runtime("the From header is not one address"))?;
            let address = lua.create_table()?;
            address.set("email", format!("{user}@{domain}"))?;
            address.set("user", user)?;
            address.set("domain", domain)?;
            Ok(address)
        })?,
    )?;
    Ok(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_headers_are_read() {
        let is = |value: &str| parse_from(value).map(|(u, d)| format!("{u}@{d}"));
        for value in [
            "a@x.org",
            " <a@x.org> ",
            "A B <a@x.org>",
            "\"B, A <c@y>\" <a@x.org>",
        ] {
            assert_eq!(is(value).as_deref(), Some("a@x.org"), "{value}");
        }
        for value in ["", "x", "a@x.org, b@x.org", "a b@x.org", "<@x.org>"] {
            assert_eq!(is(value), None, "{value}");
        }
    }

    #[test]
    fn networks_are_matched() {
        assert!(in_cidr("10.0.0.0/8", "10.1.2.3:55"));
        assert!(in_cidr("10.1.2.3", "10.1.2.3"));
        assert!(in_cidr("2001:db8::/32", "[2001:db8::1]:25"));
        assert!(!in_cidr("10.0.0.0/8", "11.1.2.3"));
        assert!(!in_cidr("nonsense", "11.1.2.3"));
    }
}
