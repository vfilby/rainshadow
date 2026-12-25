# Webhooks

A webhook lets something that isn't a member post into a channel: your CI, an alert
manager, a cron job. The server never reads what it posts. The thing that has the payload
encrypts it to the channel before the server sees it, and the members decrypt it like any
message.

Webhook entries show in the channel as lines from `~name`, where `name` is what you called
the hook. GitHub events, Grafana and Alertmanager alerts, Slack-style `{"text": …}` bodies
and plain text are formatted; anything else shows its size and type.

A webhook only posts. To read the channel and answer, run a [bot](Bots).

## Make a webhook

In the channel, in the desktop app or the terminal client:

```
/hook add ci
```

You get a **hook link** that starts with `rainshadow://` and ends in `/hook?…`. The
terminal client prints it and puts it on your clipboard where that works; the desktop app
opens a sheet with the link and a Copy button, and the copy is hidden from clipboard
history and cleared after two minutes. Whoever holds the link can post into the channel,
so treat it like a password. Only the device that ran `/hook add` can show the link again
(`/hook link ci`). If the link is lost, `/hook remove ci` and make a new one.

In a listed channel, its creator or a network op can add webhooks. In a secret channel, any
member can. A channel has at most 16, and a hook can't be named like a member.

The phone apps show webhook entries but don't manage webhooks yet; use the desktop app or
the terminal client for `/hook` commands.

## Post to it

Install `rainshadow-hook`. Linux release tarballs carry it next to `rainshadow` and
`rainshadow-server`; elsewhere build it with `cargo build --release -p rainshadow-hook`
(see [Build from source](Build-from-source)). It needs the link, as `--link` or in
`RAINSHADOW_HOOK_LINK`.

**From a script, a cron job, or CI.** The payload is encrypted where it is made, so nothing
but your own machine ever holds it in the clear:

```sh
rainshadow-hook send --link "$LINK" --text "backup finished"
rainshadow-hook send --link "$LINK" --file report.json
some-command | rainshadow-hook send --link "$LINK" --stdin
```

Add `-H X-GitHub-Event=push` and a GitHub-shaped JSON body if you want it formatted as a
GitHub event. In a GitHub Actions workflow, put the link in a repository secret and run
`rainshadow-hook send` as a step; this is the way to connect GitHub without a service of
your own. This repository does that:
[`notify.yml`](https://github.com/vfilby/rainshadow/blob/main/.github/workflows/notify.yml)
posts its pull requests and builds to a channel, fetching `rainshadow-hook` from the latest
release.

**From a provider that can only POST to a URL** (Grafana, Alertmanager, GitHub webhooks
without Actions). Run a small endpoint somewhere the provider can reach and you control, and
point the provider's webhook URL at it:

```sh
rainshadow-hook serve --link "$LINK" --listen 0.0.0.0:8787 --secret "$GITHUB_WEBHOOK_SECRET"
```

`--secret` takes requests signed the GitHub way (`X-Hub-Signature-256`; Gitea and Forgejo
too). `--bearer <token>` takes requests carrying `Authorization: Bearer <token>`, for
providers that can't sign. Without either, anyone who can reach the address can post into
the channel, and the command says so when it starts. The endpoint sees the payloads in the
clear; the rainshadow server still doesn't.

Both commands refuse a link to a plain-HTTP server that isn't on this machine.

## Remove a webhook

```
/hook remove ci
```

The link stops working at once; the channel is told. `/hook list` shows the channel's
webhooks, who made each, and how often its key has been rotated.

## Notifications

A phone that asks to be woken for every line in the channel is woken for webhook entries
too, if the server's operator lists the push relay in `--push-relays`
([Run a server](Run-a-server)). Phones set to "only what's for you" aren't.

## What a webhook reveals

To the server, for a channel with a webhook: which mailbox the channel is using now, how
many times the channel's membership has changed since the hook was made, when entries
arrive and roughly how big they are, and how many devices want waking for them. Not the
payloads, not the channel's name, not who is in it. The full list is in SPEC §13.

To an ex-member of the channel: they keep the hook's token, so they can still post entries
(shown as "(unverified)") until the hook is removed and made again. They can't read entries
posted after they left.

To the thing that posts: whatever you give it. The link holds a signing key, so entries it
posts show without "(unverified)".

Technical detail, including how the channel's key rotates and how the maker takes a hook
back if someone moves it, is in SPEC §8.12 and `docs/design/proposals/hooks/FLOWS.md`.
