use std::sync::atomic::AtomicBool;
use std::time::Instant;

use super::*;
use crate::ops::lifecycle;
use crate::state::AppState;
use crate::types::{DbBackupFile, DbServerState};

#[test]
fn batch_values_unescape() {
    assert_eq!(unescape_batch(r"a\tb\nc\\d\0"), "a\tb\nc\\d\0");
    assert_eq!(unescape_batch("plain"), "plain");
    assert_eq!(unescape_batch("end\\"), "end\\");
}

#[test]
fn listing_parses_rows() {
    let out = "information_schema\t79\t0\nmy-app\t12\t180224\nweird\\tname\t0\t0\n";
    assert_eq!(
        parse_listing(out),
        vec![
            ("information_schema".into(), 79, 0),
            ("my-app".into(), 12, 180_224),
            ("weird\tname".into(), 0, 0)
        ]
    );
    // MySQL can print the SUM as a decimal
    assert_eq!(
        parse_listing("a\t1\t16384.0000\n"),
        vec![("a".into(), 1, 16_384)]
    );
}

#[test]
fn names_are_checked() {
    let my = DbEngine::Mysql;
    assert!(validate_new_name(my, "my_app-2").is_ok());
    assert!(validate_new_name(my, "").is_err());
    assert!(validate_new_name(my, "a b").is_err());
    assert!(validate_new_name(my, "x`; DROP").is_err());
    assert!(validate_new_name(my, "MySQL").is_err());
    assert!(validate_new_name(my, &"a".repeat(65)).is_err());
    assert!(validate_new_name(my, &"a".repeat(64)).is_ok());
    let pg = DbEngine::Postgresql;
    assert!(
        validate_new_name(pg, "mysql").is_ok(),
        "only MySQL's system names are MySQL's"
    );
    assert!(
        validate_new_name(pg, "postgres").is_err() && validate_new_name(pg, "Template1").is_err()
    );
    assert!(
        validate_new_name(pg, &"a".repeat(64)).is_err(),
        "PostgreSQL names stop at 63"
    );
    assert!(validate_new_name(pg, "x\"; DROP").is_err());
}

#[test]
fn identifiers_are_quoted() {
    assert_eq!(quote_ident("my-app"), "`my-app`");
    assert_eq!(quote_ident("a`b"), "`a``b`");
}

#[test]
fn products_are_named() {
    assert_eq!(product("12.3.3-MariaDB"), ("MariaDB 12.3.3".into(), true));
    assert_eq!(product("8.3.0\n"), ("MySQL 8.3.0".into(), false));
    assert_eq!(
        product("10.11.6-MariaDB-log"),
        ("MariaDB 10.11.6".into(), true)
    );
}

#[test]
fn client_errors_skip_warnings() {
    let err = "WARNING: option --ssl-verify-server-cert is disabled, because of an insecure passwordless login.\nERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists\n";
    assert_eq!(
        client_error(err),
        "ERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists"
    );
    assert_eq!(
        client_error("mysql: [Warning] Using a password\nsomething else"),
        "something else"
    );
    assert_eq!(client_error(""), "mysql.exe failed without a message");
}

#[test]
fn site_settings_must_point_here() {
    let my = DbEngine::Mysql;
    assert_eq!(site_db_problem(my, "127.0.0.1", Some(3306), 3306), None);
    assert_eq!(site_db_problem(my, "localhost", None, 3307), None);
    assert_eq!(site_db_problem(my, "", None, 3306), None);
    assert_eq!(
        site_db_problem(my, "127.0.0.1", Some(3306), 3307).unwrap(),
        "DB_PORT is 3306; Pilotlight's MySQL is on 3307"
    );
    assert!(site_db_problem(my, "db.example.com", Some(3306), 3306)
        .unwrap()
        .contains("db.example.com"));
    assert_eq!(
        site_db_problem(DbEngine::Postgresql, "127.0.0.1", Some(5433), 5432).unwrap(),
        "DB_PORT is 5433; Pilotlight's PostgreSQL is on 5432"
    );
    assert_eq!(engine_of_connection("pgsql"), Some(DbEngine::Postgresql));
    assert_eq!(engine_of_connection(" MariaDB"), Some(DbEngine::Mysql));
    assert_eq!(engine_of_connection("sqlite"), None);
}

#[test]
fn backup_names_are_safe() {
    assert_eq!(
        backup_name(
            DbEngine::Mysql,
            "my-app",
            "2026-11-15",
            "183000",
            BackupKind::Manual
        ),
        "my-app-2026-11-15-183000.sql"
    );
    assert_eq!(
        backup_name(DbEngine::Mysql, "a/b:c", "d", "t", BackupKind::Auto),
        "a_b_c-d-t-auto.sql"
    );
    assert_eq!(
        backup_name(
            DbEngine::Postgresql,
            "shop",
            "2026-11-20",
            "090000",
            BackupKind::BeforeDrop
        ),
        "shop-2026-11-20-090000-before-drop.pg.sql"
    );
}

