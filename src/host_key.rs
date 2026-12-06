//! Verification of the SFTP server's host key.
//!
//! The key the server presents in the SSH handshake must be one the configuration trusts, or the connection is
//! dropped before any credential is sent. Trusted keys come from `SFTP_HOST_KEY` (public key lines or `SHA256:`
//! fingerprints) and from an OpenSSH `known_hosts` file (`SFTP_KNOWN_HOSTS_FILE`). Without either, nothing is trusted
//! and no connection is made.

use std::fmt::{self, Write as _};

use anyhow::{Context, Result, bail};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};

/// A host key the configuration trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Trusted {
    /// A public key: its type and its wire-format blob.
    Key { key_type: String, blob: Vec<u8> },
    /// The SHA-256 hash of a key's blob, as `ssh-keygen -l` prints it.
    Fingerprint([u8; 32]),
}

/// The keys trusted for one server, and the keys that must never be accepted.
#[derive(Debug, Default)]
pub struct TrustedKeys {
    trusted: Vec<Trusted>,
    revoked: Vec<Vec<u8>>,
}

/// How the SFTP server's host key is checked.
#[derive(Debug)]
pub enum HostKeyCheck {
    /// The server must present one of these keys.
    Verify(TrustedKeys),
    /// `SFTP_HOST_KEY_CHECK=false`: any key is accepted.
    Disabled,
}

impl HostKeyCheck {
    /// The check for `host` on `port`: with `enabled`, as [`TrustedKeys::load`]; without, no key may be configured,
    /// since trusting a key while accepting any other is contradictory.
    pub fn load(
        enabled: bool,
        host_keys: Option<&str>,
        known_hosts: Option<&str>,
        host: &str,
        port: u16,
    ) -> Result<Self> {
        if enabled {
            return TrustedKeys::load(host_keys, known_hosts, host, port).map(Self::Verify);
        }
        if host_keys.is_some() || known_hosts.is_some() {
            bail!(
                "SFTP_HOST_KEY_CHECK=false contradicts the configured host key (SFTP_HOST_KEY, \
                 SFTP_HOST_KEY_FILE or SFTP_KNOWN_HOSTS_FILE): remove one or the other"
            );
        }
        Ok(Self::Disabled)
    }
}

/// A key the server offered that isn't trusted.
#[derive(Debug, PartialEq, Eq)]
pub enum Rejection {
    /// No trusted key is the offered one.
    Unknown,
    /// The offered key is marked `@revoked` in the `known_hosts` file.
    Revoked,
}

impl TrustedKeys {
    /// Collects the keys trusted for `host` on `port` from `SFTP_HOST_KEY`'s lines and a `known_hosts` file's contents.
    /// Fails when the configuration trusts no key for the server.
    pub fn load(
        host_keys: Option<&str>,
        known_hosts: Option<&str>,
        host: &str,
        port: u16,
    ) -> Result<Self> {
        let mut keys = Self::default();
        if let Some(text) = host_keys {
            keys.trusted = parse_host_keys(text).context("invalid SFTP_HOST_KEY")?;
        }
        if let Some(text) = known_hosts {
            let entries =
                parse_known_hosts(text, host, port).context("invalid SFTP_KNOWN_HOSTS_FILE")?;
            keys.trusted.extend(entries.trusted);
            keys.revoked = entries.revoked;
        }
        if keys.trusted.is_empty() {
            let mut message = if host_keys.is_none() && known_hosts.is_none() {
                "the SFTP server's host key is not configured, so its identity can't be verified"
                    .to_owned()
            } else {
                format!("no host key for {} is configured", lookup_name(host, port))
            };
            let _ = write!(
                message,
                ". Set SFTP_HOST_KEY (or SFTP_HOST_KEY_FILE) to the server's public host key or its SHA256 \
                 fingerprint, or SFTP_KNOWN_HOSTS_FILE to a known_hosts file listing it. `ssh-keyscan -p {port} \
                 {host}` prints the keys the server offers; check their fingerprints (`ssh-keygen -lf <file>`) \
                 against the server's own (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on it) over a \
                 channel you trust before using them. Or, to connect without verifying the server's identity \
                 (anything that intercepts the connection could then receive the backups), set \
                 SFTP_HOST_KEY_CHECK=false"
            );
            bail!(message);
        }
        Ok(keys)
    }

