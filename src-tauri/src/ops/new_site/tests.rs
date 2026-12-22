use super::*;

fn c(level: &str, gates: &[&str]) -> NewSiteCheck {
    check("x", "X", level, "", gates)
}

#[test]
fn new_templates_have_their_own_gates() {
    let mysql_login = vec![c("fail", &["mysql", "wpdb"])];
    assert_eq!(
        blockers(&mysql_login, "wordpress", "sqlite", false).len(),
        1,
        "WordPress always needs MySQL"
    );
    assert!(blockers(&mysql_login, "symfony", "sqlite", false).is_empty());
    let old_php = vec![c("fail", &["php82"])];
    assert!(
        blockers(&old_php, "wordpress", "sqlite", false).is_empty(),
        "PHP 8.1 is fine for WordPress"
    );
    assert!(
        blockers(&old_php, "composer", "sqlite", false).is_empty(),
        "a package states its own PHP needs"
    );
    assert_eq!(blockers(&old_php, "symfony", "sqlite", false).len(), 1);
    let no_composer = vec![c("fail", &["composer"])];
    assert!(
        blockers(&no_composer, "wordpress", "mysql", false).is_empty(),
        "WordPress is a zip"
    );
    assert_eq!(blockers(&no_composer, "composer", "sqlite", false).len(), 1);
    let no_mysqli = vec![c("fail", &["wp"])];
    assert!(
        blockers(&no_mysqli, "laravel", "mysql", false).is_empty(),
        "Laravel uses pdo_mysql"
    );
    assert_eq!(blockers(&no_mysqli, "wordpress", "sqlite", false).len(), 1);
    assert!(is_laravel("vue") && !is_laravel("symfony") && !is_laravel("composer"));
}

#[test]
fn packages() {
    assert_eq!(
        parse_package(" cakephp/app "),
        Ok(("cakephp/app".into(), None))
    );
    assert_eq!(
        parse_package("drupal/recommended-project:^11"),
        Ok(("drupal/recommended-project".into(), Some("^11".into())))
    );
    assert_eq!(
        parse_package("yiisoft/yii2-app-basic:2.0.*"),
        Ok(("yiisoft/yii2-app-basic".into(), Some("2.0.*".into())))
    );
    assert!(parse_package("").is_err());
    assert!(parse_package("cakephp").is_err());
    assert!(
        parse_package("CakePHP/App").is_err(),
        "Composer names are lowercase"
    );
    assert!(parse_package("a/b/c").is_err());
    assert!(parse_package("-x/app").is_err());
    assert!(
        parse_package("a/b:--repository=evil").is_err(),
        "no options smuggled in as a version"
    );
    assert!(parse_package("a/b:").is_err());
    assert!(parse_package("a/b:1.0;calc").is_err());
}