#[test]
fn backup_names_parse_back() {
    let p = |f: &str| parse_backup_name(f).map(|(_, d, day, t, k)| (d, day, t, k.as_str()));
    assert_eq!(
        p("my-app-2026-11-15-183000.sql"),
        Some((
            "my-app".into(),
            "2026-11-15".into(),
            "183000".into(),
            "manual"
        ))
    );
    assert_eq!(
        p("my-app-2026-11-15-183000-auto.sql"),
        Some((
            "my-app".into(),
            "2026-11-15".into(),
            "183000".into(),
            "auto"
        ))
    );
    assert_eq!(
        p("x-2026-11-15-183000-2-before-restore.sql"),
        Some((
            "x".into(),
            "2026-11-15".into(),
            "183000".into(),
            "beforeRestore"
        ))
    );
    assert_eq!(
        p("db-1-2026-01-02-030405-before-drop.sql").unwrap().0,
        "db-1"
    );
    for engine in [DbEngine::Mysql, DbEngine::Postgresql] {
        for kind in BackupKind::ALL {
            let name = backup_name(engine, "shop_2", "2026-02-28", "235959", kind);
            assert_eq!(
                parse_backup_name(&name).map(|x| (x.0, x.1, x.4)),
                Some((engine, "shop_2".to_string(), kind)),
                "{name}"
            );
        }
    }
    assert_eq!(
        p("shop-2026-11-20-090000-auto.pg.sql"),
        Some(("shop".into(), "2026-11-20".into(), "090000".into(), "auto"))
    );
    assert_eq!(p("mysql-2026-11-15-183000.sql.part"), None);
    assert_eq!(p("notes.sql"), None);
    assert_eq!(p("-2026-11-15-183000.sql"), None);
}

#[test]
fn dumps_name_their_database() {
    let head = "-- MariaDB dump 10.19\n--\n-- Host: 127.0.0.1    Database: my-app\n\nCREATE DATABASE /*!32312 IF NOT EXISTS*/ `my-app` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\n\nUSE `my-app`;\n";
    assert_eq!(dump_database(head).as_deref(), Some("my-app"));
    assert_eq!(
        dump_database("CREATE DATABASE /*!32312 IF NOT EXISTS*/ `a``b` ;").as_deref(),
        Some("a`b")
    );
    assert_eq!(
        dump_database("-- just tables\nCREATE TABLE `t` (id int);"),
        None
    );
}

#[test]
fn only_the_oldest_automatic_backups_go() {
    let f = |n: &str| DbBackupFile {
        file: n.into(),
        path: n.into(),
        engine: DbEngine::Mysql,
        database: "a".into(),
        kind: "auto".into(),
        taken: n.into(),
        bytes: 1,
    };
    let list = [f("5"), f("4"), f("3"), f("2"), f("1")];
    assert_eq!(
        to_prune(&list, 3)
            .iter()
            .map(|b| b.file.as_str())
            .collect::<Vec<_>>(),
        ["2", "1"]
    );
    assert!(to_prune(&list, 5).is_empty());
    assert!(to_prune(&list, 9).is_empty());
    assert_eq!(to_prune(&list, 0).len(), 4, "always keeps one");
}