    /// The host key algorithms that can produce one of the trusted keys, so the server is asked for a key that can be
    /// checked rather than one of its other keys. `None` when a fingerprint is trusted: its key type isn't known.
    pub fn algorithms(&self) -> Option<Vec<&'static str>> {
        let mut algorithms = Vec::new();
        for trusted in &self.trusted {
            let Trusted::Key { key_type, .. } = trusted else {
                return None;
            };
            for algorithm in algorithms_for(key_type) {
                if !algorithms.contains(algorithm) {
                    algorithms.push(*algorithm);
                }
            }
        }
        Some(algorithms)
    }

    /// Checks the key blob the server offered.
    pub fn verify(&self, offered: &[u8]) -> Result<(), Rejection> {
        if self.revoked.iter().any(|revoked| revoked == offered) {
            return Err(Rejection::Revoked);
        }
        let fingerprint: [u8; 32] = Sha256::digest(offered).into();
        let trusted = self.trusted.iter().any(|trusted| match trusted {
            Trusted::Key { blob, .. } => blob == offered,
            Trusted::Fingerprint(trusted) => *trusted == fingerprint,
        });
        if trusted {
            Ok(())
        } else {
            Err(Rejection::Unknown)
        }
    }
}

impl fmt::Display for TrustedKeys {
    /// What is trusted, for an error message: the key types and fingerprints.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, trusted) in self.trusted.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            match trusted {
                Trusted::Key { key_type, blob } => write!(f, "{key_type} {}", fingerprint(blob))?,
                Trusted::Fingerprint(hash) => write!(f, "SHA256:{}", STANDARD_NO_PAD.encode(hash))?,
            }
        }
        Ok(())
    }
}

/// The SHA-256 fingerprint of a key blob, as `ssh-keygen -l` prints it.
pub fn fingerprint(blob: &[u8]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob)))
}

/// The key type a key blob names in its first field, such as `ssh-ed25519`.
pub fn blob_key_type(blob: &[u8]) -> Option<&str> {
    let length = u32::from_be_bytes(blob.get(..4)?.try_into().ok()?);
    let end = 4_usize.checked_add(usize::try_from(length).ok()?)?;
    std::str::from_utf8(blob.get(4..end)?).ok()
}

/// The signature algorithms of a key type that libssh2 can negotiate as host key algorithms.
fn algorithms_for(key_type: &str) -> &'static [&'static str] {
    match key_type {
        "ssh-ed25519" => &["ssh-ed25519"],
        "ecdsa-sha2-nistp256" => &["ecdsa-sha2-nistp256"],
        "ecdsa-sha2-nistp384" => &["ecdsa-sha2-nistp384"],
        "ecdsa-sha2-nistp521" => &["ecdsa-sha2-nistp521"],
        "ssh-rsa" => &["rsa-sha2-512", "rsa-sha2-256", "ssh-rsa"],
        "ssh-dss" => &["ssh-dss"],
        _ => &[],
    }
}

/// Parses `SFTP_HOST_KEY`: one trusted key per line, either a public key (`ssh-ed25519 AAAA... [comment]`, as in a
/// `.pub` file) or a fingerprint (`SHA256:...`, alone or as the whole line `ssh-keygen -l` prints). Empty lines and
/// lines starting with `#` are skipped.
fn parse_host_keys(text: &str) -> Result<Vec<Trusted>> {
    let mut keys = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        // `ssh-keygen -l` prints the key size before the fingerprint.
        let fingerprint_field = match fields.as_slice() {
            [first, ..] if first.contains(':') => Some(*first),
            [bits, second, ..] if bits.bytes().all(|byte| byte.is_ascii_digit()) => Some(*second),
            _ => None,
        };
        let key = match fingerprint_field {
            Some(field) => parse_fingerprint(field),
            None => {
                parse_public_key(&fields).map(|(key_type, blob)| Trusted::Key { key_type, blob })
            }
        };
        keys.push(key.with_context(|| format!("line {}", number + 1))?);
    }
    Ok(keys)
}

fn parse_fingerprint(field: &str) -> Result<Trusted> {
    let Some(encoded) = field.strip_prefix("SHA256:") else {
        bail!(
            "only SHA256 fingerprints are supported, not {field:?} (`ssh-keygen -lf <file>` prints one)"
        );
    };
    let hash = STANDARD_NO_PAD
        .decode(encoded.trim_end_matches('='))
        .ok()
        .and_then(|hash| <[u8; 32]>::try_from(hash).ok())
        .with_context(|| format!("{field:?} is not a SHA256 fingerprint"))?;
    Ok(Trusted::Fingerprint(hash))
}

