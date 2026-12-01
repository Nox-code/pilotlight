//! Running actions: where they apply (scope + `when`), placeholder values, and the step runner.
//!
//! Pilotlight decides whether a step worked, not the command: after a step runs, its exit code and
//! every `expect` check are evaluated here, and the first failure becomes the step's reason.
//! A failed step stops the chain unless it has `on_fail = "continue"`; steps whose `only_if`
//! guards fail are skipped.

use std::collections::HashMap;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::guards::{self, Facts};
use super::{expand, ActionDef, OnFail, Scope, Step};
use crate::error::{CmdError, CmdResult};
use crate::ops::{sites as site_ops, win_path};
use crate::services::manifest::ResolvedService;
use crate::sites::Found;
use crate::state::AppState;
use crate::types::{ActionOffer, ActionProgress, ActionRunReport, ServiceState, StepReport};
use crate::util::stream;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const DEFAULT_WAIT: u64 = 10;
/// Output kept per step for the checks (the log file has everything).
const MAX_CHECKED_OUTPUT: usize = 4 * 1024 * 1024;

/// Where an action is run: a site, a service, or neither (global).
#[derive(Debug, Clone, Default)]
pub struct Target {
    pub site: Option<String>,
    pub service: Option<String>,
}

/// Everything known about the place an action runs, for guards and placeholders.
pub struct Ctx<'a> {
    state: &'a AppState,
    site: Option<Found>,
    service: Option<ResolvedService>,
    php_dir: Option<PathBuf>,
    path_var: String,
    cwd: PathBuf,
    modules: OnceLock<Vec<String>>,
    inputs: HashMap<String, String>,
    date: String,
    time: String,
}

pub(crate) fn local_now() -> (String, String) {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime fills the struct it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    (
        format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay),
        format!("{:02}{:02}{:02}", t.wHour, t.wMinute, t.wSecond),
    )
}

impl<'a> Ctx<'a> {
    pub fn new(state: &'a AppState, target: &Target) -> CmdResult<Self> {
        let site = match &target.site {
            Some(name) => Some(
                site_ops::found(state)
                    .into_iter()
                    .find(|s| &s.name == name)
                    .ok_or_else(|| CmdError::not_found(format!("no site named {name}")))?,
            ),
            None => None,
        };
        let service = match &target.service {
            Some(name) => Some(state.service(name)?),
            None => None,
        };
        let php_dir = site
            .as_ref()
            .and_then(|s| site_ops::site_php_dir(state, &s.name))
            .or_else(|| {
                state
                    .cfg()
                    .versions
                    .get("php")
                    .map(|v| crate::php::discover::php_root(&state.root()).join(v))
            })
            .filter(|d| d.join("php.exe").is_file());
        let cwd = site
            .as_ref()
            .map(|s| s.path.clone())
            .unwrap_or_else(|| state.root());
        let (path_var, _) = site_ops::stack_path(state, &cwd);
        let (date, time) = local_now();
        Ok(Self {
            state,
            site,
            service,
            php_dir,
            path_var,
            cwd,
            modules: OnceLock::new(),
            inputs: HashMap::new(),
            date,
            time,
        })
    }

    fn site_url(&self, s: &Found) -> String {
        let scheme = site_ops::scheme(self.state);
        let port = site_ops::apache_port(self.state);
        if scheme == "http" && port != 80 {
            format!("http://{}:{port}", s.domain)
        } else {
            format!("{scheme}://{}", s.domain)
        }
    }

    /// The value of a placeholder, `None` when it does not apply here.
    pub fn lookup(&self, name: &str) -> Option<String> {
        if let Some(id) = name.strip_prefix("input.") {
            return self.inputs.get(id).cloned();
        }
        let site = self.site.as_ref();
        let svc = self.service.as_ref();
        Some(match name {
            "root" => win_path(&self.state.root()),
            "home" => win_path(&self.state.paths.home),
            "php" => win_path(&self.php_dir.as_ref()?.join("php.exe")),
            "php.dir" => win_path(self.php_dir.as_ref()?),
            "php.version" => crate::php::discover::parse_version(
                &self.php_dir.as_ref()?.file_name()?.to_string_lossy(),
            ),
            "date" => self.date.clone(),
            "time" => self.time.clone(),
            "site.name" => site?.name.clone(),
            "site.domain" => site?.domain.clone(),
            "site.path" => win_path(&site?.path),
            "site.public" => win_path(&site?.doc_root),
            "site.url" => self.site_url(site?),
            "service.name" => svc?.name.clone(),
            "service.port" => svc?.port?.to_string(),
            "service.bin" => win_path(&svc?.bin),
            "service.dir" => win_path(svc?.bin.parent()?),
            _ => return None,
        })
    }

