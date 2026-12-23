# Certificates

PHP needs a list of trusted certificate authorities for HTTPS calls: Composer, Guzzle, Laravel's `Http::get`, `file_get_contents('https://…')`. Windows builds of PHP ship without one, so Pilotlight keeps a CA bundle in the stack and points `php.ini` at it (`curl.cainfo` and `openssl.cafile`). The **Certificates** page shows that bundle and lets you add your own certificates to it.

![The Certificates page](images/certificates.webp)

[Open Certificates](pilotlight:go/certificates)

## The bundle

The top of the page shows where the bundle is (`etc\ssl\cacert.pem` in the stack), how many certificates it holds, and the date of the Mozilla data in curl.se's copy.

Pilotlight checks curl.se's copy once a month and replaces it when curl.se publishes a new one, keeping a backup of the old bundle. **Check curl.se now** runs the check straight away.

`cacert.pem` is built from two parts: curl.se's copy (`etc\ssl\cacert-upstream.pem`), then every certificate in `etc\ssl\custom`. An update from curl.se replaces only its own part, so certificates you add here are kept. Don't edit `cacert.pem` itself: Pilotlight rebuilds it.

## Adding your own

Add a certificate when PHP has to trust something curl.se's list doesn't: a company proxy that inspects HTTPS, an internal CA, or a test API with a self-signed certificate.

- **Add from file…** takes a `.pem` or `.crt` file (one or more certificates) or a binary `.cer` file.
- **Paste PEM** takes the text from `-----BEGIN CERTIFICATE-----` to `-----END CERTIFICATE-----`. Paste several at once if you have a chain.

Each certificate is saved as its own file in `etc\ssl\custom` and listed with its subject, issuer, expiry date and SHA-256 fingerprint. A certificate that is already in the bundle is skipped. **Remove** deletes its file and takes it out of the bundle. PHP reads the bundle again on its next request, so nothing needs restarting.

> [!NOTE]
> If you added certificates to `cacert.pem` by hand before this page existed, Pilotlight moves them into `etc\ssl\custom` the first time it opens the bundle, so the next update from curl.se keeps them.

## Your sites' HTTPS

When HTTPS is on for your sites, Pilotlight makes a local certificate authority and Windows trusts it, but PHP doesn't use the Windows store. **Add local CA** adds it to the bundle, so PHP code can call `https://<site>.test` (one site calling another's API, say) without certificate errors. If you change the sites' domain ending, Pilotlight makes a new CA: add it again.
