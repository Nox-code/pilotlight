//! PHP's CA bundle, `{root}\etc\ssl\cacert.pem` (php.ini's `curl.cainfo` and `openssl.cafile`).
//!
//! It is built, never edited: curl.se's copy (`cacert-upstream.pem`) followed by every certificate
//! in `custom\*.pem`. The monthly check replaces only the upstream copy and then rebuilds, so the
//! certificates added on the Certificates page survive it.
//!
//! A stack from before this split has only `cacert.pem`, maybe with certificates pasted in by
//! hand. [`ensure_split`] moves those into `custom\`: curl.se writes a "Name / ====" title above
//! each of its certificates, so a certificate without one was added by someone else.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{CertAddReport, CertificatesState, CustomCert};
use crate::util::fs::write_atomic;

/// Serialises everything that writes the bundle (the page, the monthly check, PHP installs).
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// File name the local site CA gets in `custom\`.
pub const SITE_CA_FILE: &str = "pilotlight-local-ca.pem";

pub struct Files {
    pub bundle: PathBuf,
    pub upstream: PathBuf,
    pub custom: PathBuf,
}

pub fn files(root: &Path) -> Files {
    let bundle = super::post::cacert_path(root);
    let dir = bundle.parent().unwrap_or(root).to_path_buf();
    Files {
        upstream: dir.join("cacert-upstream.pem"),
        custom: dir.join("custom"),
        bundle,
    }
}

// ---- pure: reading bundles -------------------------------------------------------------------

/// One certificate in a bundle: its lines (`start..=end`), DER, and whether curl.se's title sits
/// above it.
#[derive(Debug, Clone)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub der: Vec<u8>,
    pub titled: bool,
}

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

/// Every certificate in `text` that decodes; others are skipped.
pub fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() != BEGIN {
            i += 1;
            continue;
        }
        let Some(len) = lines[i..].iter().position(|l| l.trim() == END) else {
            break;
        };
        let end = i + len;
        let pem_text = lines[i..=end].join("\n");
        if let Ok(p) = pem::parse(&pem_text) {
            let titled = titled_at(&lines, i);
            out.push(Block {
                start: i,
                end,
                der: p.into_contents(),
                titled,
            });
        }
        i = end + 1;
    }
    out
}

/// curl.se's layout above a certificate: a name, a `====` rule, then maybe `#` comment lines
/// (newer bundles add `# Fingerprint (SHA-256): ...`).
fn titled_at(lines: &[&str], begin: usize) -> bool {
    let mut k = begin;
    while k > 0 && lines[k - 1].trim_start().starts_with('#') {
        k -= 1;
    }
    k >= 2 && is_rule(lines[k - 1]) && {
        let t = lines[k - 2].trim();
        !t.is_empty() && !t.starts_with('#') && !is_rule(t)
    }
}

fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3 && t.chars().all(|c| c == '=')
}

/// "Certificate data from Mozilla as of: ..." from curl.se's header.
pub fn upstream_date(text: &str) -> Option<String> {
    text.lines().take(40).find_map(|l| {
        l.trim_start_matches('#')
            .trim()
            .strip_prefix("Certificate data from Mozilla as of:")
            .map(|d| d.trim().to_string())
    })
}