    pub fn expand(&self, text: &str) -> String {
        expand(text, &|n| self.lookup(n))
    }

    /// `rel` against the site folder (else the root); absolute paths stay as they are.
    fn resolve(&self, rel: &str) -> PathBuf {
        let p = PathBuf::from(self.expand(rel).replace('/', "\\"));
        if p.is_absolute() {
            p
        } else {
            self.cwd.join(p)
        }
    }
}

impl Facts for Ctx<'_> {
    fn laravel(&self) -> Option<bool> {
        self.site
            .as_ref()
            .map(|s| crate::sites::is_laravel(&s.path))
    }
    fn exists(&self, rel: &str) -> bool {
        self.resolve(rel).exists()
    }
    fn env(&self, key: &str) -> Option<String> {
        let site = self.site.as_ref()?;
        crate::ops::artisan::read_env(&site.path)
            .and_then(|t| crate::ops::artisan::env_value(&t, key))
    }
    fn service(&self, name: &str) -> bool {
        self.state
            .resolved()
            .iter()
            .any(|s| s.name == name && s.enabled)
    }
    fn running(&self, name: &str) -> bool {
        self.state.supervisor.status(name).state == ServiceState::Running
    }
    fn ext(&self, name: &str) -> bool {
        let mods = self.modules.get_or_init(|| {
            self.php_dir
                .as_ref()
                .and_then(|d| crate::ops::new_site::php_modules(&d.join("php.exe")))
                .unwrap_or_default()
        });
        mods.iter().any(|m| m == name)
    }
    fn php_version(&self) -> Option<Vec<u64>> {
        let folder = self
            .php_dir
            .as_ref()?
            .file_name()?
            .to_string_lossy()
            .into_owned();
        Some(crate::php::discover::version_key(
            &crate::php::discover::parse_version(&folder),
        ))
    }
    fn tool(&self, name: &str) -> bool {
        let find = |exe: &str| std::env::split_paths(&self.path_var).any(|d| d.join(exe).is_file());
        match name {
            "node" => find("node.exe"),
            "npm" => find("npm.cmd"),
            "git" => find("git.exe"),
            "composer" => find("composer.bat") || find("composer.cmd") || find("composer.exe"),
            _ => false,
        }
    }
}

/// Why the action cannot run here, if it cannot.
pub fn unavailable(def: &ActionDef, ctx: &Ctx) -> Option<String> {
    match def.scope {
        Scope::Site if ctx.site.is_none() => return Some("pick a site to run it on".into()),
        Scope::Service => match &ctx.service {
            None => return Some("pick a service to run it on".into()),
            Some(s) if !def.service.is_empty() && def.service != s.name => {
                return Some(format!("it is for {}", def.service))
            }
            _ => {}
        },
        _ => {}
    }
    guards::first_failure(&def.when, ctx)
}

/// Whether the action is listed for this target at all (scope and service match; guards may
/// still disable it).
pub fn applies(def: &ActionDef, target: &Target) -> bool {
    match def.scope {
        Scope::Global => target.site.is_none() && target.service.is_none(),
        Scope::Site => target.site.is_some(),
        Scope::Service => target
            .service
            .as_deref()
            .is_some_and(|s| def.service.is_empty() || def.service == s),
    }
}

