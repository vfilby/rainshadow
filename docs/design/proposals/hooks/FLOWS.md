# Webhooks: sequence flows

*Slug: `hooks`. Status: built, 2026-12-19 (normative text: SPEC §8.12, §6.2, §13). This file
shows the moving parts one message at a time; where the build departed from these diagrams,
the list below says so.*

**Changed while building** (SPEC is current):
1. **Rotation is derived, not messaged.** After a removal every member of the new epoch
   derives the next delegated key from the epoch secret and signs the same link (flow 5's
   `HookKey` message is no longer sent). Two members rotating at once agree; a device that
   missed nothing needs no announcement.
2. **A reclaim extends the chain.** The root signs a link of its own (at any seq) instead of
   replacing the chain, so a long-running sealer's continuity check holds, and the root's
   pointer overrides the counter and chain rules at the server.
3. **Pointers carry a signing time.** Sealers refuse one older than 7 days (or a day in the
   future); members refresh after a day. Counter jumps are bounded (1024 per re-point) and the
   maker's client reclaims a pointer that runs ahead of the channel.
4. **Hook entries have their own cap per mailbox** (512 live), apart from members' entries,
   and 60 per hook per minute.
5. **The attestation seed stays with the maker**; the channel gets the public key. Only the
   device that made the hook can show the link.
6. **Only channel managers re-announce** hooks to newcomers; a member that already has a hook
   takes a re-announced chain only if it extends its own.
7. **The hook ID travels in a header** (`X-Rainshadow-Hook`) on the token routes, so the token
   is checked before any body is read; delete is a `POST`.
8. **Wakes.** Members give each hook's wake key a cap slot and register caps at the server,
   which posts wakes to allowlisted relays (`--push-relays`).
9. Hook lines are shown as `~name`; a hook can't be named like a current nick.

The design in one sentence: the server is a blind drop. Webhook payloads are sealed to a public key
that belongs to the channel's current MLS epoch, appended into that epoch's mailbox by the server,
and opened by members with the matching private key, which only group members can derive.

## Roles

| Role | What it is | Always on? | Holds plaintext? |
|---|---|---|---|
| **Provider** | GitHub, Grafana, a cron job: whatever fires the webhook | n/a | yes (it wrote it) |
| **Sealer** | Where the provider's HTTPS terminates and the payload is sealed. A `rainshadow-hook` CLI step in a script or GitHub Action, a small stateless service the members run, or (behind a flag, marked in the UI) the server itself | no, it pulls per event | yes, in transit |
| **Server** | `rainshadow-server`. Stores the hook's current pointer, appends sealed blobs, sends wakes | yes | never |
| **Push relay** | `rainshadow-push`, unchanged from SPEC §8.9 | yes | never |
| **Members** | Clients of the channel's members. Any of them can re-point; the one who commits does | only when they are | yes (they decrypt) |
| **Creator** | The member who made the hook. Holds the root key. Needed only at creation and to delete the hook | no | yes, as a member |

## Keys

Names used in every diagram below. Subscript *e* is the MLS epoch.

