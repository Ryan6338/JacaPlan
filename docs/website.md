# JacaPlan website

The `website/` directory is the complete static site. Preview it from the repository root with Python.

```sh
python3 -m http.server 8000 --directory website
```

Open [the local preview](http://localhost:8000/). This server previews the files only. Cloudflare applies the response headers and redirects in production.

## Cloudflare Pages

The [Website workflow](../.github/workflows/website.yml) publishes [jacaplan.com](https://jacaplan.com/) to the existing `jacaplan` Direct Upload project. Its production branch is `main`. Keep the custom domains and DNS settings attached to this project.

The **Open web app** button launches the [WebAssembly editor](web.md#automatic-deployment). The separate `jacaplan-app` Pages project serves it. Changes to the homepage alone do not rebuild the editor.

- Pull requests that change `website/`, its test script or the workflow run checks without deployment credentials.
- A push to `main` that changes files under `website/` runs the same checks. On success, a separate job checks out only `website/` at the tested commit and uses Wrangler to upload it to Pages.
- To redeploy without a file change, choose **Actions → Website → Run workflow** on `main`. Running the workflow on any other branch only verifies the site.

### One-time setup

1. In [GitHub Environments](https://github.com/Ryan6338/JacaPlan/settings/environments), create `cloudflare-pages`. Under **Deployment branches and tags**, allow only the `main` branch. Automatic publishing requires that deployments can proceed without a manual review.
2. Follow [Cloudflare’s Direct Upload CI guide](https://developers.cloudflare.com/pages/how-to/use-direct-upload-with-continuous-integration/) to create a dedicated token with **Account → Cloudflare Pages → Edit** limited to the account that owns `jacaplan`. This permission applies to Pages projects in that account.
3. Add two environment secrets in GitHub. Use `CLOUDFLARE_ACCOUNT_ID` for the account ID from Cloudflare and `CLOUDFLARE_API_TOKEN` for the token. Keep the token out of Git and logs.
4. Check the **Website** run after merging a website change. Confirm the production deployment in **Workers & Pages → jacaplan → Deployments** and run the checks below. If credentials were missing, configure them and run the workflow manually on `main`.

### Manual upload

If GitHub Actions is unavailable, use the same [Direct Upload project](https://developers.cloudflare.com/pages/get-started/direct-upload/).

1. In **Workers & Pages → jacaplan → Deployments**, choose **Create deployment**.
2. Select **Preview** to test changes or **Production** to publish. Upload the ZIP created below and verify that `index.html`, `404.html`, `_headers`, `robots.txt`, `sitemap.xml`, `site.js`, `styles.css`, `assets/`, `samples/`, `guides/` and `microsoft-project-alternative/` appear at its root.
3. Choose **Save and deploy**. Check the production responses below after publishing.

Create a fresh ZIP from the repository root. Only include the public site files.

```sh
mkdir -p output
(cd website && python3 -m zipfile -c ../output/jacaplan-pages.zip \
  index.html 404.html _headers robots.txt sitemap.xml site.js styles.css \
  assets samples guides microsoft-project-alternative)
```

### Local checks

Keep each public page in its own directory with an `index.html`. Link to the directory with a trailing slash and list its HTTPS canonical URL once in `sitemap.xml`. Keep HTML out of the download-only `samples/` directory.

```sh
node --check website/site.js
python3 scripts/test_downloads.py
```

The Python checks cover local links, fragments, assets, social metadata and the sitemap as well as the Chrome download tests described below. Recheck the rover dates and saved simulation when updating the sample.

### Production checks

- Keep both the apex and `www` DNS records proxied. The **JacaPlan www to apex** bulk redirect returns 301 and preserves paths and query strings. Keep **Always Use HTTPS** on, minimum TLS at 1.2 or later and DNSSEC active.
- The homepage should return 200 with the canonical URL `https://jacaplan.com/`. Keep that URL in sync with the social metadata, structured data, sitemap and host rules in `_headers`. The production `pages.dev` alias and preview deployments should return `X-Robots-Tag: noindex`. The custom homepage must remain indexable.
- Check the security headers on the homepage and the attachment and indexing headers on both sample plans. The apex uses a seven-day HSTS policy without subdomain coverage or preload. If a file retains old headers after deployment, refresh just its URL with **Caching → Configuration → Custom Purge**.
- Keep **Speed → Real user monitoring** disabled. The site loads scripts from its own origin and permits browser API requests only to the project's latest GitHub release endpoint. Cloudflare's server-side traffic analytics remain available.
- Test the walkthrough, schedule toggle and download links. Unknown paths should serve the custom error page with HTTP 404.

```sh
curl -sSI 'http://www.jacaplan.com/styles.css?check=1'
curl -sSI https://jacaplan.com/
curl -sSI https://jacaplan.pages.dev/
curl -fsS https://jacaplan.com/robots.txt
curl -fsS https://jacaplan.com/sitemap.xml
curl -sSI https://jacaplan.com/samples/parallel-tracks.jplan
curl -sSI https://jacaplan.com/samples/orchard-pilot.jplan
curl -sSI https://jacaplan.com/missing-page-check
```

GitHub Releases serves the desktop downloads and GitHub Pages serves the manual. The walkthrough and sample plans are served from Cloudflare Pages. The website has no build step.

## Updating the product media

The logo is copied from `assets/jacaplan.png`. The walkthrough is copied from `docs/screenshots/demo.gif`. Its still image is a frame from that GIF with the walkthrough caption cropped out. The downloadable plans are copies of `examples/parallel-tracks.jplan` and `examples/orchard-pilot.jplan`. Refresh the deployed copies when those files change.

## Desktop downloads

Publish the signed desktop release as **Latest** on GitHub. The site reads the [latest public release](https://github.com/Ryan6338/JacaPlan/releases/latest) on page load, so a new version needs no Pages deployment. Keep the `vX.Y.Z` tag and `jacaplan-X.Y.Z-<platform>` filenames used by the release workflow.

When the browser reports Windows, macOS or desktop Linux, the download section highlights that system's installers and lists the rest under **Other operating systems**. Linux packages are labelled for Debian and Ubuntu. Mobile devices, unrecognised systems and browsers with JavaScript disabled get the full installer list.

On macOS and Linux, the site checks the browser's architecture and bitness locally. If it recognises a supported 64-bit processor, the matching installer gets the main button and the other build stays available as a link. Otherwise both buttons appear with instructions for checking the processor. The site also recognises an explicit Linux ARM64 platform. Browser platform strings such as `MacIntel` and `Linux x86_64` can appear on ARM machines, so the site ignores them when choosing a processor.

Selecting a macOS installer or portable build opens a warning before the download starts. **Cancel** or **Esc** closes the warning without downloading. **Continue download** starts the selected download and opens the Mac setup guide. If the direct file link is unavailable, GitHub’s latest release page opens in a separate tab so the guide stays available.

The installer guide has five steps. The portable guide ends after the fourth step. Each animation repeats until the visitor uses **Next**, **Back** or an arrow key. **Mac setup guide** reopens the installer instructions without starting another download. Keep each looping WebP and matching `-still.webp` image in `website/assets/mac-guide/` named after the panel’s `data-clip` value. The still images are used when animation is stopped or the visitor prefers reduced motion.

**Portable downloads** expands to show all five standalone builds. The site matches exact filenames and constructs links only to uploaded assets in this repository. If any installer is missing, the site hides that option and expands the portable list. If scripts are disabled or the public API is unavailable, links open the latest release page. No GitHub token is required.

Run `python3 scripts/test_downloads.py` with Chrome installed to check the links against simulated releases without contacting GitHub. Set `CHROME` to the executable path if needed. Keep the test fixtures in sync with changes to the release filenames.
