# Desktop app

This page describes the rainshadow desktop app for macOS and Windows: its layout, keyboard
shortcuts, settings, and where it keeps your data. To install the app, see
[Getting started](Getting-started#macos-desktop-app) for macOS or
[Getting started](Getting-started#windows-desktop-app) for Windows.

Shortcuts on this page are written for macOS. On Windows, press <kbd>Ctrl</kbd> where this
page says <kbd>Command</kbd> and <kbd>Alt</kbd> where it says <kbd>Option</kbd>. The app
itself shows the shortcuts for the system it runs on. For other differences, see
[Windows](#windows).

The desktop app and the [terminal client](Terminal-client) have the same features. Every
action in the app also has a slash command that you can type in the composer. See the
[Command reference](Command-reference).

## Layout

The window has a sidebar, the conversation, and an optional panel on the right.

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
  show a lock and their tag. Channels in a group show under the group's name. A rain icon
  beside the network name means its server is out of reach; an info icon means the server
  is running an older release than the newest one (see [Updates](#updates)).

Each network has a menu with actions such as **Invite someone to jpod…**,
**New channel…**, **Browse channels…**, **Change nick…**, **What the server sees**, and
**Leave network…**.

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

In **Jump to or run…**, type a number to open that conversation, `#` to search channels,
`@` to search people, or `/` to search commands.

### Messages

| Shortcut | Action |
|---|---|
| <kbd>Option</kbd>+<kbd>Up arrow</kbd> | Select the newest message; then use the keys in [Act on a selected message](Messages-threads-and-files#act-on-a-selected-message) |
| <kbd>Tab</kbd> | Complete a nick, channel, or command |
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
| <kbd>Esc</kbd> | Close the topmost panel or sheet |

### Menu bar

| Menu | Items |
|---|---|
| **rainshadow** (macOS only) | About, **Check for Updates…**, Settings (<kbd>Command</kbd>+<kbd>,</kbd>). On Windows, Settings and **Exit** are in **File**, and About and **Check for Updates…** in **Help**. |
| **File** | **New Network** (<kbd>Command</kbd>+<kbd>N</kbd>), **Join** (<kbd>Command</kbd>+<kbd>J</kbd>), **Invite** (<kbd>Command</kbd>+<kbd>I</kbd>), **New Channel** (<kbd>Command</kbd>+<kbd>T</kbd>) |
| **Edit** | Standard editing, Find (<kbd>Command</kbd>+<kbd>F</kbd>) |
| **View** | Nicklist (<kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd>), Msgids (<kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>), Theme |
| **Window** | Quick Switcher (<kbd>Command</kbd>+<kbd>K</kbd>), Catch-up (<kbd>Command</kbd>+<kbd>0</kbd>), back and forward, unread navigation |

## Layouts

The app has two message layouts. To switch, press <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>.

- **Letter** groups consecutive messages from the same person under one name, in a
  centered column.
- **Log** shows one line per message, like an IRC client. To change the width of the nick
  column, drag the line between the nicks and the messages. Double-click it to go back to
  the default width.

## Settings

To open Settings, choose **rainshadow** > **Settings** or press
<kbd>Command</kbd>+<kbd>,</kbd>.

| Section | Settings |
|---|---|
| **appearance** | Theme (**System**, **Light**, **Dark**), message font and size, **Always show message ids**, **Also show thread replies in the channel** |
| **messages** | Message layout; **When rainshadow opens**: Catch-up when something is for you, always Catch-up, or the conversation you left open |
| **notifications** | Turn notifications on or off and choose **What notifications show**. See [Notifications](Notifications). |
| **highlight words** | Words that count as mentions of you, per network |
| **network** | **Poll interval (ms)**: how often the app checks for messages, 2000 by default, at least 250. **Data directory**, with **Copy** and **Show in Finder** (**Show in Explorer** on Windows). |
| **Encryption on this Mac** (**on this computer** on Windows) | Encrypt, change the passcode, Touch ID (macOS only), decrypt. See [Protect your data](Protect-your-data). |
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
`~/Library/Application Support/rainshadow` on macOS and in `%APPDATA%\rainshadow` on
Windows (usually `C:\Users\<you>\AppData\Roaming\rainshadow`). The terminal client uses
the same directory by default, so the two share one identity and one passcode.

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

App settings such as the theme and window position are kept separately, in
`~/Library/Application Support/com.eff3.rainshadow/` on macOS and
`%APPDATA%\com.eff3.rainshadow\` on Windows. They contain nothing private.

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

## Related pages

- [Terminal client](Terminal-client)
- [Command reference](Command-reference)
- [Protect your data](Protect-your-data)