| Name | What | Derived from | Who holds the private half |
|---|---|---|---|
| `E_e` | Epoch root, SPEC §4 | MLS exporter at epoch *e* | every member of epoch *e* |
| `mk_e` | Epoch member signing key, SPEC §4 | `E_e` | every member of epoch *e* (server knows the public half, it is in the mailbox ID) |
| `M_e` | Epoch mailbox, SPEC §4 | hash of the epoch's public keys | n/a |
| `HK_e` / `hk_e` | **Hook KEM key** (X-Wing), new | `E_e`, label `rainshadow/v1/hook-kem` | every member of epoch *e*; the server sees only `HK_e` |
| `root` | **Hook root key** (Ed25519), new | random, at creation | the creator; its public half is in the hook URL |
| `d1`, `d2`, … | **Delegated re-point key** (Ed25519), new | random, certified by `root` (then by its predecessor) | every current member, via the `Hook` / `HookKey` app message |
| `wk` | **Hook wake key** (X25519), new | random, by the server at creation | the server; members see the public half and give it a sender slot in their wake caps |
| `sealer` | **Sealer attestation key** (Ed25519), new | random, by the sealer | the sealer; its public half is announced in the channel |
| `secret` | Provider signing secret (e.g. GitHub's HMAC secret) | the human, at the provider | provider and sealer |

The **pointer** is the record the server keeps per hook:

```
Pointer {
  hook_id,             // = SHA-256(root public key)[..16]; also in the URL
  mailbox:  M_e,       // where payloads go now
  member_pk, join_pk,  // M_e's public keys, so the server can derive its ID and check mk_e
  hook_pk:  HK_e,      // what the sealer seals to
  counter:  e - e0,    // epochs since the hook was created; must strictly increase
  wake:     [ (sealed cap, slot index) ],   // for devices with notifications on
  chain:    [ cert(root -> d1), cert(d1 -> d2), ... ],
  sig_member:    Sign(mk_e, ...)   // for the server: a member of this epoch set this
  sig_delegated: Sign(d_n, ...)    // for the sealer: the channel's hook key chain set this
}
```

Two signatures for two audiences. The server checks `sig_member` against `M_e`'s own key and the
counter against what it stored; it cannot judge the chain. The sealer checks the chain from the root
public key in its URL down to `sig_delegated`; it cannot judge `sig_member`, because a malicious
server could mint a mailbox of its own and sign for it.

## 1. Creating a hook

```mermaid
sequenceDiagram
    autonumber
    actor Human
    participant A as Creator's client
    participant S as Server
    participant Ch as Channel (MLS, epoch e)
    participant Mem as Other members

    Human->>A: /hook add github-ci
    A->>A: root = new Ed25519 keypair
    A->>A: d1 = new Ed25519 keypair, cert1 = Sign(root, d1.pk)
    A->>A: HK_e, hk_e from E_e
    A->>S: POST /n/{net}/hooks (network write key)<br/>Pointer{M_e, HK_e, counter 0, chain [cert1]}<br/>signed with mk_e and d1
    S->>S: verify mk_e against M_e's keys, store pointer
    S->>S: wk = new X25519 keypair for this hook
    S-->>A: hook_id, wk.pk
    A->>Ch: Hook{hook_id, name, root.pk, d1.sk, cert1, e0 = e, wk.pk}
    Note over Ch,Mem: Sealed inside MLS. Everyone in the channel now holds d1 and can re-point.
    A-->>Human: URL https://server/hook/{hook_id}#r={root.pk}
    Human->>Human: paste URL (and provider secret) into the provider or sealer config
    Mem->>Ch: WakeCap republished with a sender slot for wk.pk (devices with notifications on)
    Mem->>S: next re-point carries those caps and slot indexes
```

The root private key never leaves the creator's device. The URL carries the root public key, so a
sealer configured with the URL has its trust anchor without any further setup.

## 2. Delivering a webhook (steady state)

```mermaid
sequenceDiagram
    autonumber
    participant P as Provider
    participant X as Sealer
    participant S as Server
    participant R as Push relay
    participant Mem as Members (epoch e)

    P->>X: POST payload, X-Hub-Signature
    X->>X: verify provider HMAC with secret (drop if bad)
    X->>S: GET /hook/{hook_id}/pointer
    S-->>X: Pointer{M_e, HK_e, chain, sig_delegated}
    X->>X: verify chain: root.pk (from URL) -> d1 -> ... -> d_n
    X->>X: verify sig_delegated over the pointer
    X->>X: att = Sign(sealer, hash(payload) || HK_e || nonce || ts)
    X->>X: blob = HPKE-Seal(HK_e, aad hook_id || hash(HK_e), {payload, headers, att})
    X->>S: POST /hook/{hook_id} (hook token)<br/>clear header {kind Hook, hash(HK_e)}, blob
    alt hash(HK_e) matches the stored pointer
        S->>S: rate limit, append to M_e as a Hook envelope
        S->>S: unmask the hook's slot token in each registered cap with wk
        S->>R: wake(cap, slot token) for each registered device
        R-->>Mem: APNs push ("activity in a channel")
        S-->>X: 201
    else stale key (a commit happened since the sealer last looked)
        S-->>X: 409, refetch the pointer
        X->>S: GET pointer again, reseal, resubmit
    end
    Mem->>S: poll M_e (normal 2 s poll)
    S-->>Mem: entries including the Hook envelope
    Mem->>Mem: hk_e from E_e, HPKE-Open
    Mem->>Mem: verify att against the sealer.pk announced in the channel,<br/>check HK_e in att equals own HK_e
    Mem->>Mem: render as "github-ci" in the channel buffer, with a message ID
```

What each party saw: the provider and sealer saw plaintext. The server saw a hook ID, a sealed blob,
and the time. The relay saw the same wake it would see for any message. Members saw the payload and
proof of which sealer sent it and which key it was sealed to.

## 3. A commit moves the epoch (including a removal)

Any commit does this: a join, a leave, a device added, a heal. A removal is the interesting case
because the removed member still holds every key of epoch *e*.

```mermaid
sequenceDiagram
    autonumber
    participant B as Committer (member)
    participant S as Server
    participant Mem as Other members
    participant X as Sealer
    participant Rm as Removed member (has E_e, not E_e+1)

    B->>S: append commit to M_e (signed mk_e)
    S-->>B: seq (landed first)
    B->>B: merge: now epoch e+1, derive E_e+1, mk_e+1, M_e+1, HK_e+1
    B->>S: PUT /hook/{hook_id}/pointer<br/>Pointer{M_e+1, HK_e+1, counter e+1-e0, caps of current members}<br/>signed mk_e+1 and d_n
    S->>S: derive M_e+1 from member_pk/join_pk, verify sig_member
    S->>S: counter > stored counter, else reject
    S->>S: chain extends the stored chain, else reject
    S->>S: store the new pointer (overwrite, no history)
    B->>S: other commit follow-ups (join info, snapshot...)
    Mem->>S: poll M_e, see the commit, merge to e+1
    Mem->>S: keep polling M_e for 60 s (late entries), then M_e+1
    Note over X,S: next webhook
    X->>S: GET pointer
    S-->>X: Pointer{M_e+1, HK_e+1}
    X->>S: blob sealed to HK_e+1, appended to M_e+1
    Rm->>Rm: cannot derive hk_e+1 (no E_e+1): cannot read
    Rm->>S: PUT pointer back to M_e signed mk_e?
    S-->>Rm: rejected: counter would not increase,<br/>and no key for any epoch after e
```

Why the removed member is locked out, in order:

1. The payload is sealed to `HK_e+1`, derived from `E_e+1`, which MLS withholds from them.
2. They cannot move the pointer forward: that needs `mk_e+1`.
3. They cannot move it back to `M_e`: the counter must strictly increase.
4. They cannot point it at a mailbox of their own with a valid `sig_member` for a new epoch of this
   group, since they are in no new epoch of it.

### 3a. The race: a webhook lands between the commit and the re-point

```mermaid
sequenceDiagram
    autonumber
    participant B as Committer
    participant S as Server
    participant X as Sealer
    participant Mem as Other members
    participant Rm as Removed member

    B->>S: append commit to M_e
    X->>S: GET pointer (still M_e, HK_e)
    X->>S: blob sealed to HK_e, appended to M_e
    B->>S: PUT pointer to M_e+1 (a moment too late)
    Mem->>S: poll M_e for 60 s after the commit: see the Hook envelope
    Mem->>Mem: open with hk_e (kept for the last few epochs)
    Rm->>S: poll M_e
    Rm->>Rm: open with hk_e: reads this one payload
    Note over Rm: Same exposure MLS already accepts for a late app message to a past epoch.
```

The window is one HTTP request wide when the committer is healthy. If the committer crashes between
the two requests, see flow 4.

## 4. Stale pointer: the committer crashed before re-pointing

```mermaid
sequenceDiagram
    autonumber
    participant C as Any member (now at e+1)
    participant S as Server
    participant X as Sealer

    X->>S: webhook, sealed to HK_e, appended to M_e (pointer is stale)
    C->>S: poll pass
    C->>S: GET /hook/{hook_id}/pointer
    S-->>C: Pointer{M_e, counter e-e0}
    C->>C: my epoch is e+1 and my counter is higher: stale
    C->>S: PUT pointer to M_e+1 (signed mk_e+1 and d_n)
    C->>S: fetch M_e from my cursor
    S-->>C: the Hook envelopes that landed there
    C->>C: open with hk_e and render (nothing lost, only delayed)
```

Every member runs this check on each poll pass for each hook in the channel, so the first one online
fixes it. The pointer only goes stale when someone commits, and someone who commits is online, so a
quiet channel with nobody online keeps a valid pointer indefinitely.

## 5. Rotating the delegated key (after a removal)

`d1` is shared with everyone who was ever in the channel while it was current, including the member
just removed. So the committer that removed someone also rotates it.

```mermaid
sequenceDiagram
    autonumber
    participant B as Committer (holds d1)
    participant Ch as Channel (MLS, epoch e+1)
    participant S as Server
    participant X as Sealer
    participant Rm as Removed member (holds d1)

    B->>B: d2 = new keypair, cert2 = Sign(d1, d2.pk || seq 2)
    B->>Ch: HookKey{hook_id, d2.sk, cert2}
    Note over Ch: Epoch e+1: the removed member cannot read this.
    B->>S: PUT pointer with chain [cert1, cert2], signed mk_e+1 and d2
    S->>S: chain extends the stored chain: accept
    X->>S: GET pointer
    S-->>X: Pointer{chain [cert1, cert2], sig by d2}
    X->>X: root -> d1 -> d2 verifies, remember d2 as the chain head
    Rm->>Rm: Sign(d1, fake pointer naming my own key)
    Rm->>S: PUT fake pointer
    S-->>Rm: rejected (no mk_e+1, counter)
    Note over Rm,S: Only if the server colludes can the fake pointer reach the sealer.
    Rm-->>X: (via colluding server) chain [cert1], signed d1
    X->>X: chain head I remember is d2, this one forks at d1: reject
```

The sealer needs to remember one thing for this last step: the newest chain head it has seen. A
standalone sealer does. A CLI step in a GitHub Action has nowhere to keep it, so for source-sealed
hooks the residual is: a removed member who held a delegated key, **and** a colluding server, can
have one more payload sealed to a key of theirs. Attestation (flow 2) makes even that visible to
members, since the attested `HK` would not be theirs.

## 6. What an outsider who controls the server can do

Someone with full control of the server who was never in the channel:

| Attempt | Result |
|---|---|
| Serve the sealer a pointer naming their own key | No `d_n` to sign it; the sealer rejects the chain |
| Mint a mailbox of their own and sign a pointer with its member key | Convinces nobody but themselves; the sealer ignores `sig_member` |
| Open a sealed blob | No `hk_e`; it is HPKE to an X-Wing key they never had |
| Drop or delay blobs | Yes. Same as withholding any message; not detected except by absence |
| Replay a blob | Members dedupe on the nonce and timestamp inside the attestation |
| Re-seal after intercepting (only possible with a trust-on-first-use sealer at first fetch) | Members open it and see the attested `HK` is not theirs: warned |

## Not in these diagrams

* Deleting a hook (creator, signed by `root`), and what members do when a hook's `Hook` message
  is retracted.
* The exact `/hook` routes, body limits, per-hook rate limits and the sealed blob's clear header.
* Provider formatters on the client, and the message ID for hook entries.
* The SPEC §13 additions: for a hooked channel the server learns the chain of epoch mailboxes
  and the number of commits since the hook was made.
* The interactive bot gateway, which is a separate design (an always-on member per bot).