#[test]
fn wordpress_offer_and_checksum() {
    let json = r#"{"offers":[{"response":"upgrade","download":"https:\/\/downloads.wordpress.org\/release\/wordpress-7.1.4.zip","packages":{"full":"https:\/\/downloads.wordpress.org\/release\/wordpress-7.1.4.zip"},"version":"7.1.4","php_version":"7.4"}]}"#;
    assert_eq!(
        parse_wp_offer(json),
        Some((
            "7.1.4".into(),
            "https://downloads.wordpress.org/release/wordpress-7.1.4.zip".into()
        ))
    );
    assert_eq!(
        parse_wp_offer(r#"{"offers":[{"version":"1","download":"http://x/wp.zip"}]}"#),
        None,
        "HTTPS only"
    );
    assert_eq!(parse_wp_offer("<html>"), None);
    assert_eq!(
        parse_sha1("B552C39CD95D89895B4E7A55AF53A03687AFF4F6\n").as_deref(),
        Some("b552c39cd95d89895b4e7a55af53a03687aff4f6")
    );
    assert_eq!(parse_sha1("<html>Not found</html>"), None);
}

#[test]
fn writes_wp_config() {
    let sample = "<?php\r\ndefine( 'DB_NAME', 'database_name_here' );\r\ndefine( 'DB_USER', 'username_here' );\r\ndefine( 'DB_PASSWORD', 'password_here' );\r\ndefine( 'DB_HOST', 'localhost' );\r\ndefine( 'AUTH_KEY',         'put your unique phrase here' );\r\ndefine( 'NONCE_SALT',       'put your unique phrase here' );\r\n/* That's all, stop editing! Happy publishing. */\r\n";
    let mut n = 0;
    let out = wp_config(
        sample,
        "my_blog",
        "root",
        r"it's\x",
        "127.0.0.1:3306",
        &mut || {
            n += 1;
            format!("salt{n}")
        },
    )
    .unwrap();
    assert!(out.contains("define( 'DB_NAME', 'my_blog' );"));
    assert!(out.contains(r"define( 'DB_PASSWORD', 'it\'s\\x' );"));
    assert!(out.contains("define( 'DB_HOST', '127.0.0.1:3306' );"));
    assert!(
        out.contains("'salt1'")
            && out.contains("'salt2'")
            && !out.contains("put your unique phrase")
    );
    assert!(out.contains("define( 'WP_ENVIRONMENT_TYPE', 'local' );\r\n\r\n/* That's all"));
    assert!(wp_config("<?php", "a", "b", "c", "d", &mut String::new).is_err());
}

#[test]
fn wp_salts_are_random_and_safe() {
    let (a, b) = (wp_salt().unwrap(), wp_salt().unwrap());
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert!(!a.contains('\'') && !a.contains('\\'));
}

#[test]
fn names() {
    assert!(validate_name("my-app").is_ok());
    assert!(validate_name("app2").is_ok());
    assert!(validate_name("").is_err());
    assert!(validate_name("My App").is_err(), "must already be clean");
    assert!(validate_name("-x").is_err());
    assert!(
        validate_name("con").is_err()
            && validate_name("com1").is_err()
            && validate_name("lpt9").is_err()
    );
    assert!(validate_name("company").is_ok() && validate_name("com").is_ok());
}

#[test]
fn options_are_blocked_only_by_their_own_failures() {
    let checks = vec![
        c("fail", &["kit", "assets"]),
        c("fail", &["mysql"]),
        c("warn", &["composer"]),
    ];
    assert!(blockers(&checks, "blank", "sqlite", false).is_empty());
    assert!(
        blockers(&checks, "laravel", "sqlite", false).is_empty(),
        "plain Laravel needs no Node"
    );
    assert_eq!(
        blockers(&checks, "laravel", "sqlite", true).len(),
        1,
        "building assets does"
    );
    assert_eq!(
        blockers(&checks, "react", "sqlite", false).len(),
        1,
        "kits always build"
    );
    assert_eq!(blockers(&checks, "laravel", "mysql", false).len(), 1);
    assert!(
        blockers(&checks, "blank", "mysql", false).is_empty(),
        "blank sites have no database"
    );
    let pg = vec![c("fail", &["pgsql"])];
    assert_eq!(blockers(&pg, "livewire", "pgsql", false).len(), 1);
    assert!(
        blockers(&pg, "laravel", "mysql", false).is_empty(),
        "a stopped PostgreSQL does not block MySQL"
    );
    assert!(
        blockers(&pg, "wordpress", "pgsql", false).is_empty(),
        "WordPress always uses MySQL"
    );
    let all = vec![c("fail", &["all"])];
    assert_eq!(blockers(&all, "blank", "sqlite", false).len(), 1);
}

#[test]
fn node_versions() {
    assert_eq!(node_version("v22.12.0\r\n"), Some(vec![22, 12, 0]));
    assert!(node_version("v20.18.3").unwrap().as_slice() < MIN_NODE.as_slice());
    assert!(node_version("v20.19.0").unwrap().as_slice() >= MIN_NODE.as_slice());
    assert_eq!(node_version("nope"), None);
}

#[test]
fn env_values_are_quoted_when_needed() {
    assert_eq!(env_quote(""), "");
    assert_eq!(env_quote("s3cret.Pw-1"), "s3cret.Pw-1");
    assert_eq!(env_quote("has space#"), "'has space#'");
    assert_eq!(env_quote("it's $x"), "\"it's $x\"");
    assert_eq!(env_quote(r#"a'b"c\d"#), r#""a'b\"c\\d""#);
}

#[test]
fn uncomments_db_settings() {
    let env = "DB_CONNECTION=sqlite\r\n# DB_HOST=127.0.0.1\r\n# DB_DATABASE=laravel\r\n";
    let out = set_env_uncomment(env, "DB_CONNECTION", "mysql");
    let out = set_env_uncomment(&out, "DB_HOST", "127.0.0.1");
    let out = set_env_uncomment(&out, "DB_DATABASE", "my_app");
    let out = set_env_uncomment(&out, "DB_PASSWORD", "");
    assert_eq!(
        out,
        "DB_CONNECTION=mysql\r\nDB_HOST=127.0.0.1\r\nDB_DATABASE=my_app\r\nDB_PASSWORD=\r\n"
    );
}

/// Live: real Laragon root, scratch home and sites folder. `cargo test live_new_site -- --ignored --nocapture`
#[test]
#[ignore]
fn live_new_site() {
    use crate::config::{AppPaths, PilotlightJson};
    let home = std::path::PathBuf::from(std::env::var("PILOTLIGHT_LIVE_HOME").unwrap());
    let www = home.join("www");
    std::fs::create_dir_all(&www).unwrap();
    let paths = AppPaths::from_home(home.clone(), false);
    let mut cfg = PilotlightJson {
        root: "C:\\laragon".into(),
        ..Default::default()
    };
    cfg.versions
        .insert("php".into(), "php-8.4.27-nts-Win32-vs17-x64".into());
    cfg.versions.insert(
        "mysql".into(),
        std::env::var("PILOTLIGHT_LIVE_MYSQL").unwrap_or_default(),
    );
    cfg.prefs.sites_dir = www.to_string_lossy().into_owned();
    let state = AppState::new(paths, cfg);
    let env = preflight(&state);
    for c in &env.checks {
        println!(
            "{:5} {:12} {:?} {} fix={:?}",
            c.level, c.label, c.gates, c.detail, c.fix
        );
    }
    println!("name: {:?}", check_name(&state, "pilotlight-live").detail);
    let template = std::env::var("PILOTLIGHT_LIVE_TEMPLATE").unwrap_or_else(|_| "blank".into());
    let db = std::env::var("PILOTLIGHT_LIVE_DB").unwrap_or_else(|_| "sqlite".into());
    let req = NewSiteRequest {
        name: "pilotlight-live".into(),
        template,
        database: db,
        build_assets: std::env::var("PILOTLIGHT_LIVE_ASSETS").is_ok(),
        package: std::env::var("PILOTLIGHT_LIVE_PACKAGE").ok(),
    };
    if std::env::var("PILOTLIGHT_LIVE_CANCEL").is_ok() {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(8));
            cancel();
        });
    }
    let r = create(&state, &req, &|p| {
        if let Some(s) = p.step {
            println!("STEP {s}");
        }
        if let Some(l) = p.line {
            println!("  | {l}");
        }
    });
    println!("{r:?}");
}

