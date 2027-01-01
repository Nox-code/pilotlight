//! Staying up to date: newer versions of installed tools, and the CA bundle PHP uses.

use super::*;

/// Newer releases of what the stack has: the newest on each installed line for versioned tools,
/// the latest for single-copy ones. Catalogs are fetched in parallel (cached for an hour); one
/// that cannot be reached is skipped, so being offline shows nothing rather than an error.
pub fn check_updates(state: &AppState, refresh: bool) -> Vec<ToolUpdate> {
    let root = state.root();
    if !config::validate_root(&root) {
        return Vec::new();
    }
    let setup = setup_state(state);
    let installed = |t: Tool| {
        setup
            .tools
            .iter()
            .find(|s| s.tool == t)
            .map(|s| s.installed.clone())
            .unwrap_or_default()
    };
    let mut found: Vec<(usize, Vec<ToolUpdate>)> = std::thread::scope(|sc| {
        let mut jobs = Vec::new();
        for (i, &tool) in updates::VERSIONED.iter().chain(updates::SINGLE).enumerate() {
            let have = installed(tool);
            if have.is_empty() {
                continue;
            }
            let root = &root;
            jobs.push(sc.spawn(move || {
                let single = updates::SINGLE.contains(&tool);
                // read the installed version first: no catalog fetch for a copy that says nothing
                let current = if single {
                    updates::single_version(root, tool)
                } else {
                    None
                };
                if single && current.is_none() {
                    return (i, Vec::new());
                }
                let Ok(cat) = catalog_for(tool, refresh) else {
                    return (i, Vec::new());
                };
                (
                    i,
                    match current {
                        Some(v) => updates::newer_single(&v, &cat).into_iter().collect(),
                        None => updates::newer_on_line(tool, &have, &cat),
                    },
                )
            }));
        }
        jobs.into_iter().filter_map(|j| j.join().ok()).collect()
    });
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().flat_map(|(_, u)| u).collect()
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// When the CA bundle is checked: `Status` only reports, `IfDue` checks monthly (Pilotlight's start),
/// `Now` checks regardless (Setup's "Check now").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacertCheck {
    Status,
    IfDue,
    Now,
}

/// Checks the stack's copy of curl.se's CA bundle against curl.se's published SHA-256 (see
/// [`CacertCheck`]), and replaces it when curl.se has a newer one; `cacert.pem` is then rebuilt
/// (backup first) with the certificates added on the Certificates page kept (see [`cabundle`]).
/// A stack without a bundle is left alone: installing PHP fetches it.
pub fn check_cacert(state: &AppState, when: CacertCheck) -> CmdResult<CacertStatus> {
    let root = state.root();
    let path = post::cacert_path(&root);
    let stamp = state.paths.home.join("cacert-checked");
    let last = std::fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    let mut st = CacertStatus {
        path: path.to_string_lossy().into_owned(),
        exists: path.is_file(),
        checked_at: last,
        message: None,
        backup: None,
    };
    let go = match when {
        CacertCheck::Status => false,
        CacertCheck::IfDue => updates::cacert_due(last, now_secs()),
        CacertCheck::Now => true,
    };
    if !go || !config::validate_root(&root) || !st.exists {
        return Ok(st);
    }
    let _ca_lock = cabundle::lock();
    cabundle::ensure_split(&root)?;
    let upstream = cabundle::files(&root).upstream;
    let sums = download::get_text(post::CACERT_SHA_URL)?;
    let sha = catalog::checksum_from_list(&sums, Some("cacert.pem"))
        .or_else(|| catalog::checksum_from_list(&sums, None))
        .ok_or_else(|| CmdError::invalid("no SHA-256 in cacert.pem.sha256"))?;
    if download::sha256_hex(&std::fs::read(&upstream)?).eq_ignore_ascii_case(&sha) {
        st.message = Some("The CA bundle is up to date.".into());
        cabundle::rebuild(&root)?;
    } else {
        let tmp = path.with_file_name("cacert.pem.download");
        let never = AtomicBool::new(false);
        download::download(
            post::CACERT_URL,
            &tmp,
            &Expect::Sha256(sha),
            &never,
            &mut |_, _| {},
        )?;
        let backup =
            crate::util::fs::backup_file(&path, &state.paths.backups, "a CA bundle update")?;
        std::fs::rename(&tmp, &upstream)
            .map_err(|e| CmdError::Io(format!("cannot replace {}: {e}", upstream.display())))?;
        cabundle::rebuild(&root)?;
        let kept = cabundle::custom_files(&cabundle::files(&root).custom).len();
        st.message = Some(if kept == 0 {
            "Updated the CA bundle (cacert.pem) from curl.se.".into()
        } else {
            format!("Updated the CA bundle (cacert.pem) from curl.se, keeping the {kept} certificate{} you added.", if kept == 1 { "" } else { "s" })
        });
        st.backup = Some(backup.to_string_lossy().into_owned());
    }
    let now = now_secs();
    std::fs::write(&stamp, now.to_string())?;
    st.checked_at = Some(now);
    Ok(st)
}
