use super::*;

#[test]
fn targets_per_layout() {
    let root = Path::new("C:\\k");
    let mk = |tool, folder: &str, layout| Pkg {
        tool,
        version: "1".into(),
        label: "x".into(),
        folder: folder.into(),
        url: String::new(),
        checksum: Checksum::None,
        size: None,
        recommended: false,
        layout,
        note: None,
        extra: None,
    };
    assert_eq!(
        target(root, &mk(Tool::Php, "php-8.4", Layout::Flat)),
        Path::new("C:\\k\\bin\\php\\php-8.4")
    );
    assert_eq!(
        target(
            root,
            &mk(Tool::Mariadb, "mariadb-11.8.9-winx64", Layout::StripTop)
        ),
        Path::new("C:\\k\\bin\\mysql\\mariadb-11.8.9-winx64")
    );
    assert_eq!(
        target(root, &mk(Tool::Mailpit, "", Layout::Flat)),
        Path::new("C:\\k\\bin\\mailpit")
    );
    assert_eq!(
        installed_marker(root, &mk(Tool::Mailpit, "", Layout::Flat)),
        Path::new("C:\\k\\bin\\mailpit\\mailpit.exe")
    );
    assert_eq!(
        target(
            root,
            &mk(Tool::Composer, "", Layout::File("composer.phar".into()))
        ),
        Path::new("C:\\k\\bin\\composer\\composer.phar")
    );
}

