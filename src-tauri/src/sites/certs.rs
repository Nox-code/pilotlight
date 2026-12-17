//! HTTPS for sites: a local certificate authority Pilotlight generates (pure Rust, nothing
//! downloaded), trusted for the current Windows user only, plus one certificate per site.
//!
//! The CA carries a Name Constraints extension limited to `.<tld>` and `localhost`, so even if its
//! key leaked it could not be used to impersonate any real website. Files live in
//! `PILOTLIGHT_HOME\certs`; site certificates sit in a folder named after the CA, so a new CA (new TLD)
//! never reuses certificates signed by the old one.

use std::hash::{Hash, Hasher};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType,
};

use crate::error::CmdError;
use crate::util::win::CREATE_NO_WINDOW;

pub struct Ca {
    pub crt: PathBuf,
    pub key: PathBuf,
    /// Common name, unique per CA (used to find it in the Windows store).
    pub name: String,
}

fn certs_dir(home: &Path) -> PathBuf {
    home.join("certs")
}

/// Pilotlight's site CA certificate, whether or not it exists yet.
pub fn ca_crt_path(home: &Path) -> PathBuf {
    certs_dir(home).join("pilotlight-ca.crt")
}

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::Io(format!("certificate: {e}"))
}

/// (year, month, day) of a unix time (pure; proleptic Gregorian).
pub fn civil(secs: u64) -> (i32, u8, u8) {
    let days = (secs / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    (y, m, d)
}

fn today() -> (i32, u8, u8) {
    civil(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    )
}

/// The CA for `tld`, created on first use. A CA made for another TLD is replaced (its name
/// constraint would reject the new domains); the caller then has to trust the new one.
pub fn ensure_ca(home: &Path, tld: &str) -> Result<Ca, CmdError> {
    let dir = certs_dir(home);
    let (crt, key, meta) = (
        dir.join("pilotlight-ca.crt"),
        dir.join("pilotlight-ca.key"),
        dir.join("pilotlight-ca.txt"),
    );
    if let Ok(m) = std::fs::read_to_string(&meta) {
        let mut lines = m.lines();
        if let (Some(t), Some(name)) = (lines.next(), lines.next()) {
            if t == tld && crt.is_file() && key.is_file() {
                return Ok(Ca {
                    crt,
                    key,
                    name: name.to_string(),
                });
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let (y, m, d) = today();
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "this PC".into());
    let name = format!(
        "Pilotlight local CA for .{tld} on {host} ({y}-{m:02}-{d:02} {})",
        std::process::id()
    );
    let mut params = CertificateParams::new(Vec::<String>::new()).map_err(err)?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, name.clone());
    dn.push(
        DnType::OrganizationName,
        "Pilotlight (local development only)",
    );
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName(tld.to_string()),
            GeneralSubtree::DnsName("localhost".into()),
        ],
        excluded_subtrees: Vec::new(),
    });
    params.not_before = rcgen::date_time_ymd(y, m, d);
    params.not_after = rcgen::date_time_ymd(y + 10, m, d.min(28));
    let kp = KeyPair::generate().map_err(err)?;
    let cert = params.self_signed(&kp).map_err(err)?;
    crate::util::fs::write_atomic(&crt, cert.pem().as_bytes())?;
    crate::util::fs::write_atomic(&key, kp.serialize_pem().as_bytes())?;
    crate::util::fs::write_atomic(&meta, format!("{tld}\n{name}\n").as_bytes())?;
    Ok(Ca { crt, key, name })
}

fn ca_folder(ca: &Ca) -> Result<PathBuf, CmdError> {
    let pem = std::fs::read(&ca.crt)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pem.hash(&mut h);
    Ok(ca
        .crt
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("sites-{:016x}", h.finish())))
}

