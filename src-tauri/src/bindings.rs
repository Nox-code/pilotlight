//! The TypeScript types the frontend uses for everything a command sends or takes
//! (`src/lib/bindings/`), generated from the Rust types by ts-rs so the two can't drift apart.
//!
//! `cargo test` regenerates them; commit the result. CI regenerates them too and fails if the
//! committed files differ. `src/lib/types.ts` re-exports them next to the frontend's own types.

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ts_rs::{Config, TS};

    use crate::error::CmdError;
    use crate::types::*;
    use crate::updater::{UpdateInfo, UpdateProgress};

    fn export<T: TS + 'static>(cfg: &Config) {
        T::export_all(cfg).unwrap_or_else(|e| panic!("cannot export {}: {e}", T::name(cfg)));
    }

    /// Writes every binding afresh: the folder is emptied first, so a type that is gone loses its
    /// file too.
    #[test]
    fn export_typescript_bindings() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/lib/bindings");
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                if e.path().extension().is_some_and(|x| x == "ts") {
                    std::fs::remove_file(e.path()).unwrap();
                }
            }
        }
        // u64 sizes, timestamps and counts all fit in a JS number
        let cfg = Config::new().with_large_int("number").with_out_dir(&dir);
        export::<CmdError>(&cfg);
        export::<UpdateInfo>(&cfg);
        export::<UpdateProgress>(&cfg);
        export::<ServiceState>(&cfg);
        export::<HealthKind>(&cfg);
        export::<Mode>(&cfg);
        export::<AppConfig>(&cfg);
        export::<LogSource>(&cfg);
        export::<ServiceInfo>(&cfg);
        export::<ServiceStatus>(&cfg);
        export::<ProcessRef>(&cfg);
        export::<PortStatus>(&cfg);
        export::<ServiceSample>(&cfg);
        export::<MonitorTick>(&cfg);
        export::<ActionResult>(&cfg);
        export::<ActionReport>(&cfg);
        export::<PhpVersion>(&cfg);
        export::<CrashNotice>(&cfg);
        export::<Site>(&cfg);
        export::<DoctorReport>(&cfg);
        export::<ArtisanResult>(&cfg);
        export::<SiteProc>(&cfg);
        export::<SiteNode>(&cfg);
        export::<SitesState>(&cfg);
        export::<BrokenSite>(&cfg);
        export::<SitesApplyReport>(&cfg);
        export::<PhpExtension>(&cfg);
        export::<PhpIniInfo>(&cfg);
        export::<HookVersion>(&cfg);
        export::<PhpState>(&cfg);
        export::<ApacheModPhp>(&cfg);
        export::<PhpSwitchReport>(&cfg);
        export::<PhpStep>(&cfg);
        export::<PhpProgress>(&cfg);
        export::<PhpDone>(&cfg);
        export::<NukePreview>(&cfg);
        export::<NukeFailure>(&cfg);
        export::<NukeReport>(&cfg);
        export::<LogChunk>(&cfg);
        export::<ScriptInfo>(&cfg);
        export::<ScriptResult>(&cfg);
        export::<ApacheIncludeStatus>(&cfg);
        export::<NewSiteCheck>(&cfg);
        export::<NewSiteFix>(&cfg);
        export::<DbServerState>(&cfg);
        export::<DbServer>(&cfg);
        export::<DbInfo>(&cfg);
        export::<SiteDb>(&cfg);
        export::<DbEngine>(&cfg);
        export::<DatabasesState>(&cfg);
        export::<DbTools>(&cfg);
        export::<ShareCheck>(&cfg);
        export::<ShareInfo>(&cfg);
        export::<SharesState>(&cfg);
        export::<ThemeInfo>(&cfg);
        export::<ThemeError>(&cfg);
        export::<ThemesState>(&cfg);
        export::<SiteRedis>(&cfg);
        export::<SiteRedisFix>(&cfg);
        export::<ServiceVersionReport>(&cfg);
        export::<NodeVersionReport>(&cfg);
        export::<ProfileChange>(&cfg);
        export::<ProfileInfo>(&cfg);
        export::<ProfileStartable>(&cfg);
        export::<ProfilesState>(&cfg);
        export::<ProfileReport>(&cfg);
        export::<ProfileDone>(&cfg);
        export::<DbBackupFile>(&cfg);
        export::<RestoreResult>(&cfg);
        export::<MailState>(&cfg);
        export::<MailpitInfo>(&cfg);
        export::<MailMessage>(&cfg);
        export::<PhpMail>(&cfg);
        export::<SiteMail>(&cfg);
        export::<MailFixReport>(&cfg);
        export::<DbBackup>(&cfg);
        export::<NewSiteEnv>(&cfg);
        export::<NewSiteRequest>(&cfg);
        export::<NewSiteProgress>(&cfg);
        export::<NewSiteReport>(&cfg);
        export::<ActionInfo>(&cfg);
        export::<ActionOffer>(&cfg);
        export::<ActionProgress>(&cfg);
        export::<StepReport>(&cfg);
        export::<ActionRunReport>(&cfg);
        export::<Tool>(&cfg);
        export::<PathTool>(&cfg);
        export::<ToolHealth>(&cfg);
        export::<ToolStatus>(&cfg);
        export::<SetupState>(&cfg);
        export::<AvailableVersion>(&cfg);
        export::<ToolUpdate>(&cfg);
        export::<CacertStatus>(&cfg);
        export::<CustomCert>(&cfg);
        export::<CertificatesState>(&cfg);
        export::<CertAddReport>(&cfg);
        export::<InstallProgress>(&cfg);
        export::<InstallReport>(&cfg);
        export::<WebServerReport>(&cfg);
        export::<RunRecord>(&cfg);
        export::<ScheduleInfo>(&cfg);
        export::<CronicalJob>(&cfg);
        export::<CronicalState>(&cfg);
        export::<SchedulesState>(&cfg);
        export::<WhenPreview>(&cfg);
        export::<SchedulePreset>(&cfg);
        export::<ScheduleAlert>(&cfg);
        export::<PhpPoolGroup>(&cfg);
        export::<PhpPoolState>(&cfg);
        export::<ConfigFile>(&cfg);
        export::<ConfigText>(&cfg);
        export::<ConfigSaveReport>(&cfg);
        export::<BackupList>(&cfg);
        export::<BackupDiff>(&cfg);
        export::<RestoreReport>(&cfg);
        export::<ApacheModule>(&cfg);
        export::<ApacheModules>(&cfg);
        write_index(&dir);
    }

    /// `index.ts`: every binding, so the frontend can `export type * from './bindings'`.
    fn write_index(dir: &std::path::Path) {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let stem = name.strip_suffix(".ts")?;
                (stem != "index").then(|| stem.to_string())
            })
            .collect();
        names.sort();
        let mut out = String::from(
            "// Generated by `cargo test` (src-tauri/src/bindings.rs). Do not edit this file manually.

",
        );
        for n in names {
            out.push_str(&format!(
                "export type {{ {n} }} from './{n}';
"
            ));
        }
        std::fs::write(dir.join("index.ts"), out).unwrap();
    }
}
