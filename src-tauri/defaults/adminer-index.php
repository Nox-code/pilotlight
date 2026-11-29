<?php
// Written by Pilotlight. Pilotlight rewrites this file when Adminer is installed again.
//
// Adminer for this PC only: the web server lets only local connections reach adminer.<tld>,
// and this check refuses anything else too.
$pilotlight_ip = $_SERVER['REMOTE_ADDR'] ?? '';
if ($pilotlight_ip !== '127.0.0.1' && $pilotlight_ip !== '::1') {
    http_response_code(403);
    exit('Adminer is only open to this PC.');
}

// Pilotlight's Databases page opens ?pilotlight=<server|pgsql>&host=...&user=...&db=... to log in to
// Pilotlight's own servers, which need no password from this PC. No password ever goes in a link:
// for a login that has one, Pilotlight opens the normal login form instead.
if (isset($_GET['pilotlight']) && in_array($_GET['pilotlight'], ['server', 'pgsql'], true) && !isset($_GET['username']) && empty($_POST)) {
    $_POST['auth'] = [
        'driver' => $_GET['pilotlight'],
        'server' => (string) ($_GET['host'] ?? ''),
        'username' => (string) ($_GET['user'] ?? ''),
        'password' => '',
        'db' => (string) ($_GET['db'] ?? ''),
        'permanent' => '',
    ];
    define('PILOTLIGHT_AUTOLOGIN', true);
    // Adminer builds its redirect from the request: leave Pilotlight's own parameters out of it
    foreach (['pilotlight', 'host', 'user', 'db'] as $pilotlight_key) {
        unset($_GET[$pilotlight_key]);
    }
    $_SERVER['REQUEST_URI'] = strtok($_SERVER['REQUEST_URI'] ?? '/', '?');
    $_SERVER['QUERY_STRING'] = '';
}

function adminer_object() {
    class PilotlightAdminer extends Adminer\Adminer {
        // Adminer refuses empty passwords by default; Pilotlight's servers have none from this PC
        function login($login, $password) {
            return true;
        }

        // the login form keeps its token check; only Pilotlight's own link skips it
        function verifyLoginToken() {
            return !defined('PILOTLIGHT_AUTOLOGIN') && parent::verifyLoginToken();
        }
    }
    return new PilotlightAdminer;
}

include __DIR__ . '/adminer.php';
