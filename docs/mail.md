# Mail

Pilotlight catches the mail your sites send with [Mailpit](https://mailpit.axllent.org), so nothing reaches a real inbox. Mailpit accepts SMTP on `127.0.0.1:1025` and has a web inbox at `http://localhost:8025`.

![The Mail page](images/mail.webp)

## Setting it up

1. Install Mailpit from [Setup](pilotlight:go/setup) and [start it](pilotlight:start/mailpit).
2. Point PHP and your sites at it. The Mail page checks both and fixes each with one click:
   - **PHP's `mail()`:** the `php.ini` setting that plain PHP and WordPress use, for each PHP version.
   - **Sites:** the `MAIL_*` settings in each Laravel site's `.env`. **Point at Mailpit** sets them (backing up `.env` first).

New Laravel sites from [New site](sites.md#a-new-site) are set up for Mailpit already.

## Reading mail

The page shows the unread count and the newest messages; **Open inbox** opens Mailpit's own inbox in your browser for the full message, HTML preview, headers and attachments. The sidebar shows an unread badge on **Mail** whenever new mail arrives.
