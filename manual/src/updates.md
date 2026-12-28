# Install and update JacaPlan

## Install JacaPlan

Choose the installer for your operating system and processor at [jacaplan.com](https://jacaplan.com/#download). If the site recognises your operating system, it shows those installers first. To download for a different computer, look under **Other operating systems**. Save your work and close JacaPlan before installing a newer version.

- **Windows x86-64** — Run the file ending in `windows-x86_64-setup.exe`. Setup adds JacaPlan to your Start menu for your Windows account. You can also select a desktop shortcut. Remove it through **Settings → Apps → Installed apps**.
- **macOS** — Open `macos-aarch64.pkg` for Apple silicon or `macos-x86_64.pkg` for Intel and follow Installer. Launch **JacaPlan** from **Applications**. To remove it, quit and move **JacaPlan.app** to the Trash.
- **Debian and Ubuntu** — Choose `linux-x86_64.deb` for AMD64 or `linux-aarch64.deb` for ARM64. Open the package in your software installer or run `sudo apt install ./filename.deb` in the download directory, using the actual filename. Launch **JacaPlan** from the applications menu. Remove it with `sudo apt remove jacaplan`. If the package manager reports incompatible dependencies or you use another distribution, try the portable build.

The project supplies a detached `.sig` for each download. Windows or macOS may warn about an unrecognised publisher or block installation. Follow your organisation’s approval process and [verify the download](https://github.com/Ryan6338/JacaPlan/blob/main/docs/desktop-releases.md#verify-the-payload) before proceeding.

## Install a portable build

Expand **Portable downloads** at [jacaplan.com](https://jacaplan.com/#download) and choose the executable for your operating system and processor. Keep the original filename until you finish any [signature verification](https://github.com/Ryan6338/JacaPlan/blob/main/docs/desktop-releases.md#verify-the-payload).

| Platform | Filename ending | Local name |
| --- | --- | --- |
| Windows on x86-64 | `windows-x86_64.exe` | `jacaplan.exe` |
| macOS on Apple Silicon | `macos-aarch64` | `jacaplan` |
| macOS on Intel | `macos-x86_64` | `jacaplan` |
| Linux on x86-64 | `linux-x86_64` | `jacaplan` |
| Linux on ARM64 | `linux-aarch64` | `jacaplan` |

Place the executable in a folder you can write to and rename it as shown. On Windows, open `jacaplan.exe`. On Linux and macOS, open a terminal in that folder, run `chmod +x jacaplan` and start it with `./jacaplan`. Follow your operating system’s approval process for downloaded applications.

## Open JacaPlan

Open a `.jplan` file from **File → Open plan…** or from your file manager. If another app is already associated with the extension, choose **Open with** and select JacaPlan.

The title bar shows the project name, save status and running version. Open the three-line **Project menu** beside **File** for **Configure Project**, **Theme** and **Task categories**. Choose **File → Save** to save the plan.

## Read release notes

Click the version number at the top right to read release notes. It always shows the version you’re running. The window shows notes for the available update or, if there isn’t one, the running version. The app includes the current notes for offline use.

## Check for updates

Open the three-line **Project menu** beside **File** and choose **Check for updates…**. You can also open the version window and select **Check now**. Manual checks work with automatic checks turned off.

<figure class="app-figure app-figure--side">
  <a href="images/updates/check.png">
    <img src="images/updates/check.png" width="372" height="323" alt="The three-line Project menu is open and Check for updates is visible.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Project menu</strong> Open the three-line menu beside File.</span></li>
      <li><b>B</b><span><strong>Check for updates…</strong> Open the update window and look for a new stable release.</span></li>
    </ul>
  </figcaption>
</figure>

## Install an update

JacaPlan normally checks for updates when it opens and once a day while it’s running. Clear **Check for updates automatically** in the update window to turn off background checks.

When a newer stable release is available, a separate **Update to** button appears beside the running version. On narrow windows, hover over the circular arrows to see the new version. Select the button to review the release notes. **Settings** gives you access to update checks while reviewing a release.

- **Update now** starts the download. The window shows **Downloading update…** with a percentage, then **Installing update…**. On macOS or Debian, approve the system’s administrator prompt if it appears.
- **Restart** opens the updated app and reopens your clean local plan. If you have unsaved work, close the Updates window, save your work and return to it to restart.
- **Remind me later** hides this version for three days.
- **Skip this version** hides this version until a newer one arrives. A manual check still shows it.
- **Download in web browser** downloads the file named above the button for manual installation. If there’s no matching signed download, **View release on GitHub** opens the release page instead.

To install an update manually, save your work and get the latest installer or portable download at [jacaplan.com](https://jacaplan.com/#download). If an update fails verification, keep using your current copy and [report the issue](support.md).