/// Parses `<key type> <base64 key> [comment]` into the key type and its blob, checking that both name the same type.
fn parse_public_key(fields: &[&str]) -> Result<(String, Vec<u8>)> {
    let [key_type, encoded, ..] = fields else {
        bail!("expected a public key (`<type> <base64 key>`) or a SHA256 fingerprint");
    };
    let blob = STANDARD.decode(encoded).with_context(|| {
        format!("the {key_type} key is not valid base64 (expected `<type> <base64 key>`)")
    })?;
    match blob_key_type(&blob) {
        Some(blob_type) if blob_type == *key_type => Ok(((*key_type).to_owned(), blob)),
        Some(blob_type) => {
            bail!("the key is labelled {key_type} but its data is a {blob_type} key")
        }
        None => bail!("the {key_type} key data is not an SSH public key"),
    }
}

/// The keys a `known_hosts` file lists for one server.
#[derive(Debug, Default)]
struct KnownHostsEntries {
    trusted: Vec<Trusted>,
    /// Keys marked `@revoked`, for any host: such a key must never be accepted.
    revoked: Vec<Vec<u8>>,
}

/// Parses an OpenSSH `known_hosts` file (see sshd(8)) and keeps the keys listed for `host` on `port`: entries with
/// plain host patterns (`*` and `?` wildcards, `!` negation, `[host]:port` for ports other than 22) and hashed ones
/// (`|1|salt|hash`). Lines marked `@revoked` revoke their key; `@cert-authority` lines are ignored, since host
/// certificates aren't supported. A line that can't be parsed fails the whole file.
fn parse_known_hosts(text: &str, host: &str, port: u16) -> Result<KnownHostsEntries> {
    let name = lookup_name(host, port);
    let mut entries = KnownHostsEntries::default();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        parse_known_hosts_line(line, &name, &mut entries)
            .with_context(|| format!("line {}", number + 1))?;
    }
    Ok(entries)
}

fn parse_known_hosts_line(line: &str, name: &str, entries: &mut KnownHostsEntries) -> Result<()> {
    let mut fields: Vec<&str> = line.split_whitespace().collect();
    let marker = match fields.first() {
        Some(field) if field.starts_with('@') => Some(fields.remove(0)),
        _ => None,
    };
    let [patterns, key @ ..] = fields.as_slice() else {
        bail!("expected `<hosts> <type> <base64 key>`");
    };
    let (key_type, blob) = parse_public_key(key)?;
    match marker {
        None => {
            if hosts_match(patterns, name)? {
                entries.trusted.push(Trusted::Key { key_type, blob });
            }
        }
        Some("@revoked") => entries.revoked.push(blob),
        Some("@cert-authority") => {}
        Some(marker) => bail!("unknown marker {marker}"),
    }
    Ok(())
}

