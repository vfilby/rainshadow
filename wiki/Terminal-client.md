# Terminal client

This page describes `rainshadow`, the terminal client: how to start it, its layout, key
bindings, and settings. It's for people who prefer a terminal chat client in the style of
WeeChat or irssi. To install it, see [Getting started](Getting-started#terminal-client).

The terminal client and the [desktop app](Desktop-app) have the same features and take the
same slash commands. See the [Command reference](Command-reference).

## Start the client

```sh
rainshadow
```

On first run, the client asks for a new passcode to encrypt your data. After that, it asks
for the passcode at every start. To get started from inside the client, enter
`/help start`.

### Command-line options

| Option | Description |
|---|---|
| `--data-dir <path>` | Where to keep your keys, networks, and history. See [Where your data lives](#where-your-data-lives). |
| `--poll-ms <n>` | How often to check for messages, in milliseconds. The default is `2000`. |
| `--passcode-cmd <command>` | Run a command to get the passcode instead of asking. |
| `--new-passcode-cmd <command>` | Run a command to get a new passcode, on first run or with `--encrypt` or `--change-passcode`. |
| `--no-encrypt` | On first run, keep the data directory unencrypted. |
| `--encrypt` | Encrypt an unencrypted data directory, then exit. |
| `--change-passcode` | Change the passcode, then exit. |
| `--decrypt` | Decrypt the data directory, then exit. |
| `--fake` | Run with sample data and no server or encryption, to try the interface. |
| `--fake-empty` | Like `--fake`, but starting from the first-run view. |
| `--version` | Print the version and the commit it was built from. |

For details on the passcode options, see [Protect your data](Protect-your-data#terminal-client).

### Where your data lives

The data directory holds your keys, networks, history, and the client's settings. By default
it's in the following place:

| Platform | Default data directory |
|---|---|
| macOS | `~/Library/Application Support/rainshadow` |
| Linux | `$XDG_DATA_HOME/rainshadow` if `XDG_DATA_HOME` is set to an absolute path, else `~/.local/share/rainshadow` |

To use another directory, start the client with `--data-dir <path>`.

### Run two identities on one machine

Each data directory is one identity. The terminal client and the desktop app share the
default data directory, and only one client can open it at a time. To run a second
identity, for example to test, give it its own data directory:

```sh
rainshadow --data-dir ~/rainshadow-lpod
```

## Layout

- **Left:** the buffer list. Buffer 0 is the status buffer; then each network with its
  channels and direct messages, numbered.
- **Center:** the conversation. Each line shows the time, the nick, and the text. When
  message IDs are on, they show dimmed on the right.
- **Right:** the member list, with `@` before ops. Press <kbd>F3</kbd> to show or hide it.
- **Top:** the title bar, with the conversation name and topic.
- **Bottom:** the status bar, the hotlist of what needs you, and the input line with a
  prompt such as `[tahlequah@jpod]`.

When a server is offline, the status bar says so and shows how many messages are waiting.

## Key bindings

| Keys | Action |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>K</kbd> (with the cursor at the end of the line) or <kbd>Ctrl</kbd>+<kbd>G</kbd> | Palette: jump to a channel, direct message, or person, or run a command. Type `/`, `#`, or `@` to narrow it. |
| <kbd>Alt</kbd>+<kbd>0</kbd> | Catch-up: everything new, and what's for you |
| <kbd>Alt</kbd>+<kbd>1</kbd> to <kbd>Alt</kbd>+<kbd>9</kbd>, <kbd>Ctrl</kbd>+<kbd>N</kbd>, <kbd>Ctrl</kbd>+<kbd>P</kbd>, <kbd>Alt</kbd>+<kbd>Left arrow</kbd>, <kbd>Alt</kbd>+<kbd>Right arrow</kbd> | Switch buffers |
| <kbd>Alt</kbd>+<kbd>A</kbd> | Go to the next thing that needs you |
| <kbd>Alt</kbd>+<kbd><</kbd> | Go back to the buffer you came from |
| <kbd>Page Up</kbd>, <kbd>Page Down</kbd>, mouse wheel | Scroll. <kbd>Page Up</kbd> at the top loads older history. |
| <kbd>Tab</kbd> | Complete a nick or command. With nothing to complete, switch the input between the channel and the thread panel. |
| <kbd>Up arrow</kbd>, <kbd>Down arrow</kbd> | Step through input history |
| <kbd>Ctrl</kbd>+<kbd>A</kbd>, <kbd>Ctrl</kbd>+<kbd>E</kbd>, <kbd>Ctrl</kbd>+<kbd>U</kbd>, <kbd>Ctrl</kbd>+<kbd>K</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> | Edit the input line: go to the start or end, delete to the start or end, delete the previous word |
| <kbd>Alt</kbd>+<kbd>Up arrow</kbd>, <kbd>Alt</kbd>+<kbd>Down arrow</kbd> | Select a message. See [Act on a selected message](Messages-threads-and-files#act-on-a-selected-message). |
| <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>Up arrow</kbd>, <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>Down arrow</kbd> | Move the current channel, or network, up or down in your sidebar. See [Arrange your sidebar](Channels-and-direct-messages#arrange-your-sidebar). |
| <kbd>Alt</kbd>+<kbd>W</kbd> | Expand folded joins and topic changes; press again to fold them |
| <kbd>F2</kbd> | Show or hide message IDs |
| <kbd>F3</kbd> | Show or hide the member panel |
| <kbd>F4</kbd> | Switch the input between the channel and the thread panel |
| <kbd>Esc</kbd> | Close the member panel, then the thread, search, or catch-up, then the selection |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Quit |

### Mouse

With the mouse on, you can click to do the following:

| Click | Action |
|---|---|
| A buffer | Switch to it |
| A message ID | Start a reply |
| A nick | Insert it in the input line |
| A file name | Save the file |
| `[N replies ▸]` | Open the thread |
| `[N users ▸]` | Open the member panel |

To select text with the mouse on, hold <kbd>Shift</kbd> while you drag. In iTerm2, hold
<kbd>Option</kbd>. To turn the mouse off, enter `/set mouse off`.

## Settings

Settings are kept in `tui.conf` in your data directory. They contain nothing private and
aren't encrypted. To show all settings, enter `/set`. To change one, enter
`/set <key> <value>`, for example `/set runs on`.

| Key | Values | Description |
|---|---|---|
| `timestamp` | strftime format, for example `%H:%M:%S` | Format of the time column |
| `timestamp_old` | strftime format, for example `%d/%m %H:%M` | Format of the time column for messages from before today. The default, `%b %d %H:%M`, shows `Dec 26 14:02`. The column widens only when the buffer shows such a message. |
| `nick_width` | 6 to 32 | Width of the nick column |
| `mouse` | `on`, `off` | Mouse support. `off` restores normal terminal text selection. |
| `bell` | `both`, `audible`, `visual`, `off` | What happens on mentions |
| `ids` | `on`, `off` | The message ID column |
| `history` | 50 to 5000 | Lines loaded per buffer at startup |
| `threads` | `panel`, `inline` | Show replies only in the thread panel, or also in the channel |
| `dev` | `on`, `off` | Developer mode: group IDs and epochs in the title bar |
| `runs` | `on`, `off` | Leave the nick column blank when the same person keeps talking |
| `theme` | `dark`, `light` | Colors for your terminal's background |
| `catchup` | `on`, `off` | Open Catch-up at start when something is for you |
| `links` | `on`, `off` | Show saved files' paths as terminal links. Turn off if your terminal prints stray characters. |

## Get help in the client

- `/help` lists all commands and keys.
- `/help <command>` shows usage, an example, and what the command does, who sees it, and
  what the server sees. For example, `/help kick`.
- `/help start` walks you through the first steps.

## Related pages

- [Command reference](Command-reference)
- [Desktop app](Desktop-app)
- [Protect your data](Protect-your-data)
