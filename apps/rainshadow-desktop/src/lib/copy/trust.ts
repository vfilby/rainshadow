// Every security claim the GUI makes, in one place (REDESIGN §6, trust risk 1).
//
// Each sentence here is a promise about what the protocol does. They are written against
// one protocol version (SPEC §13, §13.1, §9.1, §6.4, §7, §8.8) and `trust.test.ts` fails
// when the version in rainshadow-proto changes, so a bump can't ship with stale copy.
// Rules for editing: names and plain sentences, never crypto words; never "verified",
// "trusted", "online", "delivered" or "read"; admit the leaks.

import { Here, backupExamples, here, isMac, notifier } from "../platform";

/** Client-to-client protocol (`rainshadow_proto::CLIENT_PROTOCOL`) this copy describes. */
export const COPY_CLIENT_PROTOCOL = 3;
/** Server API (`rainshadow_proto::PROTOCOL_VERSION`) this copy describes. */
export const COPY_SERVER_API = "v4";
/** Shown under every trust surface. */
export const COPY_BASIS = "Based on SPEC §13 for this version of rainshadow";

export type Claim = { lead: string; rest: string; note?: string };

/** "14 days" from a server TTL in seconds (SPEC §6.4; default 14 days). */
export function retention(ttlSecs: number | null | undefined): string {
  const s = ttlSecs && ttlSecs > 0 ? ttlSecs : 14 * 86_400;
  const d = Math.round(s / 86_400);
  if (d >= 1) return d === 1 ? "1 day" : `${d} days`;
  const h = Math.max(1, Math.round(s / 3600));
  return h === 1 ? "1 hour" : `${h} hours`;
}

// ---- What the server sees (trust P6; SPEC §13) ----

export const serverNeverSees: Claim[] = [
  { lead: "Nicks", rest: " or who anyone is" },
  { lead: "Network and channel names", rest: ", topics" },
  { lead: "Member lists", rest: " or who is an op" },
  { lead: "Message text", rest: ", edits, reactions" },
  { lead: "File names", rest: ", types, captions or content" },
  { lead: "Invitations", rest: ": who invited whom, to what" },
];

export function serverCanSee(network: string): Claim[] {
  return [
    {
      lead: "When you write and fetch, and roughly how much.",
      rest: " Every message is a sealed blob padded to a size bucket.",
    },
    {
      lead: "Which mailboxes your device checks, from which IP.",
      rest:
        " Your app asks for all of them every 2 s. That links your channels to each other, and shows which devices check the same mailbox: who shares a group with whom, without names. If you use several devices, it can tell they're one person's.",
      note: "A fix is planned (relays, jitter).",
    },
    {
      lead: "Files: about how big, who uploaded, who downloaded and when.",
      rest: " Pictures are fetched as they scroll into view, so those downloads are near-automatic.",
    },
    {
      lead: `That ${network} exists`,
      rest: `, and which network a write is for while handling it. It stores the last day ${network} was written to, nothing finer.`,
    },
    {
      lead: `That someone on ${network} set or changed their picture.`,
      rest: " Never whose picture it is or what it shows. Pictures are sealed to a larger size bucket than other network messages, so after someone joins it can also guess roughly how many members have one.",
    },
    {
      lead: "For a channel with a webhook: which mailbox that channel uses now",
      rest: ", how many times its membership has changed since the hook was made, when entries arrive and how many devices want waking for them. Never the payload: it is sealed to the channel before it reaches the server.",
    },
  ];
}

export function serverKeeps(ttlSecs: number | null | undefined): Claim[] {
  return [
    { lead: "Keeps", rest: ` messages and files ${retention(ttlSecs)}, then deletes them.` },
    { lead: "Promises not to log", rest: " IPs or which mailbox was asked for." },
  ];
}

export const operatorPromise =
  "That last line is the operator's word, not math. Everything under \"it can see\" is what a server that does log could learn.";

/** The server never confirms that anyone read anything; said once where a tick would be. */
export const cantKnowRead = "rainshadow can't know. The server is never told who fetched it.";

export const forkingServer =
  "Members don't yet compare notes about the group's state, so a server that hides messages from some people, or shows two groups different histories, would go unnoticed (SPEC §14 L5).";

// ---- What others on the network can infer (SPEC §13.1) ----

