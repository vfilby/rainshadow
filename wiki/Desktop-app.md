# Desktop app

This page describes the rainshadow desktop app for macOS, Windows, and Linux: its layout,
keyboard shortcuts, settings, and where it keeps your data. To install the app, see
Getting started for [macOS](Getting-started#macos-desktop-app),
[Windows](Getting-started#windows-desktop-app), or
[Linux](Getting-started#linux-desktop-app).

Shortcuts on this page are written for macOS. On Windows and Linux, press <kbd>Ctrl</kbd>
where this page says <kbd>Command</kbd> and <kbd>Alt</kbd> where it says <kbd>Option</kbd>.
The app itself shows the shortcuts for the system it runs on. For other differences, see
[Windows](#windows) and [Linux](#linux).

The desktop app and the [terminal client](Terminal-client) have the same features. Every
action in the app also has a slash command that you can type in the composer. See the
[Command reference](Command-reference).

## Layout

The window has a sidebar, the conversation, and an optional panel on the right. To
resize the sidebar or the thread panel, drag the line between it and the conversation.
Double-click the line to go back to the default width.

### Sidebar

From top to bottom, the sidebar shows:

- **Jump to or run…** (<kbd>Command</kbd>+<kbd>K</kbd>): a field to jump to any channel,
  direct message, or person, or to run a command.
- **Catch-up** (<kbd>Command</kbd>+<kbd>0</kbd>): everything new, by network.
- **For you**: a few items that need your attention, such as direct messages, mentions,
  and replies. Items leave the list once you've seen them.
- One section per network, with your nick on that network and `@` if you're an op. Under
  it are the network's channels and direct messages, numbered for
  <kbd>Command</kbd>+<kbd>1</kbd> through <kbd>Command</kbd>+<kbd>9</kbd>. Secret channels
  show a lock and their tag. Channels show under their section: yours, or else the group
  everyone sees. Drag channels, section names, and network names to arrange them, or
  right-click a channel or a section name (see
  [Arrange your sidebar](Channels-and-direct-messages#arrange-your-sidebar)). A rain icon
  beside the network name means its server is out of reach; an info icon means the server
  is running an older release than the newest one (see [Updates](#updates)).

Each network has a menu with actions such as **Invite someone to jpod…**,
**New channel…**, **Browse channels…**, **Change nick…**, **What the server sees**,
**Move jpod up**, **Reset my sections**, and **Leave network…**.

### Title bar

The title bar shows the network and conversation name, the topic, and the people in the
conversation.

- The kind label, such as `open · 5 can read` or `secret · 4 can read`, opens
  **Who can read**: the members, when each one could start reading, and what the rest of
  the network and the server can see.
- Click a nick to open their card, with their fingerprint and actions such as
  **Message**, **Mention**, and **Compare**.
- **Details** opens a sheet with who sees what, members, files, and the conversation's
  settings.
- The **⋯** menu has actions such as adding someone to the channel, inviting someone to
  the network, creating a channel, and setting the notify level.

### Composer

Above the composer, a line says who the message is sealed for, for example
"Sealed for blackberry, ruffles, granny and you". When you type a command, the composer
shows what the command does, who sees it, and whether you can undo it.

Press <kbd>Return</kbd> to send and <kbd>Shift</kbd>+<kbd>Return</kbd> for a new line.
Attach files with the attach button, by dropping them, or by pasting.

To insert an emoji, type a colon and the start of its name, such as `:tada`. A list of
matching emoji appears; press <kbd>Up arrow</kbd> or <kbd>Down arrow</kbd> to choose one
and <kbd>Tab</kbd> or <kbd>Return</kbd> to insert it, or press <kbd>Escape</kbd> to keep
typing. A complete name between colons, such as `:joy:`, becomes the emoji as soon as you
type the closing colon. Names follow the usual shortcodes (`:+1:`, `:fire:`, `:rocket:`)
and the Unicode names in lowercase with underscores.

### What the server sees

**What the server sees**, in the network menu and in **Details**, explains what the
server can and can't see for that network. In the composer, `/privacy server` shows the
same information.

## Keyboard shortcuts

Press <kbd>Command</kbd>+<kbd>/</kbd> to show all shortcuts in the app.

### Move around

| Shortcut | Action |
|---|---|
| <kbd>Command</kbd>+<kbd>K</kbd> | Jump to a conversation or person, or run a command |
| <kbd>Command</kbd>+<kbd>0</kbd> | Open Catch-up |
| <kbd>Command</kbd>+<kbd>1</kbd> to <kbd>Command</kbd>+<kbd>9</kbd> | Open a conversation by its number |
| <kbd>Option</kbd>+<kbd>A</kbd> | Go to the next thing for you |
| <kbd>Option</kbd>+<kbd>Tab</kbd> | Go back to the conversation you were in before |
| <kbd>Command</kbd>+<kbd>[</kbd>, <kbd>Command</kbd>+<kbd>]</kbd> | Go back or forward through where you've been |
| <kbd>F6</kbd> | Move between the sidebar, the messages, and the composer |
| <kbd>Option</kbd>+<kbd>Command</kbd>+<kbd>Up arrow</kbd>, <kbd>Option</kbd>+<kbd>Command</kbd>+<kbd>Down arrow</kbd> | Move the current channel, or network, up or down in your sidebar |

In **Jump to or run…**, type a number to open that conversation, `#` to search channels,
`@` to search people, or `/` to search commands.

### Messages

| Shortcut | Action |
|---|---|
| <kbd>Option</kbd>+<kbd>Up arrow</kbd> | Select the newest message; then use the keys in [Act on a selected message](Messages-threads-and-files#act-on-a-selected-message) |
| <kbd>Tab</kbd> | Complete a nick, channel, command, or `:emoji` name |
| <kbd>Up arrow</kbd>, <kbd>Down arrow</kbd> | Step through what you typed before (in an empty composer) |

### Panels and windows

| Shortcut | Action |
|---|---|
| <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd> | Show **Who can read** |
| <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> | Switch between the Letter and Log layouts |
| <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> | Show or hide message IDs |
| <kbd>Command</kbd>+<kbd>F</kbd> | Find in this conversation |
| <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> | Search everything on this computer |
| <kbd>Command</kbd>+<kbd>/</kbd> | Show keyboard shortcuts |
| <kbd>Command</kbd>+<kbd>,</kbd> | Open Settings |
| <kbd>Command</kbd>+<kbd>=</kbd>, <kbd>Command</kbd>+<kbd>-</kbd> | Make all text bigger or smaller (**Text size** in Settings) |
| <kbd>Esc</kbd> | Close the topmost panel or sheet |

### Menu bar

| Menu | Items |
|---|---|
| **rainshadow** (macOS only) | About, **Check for Updates…**, Settings (<kbd>Command</kbd>+<kbd>,</kbd>). On Windows and Linux, Settings and **Quit rainshadow** are in **File**, and About and **Check for Updates…** in **Help**. |
| **File** | **New Network** (<kbd>Command</kbd>+<kbd>N</kbd>), **Join** (<kbd>Command</kbd>+<kbd>J</kbd>), **Invite** (<kbd>Command</kbd>+<kbd>I</kbd>), **New Channel** (<kbd>Command</kbd>+<kbd>T</kbd>) |
| **Edit** | Standard editing, Find (<kbd>Command</kbd>+<kbd>F</kbd>) |
| **View** | Who Can Read (<kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd>), Letter / Log (<kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>), Show Message IDs (<kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>), Theme, **Zoom In** (<kbd>Command</kbd>+<kbd>=</kbd>), **Zoom Out** (<kbd>Command</kbd>+<kbd>-</kbd>), **Actual Size** |
| **Window** | Quick Switcher (<kbd>Command</kbd>+<kbd>K</kbd>), Catch-up (<kbd>Command</kbd>+<kbd>0</kbd>), back and forward, unread navigation |

## Layouts

The app has two message layouts. To switch, press <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>.

- **Letter** groups consecutive messages from the same person under one name, in a
  reading column at the left of the conversation.
- **Log** shows one line per message, like an IRC client. To change the width of the nick
  column, drag the line between the nicks and the messages. Double-click it to go back to
  the default width.

## Settings

To open Settings, choose **rainshadow** > **Settings** or press
<kbd>Command</kbd>+<kbd>,</kbd>.

| Section | Settings |
|---|---|
| **appearance** | Theme (**System**, **Light**, **Dark**). **Message font**: **System**, **Serif**, **Monospace**, or **Custom** with the name of a font installed on your computer (messages and the composer; the system font shows if the name isn't installed). **Message size** (10 to 24 px; the Letter layout reads 1.5 px larger than the Log layout). **Text size** (80% to 200%): everything in the window, like zooming a web page; <kbd>Command</kbd>+<kbd>=</kbd> and <kbd>Command</kbd>+<kbd>-</kbd> step it, **Reset** or **View** > **Actual Size** puts it back. **Always show message ids**, **Also show thread replies in the channel** |
| **messages** | Message layout; **When rainshadow opens**: Catch-up when something is for you, always Catch-up, or the conversation you left open |
| **notifications** | Turn notifications on or off and choose **What notifications show**. See [Notifications](Notifications). |
| **highlight words** | Words that count as mentions of you, per network |
| **network** | **Poll interval (ms)**: how often the app checks for messages, 2000 by default, at least 250. **Data directory**, with **Copy** and **Show in Finder** (**Show in Explorer** on Windows, **Show in Files** on Linux). |
| **Encryption on this Mac** (**on this computer** on Windows and Linux) | Encrypt, change the passcode, Touch ID (macOS only), decrypt. See [Protect your data](Protect-your-data). |
| **developer** | **Developer mode**: shows network IDs, epochs, mailboxes, and fingerprints. It never shows secrets. |
| About | Version, **Check for updates**, **Check now** |

## Updates

The app checks GitHub for a newer release 15 seconds after launch and every 6 hours. When
there is one, a banner appears. Click **Download** to open the release page, then replace
the app with the new one. The app doesn't install updates itself.

To check now, choose **rainshadow** > **Check for Updates…**. To stop checking, turn off
**Check for updates** in Settings. The update check is the only request rainshadow makes to
anyone other than your servers; GitHub sees your IP address.

Settings > About shows this app's version and the newest release.

### Server versions

Every release publishes the apps and the server under one version number, so the same check
tells you when a server is behind. Each network's menu shows its server and the release it
runs. When a newer release is out, an info icon appears beside the network name in the
sidebar; hold the pointer over it to see both versions, or click it to open
**What the server sees**, which names them too. Only the server's operator can update it;
until they do, everything keeps working, as long as the two sides still speak the same API
(see [Troubleshooting](Troubleshooting)).

The app reads a server's version when it first uses it, whenever the server comes back after
being out of reach, and about once an hour, so a server that's updated while the app is
open is noticed within the hour.

## Data directory

The app keeps your keys, networks, and history in
`~/Library/Application Support/rainshadow` on macOS, in `%APPDATA%\rainshadow` on
Windows (usually `C:\Users\<you>\AppData\Roaming\rainshadow`), and in
`~/.local/share/rainshadow` on Linux (`$XDG_DATA_HOME/rainshadow` if you set
`XDG_DATA_HOME`). The terminal client uses the same directory by default, so the two share
one identity and one passcode.

Only one client can open the data directory at a time. If the terminal client has it open,
the app says so. Quit the other client and click **Retry**, or click
**Use a different data dir…** to open another one, which is a different identity. You can
also set `RAINSHADOW_DATA_DIR` when you start the app:

```sh
RAINSHADOW_DATA_DIR=~/rainshadow-lpod /Applications/rainshadow.app/Contents/MacOS/rainshadow-desktop
```

On Windows, in PowerShell:

```powershell
$env:RAINSHADOW_DATA_DIR = "$HOME\rainshadow-lpod"; & "$env:LOCALAPPDATA\rainshadow\rainshadow-desktop.exe"
```

On Linux, with the AppImage:

```sh
RAINSHADOW_DATA_DIR=~/rainshadow-lpod ./rainshadow-X.Y.Z-linux-x86_64.AppImage
```

App settings such as the theme and window position are kept separately, in
`~/Library/Application Support/com.eff3.rainshadow/` on macOS,
`%APPDATA%\com.eff3.rainshadow\` on Windows, and `~/.config/com.eff3.rainshadow/` on Linux.
They contain nothing private.

## Windows

The Windows app is the same app with a few differences:

- **Install**: run `rainshadow-X.Y.Z-windows-x86_64-setup.exe`, or install the `.msi` with
  Windows Installer. Both install for your user account only and need no administrator
  rights. A newer version installs over the old one.
- **SmartScreen**: the build isn't signed, so Windows warns the first time you run the
  installer. Click **More info**, then **Run anyway**. See
  [Getting started](Getting-started#windows-desktop-app).
- **Shortcuts** use <kbd>Ctrl</kbd> instead of <kbd>Command</kbd> and <kbd>Alt</kbd> instead
  of <kbd>Option</kbd>. The menu bar is inside the window.
- **Unlock** is by passcode only. There is no Windows Hello unlock yet.
- **Clipboard**: a copied invite link is cleared after two minutes as on macOS, but Windows
  has no way to hide it from clipboard history. If you use clipboard history
  (<kbd>Win</kbd>+<kbd>V</kbd>), delete the link there too.
- **Badge**: the taskbar icon shows no unread count. The sidebar does.
- **Data** lives in `%APPDATA%\rainshadow` (see [Data directory](#data-directory)).

## Linux

The Linux app is the same app for 64-bit x86 Linux, with a few differences:

- **Install**: choose one of the two downloads. Both need glibc 2.35 or later (Ubuntu 22.04,
  Debian 12, Fedora 36, or newer). See
  [Getting started](Getting-started#linux-desktop-app).
  - The **AppImage** runs on most distributions without installing anything. Make it
    executable and run it. It needs FUSE 2: install `libfuse2` (`libfuse2t64` on Ubuntu 24.04
    and later), or run it with `--appimage-extract-and-run`. To update, download the new
    AppImage and delete the old one.
  - The **.deb** package is for Debian, Ubuntu, and their derivatives. It installs the app
    in your applications menu and pulls in the libraries it needs, such as WebKitGTK. A newer
    version installs over the old one.
- **Signing**: the builds aren't signed. Check a download against `SHA256SUMS-linux-desktop`
  from the same release.
- **Shortcuts** use <kbd>Ctrl</kbd> instead of <kbd>Command</kbd> and <kbd>Alt</kbd> instead
  of <kbd>Option</kbd>. The menu bar is inside the window. Some desktops use
  <kbd>Alt</kbd>+<kbd>Tab</kbd> to switch windows, so it may not reach the app.
- **Unlock** is by passcode only.
- **Notifications** are shown by your desktop's notification service. Click one to open its
  conversation. On Wayland, the desktop may only say that rainshadow is ready instead of
  bringing the window to the front.
- **Clipboard**: a copied invite link is marked as a secret, so clipboard managers that
  honor the convention, such as KDE's Klipper, don't keep it in their history. It's cleared
  after two minutes if it's still on the clipboard, and is gone when you quit the app. The
  app needs no clipboard tools such as `xclip` or `wl-clipboard`; the terminal client does.
- **Badge**: the app shows no unread count on its icon. The sidebar does.
- **Blank window**: on some graphics drivers, mostly NVIDIA's under Wayland, WebKitGTK shows
  an empty window. The app turns off the WebKitGTK renderer that causes this by setting
  `WEBKIT_DISABLE_DMABUF_RENDERER=1`, unless you set that variable yourself. If the window
  is still blank, start the app with `WEBKIT_DISABLE_COMPOSITING_MODE=1`.
- **Data** lives in `~/.local/share/rainshadow`, and app settings in
  `~/.config/com.eff3.rainshadow` (see [Data directory](#data-directory)).

## Related pages

- [Terminal client](Terminal-client)
- [Command reference](Command-reference)
- [Protect your data](Protect-your-data)