/// The name a server is listed under in `known_hosts`: the host alone on port 22, else `[host]:port`.
fn lookup_name(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

/// Whether a `known_hosts` host field names `name`: a hashed name, or comma-separated patterns of which one matches
/// and no negated (`!`) one does.
fn hosts_match(patterns: &str, name: &str) -> Result<bool> {
    if let Some(hashed) = patterns.strip_prefix("|1|") {
        let (salt, hash) = hashed
            .split_once('|')
            .context("a hashed host name must be `|1|<salt>|<hash>`")?;
        let salt = STANDARD
            .decode(salt)
            .context("the hashed host name's salt is not valid base64")?;
        let hash = STANDARD
            .decode(hash)
            .context("the hashed host name is not valid base64")?;
        let mut mac = Hmac::<Sha1>::new_from_slice(&salt).context("invalid salt")?;
        mac.update(name.as_bytes());
        return Ok(mac.verify_slice(&hash).is_ok());
    }
    let mut matched = false;
    for pattern in patterns.split(',') {
        let pattern = pattern.to_ascii_lowercase();
        if let Some(negated) = pattern.strip_prefix('!') {
            if wildcard_match(negated.as_bytes(), name.as_bytes()) {
                return Ok(false);
            }
        } else if wildcard_match(pattern.as_bytes(), name.as_bytes()) {
            matched = true;
        }
    }
    Ok(matched)
}

/// Matches `name` against a pattern where `*` stands for any number of characters and `?` for exactly one.
fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| wildcard_match(rest, &name[skip..])),
        Some((b'?', rest)) => !name.is_empty() && wildcard_match(rest, &name[1..]),
        Some((byte, rest)) => name.first() == Some(byte) && wildcard_match(rest, &name[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key blob of the given type with filler key data: only its bytes are compared, never used to verify a
    /// signature.
    fn blob(key_type: &str, filler: u8) -> Vec<u8> {
        let mut blob = Vec::new();
        for field in [key_type.as_bytes(), &[filler; 32]] {
            blob.extend_from_slice(&u32::try_from(field.len()).unwrap().to_be_bytes());
            blob.extend_from_slice(field);
        }
        blob
    }

    fn public_key(key_type: &str, filler: u8) -> String {
        format!("{key_type} {}", STANDARD.encode(blob(key_type, filler)))
    }

    /// A hashed `known_hosts` name, as `ssh-keygen -H` writes it: with a random 20-byte salt.
    fn hashed(name: &str) -> String {
        use std::hash::{BuildHasher, RandomState};
        let salt: Vec<u8> = (0..3)
            .flat_map(|_| RandomState::new().hash_one(name).to_le_bytes())
            .take(20)
            .collect();
        let mut mac = Hmac::<Sha1>::new_from_slice(&salt).unwrap();
        mac.update(name.as_bytes());
        format!(
            "|1|{}|{}",
            STANDARD.encode(salt),
            STANDARD.encode(mac.finalize().into_bytes())
        )
    }

    fn load(host_keys: Option<&str>, known_hosts: Option<&str>) -> Result<TrustedKeys> {
        TrustedKeys::load(host_keys, known_hosts, "sftp.example.com", 22)
    }

    #[test]
    fn accepts_the_configured_public_key() {
        let keys = load(
            Some(&format!("{} backup server", public_key("ssh-ed25519", 1))),
            None,
        )
        .unwrap();
        assert_eq!(keys.verify(&blob("ssh-ed25519", 1)), Ok(()));
        assert_eq!(keys.algorithms(), Some(vec!["ssh-ed25519"]));
    }

    #[test]
    fn rejects_another_key() {
        let keys = load(Some(&public_key("ssh-ed25519", 1)), None).unwrap();
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 2)),
            Err(Rejection::Unknown)
        );
        // The same key data under another type is another key.
        assert_eq!(keys.verify(&blob("ssh-rsa", 1)), Err(Rejection::Unknown));
    }

    #[test]
    fn accepts_the_configured_fingerprint() {
        let offered = blob("ecdsa-sha2-nistp256", 3);
        let printed = fingerprint(&offered);
        for line in [
            printed.clone(),
            format!("256 {printed} root@example.com (ECDSA)"),
            format!("{printed}="),
        ] {
            let keys = load(Some(&line), None).unwrap();
            assert_eq!(keys.verify(&offered), Ok(()), "{line}");
            assert_eq!(
                keys.verify(&blob("ecdsa-sha2-nistp256", 4)),
                Err(Rejection::Unknown)
            );
            assert_eq!(keys.algorithms(), None);
        }
    }

    #[test]
    fn trusts_every_configured_key() {
        let text = format!(
            "# the server's keys\n\n{}\n{}\n",
            public_key("ssh-rsa", 1),
            public_key("ssh-ed25519", 2)
        );
        let keys = load(Some(&text), None).unwrap();
        assert_eq!(keys.verify(&blob("ssh-rsa", 1)), Ok(()));
        assert_eq!(keys.verify(&blob("ssh-ed25519", 2)), Ok(()));
        assert_eq!(
            keys.algorithms(),
            Some(vec![
                "rsa-sha2-512",
                "rsa-sha2-256",
                "ssh-rsa",
                "ssh-ed25519"
            ])
        );
    }

    #[test]
    fn refuses_without_a_configured_key() {
        let error = format!("{:#}", load(None, None).unwrap_err());
        assert!(error.contains("host key is not configured"), "{error}");
        assert!(
            error.contains("ssh-keyscan -p 22 sftp.example.com"),
            "{error}"
        );
        assert!(error.contains("SFTP_HOST_KEY_CHECK=false"), "{error}");

        let error = format!("{:#}", load(Some("# nothing yet\n"), None).unwrap_err());
        assert!(
            error.contains("no host key for sftp.example.com"),
            "{error}"
        );

        let known_hosts = format!("other.example.com {}\n", public_key("ssh-ed25519", 1));
        let error = format!("{:#}", load(None, Some(&known_hosts)).unwrap_err());
        assert!(
            error.contains("no host key for sftp.example.com"),
            "{error}"
        );
    }

    #[test]
    fn check_can_be_disabled() {
        let check = |host_keys, known_hosts| {
            HostKeyCheck::load(false, host_keys, known_hosts, "sftp.example.com", 22)
        };
        assert!(matches!(check(None, None), Ok(HostKeyCheck::Disabled)));

        let key = public_key("ssh-ed25519", 1);
        let known_hosts = format!("sftp.example.com {key}");
        for (host_keys, known_hosts) in [
            (Some(key.as_str()), None),
            (None, Some(known_hosts.as_str())),
            // Configured even when it lists no key for this server.
            (Some(""), None),
        ] {
            let error = format!("{:#}", check(host_keys, known_hosts).unwrap_err());
            assert!(
                error.contains("SFTP_HOST_KEY_CHECK=false contradicts"),
                "{error}"
            );
        }

        let enabled = HostKeyCheck::load(true, Some(&key), None, "sftp.example.com", 22).unwrap();
        let HostKeyCheck::Verify(keys) = enabled else {
            panic!("the check is enabled");
        };
        assert_eq!(keys.verify(&blob("ssh-ed25519", 1)), Ok(()));
        assert!(HostKeyCheck::load(true, None, None, "sftp.example.com", 22).is_err());
    }

    #[test]
    fn rejects_invalid_host_keys() {
        let ed25519 = STANDARD.encode(blob("ssh-ed25519", 1));
        for (text, expected) in [
            (
                "MD5:16:27:ac:a5:76:28:2d:36:63:1b:56:4d:eb:df:a6:48",
                "only SHA256",
            ),
            ("SHA256:tooshort", "is not a SHA256 fingerprint"),
            ("ssh-ed25519", "expected a public key"),
            ("ssh-ed25519 not-base64!", "not valid base64"),
            (
                &format!("ssh-rsa {ed25519}"),
                "labelled ssh-rsa but its data is a ssh-ed25519 key",
            ),
            (
                &format!("sftp.example.com ssh-ed25519 {ed25519}"),
                "not valid base64",
            ),
        ] {
            let error = format!("{:#}", load(Some(text), None).unwrap_err());
            assert!(error.contains("SFTP_HOST_KEY: line 1"), "{text}: {error}");
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn known_hosts_plain_entries() {
        let text = format!(
            "# comment\n\nother.example.com {}\nsftp.example.com,192.0.2.10 {} comment\n",
            public_key("ssh-ed25519", 1),
            public_key("ssh-ed25519", 2)
        );
        let keys = load(None, Some(&text)).unwrap();
        assert_eq!(keys.verify(&blob("ssh-ed25519", 2)), Ok(()));
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Unknown)
        );

        // Host names don't depend on case.
        let keys = TrustedKeys::load(None, Some(&text), "SFTP.Example.com", 22).unwrap();
        assert_eq!(keys.verify(&blob("ssh-ed25519", 2)), Ok(()));
    }

    #[test]
    fn known_hosts_hashed_entries() {
        let text = format!(
            "{} {}\n{} {}\n",
            hashed("other.example.com"),
            public_key("ssh-ed25519", 1),
            hashed("sftp.example.com"),
            public_key("ssh-ed25519", 2),
        );
        let keys = load(None, Some(&text)).unwrap();
        assert_eq!(keys.verify(&blob("ssh-ed25519", 2)), Ok(()));
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Unknown)
        );
    }

    #[test]
    fn known_hosts_ports() {
        let text = format!(
            "sftp.example.com {}\n[sftp.example.com]:2222 {}\n{} {}\n",
            public_key("ssh-ed25519", 1),
            public_key("ssh-ed25519", 2),
            hashed("[sftp.example.com]:2200"),
            public_key("ssh-ed25519", 3),
        );
        let on_port =
            |port| TrustedKeys::load(None, Some(&text), "sftp.example.com", port).unwrap();
        assert_eq!(on_port(22).verify(&blob("ssh-ed25519", 1)), Ok(()));
        assert_eq!(
            on_port(22).verify(&blob("ssh-ed25519", 2)),
            Err(Rejection::Unknown)
        );
        assert_eq!(on_port(2222).verify(&blob("ssh-ed25519", 2)), Ok(()));
        assert_eq!(
            on_port(2222).verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Unknown)
        );
        assert_eq!(on_port(2200).verify(&blob("ssh-ed25519", 3)), Ok(()));
        let error = format!(
            "{:#}",
            TrustedKeys::load(None, Some(&text), "sftp.example.com", 2223).unwrap_err()
        );
        assert!(
            error.contains("no host key for [sftp.example.com]:2223"),
            "{error}"
        );
        assert!(
            error.contains("ssh-keyscan -p 2223 sftp.example.com"),
            "{error}"
        );
    }

    #[test]
    fn known_hosts_patterns() {
        let text = format!(
            "*.example.com,!backup?.example.com {}\n2001:db8::10 {}\n",
            public_key("ssh-ed25519", 1),
            public_key("ssh-ed25519", 2)
        );
        let keys = |host| TrustedKeys::load(None, Some(&text), host, 22);
        assert_eq!(
            keys("sftp.example.com")
                .unwrap()
                .verify(&blob("ssh-ed25519", 1)),
            Ok(())
        );
        assert!(keys("backup1.example.com").is_err());
        assert!(keys("example.org").is_err());
        assert_eq!(
            keys("2001:db8::10")
                .unwrap()
                .verify(&blob("ssh-ed25519", 2)),
            Ok(())
        );
    }

    #[test]
    fn known_hosts_only_keys_of_the_offered_type_match() {
        let text = format!(
            "sftp.example.com {}\nsftp.example.com {}\n",
            public_key("ssh-rsa", 1),
            public_key("ecdsa-sha2-nistp256", 2)
        );
        let keys = load(None, Some(&text)).unwrap();
        assert_eq!(keys.verify(&blob("ssh-rsa", 1)), Ok(()));
        assert_eq!(keys.verify(&blob("ecdsa-sha2-nistp256", 2)), Ok(()));
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Unknown)
        );
        assert_eq!(
            keys.algorithms(),
            Some(vec![
                "rsa-sha2-512",
                "rsa-sha2-256",
                "ssh-rsa",
                "ecdsa-sha2-nistp256"
            ])
        );
    }

    #[test]
    fn known_hosts_revoked_keys_are_rejected() {
        let text = format!(
            "sftp.example.com {key}\n@revoked * {key}\n@cert-authority *.example.com {ca}\nsftp.example.com {other}\n",
            key = public_key("ssh-ed25519", 1),
            ca = public_key("ssh-ed25519", 3),
            other = public_key("ssh-ed25519", 2),
        );
        let keys = load(None, Some(&text)).unwrap();
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Revoked)
        );
        // A certificate authority's key isn't a host key.
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 3)),
            Err(Rejection::Unknown)
        );
        assert_eq!(keys.verify(&blob("ssh-ed25519", 2)), Ok(()));

        // A revoked key stays rejected when SFTP_HOST_KEY trusts it.
        let keys = load(Some(&public_key("ssh-ed25519", 1)), Some(&text)).unwrap();
        assert_eq!(
            keys.verify(&blob("ssh-ed25519", 1)),
            Err(Rejection::Revoked)
        );
    }

    #[test]
    fn known_hosts_invalid_lines_fail() {
        let key = public_key("ssh-ed25519", 1);
        for (text, expected) in [
            (
                format!("@marker sftp.example.com {key}"),
                "unknown marker @marker",
            ),
            (
                "sftp.example.com ssh-ed25519".to_owned(),
                "expected a public key",
            ),
            ("sftp.example.com".to_owned(), "expected a public key"),
            (format!("|1|c2FsdA== {key}"), "|1|<salt>|<hash>"),
            (format!("@revoked {key}"), "expected a public key"),
        ] {
            let text = format!("# keys\n{text}\n");
            let error = format!("{:#}", load(None, Some(&text)).unwrap_err());
            assert!(
                error.contains("SFTP_KNOWN_HOSTS_FILE: line 2"),
                "{text}: {error}"
            );
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    #[test]
    fn fingerprints_match_ssh_keygen() {
        // An ed25519 public key and the fingerprint `ssh-keygen -lf` prints for it.
        let key =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHU1M9zb7fXwMWLiGPTlXJwl0bts94n4vUPU6jFIyig4";
        let blob = STANDARD
            .decode(key.split_whitespace().nth(1).unwrap())
            .unwrap();
        assert_eq!(blob_key_type(&blob), Some("ssh-ed25519"));
        assert_eq!(
            fingerprint(&blob),
            "SHA256:rrw/L9QgGKP0d1wkQX0WWQfWBxLI3uqKsgMso4KLdB0"
        );
    }
}
