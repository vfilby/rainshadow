# Shared brief: rainshadow desktop UI redesign proposals

You are a senior UI/UX designer on a small design team. The product owner wants a much better desktop GUI
for **rainshadow** and has explicitly stepped aside because they only know Slack and fear the UI drifting
toward it. Your job: an independent, opinionated proposal from your assigned lens. Other designers cover
other lenses in parallel; go deep on yours rather than covering everything.

## The product
- Repo (git worktree, work ONLY here): /Users/vfilby/Projects/rainshadow/.claude/worktrees/ui-design
- Read first: README.md, GUI.md (desktop design doc), TEAM-GUI.md, and skim SPEC.md for the model
  (networks, open/closed #channels with tags like `#offshore~n7edv4`, queries/DMs, nicks, ops, invites,
  threads, reactions, files, offline outbox, "what the server sees").
- End-to-end encrypted (MLS, post-quantum), metadata-minimizing dead-drop server, no accounts.
  IRC heritage: networks, #channels, nicks, ops, /commands. Tagline: "Gather where the storm doesn't
  reach. Private communication sheltered from the clouds." Mark: a mountain range (assets/rainshadow.svg,
  assets/alternatives/).
- Two equal clients on one core: a weechat-style TUI (crates/rainshadow-tui) and the macOS desktop app
  (apps/rainshadow-desktop: Tauri 2 + Svelte 5; components in src/components, styles in src/app.css).
  Proposals target the GUI first; say how the TUI should follow where it makes sense.
- Current UI screenshots (dark + light, 1280x800, mock data), taken with the e2e `screens` spec. Look at them
  (the Read tool renders images). Read the Svelte components/app.css to understand what exists.
  `pnpm dev` in apps/rainshadow-desktop serves the real UI on a mock backend if you want to click around
  (use a port other than 1420, e.g. `npx vite --port 15xx`, and stop it when done).

## Hard constraints
- **Do not trend toward Slack.** No aubergine/purple sidebar, no workspace icon rail clone, no Slack
  vocabulary (huddle, canvas, Slack Connect, workflow builder), no Slack-identical layout+colour+icon
  combination. Have a reason for every element that is not "Slack does it". Differentiate on what
  rainshadow is: private, IRC-rooted, calm, self-hosted, few people who trust each other.
- Keep the real model: networks, channels (open/closed, tags), DMs, nicks, ops, threads, reactions, files,
  invites, offline/queued state. Don't invent server features the protocol can't support (no
  server-side search, no server-known presence, no read receipts unless you note the cost).
- Do NOT edit app source code. Write only inside your own folder: `docs/design/proposals/<your-slug>/`.

## Deliverables (in docs/design/proposals/<your-slug>/)
1. `PROPOSAL.md`:
   - One-paragraph thesis of your direction.
   - Diagnosis of the current GUI from your lens (cite specific screenshots/components).
   - Principles (3-6).
   - Concrete proposals, each with: what, why, mockup reference, impact (H/M/L), effort (S/M/L), and
     the Svelte components it touches.
   - "TUI follow-through": what carries over to the terminal client and what shouldn't.
   - Risks / open questions for the owner.
   - Tight: roughly 1000-2000 words. Images via relative paths.
2. Mockups: 1-3 self-contained static HTML files (`mockup-*.html`; inline CSS, no network/CDN fonts; use
   system font stacks) showing your key screens with realistic mock data (the orca cast from the
   current mock: tahlequah, blackberry, ruffles, scarlet, granny; networks jpod and lpod). Dark and light
   if theme matters to your lens.
3. PNG screenshots of each mockup at 1280x800 in the same folder, rendered with Playwright. Write a small
   `render.cjs` in your folder that does
   `require('/Users/vfilby/Projects/rainshadow/.claude/worktrees/ui-design/apps/rainshadow-desktop/node_modules/playwright')`
   (or `@playwright/test`), opens `file://…/mockup-x.html`, and screenshots it. Look at your PNGs and
   iterate until they genuinely look good; polish matters, this is a design pitch.

Do not run git commands that change state (no commit/stash/checkout/branch); the lead commits. When done,
reply with: your slug, a 5-line summary of the direction, the top 3 proposals, and the files produced.
