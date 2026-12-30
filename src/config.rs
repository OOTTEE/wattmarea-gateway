//! The settings file. It carries passwords: errors never quote it.

use std::{collections::HashSet, fmt, net::IpAddr, os::unix::fs::PermissionsExt, path::Path};

use anyhow::{Context, bail, ensure};
use serde::Deserialize;
use url::Url;

/// A token or a password. It can't end up in the log by mistake.
#[derive(Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Secret {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Address of Wattmarea.
    pub server: Url,
    pub token: Secret,
    #[serde(default = "ten")]
    pub interval_seconds: u64,
    #[serde(rename = "device")]
    pub devices: Vec<DeviceConfig>,
}

fn ten() -> u64 {
    10
}

/// Each device has its own access.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    pub kind: Kind,
    /// An IP or a name, with a port if it isn't the usual one.
    pub address: String,
    #[serde(default = "admin")]
    pub user: String,
    /// Empty if the device doesn't ask for it.
    #[serde(default)]
    pub password: Secret,
}

fn admin() -> String {
    "admin".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ShellyGen1,
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let shown = path.display();
        let meta = std::fs::metadata(path).with_context(|| format!("cannot open {shown}"))?;
        ensure!(
            meta.permissions().mode() & 0o007 == 0,
            "{shown} has passwords and any user can open it. Run: chmod o= {shown}"
        );
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {shown}"))?;
        Self::parse(&text).with_context(|| format!("{shown} is not valid"))
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        // The whole error would quote the line, with its password.
        let config: Self = toml::from_str(text).map_err(|e| {
            let line = e.span().map_or(1, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
            // Some messages quote the value: only the known ones are shown.
            let known = ["missing field", "unknown field", "unknown variant"];
            match e.message() {
                m if known.iter().any(|k| m.starts_with(k)) => anyhow::anyhow!("line {line}: {m}"),
                _ => anyhow::anyhow!("line {line}: a value or the syntax is wrong"),
            }
        })?;
        check_server(&config.server)?;
        ensure!(!config.token.reveal().trim().is_empty(), "token is empty");
        ensure!(
            config.token.reveal().bytes().all(|b| b.is_ascii_graphic()),
            "token has characters that don't belong to one"
        );
        // Wattmarea leaves out powers less than 5 seconds apart.
        ensure!((10..=300).contains(&config.interval_seconds), "interval_seconds must be between 10 and 300");
        ensure!(!config.devices.is_empty(), "there are no devices");
        let mut seen = HashSet::new();
        for d in &config.devices {
            device_url(&d.address)?;
            ensure!(seen.insert(d.address.to_lowercase()), "{} is repeated", d.address);
            ensure!(!d.user.contains(':'), "the user of {} can't have a colon", d.address);
        }
        Ok(config)
    }
}

/// The token goes in every request: without encryption, only inside the home.
fn check_server(url: &Url) -> anyhow::Result<()> {
    let host = url.host_str().context("server must be like https://wattmarea.example")?;
    ensure!(
        url.username().is_empty() && url.password().is_none() && url.query().is_none(),
        "server must be only the address, like https://wattmarea.example"
    );
    let home = match host.trim_matches(['[', ']']).parse() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        // A name without dots is another container or a machine at home.
        Err(_) => !host.contains('.') || host.ends_with(".local"),
    };
    match url.scheme() {
        "https" => Ok(()),
        "http" if home => Ok(()),
        "http" => bail!("server must be https: the token would travel unencrypted"),
        _ => bail!("server must start with https://"),
    }
}

/// Only a name or an IP, with an optional port: nothing that changes the path that is requested.
pub fn device_url(address: &str) -> anyhow::Result<Url> {
    let ok = !address.is_empty()
        && address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    ensure!(ok, "a device's address must be like 192.168.1.50");
    format!("http://{address}/").parse().context("a device's address must be like 192.168.1.50")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
server = "https://wattmarea.example"
token = "abc"
[[device]]
kind = "shelly_gen1"
address = "192.168.1.50"
password = "hunter2"
"#;

    fn error(text: &str) -> String {
        format!("{:#}", Config::parse(text).unwrap_err())
    }

    #[test]
    fn the_example_is_valid() {
        let c = Config::parse(include_str!("../gateway.example.toml")).unwrap();
        assert_eq!((c.interval_seconds, c.devices.len()), (10, 2));
    }

    #[test]
    fn each_device_has_its_access() {
        let more =
            format!("{GOOD}[[device]]\nkind = \"shelly_gen1\"\naddress = \"192.168.1.51\"\nuser = \"ana\"\n");
        let c = Config::parse(&more).unwrap();
        assert_eq!((c.devices[0].user.as_str(), c.devices[0].password.reveal()), ("admin", "hunter2"));
        assert_eq!((c.devices[1].user.as_str(), c.devices[1].password.reveal()), ("ana", ""));
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn errors_say_where_but_never_quote_a_password() {
        for bad in [
            GOOD.replace("\"hunter2\"", "\"hunter2"),
            GOOD.replace("\"hunter2\"", "hunter2"),
            GOOD.replace("password = \"hunter2\"", "password = [\"hunter2\"]"),
            GOOD.replace("kind = \"shelly_gen1\"", "kind = 3"),
        ] {
            let e = error(&bad);
            assert!(e.contains("line ") && !e.contains("hunter2"), "{e}");
        }
        assert!(error(&GOOD.replace("password", "pasword")).contains("unknown field `pasword`"));
        assert!(error(&GOOD.replace("token = \"abc\"\n", "")).contains("missing field `token`"));
    }

    #[test]
    fn the_token_only_travels_unencrypted_at_home() {
        let with = |server: &str| Config::parse(&GOOD.replace("https://wattmarea.example", server));
        for ok in ["http://192.168.1.20", "http://wattmarea:8090", "http://pi.local", "http://127.0.0.1:8090"]
        {
            assert!(with(ok).is_ok(), "{ok}");
        }
        for bad in ["http://wattmarea.example", "http://8.8.8.8", "ftp://x", "https://a:b@x.example"] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn device_addresses_are_only_a_host() {
        assert_eq!(device_url("192.168.1.50").unwrap().as_str(), "http://192.168.1.50/");
        assert_eq!(device_url("meter.local:8080").unwrap().as_str(), "http://meter.local:8080/");
        for bad in ["", "a/b", "u:p@host", "http://x", "x?y", "x#y", "a b"] {
            assert!(device_url(bad).is_err(), "{bad}");
        }
        assert!(
            error(&format!("{GOOD}[[device]]\nkind = \"shelly_gen1\"\naddress = \"192.168.1.50\"\n"))
                .contains("repeated")
        );
    }

    #[test]
    fn a_file_that_others_can_open_is_refused() {
        let path = std::env::temp_dir().join(format!("gateway-test-{}.toml", std::process::id()));
        std::fs::write(&path, GOOD).unwrap();
        let try_mode = |mode| {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            Config::load(&path).is_ok()
        };
        let results = [try_mode(0o600), try_mode(0o640), try_mode(0o644)];
        std::fs::remove_file(&path).unwrap();
        assert_eq!(results, [true, true, false]);
    }
}
