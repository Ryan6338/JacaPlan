# Maintain and publish the manual

The book uses [mdBook 0.5.3](https://github.com/rust-lang/mdBook/releases/tag/v0.5.3). Install that release or run `cargo install mdbook --version 0.5.3 --locked`. Add a chapter to `manual/src/SUMMARY.md` explicitly. Copy public attachments into the corresponding book directory. Keep draft evidence outside `manual/src`.

```sh
mdbook --version
mdbook test
mdbook build
python3 scripts/check-manual.py book-output
```

Use `python` in PowerShell if that is how Python 3 is installed. `mdbook test` checks Rust examples. Run shell and CLI examples separately. Open `book-output/index.html` to review the rendered manual. Use `mdbook serve` for a local preview with search. Check the static build under a repository subpath before changing deployment.

## Publish to GitHub Pages

In the repository, set **Settings → Pages → Build and deployment → Source** to **GitHub Actions**. Restrict the **github-pages** environment to `main` and require review of workflow changes.

Each push to `main` starts the **Manual** workflow. It tests the examples, builds the book and checks the generated pages, search index and downloads before deploying `book-output/`. The expected site for `Ryan6338/JacaPlan` is [the JacaPlan manual](https://ryan6338.github.io/JacaPlan/).

To check a branch without publishing, choose **Actions → Manual → Run workflow** and leave **Deploy the verified manual from main** unchecked. To publish the current version again, select `main` and tick that option. Other branches and tags can only run the checks.

After the first deployment, open the deployment URL shown in the **github-pages** environment. Verify the home page, next and previous navigation, mobile sidebar, search, all three sample downloads and notices. Test from a browser without repository credentials. Compare downloaded sample checksums with the approved source. The URLs must work beneath the repository path.

## Roll back

Revert the affected documentation commit on `main`. Pushing the revert automatically rebuilds and redeploys the manual. If exposure requires taking the site down, use the Pages settings to unpublish it and handle any leaked material separately. Inspect the site and deployment history after rollback. [GitHub Pages workflow documentation](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages).