/// Splits an old hand-edited bundle into curl.se's part (text without the others) and the
/// certificates someone added (DER). A bundle with no curl.se titles at all is not curl.se's:
/// it is kept whole as the upstream part rather than guessed at.
pub fn split_custom(text: &str) -> (String, Vec<Vec<u8>>) {
    let all = blocks(text);
    if !all.iter().any(|b| b.titled) {
        return (text.to_string(), Vec::new());
    }
    let custom: Vec<&Block> = all.iter().filter(|b| !b.titled).collect();
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = String::with_capacity(text.len());
    for (n, line) in lines.iter().enumerate() {
        if custom.iter().any(|b| n >= b.start && n <= b.end) {
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    (kept, custom.into_iter().map(|b| b.der.clone()).collect())
}

/// The bundle: curl.se's text, then each custom certificate under a comment naming its file.
pub fn compose(upstream: &str, custom: &[(String, String)]) -> String {
    let mut s = upstream.trim_end().to_string();
    s.push('\n');
    if !custom.is_empty() {
        s.push_str("\n# ---- Added on Pilotlight's Certificates page (etc\\ssl\\custom) ----\n");
        for (file, pem) in custom {
            s.push_str(&format!("\n# {file}\n{}\n", pem.trim_end()));
        }
    }
    s
}

pub fn to_pem(der: &[u8]) -> String {
    pem::encode_config(
        &pem::Pem::new("CERTIFICATE", der.to_vec()),
        pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF),
    )
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

pub struct Details {
    pub subject: String,
    pub common_name: Option<String>,
    pub issuer: String,
    pub not_after: i64,
}

pub fn details(der: &[u8]) -> Option<Details> {
    let (_, c) = x509_parser::parse_x509_certificate(der).ok()?;
    let d = Details {
        subject: c.subject().to_string(),
        common_name: c
            .subject()
            .iter_common_name()
            .next()
            .and_then(|a| a.as_str().ok())
            .map(str::to_string),
        issuer: c.issuer().to_string(),
        not_after: c.validity().not_after.timestamp(),
    };
    Some(d)
}

/// Every certificate in what the user gave: PEM text (one or many) or a single DER file.
pub fn read_input(bytes: &[u8]) -> CmdResult<Vec<Vec<u8>>> {
    let text = String::from_utf8_lossy(bytes);
    if text.contains("-----BEGIN") {
        let ders: Vec<Vec<u8>> = blocks(&text)
            .into_iter()
            .map(|b| b.der)
            .filter(|d| details(d).is_some())
            .collect();
        if ders.is_empty() {
            return Err(CmdError::invalid(
                "no certificate found: expected -----BEGIN CERTIFICATE----- blocks",
            ));
        }
        return Ok(ders);
    }
    if details(bytes).is_some() {
        return Ok(vec![bytes.to_vec()]);
    }
    Err(CmdError::invalid(
        "not a certificate: expected a PEM (.pem, .crt) or DER (.cer) file",
    ))
}

/// A file name for a certificate: its common name made safe, plus the start of its fingerprint.
pub fn file_name(der: &[u8]) -> String {
    let cn = details(der)
        .and_then(|d| d.common_name)
        .unwrap_or_else(|| "certificate".into());
    let mut slug: String = cn
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    let slug: String = slug.trim_matches('-').chars().take(48).collect();
    let fp: String = fingerprint(der).replace(':', "").chars().take(8).collect();
    format!(
        "{}-{}.pem",
        if slug.is_empty() {
            "certificate"
        } else {
            slug.trim_end_matches('-')
        },
        fp.to_lowercase()
    )
}

// ---- the stack's files -----------------------------------------------------------------------

/// Custom certificates as (file name, PEM text), sorted by name.
pub fn custom_files(dir: &Path) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.to_ascii_lowercase()
                .ends_with(".pem")
                .then(|| std::fs::read_to_string(e.path()).ok().map(|t| (name, t)))
                .flatten()
        })
        .collect();
    v.sort_by_key(|a| a.0.to_lowercase());
    v
}

/// Moves certificates added by hand to an old single-file bundle into `custom\` and writes the
/// upstream copy. Nothing to do once `cacert-upstream.pem` exists, or with no bundle at all.
pub fn ensure_split(root: &Path) -> CmdResult<()> {
    let f = files(root);
    if f.upstream.is_file() || !f.bundle.is_file() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&f.bundle)?;
    let (upstream, custom) = split_custom(&text);
    if !custom.is_empty() {
        std::fs::create_dir_all(&f.custom)?;
        for der in &custom {
            let path = f.custom.join(file_name(der));
            if !path.exists() {
                write_atomic(&path, to_pem(der).as_bytes())?;
            }
        }
        log::info!(
            "moved {} certificate(s) added to cacert.pem by hand into {}",
            custom.len(),
            f.custom.display()
        );
    }
    write_atomic(&f.upstream, upstream.as_bytes())?;
    Ok(())
}

