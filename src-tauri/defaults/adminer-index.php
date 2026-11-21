<?php
// Written by Kiln. Kiln rewrites this file when Adminer is installed again.
//
// Adminer for this PC only: the web server lets only local connections reach adminer.<tld>,
// and this check refuses anything else too.
$kiln_ip = $_SERVER['REMOTE_ADDR'] ?? '';
if ($kiln_ip !== '127.0.0.1' && $kiln_ip !== '::1') {
    http_response_code(403);
    exit('Adminer is only open to this PC.');
}

// Kiln's Databases page opens ?kiln=<server|pgsql>&host=...&user=...&db=... to log in to
// Kiln's own servers, which need no password from this PC. No password ever goes in a link:
// for a login that has one, Kiln opens the normal login form instead.
if (isset($_GET['kiln']) && in_array($_GET['kiln'], ['server', 'pgsql'], true) && !isset($_GET['username']) && empty($_POST)) {
    $_POST['auth'] = [
        'driver' => $_GET['kiln'],
        'server' => (string) ($_GET['host'] ?? ''),
        'username' => (string) ($_GET['user'] ?? ''),
        'password' => '',
        'db' => (string) ($_GET['db'] ?? ''),
        'permanent' => '',
    ];
    define('KILN_AUTOLOGIN', true);
    // Adminer builds its redirect from the request: leave Kiln's own parameters out of it
    foreach (['kiln', 'host', 'user', 'db'] as $kiln_key) {
        unset($_GET[$kiln_key]);
    }
    $_SERVER['REQUEST_URI'] = strtok($_SERVER['REQUEST_URI'] ?? '/', '?');
    $_SERVER['QUERY_STRING'] = '';
}

function adminer_object() {
    class KilnAdminer extends Adminer\Adminer {
        // Adminer refuses empty passwords by default; Kiln's servers have none from this PC
        function login($login, $password) {
            return true;
        }

        // the login form keeps its token check; only Kiln's own link skips it
        function verifyLoginToken() {
            return !defined('KILN_AUTOLOGIN') && parent::verifyLoginToken();
        }
    }
    return new KilnAdminer;
}

include __DIR__ . '/adminer.php';
