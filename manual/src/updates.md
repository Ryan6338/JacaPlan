# Install and update JacaPlan

## Install JacaPlan

Choose your processor under **Installers** on the [download page](https://jacaplan.com/#download). Save your work and close JacaPlan before installing a newer version.

- **Windows x86-64** — Run the file ending in `windows-x86_64-setup.exe`. Setup adds JacaPlan to your Start menu for your Windows account. You can also select a desktop shortcut. Remove it through **Settings → Apps → Installed apps**.
- **macOS** — Open `macos-aarch64.pkg` for Apple silicon or `macos-x86_64.pkg` for Intel and follow Installer. Launch **JacaPlan** from **Applications**. To remove it, quit and move **JacaPlan.app** to the Trash.
- **Debian and Ubuntu** — Choose `linux-x86_64.deb` for AMD64 or `linux-aarch64.deb` for ARM64. Open the package in your software installer or run `sudo apt install ./filename.deb` in the download directory, using the actual filename. Launch **JacaPlan** from the applications menu. Remove it with `sudo apt remove jacaplan`. If the package manager reports incompatible dependencies or you use another distribution, try the portable build.

After installation, open a `.jplan` file with JacaPlan from your file manager. If another app is already associated with the extension, choose **Open with** and select JacaPlan.

The project supplies a detached `.sig` for each download. Windows or macOS may warn about an unrecognised publisher or block installation. Follow your organisation’s approval process and [verify the download](https://github.com/Ryan6338/JacaPlan/blob/main/docs/desktop-releases.md#verify-the-payload) before proceeding.

## Install a portable build

Expand **Portable downloads** on the [download page](https://jacaplan.com/#download) or open [JacaPlan Releases](https://github.com/Ryan6338/JacaPlan/releases) and choose the executable for your operating system and processor. The `.sig` files are detached signatures. Keep the original filenames if you plan to [verify the download](https://github.com/Ryan6338/JacaPlan/blob/main/docs/desktop-releases.md#verify-the-payload).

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

Official builds read the latest stable release from a public GitHub repository. No GitHub account or token is needed. The checker requests release information over HTTPS and sends no plan data.

Choose **Check now** or open the three-line **Project menu** beside **File** and choose **Check for updates…**. You can check manually even with automatic checks disabled. If the build has no update repository, the window shows only the bundled notes. Use your original installation method to get a newer version.

## Install an update

In-app installation for macOS and Debian packages starts with v0.3.1. If you have an older packaged copy, use the installer once to get this version.

Official **Windows**, **macOS** and **Debian** installations and writable **portable builds** check on startup and once a day while open. A failed automatic check stays quiet and retries after an hour. Clear **Check for updates automatically** in the update window to turn off background checks.

When a newer stable release is available, the version button is highlighted. It continues to show the running version. Click it to read the new version’s release notes and choose an action.

- **Install Update** downloads and verifies the update, then installs it. For a macOS or Debian installation, approve the system's administrator prompt if it appears. Debian uses the desktop's polkit authentication service.
- **Restart** opens the updated app and reopens your clean local plan. If you have unsaved work, close the Updates window, save your work and return to it to restart.
- **Remind me later** hides this version for three days.
- **Skip this version** hides this version until a newer one arrives. A manual check still shows it.
- **View release on GitHub** opens the release page in your browser. Use it for a manual download if the app cannot replace its own executable.

Only the planner updates itself. The CLI and the MCP server are separate programs. Source builds and managed installations with a configured repository can check manually. Use your existing deployment method to update a managed copy. Administrators can set `JACAPLAN_MANAGED=1` to disable automatic checks and installation.

If there is no public stable release yet, try again after the first release. If GitHub limits requests, wait before retrying. If signature verification fails, keep using the current copy and report the version to the release maintainer.
