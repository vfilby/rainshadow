# Messages, threads, and files

This page explains how to send and format messages, reply in threads, edit and react,
share files, search, and keep up with what's new. It's for everyone using rainshadow.

## Send a message

Type in the composer at the bottom of a channel or direct message, then press
<kbd>Return</kbd>. On the desktop, press <kbd>Shift</kbd>+<kbd>Return</kbd> for a new line.
Line breaks are kept.

Text that starts with `/` is a command. To send an action line, like IRC's `/me`, enter
`/me <text>`, for example `/me breaches`.

Messages can be up to 4096 bytes long.

Each message shows when it was sent: the time for today's messages, and the date and time
for older ones. The time is the sender's clock, so a sender with a wrong clock shows a wrong
time.

## Format messages

Messages use Markdown in every client:

| To get | Type |
|---|---|
| Bold | `**bold**` |
| Italic | `*italic*` |
| Strikethrough | `~~strike~~` |
| Inline code | `` `code` `` |
| Code block | A fenced block between lines of three backticks |
| Quote | `> ` at the start of a line |
| List | `- ` or `1. ` at the start of a line |
| Heading | `# ` at the start of a line |
| Link | `[text](https://…)` |

rainshadow never fetches a link (no previews), and the full URL is always visible, so a
label can't hide where it points. On the desktop, click a link to open it in your browser,
or select the line (⌥↑) and press `o`. Only `http` and `https` links open. The phone apps
show links but don't open them yet.

## Message IDs

Each message has a short ID, a few hexadecimal characters such as `3fa9`. Commands that act
on a message take this ID. Any 4 or more characters that match one message are enough.

- In the terminal client, IDs show dimmed on the right. To show or hide them, press
  <kbd>F2</kbd> or enter `/ids`.
- On the desktop, select a line and press <kbd>y</kbd> to copy its ID, or turn on
  **Always show message ids** in Settings.

