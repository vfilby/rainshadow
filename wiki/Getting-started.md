# Getting started

This page explains how to install a rainshadow client, set it up for the first time, and
create or join your first network. It's for anyone who wants to start chatting.

## Before you begin

You need one of the following links. Links start with `rainshadow://`.

| You want to | You need | Who gives it to you |
|---|---|---|
| Start a new network | A creation link (`rainshadow://…/create?…`) | The owner of a rainshadow server. Each creation link works once and expires after 30 days. |
| Join an existing network | An invite link (`rainshadow://…/join?…`) | An op (operator) of that network. Each invite link works once and expires after 7 days. |

If you run your own server, you make creation links yourself. See
[Run a server](Run-a-server).

## Install a client

rainshadow has four clients. They share the same core, so they behave the same way and you
can use the same identity on several of them. See [Multiple devices](Multiple-devices).

### macOS desktop app

The desktop app runs on macOS 13 or later, on Apple silicon and Intel Macs.

1. Download `rainshadow-X.Y.Z-macos-universal.dmg` from
   [Download the apps](Home#download-the-apps).
2. Open the `.dmg` file and drag **rainshadow** to your Applications folder.
3. Open rainshadow.

The app isn't notarized yet, so macOS blocks the first launch. To allow it, do the following:

1. Open **System Settings** > **Privacy & Security**.
2. Next to the message about rainshadow, click **Open Anyway**.
3. Confirm that you want to open it.

You only do this once per download. The app tells you when a newer release is available.

### Windows desktop app

The desktop app runs on 64-bit Windows 10 or later.

1. Download `rainshadow-X.Y.Z-windows-x86_64-setup.exe` from
   [Download the apps](Home#download-the-apps). If you prefer a Windows Installer package,
   download the `.msi` instead.
2. Run the installer. It installs rainshadow for your user account and needs no
   administrator rights.
3. Open rainshadow from the Start menu.

The app isn't signed yet, so Windows SmartScreen warns the first time you run the installer.
To continue, click **More info**, then **Run anyway**. You only do this once per download.

On Windows, keyboard shortcuts use <kbd>Ctrl</kbd> where the documentation says
<kbd>Command</kbd>, and <kbd>Alt</kbd> where it says <kbd>Option</kbd>. Your data is kept in
`%APPDATA%\rainshadow`. For more, see [Desktop app](Desktop-app#windows).

### Linux desktop app

The desktop app runs on 64-bit x86 Linux with glibc 2.35 or later, for example Ubuntu 22.04,
Debian 12, Fedora 36, or newer. Each release has it as an AppImage, which runs without
installing, and as a `.deb` package for Debian and Ubuntu.

1. From [Download the apps](Home#download-the-apps), download
   `rainshadow-X.Y.Z-linux-x86_64.AppImage` or `rainshadow-X.Y.Z-linux-amd64.deb`. To check
   the download, also get `SHA256SUMS-linux-desktop` from the same release and run:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS-linux-desktop
   ```

2. Install or run it:

   - **AppImage**: make it executable and run it.

     ```sh
     chmod +x rainshadow-X.Y.Z-linux-x86_64.AppImage
     ./rainshadow-X.Y.Z-linux-x86_64.AppImage
     ```

     If it says that FUSE is missing, install `libfuse2` (`sudo apt install libfuse2t64` on
     Ubuntu 24.04 and later), or run it with `--appimage-extract-and-run`.

   - **.deb**: install it with apt, which also installs the libraries it needs, then open
     rainshadow from your applications menu.

     ```sh
     sudo apt install ./rainshadow-X.Y.Z-linux-amd64.deb
     ```

The builds aren't signed. On Linux, keyboard shortcuts use <kbd>Ctrl</kbd> where the
documentation says <kbd>Command</kbd>, and <kbd>Alt</kbd> where it says <kbd>Option</kbd>.
Your data is kept in `~/.local/share/rainshadow`. For more, see
[Desktop app](Desktop-app#linux).

### Terminal client

The terminal client, `rainshadow`, runs on macOS and Linux.

#### macOS

On macOS, install it with Homebrew. Homebrew builds it from source.

```sh
brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git
brew install rainshadow
```

To update later, run `brew upgrade rainshadow`. The same formula also installs
`rainshadow-server`.

#### Linux

On Linux, every release includes a tarball with `rainshadow`, `rainshadow-server` and the
webhook sealer `rainshadow-hook`. The binaries are statically linked and run on any
distribution, on x86_64 and 64-bit Arm.

1. From the [latest release](https://github.com/vfilby/rainshadow/releases/latest), download
   `rainshadow-X.Y.Z-linux-x86_64.tar.gz` or `rainshadow-X.Y.Z-linux-aarch64.tar.gz` for your
   architecture, and `SHA256SUMS-linux`. To find your architecture, run `uname -m`.
2. Check the download:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS-linux
   ```

3. Extract it and put `rainshadow` on your `PATH`:

   ```sh
   tar xzf rainshadow-X.Y.Z-linux-x86_64.tar.gz
   install -m 755 rainshadow ~/.local/bin
   ```

   Use `sudo install -m 755 rainshadow /usr/local/bin` to install it for every user.

Homebrew on Linux also works, with the same commands as on macOS.

Some commands can take a link from the clipboard, for example `/network join <nick>` with
the invite link copied. On Linux, this needs a clipboard tool: `wl-clipboard` on Wayland, or
`xclip` or `xsel` on X11. Without one, or in a terminal over SSH, paste the link into the
command instead: `/network join <link> <nick>`.

For details on using the terminal client, see [Terminal client](Terminal-client).

### iPhone and iPad app

The iOS app needs iOS 17 or later. It isn't on the App Store. You can get it in one of
these ways:

- Ask the maintainer for a TestFlight invitation.
- Build it yourself with Xcode. See [Build from source](Build-from-source).

### Android app

The Android app runs on Android 7.0 or later, on phones and tablets. It doesn't need Google
Play services.

1. On your device, download `rainshadow-X.Y.Z-android.apk` from
   [Download the apps](Home#download-the-apps). From a computer, scan the QR code there with
   the device's camera.
2. Open the downloaded file.
3. If Android asks, allow installs from your browser or file manager.
4. Tap **Install**.

Later releases install over the existing app and keep your data.

**Note:** To check that an APK comes from the rainshadow project, compare its signing
certificate with the SHA-256 fingerprint in the release notes. You can use
`apksigner verify --print-certs rainshadow-X.Y.Z-android.apk` on a computer, or the
AppVerifier app on the device.

## Set up the app for the first time

Every client encrypts its data on your device from the start. On first run, you choose a
passcode that unlocks it.

1. Open the app. On iOS and Android, tap **Get started**.
2. Enter a passcode of at least 8 characters, twice.
3. Optional: on a Mac that supports it, select **Unlock with Touch ID too**. On Windows
   and Linux, the passcode is the only way to unlock.
4. Click **Encrypt and continue**.

**Caution:** Nobody can recover a forgotten passcode, including the rainshadow project.
Keep it in a password manager.

On the desktop and in the terminal you can choose not to encrypt. On the desktop, click
**Continue without encryption**. In the terminal, start with `rainshadow --no-encrypt`.
Your history is then readable by anyone who can read your files or backups. For details,
see [Protect your data](Protect-your-data).

## Create a network

To start a new network, you need a creation link from a server owner.

### Desktop app

1. On the first-run screen, under **Paste the link you were sent**, paste the creation link.
2. Click **Continue**.
3. On the **Name your network** screen, enter a **Network name**, for example `jpod`.
4. Enter **Your nick**, the name others see you by on this network.
5. Click **Create network**.

To create another network later, choose **File** > **New Network** (<kbd>Command</kbd>+<kbd>N</kbd>).

### iOS and Android apps

1. Tap **Create a network**.
2. Paste the creation link, or tap **Scan QR** and scan it.
3. Enter the network name and your nick.
4. Tap **Create network**.

### Terminal client

1. Start `rainshadow`.
2. Enter the following command, replacing the link, network name, and nick:

   ```
   /network create rainshadow://chat.example/create?v=3&tls=1&t=… jpod tahlequah
   ```

   If the link is on your clipboard, you can leave it out: `/network create jpod tahlequah`.

You become the network's first op. Ops can invite people. See [Networks](Networks).

## Join a network

To join a network, you need an invite link from one of its ops. The op's app must be
running for you to get in, because it admits you automatically.

### Desktop app

1. On the first-run screen, under **Paste the link you were sent**, paste the invite link.
2. Click **Continue**.
3. On the **Check who invited you** screen, compare **Your inviter's fingerprint** with the
   inviter. Ask them to read their fingerprint to you over a channel you trust, such as a
   phone call.
4. Enter **Your nick on this network**.
5. Click **Ask to join**.

The app waits until the inviter's app lets you in. If it takes a while, click **Wait in the
background**. When you're in, the app shows the inviter's fingerprint again. Compare it
with them and click **It matches**. If it doesn't match, click **It doesn't…** and leave
the network: someone else might have made the link. To join another network later, choose **File** > **Join** (<kbd>Command</kbd>+<kbd>J</kbd>).

### iOS and Android apps

1. Tap **Join a network**.
2. Paste the invite link, or tap **Scan QR** and scan the inviter's code.
3. Compare the inviter's fingerprint with them.
4. Enter your nick and tap **Join**.

### Terminal client

Enter `/network join`, followed by the link and your nick:

```
/network join rainshadow://chat.example/join?v=3&tls=1&s=…&fp=… blackberry
```

If the link is on your clipboard, enter `/network join blackberry`. The link can be wrapped
across lines when you paste it.

When you're in, the network's members see that you joined.

## Next steps

- Join or create channels: see [Channels and direct messages](Channels-and-direct-messages).
- Learn how to reply, react, and share files: see
  [Messages, threads, and files](Messages-threads-and-files).
- Add your phone or another computer as the same person: see
  [Multiple devices](Multiple-devices).
- Check that people are who they say they are: see [Verify identities](Verify-identities).