/// Real downloads into a scratch stack. Starts no services (MySQL/MariaDB only run their
/// data-folder initialiser against the scratch data folder).
/// `PILOTLIGHT_LIVE_INSTALL=<empty scratch folder> PILOTLIGHT_LIVE_TOOLS=php,composer,node,mailpit,apache,mariadb,mysql
///  cargo test live_install -- --ignored --nocapture`
#[test]
#[ignore]
fn live_install() {
    use crate::config::{AppPaths, PilotlightJson};
    let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_INSTALL").unwrap());
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
    let paths = AppPaths::from_home(home, false);
    crate::seed::seed_defaults(&paths).unwrap();
    let cfg = PilotlightJson {
        root: root.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let state = AppState::new(paths, cfg);
    for t in std::env::var("PILOTLIGHT_LIVE_TOOLS").unwrap().split(',') {
        let tool: Tool = serde_json::from_str(&format!("\"{t}\"")).unwrap();
        let version = if tool == Tool::Mariadb {
            list_available(&state, tool, false)
                .unwrap()
                .into_iter()
                .find(|v| v.folder.starts_with("mariadb"))
                .map(|v| v.version)
        } else {
            None
        };
        let started = Instant::now();
        let r = install(&state, tool, version, &|p| {
            if let Some(l) = p.line {
                println!("  [{}] {l}", p.phase);
            }
        });
        match r {
            Ok(r) => println!(
                "{t}: OK {} in {:?}\n  -> {}\n  notes: {:#?}\n  warnings: {:#?}",
                r.version,
                started.elapsed(),
                r.path,
                r.notes,
                r.warnings
            ),
            Err(e) => println!("{t}: FAILED {e}"),
        }
    }
    println!(
        "{:#?}",
        setup_state(&state)
            .tools
            .iter()
            .map(|t| (t.tool, t.health, t.installed.clone(), t.note.clone()))
            .collect::<Vec<_>>()
    );
}

/// Fresh stack end to end: install PHP, Apache and MariaDB, start them through the real
/// lifecycle on spare ports (Apache 8089, database 3307), fetch a PHP page, query the
/// database, stop. The scratch root has its own exe paths, so nothing else gets adopted.
/// `PILOTLIGHT_LIVE_SERVE=<empty scratch folder> cargo test live_serve -- --ignored --nocapture`
#[test]
#[ignore]
fn live_serve() {
    use crate::config::{AppPaths, PilotlightJson};
    use crate::types::ServiceState;
    let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
    let paths = AppPaths::from_home(home, false);
    crate::seed::seed_defaults(&paths).unwrap();
    // spare ports in the scratch manifests
    let svc = |n: &str| paths.services.join(format!("{n}.toml"));
    // the default manifests' line endings differ (CRLF or LF), so edit line by line
    let set_port = |n: &str, from: &str, to: &str| {
        let t = std::fs::read_to_string(svc(n)).unwrap();
        let out: Vec<String> = t
            .split_inclusive('\n')
            .map(|l| {
                if l.trim_end() == format!("port = {from}") {
                    l.replacen(from, to, 1)
                } else {
                    l.to_string()
                }
            })
            .collect();
        let out = out.concat();
        assert!(
            out.contains(&format!("port = {to}")),
            "{n}.toml: port not moved"
        );
        std::fs::write(svc(n), out).unwrap();
    };
    set_port("apache", "80", "8089");
    set_port("mysql", "3306", "3307");
    let state = AppState::new(
        paths,
        PilotlightJson {
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        },
    );
    let say = |p: InstallProgress| {
        if let Some(l) = p.line {
            if p.phase != "download" {
                println!("  [{}] {l}", p.phase);
            }
        }
    };
    for tool in [Tool::Php, Tool::Apache, Tool::Mysql] {
        let r = install(&state, tool, None, &say).unwrap_or_else(|e| panic!("{tool:?}: {e}"));
        println!(
            "{tool:?} {}: notes {:?} warnings {:?}",
            r.version, r.notes, r.warnings
        );
    }
    let cfg = state.cfg();
    println!("selected: {:?}", cfg.versions);
    assert!(cfg.versions.contains_key("php"), "first PHP is selected");
    // ports
    let apache_dir = root
        .join("bin")
        .join("apache")
        .join(&cfg.versions["apache"]);
    let conf = apache_dir.join("conf").join("httpd.conf");
    let text = std::fs::read_to_string(&conf)
        .unwrap()
        .replace("\nListen 80\r", "\nListen 8089\r")
        .replace("\nListen 80\n", "\nListen 8089\n");
    std::fs::write(&conf, text).unwrap();
    let my_ini = root
        .join("bin")
        .join("mysql")
        .join(&cfg.versions["mysql"])
        .join("my.ini");
    std::fs::write(
        &my_ini,
        std::fs::read_to_string(&my_ini)
            .unwrap()
            .replace("port=3306", "port=3307"),
    )
    .unwrap();
    std::fs::write(root.join("www").join("index.php"), "<?php echo 'pilotlight-ok ', PHP_VERSION, ' ', extension_loaded('pdo_mysql') ? 'pdo' : 'nopdo';").unwrap();

    state.reload();
    let wait = |name: &str| {
        let t = Instant::now();
        loop {
            let s = state.supervisor.status(name);
            if matches!(s.state, ServiceState::Running) || t.elapsed() > Duration::from_secs(60) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let mut failures = Vec::new();
    for name in ["apache", "mysql"] {
        match crate::ops::lifecycle::start(&state, name) {
            Ok(_) => {
                let s = wait(name);
                println!("{name}: {:?} {:?}", s.state, s.last_error);
                if !matches!(s.state, ServiceState::Running) {
                    failures.push(format!("{name} did not reach running: {:?}", s.last_error));
                }
            }
            Err(e) => failures.push(format!("{name} start: {e}")),
        }
    }
    match download::get_text("http://127.0.0.1:8089/index.php") {
        Ok(body) => {
            println!("GET /index.php -> {body}");
            if !body.starts_with("pilotlight-ok ") {
                failures.push(format!("PHP page: {body}"));
            }
        }
        Err(e) => failures.push(format!("GET: {e}")),
    }
    let client = root
        .join("bin")
        .join("mysql")
        .join(&cfg.versions["mysql"])
        .join("bin")
        .join("mariadb.exe");
    match post::probe(
        &client,
        &[
            "-uroot",
            "-h127.0.0.1",
            "-P3307",
            "-N",
            "-e",
            "select version()",
        ],
        Duration::from_secs(20),
    ) {
        Some((0, v)) => println!("database: {v}"),
        other => failures.push(format!("database query: {other:?}")),
    }
    let t = Instant::now();
    let report = crate::ops::lifecycle::stop_all(&state);
    println!("stop_all in {:?}: {:?}", t.elapsed(), report);
    // the database must have been asked to shut down (its shutdown event), not killed
    let err_log = std::fs::read_dir(root.join("data"))
        .unwrap()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .find(|f| f.path().extension().is_some_and(|e| e == "err"));
    match err_log.map(|f| std::fs::read_to_string(f.path()).unwrap_or_default()) {
        Some(text) if text.contains("Shutdown complete") => {
            println!("database shut down cleanly")
        }
        other => failures.push(format!(
            "database was not shut down cleanly: {:?}",
            other.map(|t| t.lines().last().unwrap_or_default().to_string())
        )),
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The Nginx path end to end: install PHP and Nginx into an empty folder, switch the sites
/// to Nginx through the real `set_web_server`, start php-fcgi + Nginx (port 8089), fetch the
/// default server, a site by Host header and a pretty URL through its front controller.
/// `PILOTLIGHT_LIVE_SERVE=<empty scratch folder> cargo test live_serve_nginx -- --ignored --nocapture`
#[test]
#[ignore]
fn live_serve_nginx() {
    use crate::config::{AppPaths, PilotlightJson};
    use crate::types::ServiceState;
    let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let root = create_root(&base.join("stack").to_string_lossy()).unwrap();
    let paths = AppPaths::from_home(home, false);
    crate::seed::seed_defaults(&paths).unwrap();
    let ng = paths.services.join("nginx.toml");
    let t = std::fs::read_to_string(&ng).unwrap();
    let t: String = t
        .split_inclusive('\n')
        .map(|l| {
            if l.trim_end() == "port = 80" {
                l.replacen("80", "8089", 1)
            } else {
                l.to_string()
            }
        })
        .collect();
    assert!(t.contains("port = 8089"));
    std::fs::write(&ng, t).unwrap();
    let state = AppState::new(
        paths,
        PilotlightJson {
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        },
    );
    let say = |p: InstallProgress| {
        if let (Some(l), true) = (p.line, p.phase != "download") {
            println!("  [{}] {l}", p.phase);
        }
    };
    for tool in [Tool::Php, Tool::Nginx] {
        let r = install(&state, tool, None, &say).unwrap_or_else(|e| panic!("{tool:?}: {e}"));
        println!(
            "{tool:?} {}: notes {:?} warnings {:?}",
            r.version, r.notes, r.warnings
        );
        assert!(r.warnings.is_empty(), "{tool:?} warnings: {:?}", r.warnings);
    }
    // a site with a front controller, and a plain file in the sites folder
    let www = root.join("www");
    std::fs::create_dir_all(www.join("demo").join("public")).unwrap();
    std::fs::write(
        www.join("demo/public/index.php"),
        "<?php echo 'demo ', $_SERVER['REQUEST_URI'], ' ', PHP_VERSION;",
    )
    .unwrap();
    std::fs::write(
        www.join("index.php"),
        "<?php echo 'pilotlight-ok ', PHP_VERSION;",
    )
    .unwrap();

    // Apache is not installed: switching back to it must refuse
    let (_, warnings) = crate::ops::sites::set_web_server(&state, "nginx").unwrap();
    println!("switched to nginx, warnings {warnings:?}");
    assert!(crate::ops::sites::set_web_server(&state, "apache").is_err());
    let enabled: Vec<String> = state
        .entries()
        .iter()
        .filter(|e| e.info.enabled)
        .map(|e| e.info.name.clone())
        .collect();
    println!("enabled: {enabled:?}");
    assert!(
        enabled.contains(&"nginx".to_string())
            && enabled.contains(&"php-fcgi".to_string())
            && !enabled.contains(&"apache".to_string())
    );
    // no Sites apply here: that also updates the hosts file; requests use a Host header
    let files: Vec<_> = std::fs::read_dir(crate::sites::nginx::conf_dir(&root))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    println!("nginx site files: {files:?}");
    assert!(files.contains(&"00-pilotlight.demo.test.conf".to_string()));

    let mut failures = Vec::new();
    for name in ["php-fcgi", "nginx"] {
        if let Err(e) = crate::ops::lifecycle::start(&state, name) {
            failures.push(format!("{name} start: {e}"));
            continue;
        }
        let t0 = Instant::now();
        while !matches!(state.supervisor.status(name).state, ServiceState::Running)
            && t0.elapsed() < Duration::from_secs(30)
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        let s = state.supervisor.status(name);
        println!("{name}: {:?} {:?}", s.state, s.last_error);
        if !matches!(s.state, ServiceState::Running) {
            failures.push(format!("{name}: {:?} {:?}", s.state, s.last_error));
        }
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let get = |host: &str, path: &str| -> String {
        match agent
            .get(&format!("http://127.0.0.1:8089{path}"))
            .header("Host", host)
            .call()
        {
            Ok(mut r) => format!(
                "{} {}",
                r.status().as_u16(),
                r.body_mut().read_to_string().unwrap_or_default()
            ),
            Err(e) => format!("ERR {e}"),
        }
    };
    for (host, path, want) in [
        ("localhost", "/index.php", "200 pilotlight-ok "),
        ("demo.test", "/", "200 demo / "),
        ("demo.test", "/posts/42?x=1", "200 demo /posts/42?x=1 "),
        ("demo.test", "/.env", "403"),
    ] {
        let got = get(host, path);
        println!("GET {host}{path} -> {got}");
        if !got.starts_with(want) {
            failures.push(format!("{host}{path}: wanted {want:?}, got {got:?}"));
        }
    }
    let t0 = Instant::now();
    crate::ops::lifecycle::stop_all(&state);
    println!("stop_all in {:?}", t0.elapsed());
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn zip_folder_names_are_checked() {
    assert_eq!(
        folder_from_zip(Path::new("C:\\dl\\mysql-8.4.6-winx64.zip")).unwrap(),
        "mysql-8.4.6-winx64"
    );
    assert!(folder_from_zip(Path::new("C:\\dl\\my sql (1).zip")).is_err());
    assert!(folder_from_zip(Path::new("C:\\dl\\.zip")).is_err());
}

#[test]
fn install_from_zip_checks_the_contents_and_cleans_up() {
    use crate::config::{AppPaths, PilotlightJson};
    use std::io::Write;
    let d = tempfile::tempdir().unwrap();
    let root = create_root(&d.path().join("stack").to_string_lossy()).unwrap();
    let paths = AppPaths::from_home(d.path().join("home"), false);
    let state = AppState::new(
        paths,
        PilotlightJson {
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        },
    );
    let zip_with = |name: &str, entries: &[&str]| {
        let p = d.path().join(name);
        let mut w = ::zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        let o = ::zip::write::SimpleFileOptions::default()
            .compression_method(::zip::CompressionMethod::Stored);
        for e in entries {
            w.start_file(*e, o).unwrap();
            w.write_all(b"x").unwrap();
        }
        w.finish().unwrap();
        p
    };
    let quiet = |_: InstallProgress| {};
    // wrong contents: refused, nothing left in bin\mysql
    let bad = zip_with("mysql-8.4.6-winx64.zip", &["mysql-8.4.6-winx64/README"]);
    assert!(matches!(
        install_from_zip(&state, Tool::Mysql, &bad, &quiet),
        Err(CmdError::Invalid(_))
    ));
    assert_eq!(
        std::fs::read_dir(root.join("bin").join("mysql"))
            .map(|r| r.count())
            .unwrap_or(0),
        0
    );
    // right contents: unpacked under its own name (the fake node.exe will not run: a warning)
    let good = zip_with(
        "node-v22.1.0-win-x64.zip",
        &["node-v22.1.0-win-x64/node.exe"],
    );
    let r = install_from_zip(&state, Tool::Node, &good, &quiet).unwrap();
    assert!(root
        .join("bin\\nodejs\\node-v22.1.0-win-x64\\node.exe")
        .is_file());
    assert_eq!(r.version, "22.1.0");
    assert!(!r.warnings.is_empty());
    // a second time: already there
    assert!(matches!(
        install_from_zip(&state, Tool::Node, &good, &quiet),
        Err(CmdError::Invalid(_))
    ));
    // not a zip tool
    assert!(install_from_zip(&state, Tool::Mailpit, &good, &quiet).is_err());
}

#[test]
fn create_root_makes_the_layout_and_refuses_foreign_folders() {
    let d = tempfile::tempdir().unwrap();
    let r = create_root(&d.path().join("stack").to_string_lossy()).unwrap();
    assert!(config::validate_root(&r) && r.join("www").is_dir() && r.join("data").is_dir());
    // again is fine (it is a stack folder)
    assert!(create_root(&r.to_string_lossy()).is_ok());
    let foreign = d.path().join("docs");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("a.txt"), "x").unwrap();
    assert!(matches!(
        create_root(&foreign.to_string_lossy()),
        Err(CmdError::Invalid(_))
    ));
    assert!(matches!(
        create_root("relative\\path"),
        Err(CmdError::Invalid(_))
    ));
}