Most of the time you don't need IDs: select a message and use a single key instead. See
[Act on a selected message](#act-on-a-selected-message).

## Reply in a thread

A reply starts or continues a thread under the original message. The channel shows how many
replies a thread has.

- To reply, enter `/reply <msgid> <text>`, or select a message and press <kbd>r</kbd>.
- To open a thread, enter `/thread <msgid>`, or select a message and press <kbd>t</kbd>.
  On the desktop, you can also click the reply count under a message.

Replies show in the thread panel. In the terminal, enter `/set threads inline` to also show
replies in the channel. On the desktop, turn on **Also show thread replies in the channel**
in Settings.

## Edit a message

To edit one of your own messages, enter `/edit <msgid> <text>`, or select it and press
<kbd>e</kbd>. Edited messages are marked `(edited)`.

**Note:** Everyone who received the original message still has it. Editing changes what
people see, not what their devices received.

## React to a message

To add or remove a reaction, enter `/react <msgid> <emoji>`, or select the message and
press <kbd>+</kbd>. Sending the same reaction again removes it.

In the desktop app, the reaction picker offers five common reactions and a field for any
other. Type the start of an emoji's name in the field, such as `sha` for 🦈, and click one
of the suggestions or press <kbd>Return</kbd> for the first. An emoji typed or pasted into
the field is used as it is.

## Act on a selected message

In the terminal client and the desktop app, you can select a message with the keyboard and
act on it with single keys.

1. Press <kbd>Option</kbd>+<kbd>Up arrow</kbd> (desktop) or <kbd>Alt</kbd>+<kbd>Up arrow</kbd>
   (terminal) to select the newest message.
2. Press <kbd>Up arrow</kbd> or <kbd>Down arrow</kbd> to move to the message you want.
3. Press one of these keys:

| Key | Action |
|---|---|
| <kbd>r</kbd> | Reply in the thread |
| <kbd>t</kbd> | Open the thread (in the terminal, <kbd>Return</kbd> works too) |
| <kbd>+</kbd> | React |
| <kbd>e</kbd> | Edit (your own messages) |
| <kbd>y</kbd> | Copy the message ID |
| <kbd>u</kbd> | Mark unread from this message |
| <kbd>i</kbd> | Show where the message went |
| <kbd>s</kbd> | Save a shared file |
| <kbd>o</kbd> | Save a shared file and open it with your default app |
| <kbd>Esc</kbd> | Stop selecting |

On iOS and Android, touch and hold a message to see the same actions.

## Share files

You can share pictures, documents, or any other file up to 64 MB in channels and direct
messages. Files are end-to-end encrypted like messages. Only members of the channel or
direct message can find or open them.

To share a file, do one of the following:

- Desktop: click the attach button, drop a file on the conversation, or paste it.
- iOS and Android: tap **Attach**, then choose **Photo** or **File**.
- Terminal: enter `/attach <path> [caption]`. You can drag a file into the terminal to
  type its path. For example, `/attach ~/Desktop/map.png the route`.

The caption is the message's text, so you can edit it and search for it. On iOS and
Android, photos are re-encoded before sending, which removes location and camera data.

### How long files stay available

The server keeps a file for its retention period, 14 days by default. After that, people
who never opened the file can't get it. Files you send or open are kept on your device, in
your data directory, so they stay available to you.

### Save or open a file

- Desktop: on the file card, click **Save** to save it to your Downloads folder, or
  **Open** to save it and open it with your default app.
- iOS and Android: tap the file, then save or share it.
- Terminal: enter `/save [msgid] [path]`, or select the file's line and press <kbd>s</kbd>.
  To save the file and open it with your default app, enter `/open [msgid]` or press
  <kbd>o</kbd>. You can also click the file name.

Files are saved to `~/Downloads` by default and never overwrite an existing file: a number
is added to the name instead. On macOS, saved files are marked as downloaded, so Gatekeeper
checks them like browser downloads. rainshadow never runs a received file.

The desktop app shows an image inline only if its content is a PNG, JPEG, GIF, or WebP
image of 16 MB or less. It never renders SVG. Inline images download when you scroll to
them.

## Search your history

Search runs on your device, over the history it has.

- To search all conversations, enter `/search <text>`. On the desktop, press
  <kbd>Command</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd>.
- To search only the current conversation, enter `/search -here <text>`. On the desktop,
  press <kbd>Command</kbd>+<kbd>F</kbd>.

## Keep up with what's new

### Catch-up and For you

**For you** lists what needs your attention: direct messages, mentions of your nick,
replies to you, and new replies in threads you follow. **Catch-up** shows everything new,
grouped by network.

| To | Desktop | Terminal |
|---|---|---|
| Open Catch-up | <kbd>Command</kbd>+<kbd>0</kbd> | `/catchup` or <kbd>Alt</kbd>+<kbd>0</kbd> |
| Go to the next thing for you | <kbd>Option</kbd>+<kbd>A</kbd> | `/next` or <kbd>Alt</kbd>+<kbd>A</kbd> |
| Go back to where you were | <kbd>Command</kbd>+<kbd>[</kbd> | `/back` or <kbd>Alt</kbd>+<kbd><</kbd> |
| Mark everything read | **Mark all read** | `/done [network]` |

Reading on one of your devices marks messages read on your other devices too. Nobody else
is told what you read.

### Follow threads

You automatically follow threads you start or reply in. New replies in followed threads
show in For you.

- To follow a thread, enter `/follow [msgid]`.
- To stop following, enter `/unfollow [msgid]`.

### Set how loud a conversation is

Each channel and direct message has a notify level:

| Level | Enter | What counts |
|---|---|---|
| All | `/notify all` | Every message |
| For you | `/notify you` | Only what's for you |
| Quiet | `/notify quiet` | Nothing |

On the desktop, set the level from the conversation's **⋯** menu. On iOS, set it in the
conversation's details. A quiet conversation also sends no push notifications to that
device: the other members' apps can't wake it for that conversation (see
[Notifications](Notifications#ios-app)).

### Add highlight words

Highlight words count as mentions of you, in addition to your nick. They're kept on your
device, per network.

- To add one, enter `/highlight add <word>`, for example `/highlight add orca`.
- To remove one, enter `/highlight del <word>`.
- To list them, enter `/highlight`.

On the desktop, you can also manage them under **highlight words** in Settings.

### Mark messages unread

To mark a conversation unread from a message onward, enter `/unread <msgid>`, or select the
message and press <kbd>u</kbd>.

## Related pages

- [Offline and message delivery](Offline-and-message-delivery)
- [Notifications](Notifications)
- [Command reference](Command-reference)
