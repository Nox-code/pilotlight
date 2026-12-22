//! System installs through winget (Git, nvm, the VC++ runtime, DBeaver).

use super::*;

pub fn winget_id(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Git => Some("Git.Git"),
        Tool::Nvm => Some("CoreyButler.NVMforWindows"),
        Tool::Vcredist => Some("Microsoft.VCRedist.2015+.x64"),
        Tool::Dbeaver => Some("DBeaver.DBeaver.Community"),
        _ => None,
    }
}

pub(super) fn winget(run: &Run, tool: Tool) -> CmdResult<InstallReport> {
    let id = winget_id(tool).ok_or_else(|| CmdError::invalid("not a winget package"))?;
    crate::util::sandbox::guard("winget install")?;
    if !detect::winget_available() {
        return Err(CmdError::not_found(
            "winget is not available; install App Installer from the Microsoft Store",
        ));
    }
    run.phase(
        "run",
        Some(format!(
            "winget install {id} (Windows may ask for permission)"
        )),
    );
    let mut cmd = crate::util::cmd::background("winget");
    cmd.args([
        "install",
        "--id",
        id,
        "--exact",
        "--source",
        "winget",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    let mut tail: Vec<String> = Vec::new();
    let out = crate::util::stream::run(&mut cmd, Duration::from_secs(30 * 60), &CANCEL, &mut |l| {
        // winget draws spinners and progress bars; skip lines that are only that
        let t = l.trim();
        if t.chars().any(|c| c.is_alphanumeric()) && !t.starts_with('█') && !t.starts_with('▒')
        {
            tail.push(t.to_string());
            if tail.len() > 12 {
                tail.remove(0);
            }
            run.line("run", t.to_string());
        }
    })
    .map_err(|e| CmdError::Io(format!("cannot run winget: {e}")))?;
    if out.cancelled {
        return Err(CmdError::Cancelled("the install was cancelled".into()));
    }
    // 0x8A15002B: already installed, no newer version
    let already = out.code == Some(0x8A15_002B_u32 as i32);
    if !out.success() && !already {
        return Err(CmdError::Io(format!(
            "winget failed (exit {:?}): {}",
            out.code,
            tail.last().cloned().unwrap_or_default()
        )));
    }
    let mut notes = vec![if already {
        format!("{id} is already installed and up to date.")
    } else {
        format!("Installed {id}.")
    }];
    match tool {
        Tool::Nvm => notes.push("Open a new terminal and run `nvm install lts` then `nvm use lts`; Pilotlight picks up the active Node.".into()),
        Tool::Git => notes.push("New terminals (and Pilotlight's) have git on PATH.".into()),
        Tool::Dbeaver => notes.push("Open it from the Databases page to connect to Pilotlight's MySQL or PostgreSQL.".into()),
        _ => {}
    }
    Ok(InstallReport {
        tool,
        version: String::new(),
        path: String::new(),
        notes,
        warnings: Vec::new(),
        verified: true,
    })
}
