//! Actions: list, edit, import and run.

use tauri::{AppHandle, Emitter};

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::types::*;

use super::blocking;

#[tauri::command]
pub async fn list_actions(app: AppHandle) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, |s| {
        let _ = std::fs::create_dir_all(&s.paths.actions); // so Open folder works
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

/// The actions offered on a site, a service, or globally (neither given).
#[tauri::command]
pub async fn action_offers(
    app: AppHandle,
    site: Option<String>,
    service: Option<String>,
) -> CmdResult<Vec<ActionOffer>> {
    blocking(app, move |s| {
        crate::actions::run::offers(s, &crate::actions::run::Target { site, service })
    })
    .await
}

/// Site actions for every site at once (the command palette).
#[tauri::command]
pub async fn site_action_offers(app: AppHandle) -> CmdResult<Vec<(String, Vec<ActionOffer>)>> {
    blocking(app, |s| {
        Ok(crate::ops::sites::found(s)
            .into_iter()
            .filter_map(|f| {
                crate::actions::run::offers(
                    s,
                    &crate::actions::run::Target {
                        site: Some(f.name.clone()),
                        service: None,
                    },
                )
                .ok()
                .map(|o| (f.name, o))
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn save_action(
    app: AppHandle,
    id: String,
    def: crate::actions::ActionDef,
    previous: Option<String>,
) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        crate::actions::store::save(
            &s.paths.actions,
            &s.paths.backups,
            &id,
            &def,
            previous.as_deref(),
        )?;
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

#[tauri::command]
pub async fn delete_action(app: AppHandle, id: String) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        crate::actions::store::delete(&s.paths.actions, &s.paths.backups, &id)?;
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

#[tauri::command]
pub async fn set_action_hidden(
    app: AppHandle,
    id: String,
    hidden: bool,
) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        {
            let mut cfg = s.cfg_mut();
            let before = cfg.hidden_actions.clone();
            cfg.hidden_actions.retain(|h| h != &id);
            if hidden {
                cfg.hidden_actions.push(id.clone());
            }
            if let Err(e) = config::save(&s.paths, &cfg) {
                cfg.hidden_actions = before;
                return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
            }
        }
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

/// TOML text of a definition (preview, copy to share).
#[tauri::command]
pub fn action_to_toml(def: crate::actions::ActionDef) -> CmdResult<String> {
    crate::actions::to_toml(&def).map_err(CmdError::Io)
}

/// A definition from TOML text (paste to import, the TOML tab), plus its validation problems.
#[tauri::command]
pub fn action_from_toml(text: String) -> CmdResult<(crate::actions::ActionDef, Vec<String>)> {
    let def = crate::actions::from_toml(&text).map_err(CmdError::invalid)?;
    let problems = crate::actions::validate(&def);
    Ok((def, problems))
}

#[tauri::command]
pub fn validate_action(def: crate::actions::ActionDef) -> Vec<String> {
    crate::actions::validate(&def)
}

/// Runs an action, streaming `actions://progress`. No op lock: service steps take it briefly.
#[tauri::command]
pub async fn run_action(
    app: AppHandle,
    id: String,
    site: Option<String>,
    service: Option<String>,
    inputs: std::collections::HashMap<String, String>,
    run_id: String,
) -> CmdResult<ActionRunReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::actions::run::run(
            s,
            &id,
            &crate::actions::run::Target { site, service },
            &inputs,
            &run_id,
            &|p| {
                let _ = emitter.emit("actions://progress", p);
            },
        )
    })
    .await
}

#[tauri::command]
pub fn cancel_action(run_id: String) {
    crate::actions::run::cancel(&run_id);
}
