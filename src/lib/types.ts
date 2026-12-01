// Every type the backend sends or takes is generated from the Rust types by ts-rs into ./bindings
// (see src-tauri/src/bindings.rs): change the Rust type, run `cargo test`, and commit the result.
// CI fails if the committed bindings don't match the Rust types. What's below is frontend-only.

import type {
  CmdError,
  DbBackupFile,
  Expect,
  Input,
  NewSiteRequest,
  Prefs,
  Provider,
  RunRecord,
  RunWhat,
  Scope,
  Step,
  StepReport,
  When,
} from './bindings';

export type * from './bindings';

// Names the frontend uses for parts of the generated types.
export type CmdErrorKind = CmdError['kind'];
export type WebServer = Prefs['webServer'];
export type NodeSource = Prefs['nodeSource'];
export type StepStatus = StepReport['status'];
export type RunOutcome = RunRecord['outcome'];
export type DbBackupKind = DbBackupFile['kind'];
export type NewSiteTemplate = NewSiteRequest['template'];
export type NewSiteDatabase = NewSiteRequest['database'];
export type ShareProvider = Provider;
export type ScheduleWhen = When;
export type ScheduleRun = RunWhat;
// ActionDef and its parts keep the TOML field names (snake_case).
export type ActionScope = Scope;
export type ActionInput = Input;
export type ActionStep = Step;
export type ActionExpect = Expect;

/** Where an action runs: a site, a service, or neither (global). Sent as separate command arguments. */
export interface ActionTarget {
  site?: string | null;
  service?: string | null;
}
