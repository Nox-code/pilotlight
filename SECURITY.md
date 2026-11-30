# Security policy

## Supported versions

Only the latest release gets security fixes.

## Reporting a vulnerability

**Please don't open a public issue.** Report it privately through
[GitHub's private vulnerability reporting](https://github.com/Nox-code/pilotlight/security/advisories/new)
(the repository's **Security** tab, then **Report a vulnerability**).

Say what the problem is, how to reproduce it, and which version you tested. You should get a reply within a week.
Once there's a fix, we'll publish an advisory and credit you, unless you'd rather not be named.

## What is in scope

Pilotlight runs local development servers and changes some system settings: the hosts file, a local certificate
authority, the user Path and the Run key. These are especially relevant:

- anything that lets a website, a project folder or a downloaded file run code or change system settings without
  the user asking for it
- certificates or keys that Pilotlight creates being readable or usable by other users or programs
- downloads (PHP, servers, tools) that skip checksum or source checks
- services exposed beyond `localhost` when the user did not choose to share them

The local dev servers themselves are left open to the local machine on purpose. Telling us that "MySQL has no root
password" is not a vulnerability.