/// The actions offered for a target, with availability.
pub fn offers(state: &AppState, target: &Target) -> CmdResult<Vec<ActionOffer>> {
    let ctx = Ctx::new(state, target)?;
    let hidden = state.cfg().hidden_actions;
    Ok(super::store::list(&state.paths.actions, &hidden)
        .into_iter()
        .filter(|a| !a.hidden && a.problems.is_empty())
        .filter_map(|a| a.def.map(|d| (a.id, d)))
        .filter(|(_, d)| applies(d, target))
        .map(|(id, d)| {
            let reason = unavailable(&d, &ctx);
            ActionOffer {
                id,
                label: d.label.clone(),
                description: d.description.clone(),
                group: d.group.clone(),
                pinned: d.pinned,
                confirm: (!d.confirm.is_empty()).then(|| ctx.expand(&d.confirm)),
                inputs: d.inputs.clone(),
                steps: d.steps.iter().map(|s| ctx.expand(&s.title())).collect(),
                available: reason.is_none(),
                reason,
            }
        })
        .collect())
}

static RUNS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

fn runs() -> std::sync::MutexGuard<'static, Option<HashMap<String, Arc<AtomicBool>>>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stops a running action (the current step is killed; later steps do not run).
pub fn cancel(run_id: &str) {
    if let Some(flag) = runs().as_ref().and_then(|m| m.get(run_id)) {
        flag.store(true, Ordering::SeqCst);
    }
}

struct Unregister(String);
impl Drop for Unregister {
    fn drop(&mut self) {
        if let Some(m) = runs().as_mut() {
            m.remove(&self.0);
        }
    }
}

/// Checks typed input values against the definition (pure).
pub fn check_inputs(
    def: &ActionDef,
    given: &HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    for input in &def.inputs {
        let v = given
            .get(&input.id)
            .map(|v| v.trim().to_string())
            .unwrap_or_else(|| input.default.clone());
        if v.is_empty() && !input.optional {
            return Err(format!("{} is required", input.label));
        }
        if !input.choices.is_empty() && !v.is_empty() && !input.choices.contains(&v) {
            return Err(format!(
                "{}: pick one of {}",
                input.label,
                input.choices.join(", ")
            ));
        }
        super::check_input(&v).map_err(|e| format!("{}: {e}", input.label))?;
        out.insert(input.id.clone(), v);
    }
    Ok(out)
}

/// Result of the built-in checks after a step (pure parts take the gathered facts).
pub fn exit_ok(expect: &super::Expect, code: Option<i32>) -> Result<(), String> {
    if expect.any_exit {
        return Ok(());
    }
    let allowed: &[i32] = if expect.exit.is_empty() {
        &[0]
    } else {
        &expect.exit
    };
    match code {
        Some(c) if allowed.contains(&c) => Ok(()),
        Some(c) => Err(format!(
            "exit code {c} (expected {})",
            allowed
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(" or ")
        )),
        None => Err("it did not exit normally".into()),
    }
}

/// Output checks, case-insensitive (pure).
pub fn output_ok(
    expect: &super::Expect,
    output: &str,
    expand: &dyn Fn(&str) -> String,
) -> Result<(), String> {
    let low = output.to_lowercase();
    if let Some(m) = expect
        .output_has
        .iter()
        .map(|s| expand(s))
        .find(|s| !low.contains(&s.to_lowercase()))
    {
        return Err(format!("the output did not contain {m:?}"));
    }
    if let Some(m) = expect
        .output_lacks
        .iter()
        .map(|s| expand(s))
        .find(|s| low.contains(&s.to_lowercase()))
    {
        return Err(format!("the output contained {m:?}"));
    }
    Ok(())
}

fn url_status(url: &str) -> Option<u16> {
    let curl = crate::util::win::system_dir().join("curl.exe");
    let mut c = Command::new(curl);
    // --ssl-no-revoke: Pilotlight's local CA has no revocation list for Windows to check
    c.args([
        "-s",
        "-o",
        "NUL",
        "-w",
        "%{http_code}",
        "--max-time",
        "5",
        "--ssl-no-revoke",
        url,
    ])
    .creation_flags(crate::util::win::CREATE_NO_WINDOW);
    let out = c.output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .ok()
        .filter(|c: &u16| *c != 0)
}

struct Runner<'a> {
    emit: &'a dyn Fn(ActionProgress),
    run_id: String,
    log: Option<std::fs::File>,
    cancel: Arc<AtomicBool>,
}