/// Live: WordPress, Symfony and a Composer package in a scratch stack made by
/// `install::tests::live_serve` (Apache 8089, MariaDB 3307). Installs Composer into it,
/// starts both services, creates the three sites, checks them, stops everything.
/// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_new_templates -- --ignored --nocapture`
#[test]
#[ignore]
fn live_new_templates() {
    use crate::config::AppPaths;
    let base = std::path::PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
    let paths = AppPaths::from_home(base.join("home"), false);
    let cfg = crate::config::load(&paths).unwrap();
    let state = AppState::new(paths, cfg);
    if !state
        .root()
        .join("bin")
        .join("composer")
        .join("composer.phar")
        .is_file()
    {
        let r = crate::install::install(&state, crate::types::Tool::Composer, None, &|_| {});
        println!("composer: {:?}", r.map(|r| r.version));
    }
    crate::ops::databases::start_server(&state, crate::types::DbEngine::Mysql).unwrap();
    crate::ops::lifecycle::start(&state, "apache").unwrap();
    std::thread::sleep(Duration::from_secs(3));

    let env = preflight(&state);
    for c in &env.checks {
        println!("{:5} {:12} {:?} {}", c.level, c.label, c.gates, c.detail);
    }
    let mut failures = Vec::new();
    let mut check = |what: &str, ok: bool| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(what.to_string());
        }
    };
    let say = |p: NewSiteProgress| {
        if let Some(s) = p.step {
            println!("STEP {s}");
        }
    };
    let make = |name: &str, template: &str, package: Option<&str>| {
        let req = NewSiteRequest {
            name: name.into(),
            template: template.into(),
            database: "sqlite".into(),
            build_assets: false,
            package: package.map(String::from),
        };
        let r = create(&state, &req, &say);
        println!("{name}: {r:?}");
        r
    };
    let www = site_ops::sites_dir(&state);

    // WordPress: files, wp-config, database, and its install page talks to MySQL
    let wp = make("kl-wp", "wordpress", None);
    check(
        "wordpress created",
        wp.as_ref()
            .is_ok_and(|r| r.warnings.is_empty() && r.note.is_some()),
    );
    let cfg_text =
        std::fs::read_to_string(www.join("kl-wp").join("wp-config.php")).unwrap_or_default();
    check(
        "wp-config has the database",
        cfg_text.contains("'kl_wp'")
            && cfg_text.contains("'127.0.0.1:3307'")
            && !cfg_text.contains("put your unique phrase"),
    );
    match crate::install::download::get_text("http://127.0.0.1:8089/kl-wp/wp-admin/install.php") {
        Ok(body) => check(
            "install page connects to MySQL",
            body.contains("WordPress")
                && !body.contains("Error establishing a database connection"),
        ),
        Err(e) => check(&format!("install page: {e}"), false),
    }

    // Symfony: skeleton, an .htaccess, and its console runs
    let sym = make("kl-sym", "symfony", None);
    check("symfony created", sym.is_ok());
    check(
        "symfony .htaccess",
        www.join("kl-sym")
            .join("public")
            .join(".htaccess")
            .is_file(),
    );
    let php_exe = php::discover::php_root(&state.root())
        .join(&state.cfg().versions["php"])
        .join("php.exe");
    let about = capture(
        crate::util::cmd::background(&php_exe)
            .args(["bin/console", "about"])
            .current_dir(www.join("kl-sym")),
        Duration::from_secs(60),
    );
    check(
        "bin/console about",
        about
            .as_ref()
            .is_some_and(|(ok, t)| *ok && t.contains("Symfony")),
    );

    // any package, with a version constraint
    let slim = make("kl-slim", "composer", Some("slim/slim-skeleton:^4"));
    check(
        "slim created",
        slim.is_ok()
            && www
                .join("kl-slim")
                .join("public")
                .join("index.php")
                .is_file(),
    );
    check(
        "bad package refused before any work",
        make("kl-bad", "composer", Some("not a package")).is_err() && !www.join("kl-bad").exists(),
    );

    let report = crate::ops::lifecycle::stop_all(&state);
    println!("stop_all: {report:?}");
    assert!(failures.is_empty(), "{failures:#?}");
}
