# Update JacaPlan

## Install a portable build

Open [JacaPlan Releases](https://github.com/Ryan6338/JacaPlan/releases) and choose the executable for your operating system and processor. The `.sig` files are detached signatures. Keep the original filenames if you plan to [verify the download](https://github.com/Ryan6338/JacaPlan/blob/main/docs/desktop-releases.md#verify-the-payload).

| Platform | Filename ending | Local name |
| --- | --- | --- |
| Windows on x86-64 | `windows-x86_64.exe` | `jacaplan.exe` |
| macOS on Apple Silicon | `macos-aarch64` | `jacaplan` |
| macOS on Intel | `macos-x86_64` | `jacaplan` |
| Linux on x86-64 | `linux-x86_64` | `jacaplan` |
| Linux on ARM64 | `linux-aarch64` | `jacaplan` |

Place the executable in a folder you can write to and rename it as shown. On Windows, open `jacaplan.exe`. On Linux and macOS, open a terminal in that folder, run `chmod +x jacaplan` and start it with `./jacaplan`. Follow your operating system’s approval process for downloaded applications.

## Read release notes

Click the version number at the top right to open **JacaPlan updates**. The window shows release notes for the available update or the running version. Notes for the running version are also included in the app for offline use.

## Check for updates

Portable builds read the latest stable release from a public GitHub repository. No GitHub account or token is needed. The checker requests release information over HTTPS and sends no plan data.

Choose **Check now** or open the three-line **Project menu** beside **File** and choose **Check for updates…**. You can check manually even with automatic checks disabled. If the build has no update repository, the window shows only the bundled notes. Use your original installation method to get a newer version.

## Install an update

Official portable builds check on startup and once a day while open. A failed automatic check stays quiet and retries after an hour. Clear **Check for updates automatically** in the update window to turn off background checks.

When a newer stable release is available, the version button is highlighted. It continues to show the running version. Click it to read the new version’s release notes and choose an action.

- **Update now** downloads the matching portable executable and verifies its signature before replacing the program. You can keep working. **Restart now** is available for a clean local plan. If you have unsaved work, save it first and reopen JacaPlan when ready.
- **Remind me later** hides this version for three days.
- **Skip this version** hides this version until a newer one arrives. A manual check still shows it.
- **View release on GitHub** opens the release page in your browser. Use it for a manual download if the app cannot replace its own executable.

Only the planner updates itself. The CLI and the MCP server are separate programs. Source builds and managed installations with a configured repository can check manually. Use your existing deployment method to update a managed copy. Administrators can set `JACAPLAN_MANAGED=1` to disable automatic checks and replacement.

If there is no public stable release yet, try again after the first release. If GitHub limits requests, wait before retrying. If signature verification fails, keep using the current copy and report the version to the release maintainer.
