# Sharing a site

**Share on the internet** in a site's [Tools panel](sites.md#the-tools-panel) gives the site a public `https://` URL, to show a client or test a webhook. Two tunnels are supported:

| Tunnel | Account | Get it |
|---|---|---|
| Cloudflare quick tunnel | None needed | Install **cloudflared** from [Setup](pilotlight:go/setup) |
| ngrok | Free ngrok account | Put `ngrok.exe` in `<stack>\bin\ngrok` or on PATH, and your authtoken in [Settings](settings.md#sites-and-terminal) |

## Before it starts

Pilotlight checks the things that commonly break a shared site, and says how to fix each one:

- **The site has its own vhost.** Otherwise visitors could get whichever site the web server serves by default. Press **Apply** on the Sites page.
- **The site answers** on the local web server.
- **Laravel trusts the tunnel.** Behind an `https://` tunnel, Laravel builds `http://` links unless it trusts the proxy, and browsers then block its CSS and JS. **Fix** adds `trustProxies(at: '*')` to `bootstrap/app.php` (backing it up first).
- **Vite isn't running.** Visitors can't reach Vite's dev server, so pages would load without CSS and JS. Stop Vite and run `npm run build` first.

## While it's shared

The panel shows the public URL with a copy button and a QR code for phones. **Stop** closes the tunnel. Tunnels also close when Pilotlight quits.

> [!WARNING]
> Anyone with the URL can reach the site while it's shared. Don't share a site with real data or debug pages you wouldn't want seen.