export function networkInfers(network: string): Claim[] {
  return [
    {
      lead: "Sometimes, that someone got an invitation, and when.",
      rest: ` Someone on ${network} who takes one of a member's invitation keys can see invitations sent with that device's keys from the same couple of days. Taking keys uses them up. Not which channel or conversation, or by whom.`,
    },
    {
      lead: "Whether that group is very big.",
      rest: " Invitations are padded, so groups of up to a few dozen people look alike. A direct conversation looks like a small channel.",
    },
    {
      lead: "Open channels are public to the network.",
      rest: ` Their names, topics and who joins are visible to everyone on ${network}, by design.`,
    },
  ];
}

export function networkNeverLearns(network: string): Claim[] {
  return [
    { lead: "A secret channel's name", rest: ", or that it is a channel and not a direct conversation" },
    { lead: "Who sent an invitation", rest: " or who else is in that group" },
    { lead: "Anything said", rest: ` in a secret channel or a direct conversation, by anyone on ${network} outside it` },
  ];
}

export const exMembers =
  "Someone who leaves or is removed keeps what they already saw. Nothing after that reaches them; rainshadow can't take back what's on their device.";

// ---- This Mac / this computer (SPEC §9, §9.1) ----

export function thisMac(encrypted: boolean): Claim[] {
  // Touch ID is the only biometric unlock so far (macOS); elsewhere the passcode is it.
  const unlock = isMac() ? "your passcode (or Touch ID)" : "your passcode";
  return [
    encrypted
      ? {
          lead: "Encrypted at rest.",
          rest: ` Messages, keys and files on ${here()} are locked with ${unlock}. Without it they're unreadable, and there is no recovery.`,
        }
      : {
          lead: "Not encrypted at rest.",
          rest: ` Messages, keys and files on ${here()} are readable by anyone who can read your user's files, or a backup of them. Turn on a passcode in Settings.`,
        },
    {
      lead: "Notification previews",
      rest: ` are kept by ${notifier()} in its own database. Settings → Notifications decides how much they show.`,
    },
    {
      lead: "Backups and snapshots",
      rest: encrypted
        ? ` made before you turned on the passcode can still hold readable copies (${backupExamples()}).`
        : ` (${backupExamples()}) hold readable copies.`,
    },
    {
      lead: "What shows anyway:",
      rest: " how many conversations there are, file sizes and when they changed.",
    },
  ];
}

// ---- Who sees what, per channel kind (trust P5) ----

export type Reach = "yes" | "partly" | "no";
export type Cell = { reach: Reach; text: string };
export type MatrixRow = { who: string; names: string; cells: [Cell, Cell, Cell] };
export const matrixColumns = ["Name, topic, that it exists", "Who is in it", "Messages and files"] as const;
export const reachWord: Record<Reach, string> = { yes: "sees it", partly: "partly, as described", no: "can't" };

export type ChannelKind = "open" | "invite" | "secret" | "direct";

export function whoSeesWhat(o: {
  kind: ChannelKind;
  network: string;
  server: string;
  members: string[];
  others: string[];
}): MatrixRow[] {
  const members: MatrixRow = {
    who: o.kind === "direct" ? "The two of you" : "Members",
    names: o.members.join(", "),
    cells: [
      { reach: "yes", text: "Yes" },
      { reach: "yes", text: "Yes" },
      { reach: "yes", text: "From when each joined" },
    ],
  };
  const open = o.kind === "open" || o.kind === "invite";
  const rest: MatrixRow = {
    who: `Rest of ${o.network}`,
    names: o.others.length ? o.others.join(", ") : "nobody else yet",
    cells: open
      ? [
          { reach: "yes", text: "Yes: it's listed" },
          { reach: "yes", text: "Yes: joins are public on the network" },
          {
            reach: "no",
            text: o.kind === "invite" ? "No, until a member adds them" : "No, until they join; then from that moment",
          },
        ]
      : [
          { reach: "no", text: "No" },
          { reach: "partly", text: "Usually nothing. Someone who took their invitation keys can see that an invitation came, and when" },
          { reach: "no", text: "No" },
        ],
  };
  const earlier: MatrixRow = {
    who: "Earlier members",
    names: "anyone who left",
    cells: [
      { reach: "partly", text: "Remember it as it was" },
      { reach: "partly", text: "As it was when they left" },
      { reach: "partly", text: "Keep what arrived before they left. Nothing after." },
    ],
  };
  const server: MatrixRow = {
    who: "The server",
    names: o.server,
    cells: [
      { reach: "no", text: "No" },
      { reach: "partly", text: "No names. Could link the devices that fetch the same mailboxes" },
      { reach: "partly", text: "Sealed blobs: size, timing, who fetched. Never content." },
    ],
  };
  return [members, rest, earlier, server];
}