impl Runner<'_> {
    fn send(
        &self,
        step: Option<usize>,
        status: Option<&str>,
        line: Option<String>,
        reason: Option<String>,
    ) {
        (self.emit)(ActionProgress {
            run_id: self.run_id.clone(),
            step,
            status: status.map(String::from),
            line,
            reason,
        });
    }

    fn line(&mut self, step: usize, l: String) {
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{l}");
        }
        self.send(Some(step), None, Some(l), None);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Waits until `ok()` or `secs` pass (or cancel).
    fn wait_for(&self, secs: u64, ok: &dyn Fn() -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(secs);
        loop {
            if ok() {
                return true;
            }
            if Instant::now() >= until || self.cancelled() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
    }

    fn command(
        &mut self,
        i: usize,
        cmd: &mut Command,
        timeout: Duration,
    ) -> Result<(Option<i32>, String), String> {
        let mut out = String::new();
        let cancel = self.cancel.clone();
        let outcome = stream::run(cmd, timeout, &cancel, &mut |l| {
            if out.len() < MAX_CHECKED_OUTPUT {
                out.push_str(&l);
                out.push('\n');
            }
            self.line(i, l);
        })
        .map_err(|e| format!("could not start it: {e}"))?;
        if outcome.cancelled {
            return Err("cancelled".into());
        }
        if outcome.timed_out {
            return Err(format!(
                "it ran past {} s and was stopped",
                timeout.as_secs()
            ));
        }
        Ok((outcome.code, out))
    }

    /// Runs one step and applies the built-in checks. `Err` is the failure reason.
    fn step(&mut self, i: usize, step: &Step, ctx: &Ctx) -> Result<(), String> {
        let state = ctx.state;
        let cwd = if step.cwd.is_empty() {
            ctx.cwd.clone()
        } else {
            ctx.resolve(&step.cwd)
        };
        if !cwd.is_dir() {
            return Err(format!("the folder {} does not exist", win_path(&cwd)));
        }
        let timeout = if step.timeout == 0 {
            DEFAULT_TIMEOUT
        } else {
            Duration::from_secs(step.timeout)
        };
        let wait = if step.expect.wait == 0 {
            DEFAULT_WAIT
        } else {
            step.expect.wait
        };
        let env = |c: &mut Command| {
            c.current_dir(&cwd)
                .env("PATH", &ctx.path_var)
                .env("PILOTLIGHT_ROOT", win_path(&state.root()))
                .env("PILOTLIGHT_HOME", win_path(&state.paths.home));
            if let Some(d) = &ctx.php_dir {
                c.env("PILOTLIGHT_PHP", win_path(d));
            }
            if let Some(s) = &ctx.site {
                c.env("PILOTLIGHT_SITE", win_path(&s.path))
                    .env("PILOTLIGHT_SITE_URL", ctx.site_url(s));
            }
            for (k, v) in &ctx.inputs {
                c.env(format!("PILOTLIGHT_INPUT_{}", k.to_ascii_uppercase()), v);
            }
            // the MySQL login from Settings, so mysql.exe and mysqldump.exe need no -p
            let (user, password) = {
                let p = &state.cfg().prefs;
                (p.mysql_user.clone(), p.mysql_password.clone())
            };
            c.env("PILOTLIGHT_MYSQL_USER", user);
            if !password.is_empty() {
                c.env("MYSQL_PWD", password);
            }
        };
        let mut output = String::new();
        match step.kind() {
            "run" => {
                let line = ctx.expand(&step.run);
                self.line(i, format!("> {line}"));
                let mut c = Command::new(crate::util::win::system_dir().join("cmd.exe"));
                c.raw_arg(format!("/d /s /c \"{line}\""));
                env(&mut c);
                let (code, out) = self.command(i, &mut c, timeout)?;
                exit_ok(&step.expect, code)?;
                output = out;
            }
            "script" => {
                let path = state.paths.scripts.join(format!("{}.ps1", step.script));
                if !path.is_file() {
                    return Err(format!("{} does not exist", win_path(&path)));
                }
                self.line(i, format!("> {}", win_path(&path)));
                let mut c = Command::new(
                    crate::util::win::system_dir()
                        .join("WindowsPowerShell")
                        .join("v1.0")
                        .join("powershell.exe"),
                );
                c.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&path);
                env(&mut c);
                let (code, out) = self.command(i, &mut c, timeout)?;
                exit_ok(&step.expect, code)?;
                output = out;
            }
            "service" => {
                let text = ctx.expand(&step.service);
                let (verb, name) = text
                    .split_once(' ')
                    .map(|(v, n)| (v.trim(), n.trim()))
                    .ok_or("service needs a verb and a name")?;
                let label = state
                    .service(name)
                    .map(|s| s.label)
                    .map_err(|e| e.to_string())?;
                let doing = match verb {
                    "start" => "Starting",
                    "stop" => "Stopping",
                    _ => "Restarting",
                };
                self.line(i, format!("{doing} {label}..."));
                {
                    let _op = state.try_op().map_err(|e| e.to_string())?;
                    let r = match verb {
                        "start" => crate::ops::lifecycle::start(state, name),
                        "stop" => crate::ops::lifecycle::stop(state, name),
                        _ => crate::ops::lifecycle::restart(state, name),
                    };
                    r.map_err(|e| e.to_string())?;
                }
                let want_running = verb != "stop";
                let secs = if step.expect.wait == 0 {
                    60
                } else {
                    step.expect.wait
                };
                let reached = self.wait_for(secs, &|| {
                    let st = state.supervisor.status(name).state;
                    if want_running {
                        st == ServiceState::Running
                    } else {
                        matches!(st, ServiceState::Stopped | ServiceState::Crashed)
                    }
                });
                if !reached {
                    let now = state.supervisor.status(name);
                    return Err(match now.last_error {
                        Some(e) => format!("{label} is {:?}: {e}", now.state).to_lowercase(),
                        None => format!(
                            "{label} did not {} within {secs} s",
                            if want_running { "come up" } else { "stop" }
                        ),
                    });
                }
                self.line(
                    i,
                    format!(
                        "{label} is {}",
                        if want_running { "running" } else { "stopped" }
                    ),
                );
            }
            "open" => {
                let target = ctx.expand(&step.open);
                let t = if target.starts_with("http://") || target.starts_with("https://") {
                    target.clone()
                } else {
                    win_path(&ctx.resolve(&target))
                };
                let explorer = std::env::var_os("SystemRoot")
                    .map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from)
                    .join("explorer.exe");
                let mut c = Command::new(explorer);
                c.arg(&t);
                if !crate::util::sandbox::intercept(&c) {
                    c.spawn().map_err(|e| format!("cannot open {t}: {e}"))?;
                }
                self.line(i, format!("Opened {t}"));
            }
            _ => {} // checks only
        }

        // the built-in checks
        output_ok(&step.expect, &output, &|s| ctx.expand(s))?;
        for f in &step.expect.files {
            let p = ctx.resolve(f);
            if !p.exists() {
                return Err(format!("{} does not exist", win_path(&p)));
            }
        }
        if step.expect.port != 0 {
            let port = step.expect.port;
            if !self.wait_for(wait, &|| crate::services::health::tcp(port)) {
                return Err(format!(
                    "nothing is listening on port {port} after {wait} s"
                ));
            }
            self.line(i, format!("Port {port} is listening"));
        }
        if !step.expect.url.is_empty() {
            let url = ctx.expand(&step.expect.url);
            let last = std::cell::Cell::new(None);
            let ok = self.wait_for(wait, &|| {
                let s = url_status(&url);
                last.set(s);
                s.is_some_and(|c| (200..400).contains(&c))
            });
            match (ok, last.get()) {
                (true, Some(c)) => self.line(i, format!("{url} answered {c}")),
                (_, Some(c)) => return Err(format!("{url} answered {c}")),
                (_, None) => return Err(format!("{url} did not answer within {wait} s")),
            }
        }
        if self.cancelled() {
            return Err("cancelled".into());
        }
        Ok(())
    }
}