/// Writes `cacert.pem` from the upstream copy and `custom\`. Without an upstream copy (PHP not
/// installed yet) there is nothing to build.
pub fn rebuild(root: &Path) -> CmdResult<()> {
    let f = files(root);
    let Ok(upstream) = std::fs::read_to_string(&f.upstream) else {
        return Ok(());
    };
    let text = compose(&upstream, &custom_files(&f.custom));
    if std::fs::read_to_string(&f.bundle).ok().as_deref() != Some(text.as_str()) {
        write_atomic(&f.bundle, text.as_bytes())?;
    }
    Ok(())
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn state(state: &AppState) -> CertificatesState {
    let root = state.root();
    let root_valid = config::validate_root(&root);
    if root_valid {
        let _g = lock();
        if let Err(e) = ensure_split(&root).and_then(|_| rebuild(&root)) {
            log::warn!("CA bundle: {e}");
        }
    }
    let f = files(&root);
    let bundle = std::fs::read_to_string(&f.bundle).unwrap_or_default();
    let upstream = std::fs::read_to_string(&f.upstream).unwrap_or_default();
    let now = now_secs();
    let custom: Vec<CustomCert> = custom_files(&f.custom)
        .into_iter()
        .map(|(file, text)| {
            let der = blocks(&text).into_iter().next().map(|b| b.der);
            let d = der.as_deref().and_then(details);
            CustomCert {
                file,
                subject: d
                    .as_ref()
                    .map_or_else(|| "Unreadable certificate".into(), |d| d.subject.clone()),
                issuer: d.as_ref().map_or_else(String::new, |d| d.issuer.clone()),
                not_after: d.as_ref().map(|d| d.not_after),
                sha256: der.as_deref().map(fingerprint).unwrap_or_default(),
                expired: d.as_ref().is_some_and(|d| d.not_after < now),
            }
        })
        .collect();
    let site_der = std::fs::read_to_string(crate::sites::certs::ca_crt_path(&state.paths.home))
        .ok()
        .and_then(|t| blocks(&t).into_iter().next())
        .map(|b| b.der);
    let site_ca = site_der
        .as_deref()
        .and_then(details)
        .map(|d| d.common_name.unwrap_or(d.subject));
    let site_ca_included = site_der.as_ref().is_some_and(|der| {
        let fp = fingerprint(der);
        custom.iter().any(|c| c.sha256 == fp)
    });
    let checked_at = std::fs::read_to_string(state.paths.home.join("cacert-checked"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    CertificatesState {
        root_valid,
        path: f.bundle.to_string_lossy().into_owned(),
        exists: f.bundle.is_file(),
        total: blocks(&bundle).len() as u32,
        upstream_path: f.upstream.to_string_lossy().into_owned(),
        upstream_count: blocks(&upstream).len() as u32,
        upstream_date: upstream_date(&upstream),
        checked_at,
        custom_dir: f.custom.to_string_lossy().into_owned(),
        custom,
        site_ca,
        site_ca_included,
    }
}

fn need_bundle(root: &Path) -> CmdResult<Files> {
    if !config::validate_root(root) {
        return Err(CmdError::invalid("choose a stack folder first"));
    }
    ensure_split(root)?;
    let f = files(root);
    if !f.upstream.is_file() {
        return Err(CmdError::invalid(
            "there is no CA bundle yet: installing PHP from Setup fetches it",
        ));
    }
    Ok(f)
}

/// Adds every certificate in `bytes` (see [`read_input`]) to `custom\` and rebuilds the bundle.
pub fn add(state: &AppState, bytes: &[u8]) -> CmdResult<CertAddReport> {
    let g = lock();
    let root = state.root();
    let f = need_bundle(&root)?;
    let ders = read_input(bytes)?;
    let upstream = std::fs::read_to_string(&f.upstream).unwrap_or_default();
    let in_upstream: Vec<Vec<u8>> = blocks(&upstream).into_iter().map(|b| b.der).collect();
    let have: Vec<String> = custom_files(&f.custom)
        .iter()
        .filter_map(|(_, t)| blocks(t).into_iter().next())
        .map(|b| fingerprint(&b.der))
        .collect();
    let (mut added, mut skipped) = (Vec::new(), Vec::new());
    std::fs::create_dir_all(&f.custom)?;
    for der in ders {
        let Some(d) = details(&der) else {
            skipped.push("A block that is not a valid X.509 certificate.".into());
            continue;
        };
        let name = d.common_name.clone().unwrap_or_else(|| d.subject.clone());
        if have.contains(&fingerprint(&der)) {
            skipped.push(format!("{name}: already added."));
        } else if in_upstream.contains(&der) {
            skipped.push(format!("{name}: already in curl.se's bundle."));
        } else {
            write_atomic(&f.custom.join(file_name(&der)), to_pem(&der).as_bytes())?;
            added.push(name);
        }
    }
    rebuild(&root)?;
    if !added.is_empty() {
        log::info!("added to the CA bundle: {}", added.join(", "));
    }
    drop(g);
    Ok(CertAddReport {
        added,
        skipped,
        state: self::state(state),
    })
}

/// Deletes one file from `custom\` and rebuilds the bundle.
pub fn remove(state: &AppState, file: &str) -> CmdResult<CertificatesState> {
    let g = lock();
    let root = state.root();
    let f = need_bundle(&root)?;
    if file.is_empty()
        || file.contains(['\\', '/', ':'])
        || file.starts_with('.')
        || !file.to_ascii_lowercase().ends_with(".pem")
    {
        return Err(CmdError::invalid(format!("not a certificate file: {file}")));
    }
    let path = f.custom.join(file);
    if !path.is_file() {
        return Err(CmdError::NotFound(format!(
            "{file} is not in {}",
            f.custom.display()
        )));
    }
    std::fs::remove_file(&path)?;
    rebuild(&root)?;
    log::info!("removed {file} from the CA bundle");
    drop(g);
    Ok(self::state(state))
}

/// Adds Pilotlight's local site CA, so PHP's curl trusts `https://<site>.<tld>`. A CA made since
/// (new TLD) replaces the one added before.
pub fn add_site_ca(state: &AppState) -> CmdResult<CertificatesState> {
    let g = lock();
    let root = state.root();
    let f = need_bundle(&root)?;
    let crt = crate::sites::certs::ca_crt_path(&state.paths.home);
    let text = std::fs::read_to_string(&crt).map_err(|_| {
        CmdError::NotFound(
            "there is no local site CA yet: turn on HTTPS on the Sites page first".into(),
        )
    })?;
    let der = blocks(&text)
        .into_iter()
        .next()
        .ok_or_else(|| CmdError::invalid(format!("{} holds no certificate", crt.display())))?
        .der;
    std::fs::create_dir_all(&f.custom)?;
    write_atomic(&f.custom.join(SITE_CA_FILE), to_pem(&der).as_bytes())?;
    rebuild(&root)?;
    drop(g);
    Ok(self::state(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cert(cn: &str) -> Vec<u8> {
        let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        p.distinguished_name.push(rcgen::DnType::CommonName, cn);
        p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let kp = rcgen::KeyPair::generate().unwrap();
        p.self_signed(&kp).unwrap().der().to_vec()
    }

    fn curl_bundle(names: &[(&str, &[u8])]) -> String {
        let mut s = String::from(
            "##\n## Bundle of CA Root Certificates\n##\n## Certificate data from Mozilla as of: Tue Nov  4 04:12:02 2026 GMT\n##\n\n",
        );
        for (n, der) in names {
            s.push_str(&format!(
                "{n}\n{}\n# Fingerprint (SHA-256): {}\n{}\n",
                "=".repeat(n.len()),
                fingerprint(der),
                to_pem(der)
            ));
        }
        s
    }

    #[test]
    fn reads_curl_bundles() {
        let (a, b) = (cert("Root A"), cert("Root B"));
        let text = curl_bundle(&[("Root A", &a), ("Root B", &b)]);
        let bl = blocks(&text);
        assert_eq!(bl.len(), 2);
        assert!(bl.iter().all(|b| b.titled));
        assert_eq!(bl[1].der, b);
        assert_eq!(
            upstream_date(&text).as_deref(),
            Some("Tue Nov  4 04:12:02 2026 GMT")
        );
        // CRLF files read the same
        assert_eq!(blocks(&text.replace('\n', "\r\n")).len(), 2);
    }

    #[test]
    fn hand_added_certificates_are_split_out() {
        let (a, b, mine) = (cert("Root A"), cert("Root B"), cert("Corp Proxy"));
        let mut text = curl_bundle(&[("Root A", &a)]);
        text.push_str(&format!("\n{}", to_pem(&mine)));
        text.push_str(&format!("\nRoot B\n======\n{}", to_pem(&b)));
        let (upstream, custom) = split_custom(&text);
        assert_eq!(custom, vec![mine.clone()]);
        let left = blocks(&upstream);
        assert!(left.iter().all(|b| b.titled));
        assert!(left.iter().any(|x| x.der == a));
        assert!(left.iter().any(|x| x.der == b));
        assert!(!left.iter().any(|x| x.der == mine));
    }

    #[test]
    fn a_bundle_without_curl_titles_is_left_whole() {
        let mine = cert("Only Mine");
        let text = to_pem(&mine);
        let (upstream, custom) = split_custom(&text);
        assert!(custom.is_empty());
        assert_eq!(upstream, text);
    }

    #[test]
    fn compose_puts_custom_after_upstream_and_survives_a_resplit() {
        let (a, mine) = (cert("Root A"), cert("Corp Proxy"));
        let upstream = curl_bundle(&[("Root A", &a)]);
        let out = compose(&upstream, &[(file_name(&mine), to_pem(&mine))]);
        let bl = blocks(&out);
        assert_eq!(bl.len(), 2);
        assert_eq!(bl[1].der, mine);
        // the custom part is not titled, so an old-style split would find it again
        assert!(!bl[1].titled);
        assert_eq!(compose(&upstream, &[]).trim_end(), upstream.trim_end());
    }

    #[test]
    fn input_can_be_pem_or_der() {
        let (a, b) = (cert("One"), cert("Two"));
        let both = format!("{}{}", to_pem(&a), to_pem(&b));
        assert_eq!(read_input(both.as_bytes()).unwrap(), vec![a.clone(), b]);
        assert_eq!(read_input(&a).unwrap(), vec![a]);
        assert!(read_input(b"hello").is_err());
        assert!(
            read_input(b"-----BEGIN CERTIFICATE-----\nnope\n-----END CERTIFICATE-----\n").is_err()
        );
    }

    #[test]
    fn file_names_are_safe_and_distinct() {
        let a = cert("ACME Corp / Proxy CA (2026)");
        let n = file_name(&a);
        assert!(n.starts_with("acme-corp-proxy-ca-2026-"), "{n}");
        assert!(n.ends_with(".pem"));
        assert!(!n.contains(['\\', '/', ' ']));
        assert_ne!(file_name(&cert("ACME Corp / Proxy CA (2026)")), n);
    }

    #[test]
    fn details_and_fingerprint() {
        let a = cert("Root A");
        let d = details(&a).unwrap();
        assert_eq!(d.common_name.as_deref(), Some("Root A"));
        assert!(d.subject.contains("Root A"));
        assert_eq!(fingerprint(&a).len(), 32 * 3 - 1);
    }

    #[test]
    fn split_then_rebuild_on_disk() {
        let root = tempfile::tempdir().unwrap();
        let f = files(root.path());
        std::fs::create_dir_all(f.bundle.parent().unwrap()).unwrap();
        let (a, mine) = (cert("Root A"), cert("Corp Proxy"));
        let mut text = curl_bundle(&[("Root A", &a)]);
        text.push_str(&to_pem(&mine));
        std::fs::write(&f.bundle, &text).unwrap();

        ensure_split(root.path()).unwrap();
        assert!(f.upstream.is_file());
        let custom = custom_files(&f.custom);
        assert_eq!(custom.len(), 1);
        rebuild(root.path()).unwrap();
        let built: Vec<Vec<u8>> = blocks(&std::fs::read_to_string(&f.bundle).unwrap())
            .into_iter()
            .map(|b| b.der)
            .collect();
        assert_eq!(built, vec![a.clone(), mine.clone()]);

        // a new upstream (the monthly check) keeps the custom one
        let b = cert("Root B");
        std::fs::write(&f.upstream, curl_bundle(&[("Root B", &b)])).unwrap();
        rebuild(root.path()).unwrap();
        let built: Vec<Vec<u8>> = blocks(&std::fs::read_to_string(&f.bundle).unwrap())
            .into_iter()
            .map(|b| b.der)
            .collect();
        assert_eq!(built, vec![b, mine]);

        // a second split is a no-op
        ensure_split(root.path()).unwrap();
        assert_eq!(custom_files(&f.custom).len(), 1);
    }
}
