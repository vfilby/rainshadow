# Bots

A bot is a member that a program runs instead of a person. It joins a network on an invite
link, you add it to channels, and it reads and answers like anyone else: a `!deploy`
command, a stand-up reminder, a bridge to another chat.

The bot's identity and keys live in the **bot gateway**, `rainshadow-bot`. It stays online,
decrypts what the bot's channels say, and serves a small HTTP API. Your **bot program**,
written in any language, uses that API to read events and post messages. It never deals with
keys or encryption.

If you only need to post into a channel, use a [webhook](Webhooks) instead. A webhook can't
read the channel, and the server never sees what it posts.

**Important:** The gateway can read every message in every channel the bot is in, and keeps
their history on disk. Whoever controls the machine it runs on can read them too. Don't run
it on the same machine as your rainshadow server unless you accept that risk; see
[Choose where to run the gateway](#choose-where-to-run-the-gateway).

## Choose where to run the gateway

A rainshadow server is built so that it never sees messages: it stores sealed blobs it can't
open. The bot gateway is the opposite. It is a member, so it holds the keys to its channels,
and it stores their decrypted history in its data dir.

If both run on one machine, someone who breaks into that machine, or anyone who runs it, gets
more than the metadata the server keeps: they get the content of every channel the bot is
in. The other members of those channels joined trusting that the server can't read them.

Running both on one machine can still be reasonable, for example on a home server where you
run everything and are in all of the bot's channels anyway. If you do:

- Tell the channel's members that the bot's gateway runs on the server's host.
- Add the bot only to the channels that need it.
- Encrypt the gateway's data dir with a passcode (the default), and keep the passcode file
  readable only by the gateway's user.
- Keep the API on loopback (the default, `127.0.0.1:7880`) or a private container network.

Otherwise, run the gateway somewhere you'd be comfortable keeping the messages themselves:
your own machine, or a small VM that only you control.

## Set up a bot

### Before you begin

- A network op must make an invite link for the bot and be online when it joins, the same
  as for a person (see [Networks](Networks)).
- Install `rainshadow-bot`. Linux release tarballs carry it next to `rainshadow`; elsewhere,
  build it with `cargo build --release -p rainshadow-bot` (see
  [Build from source](Build-from-source)), or use the Docker image
  `ghcr.io/vfilby/rainshadow-bot` (see [Run the gateway with Docker](#run-the-gateway-with-docker)).

### Join the network

1. In the network buffer, an op runs:

   ```
   /network invite orcabot
   ```

2. Make a token for the bot API and a passcode for the gateway's data dir:

   ```sh
   openssl rand -hex 32 > bot-token
   openssl rand -base64 24 > bot-passcode
   chmod 600 bot-token bot-passcode
   ```

3. Join with the invite link:

   ```sh
   rainshadow-bot --data-dir ~/orcabot --passcode-file bot-passcode \
     --about "Answers !ping. Run by alice." \
     join 'rainshadow://…' --nick orcabot
   ```

   The command waits until the op's client lets the bot in, then prints `joined <network>
   as orcabot`.

4. Start the gateway:

   ```sh
   rainshadow-bot --data-dir ~/orcabot --passcode-file bot-passcode \
     --about "Answers !ping. Run by alice." \
     run --token-file bot-token
   ```

   It logs `bot API on http://127.0.0.1:7880`. Keep it running (a systemd unit, launchd, or
   Docker).

`--about` is what members see next to the bot's mark. Say what it does and who runs it.

### Add the bot to channels

- **Secret channels:** in the channel, run `/invite orcabot`.
- **Listed channels:** start the gateway with `--join '#ci'` (repeatable), or have your bot
  program call `POST /v1/join`.

Members see the bot marked as one: `/whois orcabot` says `(bot)` with its description, the
nick list in the terminal client and the member list in the desktop app show **bot**, and
channels say `orcabot (bot) has joined`. The first time a member's client learns about the
bot, the network buffer says that whoever runs it can read every channel it is in.

The mark is the bot's own claim. A bot that someone set up to hide what it is looks like a
person.

### Give the bot a picture

Members' apps show a picture beside each nick, and an orca for members without one. To give
the bot its own, pass a PNG, JPEG, GIF, or WebP file to `run`:

```sh
rainshadow-bot --data-dir ~/orcabot --passcode-file bot-passcode \
  run --token-file bot-token --avatar orcabot.png
```

The gateway shrinks it to a 256 × 256 square and sends it to every network the bot is on.
It sends it again only when the file changes, not every time the gateway starts. In Docker,
set `RAINSHADOW_BOT_AVATAR` to the file's path inside the container.

A bot program can also change the picture through the API: `PUT /v1/avatar` with the
picture as the request body sets it, and `DELETE /v1/avatar` goes back to the orca.

```sh
curl -X PUT -H "Authorization: Bearer $(cat bot-token)" \
  --data-binary @orcabot.png http://127.0.0.1:7880/v1/avatar
```

The answer is `{"avatar": "<id>"}`. With `--read-only`, both routes answer `403`.

## Write a bot program

The API listens on `127.0.0.1:7880` by default. Every request except `GET /healthz` needs the
token:

```
Authorization: Bearer <token>
```

Buffers, messages, and members are JSON objects; a message's `buffer` is what you send back
to post in the same place. The full list of routes and fields is in
[SPEC §8.13](https://github.com/vfilby/rainshadow/blob/main/SPEC.md#813-bots-rainshadow-bot-appbodybot).

| Route | What it does |
|---|---|
| `GET /v1/events` | A stream of events (server-sent events). Add `?since=<id>` to replay what you missed. |
| `GET /v1/buffers` | The channels and direct messages the bot is in. |
| `POST /v1/send` | Post a message: `{"buffer": …, "text": "…", "reply_to": "<message id>"}`. |
| `POST /v1/file` | Share a file: `{"buffer": …, "name": "label.png", "data": "<base64>", "caption": "…"}`. See [Share and fetch files](#share-and-fetch-files). |
| `POST /v1/file/get` | The bytes of a file someone shared: `{"buffer": …, "id": "<message id>"}`. |
| `POST /v1/status` | Show what the bot is doing: `{"buffer": …, "text": "searching email"}`. See [Show that the bot is working](#show-that-the-bot-is-working). |
| `POST /v1/history` | Earlier messages in a buffer. |
| `POST /v1/members` | Who is in a buffer. |
| `POST /v1/join`, `POST /v1/part` | Join a listed channel, leave one. |
| `POST /v1/edit`, `POST /v1/react`, `POST /v1/topic` | Edit the bot's message, react, set the topic. |
| `POST /v1/query` | Open a direct message with a member. |

### Read the event stream

Watch it with `curl`:

```sh
curl -N -H "Authorization: Bearer $(cat bot-token)" http://127.0.0.1:7880/v1/events
```

Each event is a `data:` line with a JSON object: an `id` that counts up, and the `event`.
A new message is `{"type": "line", "line": {…}}`. Skip lines where `mine` is `true`: those
are the bot's own.

This Python program answers `!ping` in the message's thread, using only the standard
library:

```python
import json, os, urllib.request

API = "http://127.0.0.1:7880"
TOKEN = os.environ["RAINSHADOW_BOT_TOKEN"]
AUTH = {"Authorization": f"Bearer {TOKEN}"}

def call(path, body):
    req = urllib.request.Request(API + path, data=json.dumps(body).encode(),
                                 headers={**AUTH, "Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(req))

with urllib.request.urlopen(urllib.request.Request(API + "/v1/events", headers=AUTH)) as stream:
    for raw in stream:
        line = raw.decode().strip()
        if not line.startswith("data:"):
            continue
        event = json.loads(line[5:]).get("event") or {}
        if event.get("type") != "line":
            continue
        msg = event["line"]
        if not msg["mine"] and msg["text"].strip() == "!ping":
            call("/v1/send", {"buffer": msg["buffer"], "text": "pong", "reply_to": msg["id"]})
```

If your program reconnects, pass the last `id` it handled as `?since=` (or the
`Last-Event-ID` header). The gateway keeps the last 1024 events. If you were away longer, the
stream starts with `{"lagged": true}`: read `POST /v1/history` to catch up.

### Receive events as webhooks

If your bot program is a web handler (a serverless function, a small Flask app), have the
gateway POST each event to it instead:

```sh
rainshadow-bot --data-dir ~/orcabot --passcode-file bot-passcode run --token-file bot-token \
  --forward http://127.0.0.1:8090/ --forward-secret "$FORWARD_SECRET"
```

Each POST carries the same JSON as a stream event, and two headers:

- `X-Rainshadow-Timestamp`: Unix time in seconds.
- `X-Rainshadow-Signature`: `sha256=` and the hex HMAC-SHA256 of `<timestamp>.<body>` with
  the forward secret.

Check the signature, and refuse old timestamps so a captured request can't be replayed. To
answer a message, respond with `200` and `{"text": "…"}`; add `"thread": true` to reply in
the message's thread. To answer with files, add `"files": [{"name": "label.png", "data":
"<base64>"}]`; the text becomes the first file's caption. Any other `2xx` posts nothing. The
bot's own messages aren't forwarded.

```python
import hashlib, hmac, json, os, time
from http.server import BaseHTTPRequestHandler, HTTPServer

SECRET = os.environ["FORWARD_SECRET"].encode()

class Bot(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        ts = self.headers.get("X-Rainshadow-Timestamp", "0")
        want = "sha256=" + hmac.new(SECRET, ts.encode() + b"." + body, hashlib.sha256).hexdigest()
        if not hmac.compare_digest(want, self.headers.get("X-Rainshadow-Signature", "")) \
                or abs(time.time() - int(ts)) > 300:
            self.send_response(401)
            self.end_headers()
            return
        event = json.loads(body).get("event") or {}
        if event.get("type") == "line" and event["line"]["text"].strip() == "!ping":
            reply = json.dumps({"text": "pong", "thread": True}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(reply)
        else:
            self.send_response(204)
            self.end_headers()

HTTPServer(("127.0.0.1", 8090), Bot).serve_forever()
```

The gateway sends events one at a time, in order, and retries a failed POST three times. A
`4xx` answer isn't retried.

### Share and fetch files

A bot can share files the same way people do with `/attach`: images show inline in the apps,
other files can be saved. Send the file base64-encoded:

```sh
curl -H "Authorization: Bearer $(cat bot-token)" -H "Content-Type: application/json" \
  -d "{\"buffer\": {\"kind\": \"channel\", \"network\": \"…\", \"id\": \"…\"},
       \"name\": \"label.png\", \"data\": \"$(base64 < label.png)\", \"caption\": \"Good to print?\"}" \
  http://127.0.0.1:7880/v1/file
```

- `buffer`: the same object `/v1/send` takes.
- `name`: the file's name. Its extension sets the type the apps show it as.
- `data`: the file's bytes, base64 (standard alphabet). At most 64 MB before encoding.
- `caption` (optional): text shown with the file.
- `reply_to` (optional): a message ID. The file goes in that message's thread.

The answer is `{"id": "<message id>"}`. The gateway encrypts and uploads the file before the
message goes out, so a large file takes a moment.

A message someone shares a file on has a `file` object (`name`, `mime`, `size`) in the event.
To get its bytes, `POST /v1/file/get` with `{"buffer": …, "id": "<message id>"}`; the answer
is the file itself, with its type as `Content-Type`. Servers keep files 14 days by default,
so fetch them while they're there.

To keep a bot from sharing or fetching files, run it with `--no-files`.

### Show that the bot is working

An answer that takes a while (a language model, a search) looks like silence. Tell the
people waiting what the bot is doing, and their apps show it dimmed above the message box:
"orcabot is thinking…", or "orcabot: searching email…".

```sh
curl -H "Authorization: Bearer $(cat bot-token)" -H "Content-Type: application/json" \
  -d '{"buffer": {"kind": "channel", "network": "…", "id": "…"}, "text": "searching email"}' \
  http://127.0.0.1:7880/v1/status
```

- `buffer`: the same object `/v1/send` takes (a message's `buffer`). Channels and direct
  messages only.
- `text`: what to show, at most 64 bytes. `""` shows "thinking…"; `null` clears it.
- `thread` (optional): a message ID. The line shows in that thread.

The answer is `{}`. Errors are the usual `{"kind": …, "message": …}`.

The line lapses 2 minutes after the last update; each refresh or new text keeps it up another
2 minutes, however long the bot works. Apps before 0.2.166 let it lapse after 30 seconds, so
repeat it at least every 20 seconds while the bot works. It clears itself when the bot posts
in that buffer. Updates are limited per buffer: one
goes out every 3 seconds at most (if you send faster, the latest one wins and goes out a
moment later) and ten a minute; past that the gateway answers `429` with kind
`rate_limited`. A clear (`"text": null`) is always accepted.

Nothing about it is stored, and it never notifies anyone. Members' apps take it only from a
member marked as a bot. Members who don't want to see it can turn it off (desktop: Settings,
"Show bot activity").

In forward mode, `--forward-status` (or `RAINSHADOW_BOT_FORWARD_STATUS=true`) does this for
you: the bot shows "thinking…" while your handler works on a message, and the line clears
when the answer is posted, or when your handler answers without one.

Other bots' activity lines don't reach `/v1/events`.

## Limit what your bot program sees

By default the API covers everything the bot is in. To narrow it, pass these to `run`:

| Flag | Effect |
|---|---|
| `--channel '#ci'` | Only these channels (repeatable). `#name` covers the listed channel and any secret channel of that name; `#name~tag` covers one secret channel. Network and status buffers are left out. |
| `--no-queries` | Leave direct messages out. |
| `--read-only` | Refuse every route that posts or changes anything. |
| `--no-files` | Refuse the file routes (`403 no_files`), and drop files from forward-mode answers. |

These limit the API, not the gateway. The gateway still decrypts and stores everything in
every channel the bot was added to, so add the bot only where it's needed.

## Run the gateway with Docker

`docker/bot.compose.yaml` runs the image with an encrypted data dir, the token and passcode
as Docker secrets, and the API on `127.0.0.1:7880`:

```sh
openssl rand -hex 32 > docker/bot-token
openssl rand -base64 24 > docker/bot-passcode
export RAINSHADOW_BOT_ABOUT="Answers !ping. Run by alice."
docker compose -f docker/bot.compose.yaml run --rm bot join 'rainshadow://…' --nick orcabot
docker compose -f docker/bot.compose.yaml up -d
```

The container runs as UID 65532, so it must be able to read both files (`chmod 0644`, or
`chown 65532`). To use forward mode, set `RAINSHADOW_BOT_FORWARD_URL` and
`RAINSHADOW_BOT_FORWARD_SECRET`. A bot program in another service of the same compose
project reaches the API at `http://bot:7880`.

### Let the bot's messages notify people

Members' phones get a notification only when the sender's client posts a wake-up to their
push relay. A client sends those only to relays on its allowlist, and the gateway has no
relay of its own, so set the allowlist or the bot's messages notify nobody:

```sh
export RAINSHADOW_PUSH_RELAYS=https://push.example.org
```

Use the relay the network's members use (ask whoever runs it), as `https://host[:port]`
with no path; separate several with commas. In `docker/bot.compose.yaml` the variable is
passed through to the container. See [Run a push relay](Run-a-push-relay).

## Remove a bot

1. Remove it from channels with `/kick orcabot`, or from the whole network with
   `/network kick orcabot` (ops only).
2. Stop the gateway.
3. Delete its data dir. It holds the history of every channel the bot was in.
