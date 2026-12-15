# The website

The site is a static page in [`site/`](../site) (HTML, CSS and one small script), published on GitHub Pages. It lives in this repository so it changes together with the product it describes. Decision D7 in the [design](DESIGN.md).

## What is in it

| Path | What |
|---|---|
| `site/index.html` | The whole page: hero, features, agents, trust model, manifest, install and FAQ. |
| `site/styles.css` | Styles. System fonts only. |
| `site/main.js` | Copy buttons for code blocks. The only script; it makes no requests. |
| `site/favicon.svg` | Copied from `design/brand/portinel-mark-dark.svg`. |
| `schema/v1/portinel.schema.json` | Not in `site/`: `scripts/build-site.sh` copies it from `schema/portinel.schema.json` at build time, so the schema has one source. |

All links between site files are relative, so the site works from `https://<owner>.github.io/portinel/` and from a custom domain at the root without changes.

## Rules for the site

It keeps the app's promise that nothing leaves the machine:

- No scripts, styles, fonts or images from other origins, no analytics and no embeds.
- No network calls from `main.js`.
- Copy that describes behavior must match the [design](DESIGN.md). Do not promise an install path that does not exist yet; the install section says what is available today.

`scripts/build-site.sh` enforces the first two and also fails on broken in-page and local links. `scripts/verify.sh site` runs it, and the `Pages` workflow runs it on every pull request that touches the site or the schema.

## Preview

Open `site/index.html` in a browser; it needs no server. To build the exact output that gets deployed, including the schema:

```sh
scripts/build-site.sh
open _site/index.html
```

`_site/` is git-ignored.

## Deploying

The `Pages` workflow (`.github/workflows/pages.yml`) builds the site and, on a push to `main` that touches the site, the schema or the workflow, deploys it. Pull requests only build and check it.

One-time setup, by the repository owner: **Settings, Pages, Source: GitHub Actions**. The workflow cannot enable Pages by itself. The first deployment appears under Settings, Pages, and in the repository's Environments as `github-pages`.

## Custom domain (open, decision D7)

Without a custom domain the site is at `https://ohurtadon.github.io/portinel/` and the schema at `https://ohurtadon.github.io/portinel/schema/v1/portinel.schema.json`. To use a domain, add it under Settings, Pages, Custom domain and create the DNS records GitHub shows, and enable Enforce HTTPS once the certificate is issued. Because every link is relative, nothing in `site/` changes.

Until that is decided, the `$schema` examples in the docs keep pointing at `raw.githubusercontent.com`, which works today.