/// Runs action `id` on `target`. Progress goes to `emit` as `actions://progress`.
pub fn run(
    state: &AppState,
    id: &str,
    target: &Target,
    inputs: &HashMap<String, String>,
    run_id: &str,
    emit: &dyn Fn(ActionProgress),
) -> CmdResult<ActionRunReport> {
    let def = super::store::get(&state.paths.actions, id)?;
    if !applies(&def, target) {
        return Err(CmdError::invalid(format!("{} cannot run here", def.label)));
    }
    let mut ctx = Ctx::new(state, target)?;
    if let Some(why) = unavailable(&def, &ctx) {
        return Err(CmdError::invalid(format!("{}: {why}", def.label)));
    }
    ctx.inputs = check_inputs(&def, inputs).map_err(CmdError::invalid)?;

    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut m = runs();
        let map = m.get_or_insert_with(HashMap::new);
        if map.contains_key(run_id) {
            return Err(CmdError::Busy("that run is already going".into()));
        }
        map.insert(run_id.to_string(), cancel.clone());
    }
    let _unregister = Unregister(run_id.to_string());

    let log_dir = state.paths.logs.join("actions");
    let _ = std::fs::create_dir_all(&log_dir);
    let log_path = log_dir.join(format!("{id}.log"));
    let mut runner = Runner {
        emit,
        run_id: run_id.to_string(),
        log: std::fs::File::create(&log_path).ok(),
        cancel,
    };
    let where_ = ctx
        .site
        .as_ref()
        .map(|s| s.domain.clone())
        .or_else(|| ctx.service.as_ref().map(|s| s.label.clone()));
    if let Some(f) = runner.log.as_mut() {
        let _ = writeln!(
            f,
            "{} {}{}",
            ctx.date,
            def.label,
            where_.map(|w| format!(" on {w}")).unwrap_or_default()
        );
    }

    let started = Instant::now();
    let mut steps: Vec<StepReport> = def
        .steps
        .iter()
        .map(|s| StepReport {
            title: ctx.expand(&s.title()),
            status: "pending".into(),
            reason: None,
            millis: 0,
        })
        .collect();
    let mut ok = true;
    let mut stopped = false;
    for (i, step) in def.steps.iter().enumerate() {
        if stopped || runner.cancelled() {
            steps[i].status = "skipped".into();
            steps[i].reason = Some(if runner.cancelled() {
                "cancelled".into()
            } else {
                "an earlier step failed".into()
            });
            runner.send(Some(i), Some("skipped"), None, steps[i].reason.clone());
            continue;
        }
        if let Some(why) = guards::first_failure(&step.only_if, &ctx) {
            steps[i].status = "skipped".into();
            steps[i].reason = Some(why.clone());
            runner.send(Some(i), Some("skipped"), None, Some(why));
            continue;
        }
        runner.send(Some(i), Some("running"), None, None);
        if let Some(f) = runner.log.as_mut() {
            let _ = writeln!(f, "==> {}", steps[i].title);
        }
        let t = Instant::now();
        let result = runner.step(i, step, &ctx);
        steps[i].millis = t.elapsed().as_millis() as u64;
        match result {
            Ok(()) => {
                steps[i].status = "ok".into();
                runner.send(Some(i), Some("ok"), None, None);
            }
            Err(why) => {
                if let Some(f) = runner.log.as_mut() {
                    let _ = writeln!(f, "[failed: {why}]");
                }
                steps[i].status = "failed".into();
                steps[i].reason = Some(why.clone());
                runner.send(Some(i), Some("failed"), None, Some(why));
                ok = false;
                if step.on_fail == OnFail::Stop || runner.cancelled() {
                    stopped = true;
                }
            }
        }
    }
    Ok(ActionRunReport {
        run_id: run_id.to_string(),
        action_id: id.to_string(),
        label: def.label.clone(),
        ok,
        cancelled: runner.cancelled(),
        steps,
        log: win_path(&log_path),
        millis: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Expect;

    #[test]
    fn exit_codes() {
        let e = Expect::default();
        assert!(exit_ok(&e, Some(0)).is_ok());
        assert_eq!(
            exit_ok(&e, Some(2)).unwrap_err(),
            "exit code 2 (expected 0)"
        );
        let e = Expect {
            exit: vec![0, 1],
            ..Default::default()
        };
        assert!(exit_ok(&e, Some(1)).is_ok());
        assert!(exit_ok(
            &Expect {
                any_exit: true,
                ..Default::default()
            },
            Some(9)
        )
        .is_ok());
        assert!(exit_ok(&e, None).is_err());
    }

    #[test]
    fn output_checks_are_case_insensitive() {
        let e = Expect {
            output_has: vec!["syntax ok".into()],
            output_lacks: vec!["SQLSTATE".into()],
            ..Default::default()
        };
        let id = |s: &str| s.to_string();
        assert!(output_ok(&e, "Syntax OK\n", &id).is_ok());
        assert_eq!(
            output_ok(&e, "nope", &id).unwrap_err(),
            "the output did not contain \"syntax ok\""
        );
        assert!(output_ok(&e, "Syntax OK\nsqlstate[HY000]", &id).is_err());
    }

    #[test]
    fn inputs_are_checked() {
        let def = crate::actions::from_toml(
            "label = \"M\"\n[[inputs]]\nid = \"name\"\nlabel = \"Name\"\n[[inputs]]\nid = \"kind\"\nlabel = \"Kind\"\nchoices = [\"a\", \"b\"]\ndefault = \"a\"\n[[steps]]\nrun = \"echo {input.name}\"",
        )
        .unwrap();
        let mut given = HashMap::new();
        assert_eq!(check_inputs(&def, &given).unwrap_err(), "Name is required");
        given.insert("name".to_string(), " Post ".to_string());
        let v = check_inputs(&def, &given).unwrap();
        assert_eq!((v["name"].as_str(), v["kind"].as_str()), ("Post", "a"));
        given.insert("kind".to_string(), "c".to_string());
        assert!(check_inputs(&def, &given).is_err());
        given.insert("kind".to_string(), "b".to_string());
        given.insert("name".to_string(), "x & y".to_string());
        assert!(check_inputs(&def, &given).is_err());
    }

    #[test]
    fn a_chain_stops_at_the_first_failure_and_skips_guarded_steps() {
        use crate::config::{AppPaths, PilotlightJson};
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("bin")).unwrap();
        let site = root.path().join("www").join("demo");
        std::fs::create_dir_all(&site).unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        std::fs::create_dir_all(&paths.actions).unwrap();
        std::fs::write(
            paths.actions.join("chain.toml"),
            r#"
label = "Chain"
scope = "site"

[[steps]]
run = "echo made> made.txt"
expect = { files = ["made.txt"] }

[[steps]]
label = "Guarded"
run = "echo never"
only_if = ["file:nope.txt"]

[[steps]]
label = "Wrong output"
run = "echo hello {site.name}"
expect = { output_has = ["goodbye"] }
on_fail = "continue"

[[steps]]
label = "Fails"
run = "exit 3"

[[steps]]
label = "After"
run = "echo after"
"#,
        )
        .unwrap();
        let cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let state = AppState::new(paths, cfg);
        let lines = Mutex::new(Vec::new());
        let target = Target {
            site: Some("demo".into()),
            service: None,
        };
        let r = run(&state, "chain", &target, &HashMap::new(), "t1", &|p| {
            if let Some(l) = p.line {
                lines.lock().unwrap().push(l);
            }
        })
        .unwrap();
        let st: Vec<&str> = r.steps.iter().map(|s| s.status.as_str()).collect();
        assert_eq!(
            st,
            ["ok", "skipped", "failed", "failed", "skipped"],
            "{:?}",
            r.steps
        );
        assert!(!r.ok);
        assert_eq!(
            r.steps[2].reason.as_deref(),
            Some("the output did not contain \"goodbye\"")
        );
        assert_eq!(
            r.steps[3].reason.as_deref(),
            Some("exit code 3 (expected 0)")
        );
        assert!(lines.lock().unwrap().iter().any(|l| l == "hello demo"));
        assert!(site.join("made.txt").is_file(), "runs in the site folder");
        assert!(
            run(
                &state,
                "chain",
                &Target::default(),
                &HashMap::new(),
                "t2",
                &|_| {}
            )
            .is_err(),
            "site actions need a site"
        );
    }

    /// Live, CHANGES the site: runs the listed actions on a throwaway site in a scratch sites folder.
    /// `PILOTLIGHT_LIVE_HOME=<scratch home with services\> PILOTLIGHT_LIVE_SITES=<scratch www> PILOTLIGHT_LIVE_SITE=<name>
    /// PILOTLIGHT_LIVE_ACTIONS=id,id [PILOTLIGHT_LIVE_MYSQL=1 starts MySQL first] cargo test live_run_actions -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_run_actions() {
        use crate::config::{AppPaths, PilotlightJson};
        let home = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_HOME").unwrap());
        let paths = AppPaths::from_home(home, false);
        let mut cfg = PilotlightJson {
            root: "C:\\laragon".into(),
            ..Default::default()
        };
        cfg.versions
            .insert("php".into(), "php-8.4.27-nts-Win32-vs17-x64".into());
        cfg.versions
            .insert("mysql".into(), "mysql-8.3.0-winx64".into());
        cfg.prefs.sites_dir = std::env::var("PILOTLIGHT_LIVE_SITES").unwrap();
        let state = AppState::new(paths, cfg);
        if std::env::var("PILOTLIGHT_LIVE_MYSQL").is_ok() {
            println!(
                "start mysql: {:?}",
                crate::ops::lifecycle::start(&state, "mysql").map(|s| s.state)
            );
            let t = Instant::now();
            while !matches!(
                state.supervisor.status("mysql").state,
                crate::types::ServiceState::Running
            ) && t.elapsed() < Duration::from_secs(60)
            {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        let site = Target {
            site: Some(std::env::var("PILOTLIGHT_LIVE_SITE").unwrap()),
            service: None,
        };
        for id in std::env::var("PILOTLIGHT_LIVE_ACTIONS").unwrap().split(',') {
            let target = match id {
                "mysql-backup" => Target {
                    site: None,
                    service: Some("mysql".into()),
                },
                "apache-test-config" => Target {
                    site: None,
                    service: Some("apache".into()),
                },
                _ => site.clone(),
            };
            let r = run(&state, id, &target, &HashMap::new(), id, &|_| {});
            match r {
                Ok(r) => {
                    println!("== {id}: ok={} in {} ms", r.ok, r.millis);
                    for s in &r.steps {
                        println!(
                            "   {:8} {} {}",
                            s.status,
                            s.title,
                            s.reason.clone().unwrap_or_default()
                        );
                    }
                    if !r.ok {
                        println!("{}", r.log);
                    }
                }
                Err(e) => println!("== {id}: error {e}"),
            }
        }
        let _ = crate::ops::lifecycle::stop(&state, "mysql");
    }

    /// Live, read-only: `PILOTLIGHT_LIVE_HOME=<scratch> cargo test live_actions -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_actions() {
        use crate::config::{AppPaths, PilotlightJson};
        let home = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_HOME").unwrap());
        let paths = AppPaths::from_home(home, false);
        let mut cfg = PilotlightJson {
            root: "C:\\laragon".into(),
            ..Default::default()
        };
        cfg.versions
            .insert("php".into(), "php-8.4.27-nts-Win32-vs17-x64".into());
        let state = AppState::new(paths, cfg);
        let site = Target {
            site: Some("ally".into()),
            service: None,
        };
        for o in offers(&state, &site).unwrap() {
            println!(
                "offer {:24} available={} {:?} steps={:?}",
                o.id, o.available, o.reason, o.steps
            );
        }
        let apache = Target {
            site: None,
            service: Some("apache".into()),
        };
        println!(
            "apache offers: {:?}",
            offers(&state, &apache)
                .unwrap()
                .iter()
                .map(|o| (&o.id, o.available))
                .collect::<Vec<_>>()
        );
        for (id, t) in [
            ("laravel-about", &site),
            ("laravel-routes", &site),
            ("apache-test-config", &apache),
        ] {
            let n = Mutex::new(0usize);
            let r = run(&state, id, t, &HashMap::new(), id, &|p| {
                if p.line.is_some() {
                    *n.lock().unwrap() += 1;
                }
            })
            .unwrap();
            println!(
                "{id}: ok={} lines={} {:?}",
                r.ok,
                n.lock().unwrap(),
                r.steps
                    .iter()
                    .map(|s| (&s.status, &s.reason))
                    .collect::<Vec<_>>()
            );
        }
    }
}