/** The grey box that teaches the other kind by contrast. */
export function otherKind(kind: ChannelKind, name: string, network: string): { lead: string; rest: string } | null {
  if (kind === "secret")
    return {
      lead: `If ${name} were listed instead:`,
      rest: ` everyone on ${network} would see its name, topic and who joins, and could join it. The kind is fixed when a channel is made: secret stays secret.`,
    };
  if (kind === "open" || kind === "invite")
    return {
      lead: `If ${name} were secret instead:`,
      rest: ` nobody else on ${network} would know it exists, and only members could add someone. The kind is fixed when a channel is made.`,
    };
  return null;
}

export function kindSentence(kind: ChannelKind, network: string, count: number): string {
  const people = `${count} ${count === 1 ? "person" : "people"}, you included.`;
  switch (kind) {
    case "secret":
      return `${people} Only they can add someone; nobody else on ${network} knows it exists.`;
    case "invite":
      return `${people} Listed on ${network}, but only members can add someone.`;
    case "open":
      return `${people} Anyone on ${network} can join and read from then on.`;
    case "direct":
      return "Only the two of you. Nobody else on the network can tell what it is.";
  }
}

export const tagExplain = (name: string) =>
  `Secret channels can share a name; the tag tells them apart. If someone mentions a ${name} with a different tag, it's a different channel with different people.`;

export function lasts(ttlSecs: number | null | undefined, encrypted: boolean): Array<[string, string]> {
  return [
    ["Server", `${retention(ttlSecs)}, then gone`],
    [Here(), `until you leave · ${encrypted ? "encrypted at rest" : "not encrypted at rest"}`],
    ["Others' devices", "up to them"],
  ];
}

export const addSomeone = (name: string) =>
  `They'll see the name, members and topic, and messages from the moment they're added, not before. Everyone in ${name} sees a line in the log.`;

export const noHistoryForNewcomers = "Newcomers don't get history: they read from the moment they arrive.";

// ---- Add to channel (trust P8) ----

export function addPreview(o: { nick: string; me: string; channel: string; network: string; members: string[]; closed: boolean }) {
  const others = o.members.filter((m) => m !== o.me);
  return {
    willSee: [
      others.length ? `who is in it now: ${others.join(", ")} and you` : "who is in it now: you",
      "the topic as it is now",
      "everything said from now on",
    ],
    wontSee: ["anything said before this moment", `anything ${o.nick}'s own device doesn't already hold`],
    seam: `${o.me} added ${o.nick}. ${o.members.length + 1} can read from here on.`,
    rest: o.closed
      ? `Others on ${o.network} can't tell what ${o.nick} was added to, and usually not that they were added at all.`
      : `${o.channel} is listed: everyone on ${o.network} sees ${o.nick} join it.`,
  };
}

// ---- Compared marks (C18) ----

export const compared = {
  mark: "compared",
  never: "not compared",
  get explain() {
    return `Only on ${here()}. Nobody else is told, not even them.`;
  },
  changed: (nick: string) => `${nick}'s key changed since you compared. Compare again?`,
  how: (nick: string) =>
    `Read each other your fingerprints by voice or in person. If they match, the ${nick} here is the person you think.`,
};

// ---- Invite (audit P4, trust P7) ----

export const inviteFacts = (who: string) => [
  { icon: "once", lead: "Works once", rest: `After ${who} is in, the link is dead. You can revoke it before then.` },
  { icon: "key", lead: "Whoever holds it can ask to join", rest: "Send it privately: a direct message elsewhere, or in person. Not in a public channel." },
  { icon: "moon", lead: "Your rainshadow lets them in", rest: "Keep the app (or the terminal client) open until they're admitted. There's no server that does it for you." },
];

export const inviteNoteHelp = (who: string) =>
  `A note for you, so you can tell your invites apart. It stays on ${here()}; nobody else sees it, not even ${who}.`;

export const inviteSend = {
  link: "Signal, a text, a note in person. It only lets someone ask; you still admit them.",
  fingerprint: (who: string) =>
    `When ${who} pastes the link, rainshadow shows them these same 8 groups. Same code: the link came from you. Do it by voice or in person, not in the same message as the link.`,
  keepOpen: (who: string) => `Keep rainshadow open. When ${who} asks to join, you'll be told, and they're admitted automatically.`,
};