/// `(crt, key)` for `domain` (also valid for `*.domain`), signed by `ca`, created when missing.
/// Valid 825 days from the day it is made.
pub fn site_cert(ca: &Ca, domain: &str) -> Result<(PathBuf, PathBuf), CmdError> {
    let dir = ca_folder(ca)?;
    let (crt, key) = (
        dir.join(format!("{domain}.crt")),
        dir.join(format!("{domain}.key")),
    );
    if crt.is_file() && key.is_file() {
        return Ok((crt, key));
    }
    std::fs::create_dir_all(&dir)?;
    let ca_key = KeyPair::from_pem(&std::fs::read_to_string(&ca.key)?).map_err(err)?;
    let issuer =
        Issuer::from_ca_cert_pem(&std::fs::read_to_string(&ca.crt)?, &ca_key).map_err(err)?;
    let mut params =
        CertificateParams::new(vec![domain.to_string(), format!("*.{domain}")]).map_err(err)?;
    params.subject_alt_names = vec![
        SanType::DnsName(domain.try_into().map_err(err)?),
        SanType::DnsName(format!("*.{domain}").as_str().try_into().map_err(err)?),
    ];
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, domain);
    params.distinguished_name = dn;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let (y, m, d) = today();
    params.not_before = rcgen::date_time_ymd(y, m, d);
    let end = std::time::SystemTime::now() + std::time::Duration::from_secs(825 * 86_400);
    let (ey, em, ed) = civil(
        end.duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    params.not_after = rcgen::date_time_ymd(ey, em, ed);
    let kp = KeyPair::generate().map_err(err)?;
    let cert = params.signed_by(&kp, &issuer).map_err(err)?;
    crate::util::fs::write_atomic(&crt, cert.pem().as_bytes())?;
    crate::util::fs::write_atomic(&key, kp.serialize_pem().as_bytes())?;
    Ok((crt, key))
}

fn certutil(args: &[&str]) -> Result<bool, CmdError> {
    let exe = crate::util::win::system_dir().join("certutil.exe");
    let status = std::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| CmdError::win32(format!("cannot run certutil: {e}")))?;
    Ok(status.success())
}

/// Whether the current user's Trusted Root store holds the CA.
pub fn is_trusted(ca: &Ca) -> bool {
    certutil(&["-user", "-store", "Root", &ca.name]).unwrap_or(false)
}

/// Adds the CA to the current user's Trusted Root store. Windows asks the user to confirm;
/// declining gives `Cancelled`.
pub fn trust(ca: &Ca) -> Result<(), CmdError> {
    crate::util::sandbox::guard("trusting a certificate")?;
    let path = ca.crt.to_string_lossy().into_owned();
    if certutil(&["-user", "-addstore", "Root", &path])? && is_trusted(ca) {
        Ok(())
    } else {
        Err(CmdError::Cancelled(
            "the certificate was not added (the Windows prompt was declined)".into(),
        ))
    }
}

/// Removes the CA from the current user's Trusted Root store (no-op if absent).
pub fn untrust(ca: &Ca) -> Result<(), CmdError> {
    if is_trusted(ca) {
        crate::util::sandbox::guard("removing a trusted certificate")?;
        certutil(&["-user", "-delstore", "Root", &ca.name])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(951_782_400), (2000, 2, 29));
        assert_eq!(civil(1_793_836_800), (2026, 11, 5));
    }

    #[test]
    fn ca_is_reused_per_tld_and_signs_site_certs() {
        let home = tempfile::tempdir().unwrap();
        let ca = ensure_ca(home.path(), "test").unwrap();
        let again = ensure_ca(home.path(), "test").unwrap();
        assert_eq!(ca.name, again.name, "same TLD reuses the CA");
        let pem = std::fs::read_to_string(&ca.crt).unwrap();
        assert!(pem.starts_with("-----BEGIN CERTIFICATE-----"));

        let (crt, key) = site_cert(&ca, "ally.test").unwrap();
        assert!(crt.is_file() && key.is_file());
        let (crt2, _) = site_cert(&ca, "ally.test").unwrap();
        assert_eq!(crt, crt2);
        // the site cert is signed by the CA and covers the wildcard
        let der = pem::parse(std::fs::read_to_string(&crt).unwrap()).unwrap();
        let (_, parsed) = x509_parser::parse_x509_certificate(der.contents()).unwrap();
        let ca_der = pem::parse(&pem).unwrap();
        let (_, ca_parsed) = x509_parser::parse_x509_certificate(ca_der.contents()).unwrap();
        assert_eq!(parsed.issuer(), ca_parsed.subject());
        assert!(
            parsed
                .verify_signature(Some(ca_parsed.public_key()))
                .is_ok(),
            "not signed by the CA"
        );
        let sans = parsed
            .subject_alternative_name()
            .unwrap()
            .unwrap()
            .value
            .general_names
            .len();
        assert_eq!(sans, 2);
        assert!(
            ca_parsed.name_constraints().unwrap().is_some(),
            "CA must be name-constrained"
        );

        let other = ensure_ca(home.path(), "localhost").unwrap();
        assert_ne!(other.name, ca.name, "a new TLD gets a new CA");
        let (crt3, _) = site_cert(&other, "ally.localhost").unwrap();
        assert_ne!(crt3.parent(), crt.parent(), "site certs are kept per CA");
    }
}