/// Live: a scratch stack made by `install::tests::live_serve` (MariaDB on port 3307), its
/// `home` and `stack` folders reused. Starts and stops only that MariaDB; no hosts, no sites apply.
/// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_databases -- --ignored --nocapture`
#[test]
#[ignore]
fn live_databases() {
    use crate::config::AppPaths;
    let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
    let paths = AppPaths::from_home(base.join("home"), false);
    let cfg = crate::config::load(&paths).unwrap();
    let state = AppState::new(paths, cfg);
    assert_eq!(
        probe(&state).0.state,
        DbServerState::Stopped,
        "starts stopped"
    );

    start_server(&state, DbEngine::Mysql).unwrap();
    // leftovers of an earlier run that failed part way
    for db in ["dbdemo_app", "pilotlight-live_b"] {
        let _ = drop_db(&state, DbEngine::Mysql, db, db, false);
    }
    let s = status(&state, DbEngine::Mysql);
    println!("server: {:?}", s.server);
    assert_eq!(s.server.state, DbServerState::Ok);
    assert!(!s.server.external);
    assert!(s.databases.iter().any(|d| d.name == "mysql" && d.system));

    // a site whose .env names a missing database
    let site = state.root().join("www").join("dbdemo");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(
        site.join(".env"),
        "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3307\nDB_DATABASE=dbdemo_app\n",
    )
    .unwrap();
    let mut failures = Vec::new();
    let mut check = |what: &str, ok: bool| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failures.push(what.to_string());
        }
    };
    let s = status(&state, DbEngine::Mysql);
    check(
        "site listed as missing its database",
        s.sites
            .iter()
            .any(|x| x.site == "dbdemo" && !x.exists && x.problem.is_none()),
    );
    check(
        "create for site",
        create_for_site(&state, "dbdemo").ok().as_deref() == Some("dbdemo_app"),
    );
    check(
        "create for site again is a no-op",
        create_for_site(&state, "dbdemo").is_ok(),
    );
    let s = status(&state, DbEngine::Mysql);
    check(
        "database shows its site",
        s.databases
            .iter()
            .any(|d| d.name == "dbdemo_app" && d.sites == ["dbdemo.test"]),
    );

    check(
        "create",
        create(&state, DbEngine::Mysql, "pilotlight-live_b").is_ok(),
    );
    check(
        "create duplicate refused",
        create(&state, DbEngine::Mysql, "pilotlight-live_b").is_err(),
    );
    check(
        "bad name refused",
        create(&state, DbEngine::Mysql, "a b").is_err(),
    );
    let server = connect(&state, DbEngine::Mysql).unwrap();
    let Server::My(conn) = &server else {
        panic!("not MySQL")
    };
    conn.query("CREATE TABLE `pilotlight-live_b`.t (id INT PRIMARY KEY, v VARCHAR(20)); INSERT INTO `pilotlight-live_b`.t VALUES (1, 'kept')").unwrap();
    let s = status(&state, DbEngine::Mysql);
    check(
        "table counted",
        s.databases
            .iter()
            .any(|d| d.name == "pilotlight-live_b" && d.tables == 1),
    );

    let b = backup(&state, DbEngine::Mysql, "pilotlight-live_b");
    println!("backup: {b:?}");
    let dump = b
        .as_ref()
        .map(|b| std::fs::read_to_string(&b.path).unwrap_or_default())
        .unwrap_or_default();
    check(
        "backup has the schema and rows",
        dump.contains("CREATE DATABASE") && dump.contains("'kept'"),
    );

    // automatic backups: a new file only when the database changed, the oldest pruned
    let autos =
        |state: &AppState| autos_of(&list_backups(state), DbEngine::Mysql, "pilotlight-live_b");
    let never = AtomicBool::new(false);
    let deadline = || Instant::now() + Duration::from_secs(300);
    let before = autos(&state).len();
    let r = auto_backup(&state, &never, deadline());
    println!("auto: {:?}", r);
    check(
        "auto backup ran",
        r.error.is_none() && autos(&state).len() == before + 1,
    );
    let r = auto_backup(&state, &never, deadline());
    println!("auto again: {:?}", r.lines);
    check(
        "unchanged database is not dumped again",
        autos(&state).len() == before + 1
            && r.lines
                .iter()
                .any(|l| l.starts_with("pilotlight-live_b: unchanged")),
    );
    let first_auto = autos(&state)[0].clone();
    state.cfg_mut().prefs.db_backup_keep = 1;
    conn.query("INSERT INTO `pilotlight-live_b`.t VALUES (2, 'later'); CREATE TABLE `pilotlight-live_b`.extra (id INT)").unwrap();
    let r = auto_backup(&state, &never, deadline());
    println!("auto after a change: {:?}", r.lines);
    let now = autos(&state);
    check(
        "changed database dumped, older automatic one pruned",
        now.len() == 1 && now[0].file != first_auto.file,
    );
    state.cfg_mut().prefs.db_backup_keep = 5;
    let first_auto = backup(&state, DbEngine::Mysql, "pilotlight-live_b").unwrap();
    // restore the hand-made dump (two rows, the extra table) after more changes
    conn.query(
        "DELETE FROM `pilotlight-live_b`.t; CREATE TABLE `pilotlight-live_b`.newer (id INT)",
    )
    .unwrap();
    let file = first_auto.path.rsplit('\\').next().unwrap().to_string();
    let restored = restore(&state, &file, true);
    println!("restore: {restored:?}");
    check(
        "restore made a before-restore backup",
        restored.as_ref().is_ok_and(|r| {
            r.backup
                .as_ref()
                .is_some_and(|b| b.path.ends_with("-before-restore.sql"))
        }),
    );
    check(
        "restored rows",
        conn.query("SELECT COUNT(*) FROM `pilotlight-live_b`.t")
            .unwrap_or_default()
            .trim()
            == "2",
    );
    check(
        "tables made after the backup are gone",
        !conn
            .query("SHOW TABLES FROM `pilotlight-live_b`")
            .unwrap_or_default()
            .contains("newer"),
    );
    check(
        "restore refuses a path",
        restore(&state, "..\\pilotlight.json", false).is_err(),
    );
    check(
        "drop needs the typed name",
        drop_db(
            &state,
            DbEngine::Mysql,
            "pilotlight-live_b",
            "pilotlight-live",
            false,
        )
        .is_err(),
    );
    check(
        "system database refused",
        drop_db(&state, DbEngine::Mysql, "mysql", "mysql", false).is_err(),
    );
    let dropped = drop_db(
        &state,
        DbEngine::Mysql,
        "pilotlight-live_b",
        "pilotlight-live_b",
        true,
    );
    println!("drop: {dropped:?}");
    check("drop with backup", matches!(dropped, Ok(Some(_))));
    check(
        "dropped",
        !server
            .existing()
            .unwrap()
            .iter()
            .any(|d| d == "pilotlight-live_b"),
    );
    // restore the first dump: it recreates the database itself
    let file = b
        .as_ref()
        .unwrap()
        .path
        .rsplit('\\')
        .next()
        .unwrap()
        .to_string();
    let r = restore(&state, &file, true);
    check(
        "restore a dropped database",
        r.as_ref().is_ok_and(|r| r.backup.is_none()),
    );
    check(
        "restored rows",
        conn.query("SELECT v FROM `pilotlight-live_b`.t")
            .unwrap_or_default()
            .trim()
            == "kept",
    );
    for b in list_backups(&state).iter().filter(|b| {
        b.kind == "auto" || b.database == "pilotlight-live_b" || b.database == "dbdemo_app"
    }) {
        delete_backup(&state, &b.file).unwrap();
    }
    check(
        "clean up",
        drop_db(
            &state,
            DbEngine::Mysql,
            "pilotlight-live_b",
            "pilotlight-live_b",
            false,
        )
        .is_ok()
            && drop_db(&state, DbEngine::Mysql, "dbdemo_app", "dbdemo_app", false).is_ok(),
    );
    std::fs::remove_dir_all(&site).unwrap();

    lifecycle::stop(&state, mysql::SERVICE).unwrap();
    check(
        "stopped again",
        probe(&state).0.state == DbServerState::Stopped,
    );
    assert!(failures.is_empty(), "failed: {failures:?}");
}