export function inviterSteps(who: string, server: string) {
  return [
    { title: "Link made", body: "Single-use. It holds no password for the server." },
    { title: "You sent it privately", body: "Outside rainshadow, your choice how. Whoever holds the link can ask to join, so don't post it anywhere shared." },
    {
      title: `A request arrives, calling itself "${who}"`,
      body: `Left on ${server}, sealed. Your rainshadow lets it in on its own, because the link was open.`,
    },
    { title: `Compare fingerprints with ${who}`, body: `The only way to know the "${who}" who joined is the person you sent the link to. Do it by voice or in person.` },
    { title: `Mark ${who} as compared`, body: compared.explain },
  ];
}

export const invitesListLead =
  "Links you've made. Unused ones still work: anyone holding one can ask to join until it's used or revoked.";
export const inviteUsed = "used: someone was admitted";
export const inviteUnused = "not used yet";

// ---- First run and joining (audit P3, trust P7) ----

export const welcome = {
  headline: "Gather where the storm doesn't reach.",
  lead: "Private chat for a few people who trust each other. No accounts: you get in with a link from someone already inside.",
  get terminal() {
    return `Using the terminal client too? It shares ${here()}'s identity; run one at a time.`;
  },
};

export const journey = [
  { title: "Paste your link", body: "Someone sent you a rainshadow:// link." },
  { title: "Check who sent it, pick a nick", body: "Compare one short code with them." },
  { title: "They let you in", body: "Their rainshadow admits you, usually within a minute while their app is open." },
];

export const deviceJourney = [
  { title: "Paste your device link", body: "Made with /device link on a device you already use." },
  { title: "Check it's from your device", body: "Same short code on both screens." },
  { title: "Your device adds this one", body: "Usually within a minute while rainshadow is open there." },
];

export const pasteHelp = "Wrapped or copied from a terminal is fine; extra spaces and box lines are ignored.";
export const linkKinds = {
  invite: { title: "An invite", body: "From someone on a network. Looks like", eg: "…/join?…" },
  create: { title: "A creation link", body: "From a server's owner, to start your own.", eg: "…/create?…" },
};
export const noLinkYet =
  "Ask someone who is already on a rainshadow network to invite you: their app makes a one-time link. To start your own network you need a creation link from whoever runs a rainshadow server.";
export const runServer =
  "A server only relays sealed, anonymous blobs: it never sees names, nicks or messages. Its owner lets new networks in with a single-use creation link. Run this on the server and paste the link it prints:";
export const serverCommand = "rainshadow-server --db rainshadow.db ticket --url <its public URL>";

export const checkInviter =
  "Ask them to read theirs from their invite sheet. If it matches, the link really came from them. If it doesn't, don't join: someone else made this link.";
export const checkDevice =
  "Your other device shows this code next to the link. If it matches, the link is yours. This device joins as you: same nick, channels and the last week of history.";
export const nickHelp = "Only members see it. You can change it later with /nick.";
export const networkNameHelp = "Only members ever see it; the server stores no names.";

export const waiting = {
  title: "Your request is waiting on the server",
  lead: "Your inviter's rainshadow lets you in the next time it's running. There's nothing else for you to do, and no server that could do it for them.",
  steps: (server: string) => [
    { title: `Request left on ${server}`, body: "Sealed: the server can't tell who it's for or from." },
    {
      title: "Inviter's rainshadow admits you",
      body: "Happens on its own as soon as their app or terminal client is open. If it's been a while, nudge them on another channel.",
    },
    { title: "You're in", body: "The network and its open #channels appear." },
  ],
  fingerprint: "Inviter's fingerprint (from your link)",
  get meanwhile() {
    return `lock ${here()}'s copy of your messages with a passcode.`;
  },
  resumes: "You can quit; it resumes next launch.",
};

export const deviceWaiting = {
  title: "Waiting for your other device",
  lead: "Your other device answers the next time rainshadow is running there. Then this device shows a code: type it on the other device to let this one in.",
  steps: (server: string) => [
    { title: `Request left on ${server}`, body: "Sealed: the server can't tell who it's for or from." },
    { title: "Type the code on your other device", body: "The code appears here once it answers. It proves this is the device you meant to add." },
    { title: "You're in", body: "Your networks, channels and recent history appear here." },
  ],
  fingerprint: "Your other device's fingerprint (from the link)",
  code: "Type this code on your other device",
  noCode: "The code appears here once your other device answers.",
};

export const joined = {
  canSee: (members: number) =>
    `The ${members} members, the listed channels and what's said in channels you join, from now on.`,
  cantSee: "Anything said before you arrived, and secret channels, until a member adds you.",
  compare: (inviter: string) =>
    `The link could have been copied on its way to you. Hearing the same code from ${inviter} rules that out.`,
};