#[test]
fn adminer_links() {
    let b = "http://adminer.test:8089/";
    // no password: Pilotlight's index.php logs in from the link
    assert_eq!(
        adminer_link(b, DbEngine::Mysql, 3307, "root", false, None),
        "http://adminer.test:8089/?pilotlight=server&host=127.0.0.1%3A3307&user=root"
    );
    assert_eq!(
        adminer_link(
            b,
            DbEngine::Postgresql,
            5432,
            "postgres",
            false,
            Some("kl_pg")
        ),
        "http://adminer.test:8089/?pilotlight=pgsql&host=127.0.0.1%3A5432&user=postgres&db=kl_pg"
    );
    // a password never goes in the link: Adminer's own form opens, filled in
    let with_pw = adminer_link(b, DbEngine::Mysql, 3306, "dev user", true, Some("a&b"));
    assert_eq!(
        with_pw,
        "http://adminer.test:8089/?server=127.0.0.1%3A3306&username=dev%20user&db=a%26b"
    );
    assert!(!with_pw.contains("pilotlight="));
}

#[test]
fn dbeaver_command_line() {
    let a = dbeaver_args("MariaDB", 3307, ("root", ""), Some("app"));
    assert_eq!(a[..3], ["-nosplash", "-bringToFront", "-con"]);
    assert_eq!(a[3], "driver=MariaDB|host=127.0.0.1|port=3307|user=root|database=app|name=Pilotlight MariaDB|connect=true");
    assert!(dbeaver_args("MySQL", 3306, ("root", "pw"), None)[3].contains("|password=pw|"));
}

#[test]
fn heidisql_command_line() {
    let login = ("root".to_string(), String::new());
    assert_eq!(
        heidisql_args(3307, &login, None),
        [
            "--nettype=0",
            "--host=127.0.0.1",
            "--port=3307",
            "--user=root"
        ]
    );
    let login = ("dev".to_string(), "pw".to_string());
    assert_eq!(
        heidisql_args(3306, &login, Some("app")).last().unwrap(),
        "--databases=app"
    );
    assert!(heidisql_args(3306, &login, None).contains(&"--password=pw".to_string()));
}
