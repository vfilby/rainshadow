//! Data transfer objects: the only shapes that cross the Tauri bridge into JavaScript.
//!
//! The shapes shared with the iOS app live in `rainshadow-dto` (re-exported here; its docs
//! have the rules, GUI.md §7). This file adds the desktop-only ones (app info, encryption,
//! menu and app events) and generates the TypeScript bindings.
//! * Every type derives `ts_rs::TS`; `src/lib/api/bindings.ts` is generated from them.
//!   Regenerate with `UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings`; the test
//!   fails if the committed file is stale.

pub use rainshadow_dto::*;
use serde::{Deserialize, Serialize};
use ts_rs::TS;


#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AppInfoDto {
    pub version: String,
    pub data_dir: String,
    /// `RAINSHADOW_DATA_DIR` pins the data dir (the UI can't switch it).
    pub data_dir_from_env: bool,
    pub poll_ms: u64,
    /// Set when the core could not open the data dir (e.g. another rainshadow client has it
    /// open). Every other core command then fails with kind `startup`; show this message
    /// with a Retry button that calls `retry_startup`.
    pub startup_error: Option<String>,
    /// The data dir is encrypted and not unlocked yet (SPEC §9.1): show the unlock screen
    /// (`unlock` / `unlock_touch_id`) before anything else. The core isn't running.
    pub locked: bool,
    /// Offer "Unlock with Touch ID" on the unlock screen.
    pub touch_id_unlock: bool,
    /// The data dir is new (no vault, no state): show the one-time setup screen before
    /// anything else (SPEC §9.1: encrypted by default). `setup_encryption` creates it
    /// encrypted; `skip_encryption` starts it in plaintext. The core isn't running.
    pub needs_setup: bool,
    /// Touch ID unlock can be set up in this build on this Mac (the setup screen's toggle).
    /// Always false off macOS (keychain.rs), so the UI never shows the option there.
    pub touch_id_available: bool,
    /// Shortest passcode the core accepts (`atrest::MIN_PASSCODE_LEN`).
    pub min_passcode_len: u32,
    /// The platform the shell runs on: `std::env::consts::OS`, so "macos", "windows" or
    /// "linux" (anything else passed through). The UI picks shortcut glyphs, wording and
    /// window chrome from it (src/lib/platform.ts).
    pub os: String,
}

/// Encryption at rest for Settings (SPEC §9.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EncryptionDto {
    pub encrypted: bool,
    /// A Touch ID (Keychain) unlock is set up.
    pub touch_id: bool,
    /// Touch ID unlock can be set up in this build on this Mac.
    pub touch_id_available: bool,
    /// Why not, when it isn't (unsigned build, no Touch ID, …). Display-ready.
    pub touch_id_unavailable_reason: Option<String>,
    pub min_passcode_len: u32,
}

// ---------------------------------------------------------------------------------------
// App events (on the `rainshadow://app` channel): native UI → webview
// ---------------------------------------------------------------------------------------

/// Menu bar actions. The menu item id is the snake_case name.
///
/// Phase R: `status_buffer` and `prev_unread` are no longer in the menu (⌘0 is `catch_up`;
/// the status buffer's notices live in Catch-up). `next_unread` stays as "Next for You" with
/// no shortcut: ⌥A and ⌥↑/⌥↓ (select a line) are the webview's, matched on `KeyboardEvent.code`.
/// `toggle_nicklist` (⌘⇧L) now means the Who can read panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MenuAction {
    Settings,
    NewNetwork,
    JoinNetwork,
    Invite,
    NewChannel,
    ToggleNicklist,
    ToggleMsgids,
    ThemeSystem,
    ThemeDark,
    ThemeLight,
    StatusBuffer,
    QuickSwitcher,
    PrevBuffer,
    NextBuffer,
    NextUnread,
    PrevUnread,
    Find,
    /// ⌘0: open Catch-up (the GUI's buffer 0).
    CatchUp,
    /// ⌘⇧D: switch the current buffer between Letter and Log.
    ToggleDensity,
    /// ⌘/: the keys sheet.
    KeysSheet,
    /// ⌘⇧F: search all buffers.
    SearchAll,
    /// rainshadow menu: look for a newer release now (update.rs).
    CheckForUpdates,
    /// ⌘= / ⌘-: text size (settings `ui_scale`, webview zoom) one step up or down.
    ZoomIn,
    ZoomOut,
    /// View › Actual Size: text size back to 100%.
    ZoomReset,
    /// ⌘Q. Ours, not the predefined item, so the webview can warn first when history for a
    /// newly linked device is still going out; it then calls `quit`.
    Quit,
}

impl MenuAction {
    pub const ALL: [MenuAction; 26] = [
        MenuAction::Settings,
        MenuAction::NewNetwork,
        MenuAction::JoinNetwork,
        MenuAction::Invite,
        MenuAction::NewChannel,
        MenuAction::ToggleNicklist,
        MenuAction::ToggleMsgids,
        MenuAction::ThemeSystem,
        MenuAction::ThemeDark,
        MenuAction::ThemeLight,
        MenuAction::StatusBuffer,
        MenuAction::QuickSwitcher,
        MenuAction::PrevBuffer,
        MenuAction::NextBuffer,
        MenuAction::NextUnread,
        MenuAction::PrevUnread,
        MenuAction::Find,
        MenuAction::CatchUp,
        MenuAction::ToggleDensity,
        MenuAction::KeysSheet,
        MenuAction::SearchAll,
        MenuAction::CheckForUpdates,
        MenuAction::ZoomIn,
        MenuAction::ZoomOut,
        MenuAction::ZoomReset,
        MenuAction::Quit,
    ];

    /// The menu item id (= the serde name).
    pub fn id(self) -> String {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::String(s)) => s,
            _ => unreachable!("unit variants serialize to strings"),
        }
    }

    pub fn from_id(id: &str) -> Option<MenuAction> {
        serde_json::from_value(serde_json::Value::String(id.to_string())).ok()
    }
}

/// Native-side events for the webview on [`crate::bridge::APP_CHANNEL`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppEventDto {
    /// A menu item (or its keyboard shortcut) was chosen.
    Menu { action: MenuAction },
    /// Switch to this buffer (the user activated the app right after a notification for it).
    OpenBuffer { buffer: BufferRef },
    /// A newer release is out (update.rs; found by the periodic or a manual check).
    UpdateAvailable { update: UpdateDto },
    /// An update check finished (update.rs): what the newest release is, newer or not. The
    /// UI compares it with each server's version.
    UpdateChecked { check: UpdateCheckDto },
}

/// A newer release than this build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UpdateDto {
    /// This build's version (X.Y.Z).
    pub current: String,
    /// The newer release's version.
    pub latest: String,
    /// Its release page on GitHub (downloads). `open_update` opens it.
    pub url: String,
}

/// The result of `check_for_updates`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UpdateCheckDto {
    /// This build's version (X.Y.Z).
    pub current: String,
    /// The newest published release (None before the first one).
    #[ts(optional)]
    pub latest: Option<String>,
    /// Set when `latest` is newer than `current`.
    #[ts(optional)]
    pub update: Option<UpdateDto>,
}

// ---------------------------------------------------------------------------------------
// TypeScript bindings
// ---------------------------------------------------------------------------------------

/// Path of the generated bindings, relative to this crate.
pub const BINDINGS_PATH: &str = "../src/lib/api/bindings.ts";

/// The full text of `src/lib/api/bindings.ts`.
pub fn bindings() -> String {
    let cfg = ts_rs::Config::new().with_large_int("number");
    let decls = [
        BufferRef::decl(&cfg),
        NotifyLevelDto::decl(&cfg),
        ReadPositionDto::decl(&cfg),
        BufferDto::decl(&cfg),
        ServerDto::decl(&cfg),
        NetworkDto::decl(&cfg),
        ChannelDto::decl(&cfg),
        ComparedDto::decl(&cfg),
        MemberDto::decl(&cfg),
        ComparedMarkDto::decl(&cfg),
        LineKindDto::decl(&cfg),
        ReactionDto::decl(&cfg),
        LineStateDto::decl(&cfg),
        FileDto::decl(&cfg),
        FileMediaDto::decl(&cfg),
        MemberChangeKindDto::decl(&cfg),
        MemberChangeDto::decl(&cfg),
        ChatLineDto::decl(&cfg),
        ForYouReasonDto::decl(&cfg),
        ForYouItemDto::decl(&cfg),
        BufferCatchUpDto::decl(&cfg),
        CatchUpDto::decl(&cfg),
        ThreadSummaryDto::decl(&cfg),
        ActivityDto::decl(&cfg),
        MessagePathDto::decl(&cfg),
        SealedForDto::decl(&cfg),
        SealedHowDto::decl(&cfg),
        UndoKindDto::decl(&cfg),
        EffectRowDto::decl(&cfg),
        CommandEffectDto::decl(&cfg),
        HistoryPageDto::decl(&cfg),
        PendingJoinDto::decl(&cfg),
        InviteDto::decl(&cfg),
        DevMailboxDto::decl(&cfg),
        DevMemberDto::decl(&cfg),
        DevGroupDto::decl(&cfg),
        DevInviteDto::decl(&cfg),
        DevNetworkDto::decl(&cfg),
        DeviceDto::decl(&cfg),
        HookDto::decl(&cfg),
        DeviceLinkRequestDto::decl(&cfg),
        RecoveryStatusDto::decl(&cfg),
        NetworkRecoveryDto::decl(&cfg),
        HistoryTransferDto::decl(&cfg),
        HistoryTransferStateDto::decl(&cfg),
        KeyStatusDto::decl(&cfg),
        PendingDto::decl(&cfg),
        ConnectivityDto::decl(&cfg),
        EventDto::decl(&cfg),
        ErrorDto::decl(&cfg),
        AppInfoDto::decl(&cfg),
        EncryptionDto::decl(&cfg),
        MenuAction::decl(&cfg),
        AppEventDto::decl(&cfg),
        UpdateDto::decl(&cfg),
        UpdateCheckDto::decl(&cfg),
        crate::settings::ThemeDto::decl(&cfg),
        crate::settings::MessageFont::decl(&cfg),
        crate::settings::NotificationDetail::decl(&cfg),
        crate::settings::Density::decl(&cfg),
        crate::settings::CatchUpOnLaunch::decl(&cfg),
        crate::settings::SettingsDto::decl(&cfg),
        rainshadow_commands::NotifyChoice::decl(&cfg),
        rainshadow_commands::PrivacyTopic::decl(&cfg),
        rainshadow_commands::Command::decl(&cfg),
    ];
    let mut out = String::from(
        "// GENERATED by apps/rainshadow-desktop/src-tauri/src/dto.rs (ts-rs). Do not edit.\n\
         // Regenerate: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings\n",
    );
    for d in decls {
        out.push_str("\nexport ");
        out.push_str(&d);
        out.push('\n');
    }
    out
}

/// An `http://` or `https://` URL fit to hand to the browser (`open_link`): one line, no
/// control, format (zero-width, bidi) or space characters, not absurdly long. Every other
/// scheme is refused, so a message can't open a file, a program or a custom handler.
pub fn web_link(url: &str) -> bool {
    use rainshadow_proto::names::is_format_char;
    const MAX: usize = 8 * 1024;
    let lower = url.get(..8).map(str::to_ascii_lowercase).unwrap_or_default();
    let scheme = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return false;
    };
    url.len() > scheme
        && url.len() <= MAX
        && !url.chars().any(|c| c.is_control() || c.is_whitespace() || is_format_char(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainshadow_core::{
        BufferCatchUp, BufferId, BufferInfo, CatchUp, ChannelId, ChatLine, ClientError, Compared,
        ComparedMark, DevGroup, DevInvite, DevMailbox, DevMember, DevNetworkInfo, Event, ForYouItem, ForYouReason,
        HistoryPage, InviteInfo, KeyStatus, LineKind, LineState, Member, MemberChange, MemberChangeKind,
        MessagePath, NetworkId, NetworkInfo, NotifyLevel, PendingInfo, PendingJoinInfo, Reaction, ReadPosition, SealedFor,
        ServerConnectivity, ThreadSummary,
    };
    use rainshadow_proto::ids::{MemberId, MsgId};

    #[test]
    fn file_media_and_openable() {
        assert_eq!(media_kind("a.pdf", "application/octet-stream"), Some(FileMediaDto::Pdf));
        assert_eq!(media_kind("a.bin", "application/pdf"), Some(FileMediaDto::Pdf));
        assert_eq!(media_kind("tone.OPUS", "application/octet-stream"), Some(FileMediaDto::Audio));
        assert_eq!(media_kind("a.m4a", "audio/mp4"), Some(FileMediaDto::Audio));
        assert_eq!(media_kind("a.png", "image/png"), None);
        assert!(openable_name("notes.PDF") && openable_name("song.mp3") && openable_name("a.mp4"));
        for bad in ["Installer.app", "run.command", "x.SH", "setup.pkg", "a.dmg", "Makefile", "link.webloc", "a.zip"] {
            assert!(!openable_name(bad), "{bad}");
        }
    }

    #[test]
    fn web_links_are_http_only() {
        assert!(web_link("https://github.com/vfilby/rainshadow/actions/runs/1"));
        assert!(web_link("HTTP://a.b/x?y=1#z"));
        for bad in [
            "",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "rainshadow://x/hook?k",
            "ftp://a.b/",
            "https://a.b/x y",
            "https://a.b/x\u{200b}",
            "https://a.b/\n",
            "xhttps://a.b/",
        ] {
            assert!(!web_link(bad), "{bad:?}");
        }
        assert!(!web_link(&format!("https://a.b/{}", "x".repeat(8 * 1024))));
    }

    #[test]
    fn bindings_are_up_to_date() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(BINDINGS_PATH);
        let want = bindings();
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "{} is stale; run: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop bindings",
            path.display()
        );
    }

    #[test]
    fn ids_round_trip() {
        let n = NetworkId([7; 16]);
        assert_eq!(network_from_str(&network_to_str(&n)).unwrap(), n);
        let m = MsgId([9; 32]);
        assert_eq!(msgid_from_str(&m.to_hex()).unwrap(), m);
        let b = BufferId::Query { network: n, peer: MemberId([3; 16]) };
        let r: BufferRef = (&b).into();
        assert_eq!(BufferId::try_from(&r).unwrap(), b);
        assert!(network_from_str("zz").is_err());
    }

    #[test]
    fn events_serialize_with_type_tag() {
        let e = EventDto::BufferClosed { buffer: BufferRef::Status };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"buffer_closed","buffer":{"kind":"status"}}"#
        );
    }

    const NET: NetworkId = NetworkId([7; 16]);

    fn chan() -> BufferId {
        BufferId::Channel { network: NET, id: ChannelId([3; 16]) }
    }

    fn info() -> BufferInfo {
        BufferInfo {
            id: chan(),
            title: "#general".into(),
            topic: Some("click".into()),
            unread: 4,
            closed: false,
            invite_only: true,
            group: Some("Pro\u{202e}jects".into()),
            section: Some("Pro\u{202e}jects".into()),
            sort: 2,
            mentions: 2,
            last_activity_ms: 1_700_000_000_000,
            for_you: 3,
            notify: NotifyLevel::ForYou,
            read: ReadPosition { seq: 10, at_ms: 20, prev_seq: 5, prev_at_ms: 15 },
        }
    }

    fn line() -> ChatLine {
        ChatLine {
            id: Some(MsgId([9; 32])),
            buffer: chan(),
            from: Some(MemberId([3; 16])),
            nick: "blackberry".into(),
            ts_ms: 5,
            kind: LineKind::Action,
            text: "breaches".into(),
            reply_to: Some(MsgId([8; 32])),
            reply_count: 1,
            edited: true,
            reactions: vec![Reaction { emoji: "🌊".into(), nicks: vec!["tahlequah".into()] }],
            mine: false,
            mentions_me: true,
            seq: 42,
            state: Default::default(),
            file: None,
            change: None,
            for_you: Some(ForYouReason::Mention),
        }
    }

    /// Inputs the GUI's mock parser (src/lib/api/mock.ts `parseMock`) must parse exactly like
    /// rainshadow-commands. The expected results are generated from the real parser into
    /// `commands.fixture.json`; a vitest checks the mock against it (review L5).
    const PARSE_CASES: &[&str] = &[
        "", "   ", "hello pod", "//not a command", "/me breaches", "/me",
        "/server add http://h:7878 tok", "/server add http://h:7878", "/server list", "/server",
        "/network create kpod", "/network create kpod alice",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc kpod",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc kpod alice",
        "/network create rainshadow://h:7878/create?v=3&tls=0&t=abc", "/network invite",
        "/network kick carol", "/network kick carol too noisy", "/network kick",
        "/network join rainshadow://h/join?v=3 bob", "/network join bob", "/network join",
        "/network list", "/network", "/network leave", "/network part", "/network pending",
        "/network cancel 0123456789abcdef", "/network invites", "/network revoke 0123456789abcdef",
        "/device link", "/device", "/devices list", "/device add", "/device add rainshadow://h:1/device?v=3&tls=0&s=x", "/device add laptop",
        "/device remove 1a2b 3c4d", "/device remove", "/device name work laptop", "/device history", "/device history 90",
        "/device history forever", "/device bogus",
        "/device remove work laptop --key ABCD-EFGH-1234-5678-ABCD-EFGH-1234-5678", "/device remove laptop --key",
        "/network leave --key ABCD-EFGH-1234-5678-ABCD-EFGH-1234-5678", "/network leave now",
        "/network recover rainshadow://h/recover?v=3&tls=0&s=x&fp=y&m=z alice",
        "/network recover rainshadow://h/recover?v=3&tls=0&s=x&fp=y&m=z alice --key ABCD-EFGH", "/network recover alice", "/network recover",
        "/recovery", "/recovery status", "/recovery setup", "/recovery forget", "/recovery link alice", "/recovery link",
        "/recovery gating on", "/recovery gating off --key ABCD-EFGH", "/recovery gating maybe", "/recovery rotate",
        "/recovery rotate --key ABCD-EFGH", "/recovery bogus",
        "/hook", "/hook list", "/hooks", "/webhook add ci", "/hook add ci", "/hook add", "/hook add two words",
        "/hook link ci", "/hook link", "/hook remove ci", "/hook rm ci", "/hook del ci", "/hook remove", "/hook bogus",
        "/network bogus", "/nick tahlequah", "/nick", "/avatar ~/me.png", "/avatar \"my orca.jpg\"", "/avatar clear",
        "/avatar none", "/avatar", "/avatar a.png b.png", "/join #general", "/join general",
        "/join #Ops +s", "/join #Ops secret", "/join #Ops +i", "/join #Ops closed", "/join ops open", "/join #ops closed now", "/join #ops +x", "/join", "/invite bob", "/invite bob #ops", "/invite", "/part",
        "/part bye all", "/topic", "/topic new topic here", "/list", "/names", "/whois bob",
        "/whois", "/query blackberry", "/query", "/msg bob hi there", "/msg #general hi", "/msg bob",
        "/reply a64a yes", "/reply a64a", "/thread a64a", "/thread", "/edit a64a fixed",
        "/edit a64a", "/react a64a 🌊", "/react a64a", "/op bob", "/deop bob", "/op",
        "/kick bob", "/kick bob #general", "/kick bob #general too noisy", "/kick bob too noisy",
        "/kick", "/search orca", "/find orca", "/search", "/unread a64a", "/unread",
        "/buffer 3", "/buffer", "/close", "/poll", "/ids", "/help", "/help kick", "/quit",
        "/frobnicate", "/QUERY Blackberry", "/rename #lobby", "/rename Lobby", "/rename",
        "/rename #a #b", "/mode", "/mode invite", "/mode Invite-Only", "/mode open", "/mode +i",
        "/group", "/group  Side projects ", "/ungroup", "/dev", "/dev on", "/dev OFF", "/dev maybe",
        "/attach ~/a.png", "/attach ~/a.png look at this", "/attach \"My Report.pdf\" q3",
        "/attach /Users/v/My\\ Report.pdf", "/upload a.txt", "/attach", "/save a64a",
        "/save a64a ~/x.pdf", "/save a64a two words", "/save xyz", "/save", "/save ~/Desktop",
        "/save \"./out dir\"", "/save x.pdf", "/open", "/open A64A", "/open a64a b", "/open xyz",
        // phase R (REDESIGN §5, §12)
        "/network invite for granny from the meetup", "/catchup", "/catch-up", "/catchup now", "/done",
        "/done jpod", "/done a b", "/follow", "/follow a64a", "/follow xyz", "/unfollow a64a",
        "/notify", "/notify all", "/notify You", "/notify quiet", "/notify loud", "/highlight",
        "/highlight list", "/highlight add orca", "/highlight del orca", "/highlight add", "/hl add click",
        "/verify blackberry", "/verify", "/unverify blackberry", "/why a64a", "/why", "/privacy",
        "/privacy server", "/privacy network", "/privacy here", "/privacy elsewhere", "/next", "/back",
    ];

    fn parse_fixture() -> String {
        let cases: Vec<serde_json::Value> = PARSE_CASES
            .iter()
            .map(|input| match rainshadow_commands::parse(input) {
                Ok(c) => serde_json::json!({ "input": input, "ok": c }),
                Err(m) => serde_json::json!({
                    "input": input,
                    "error": if m.is_empty() { "empty" } else { "usage" },
                }),
            })
            .collect();
        let mut s = serde_json::to_string_pretty(&cases).unwrap();
        s.push('\n');
        s
    }

    #[test]
    fn command_fixture_is_up_to_date() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/lib/api/commands.fixture.json");
        let want = parse_fixture();
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            have == want,
            "commands.fixture.json is stale: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture"
        );
    }

    /// Write (UPDATE_BINDINGS=1) or check a file generated from Rust for the frontend.
    fn generated(rel: &str, want: String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            std::fs::write(&path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(have == want, "{rel} is stale: UPDATE_BINDINGS=1 cargo test -p rainshadow-desktop fixture");
    }

    fn pretty(v: &impl serde::Serialize) -> String {
        let mut s = serde_json::to_string_pretty(v).unwrap();
        s.push('\n');
        s
    }

    /// Messages the app's markdown port (src/lib/markdown.ts) must parse exactly like
    /// `rainshadow_commands::markdown` (the TUI's).
    const MARKDOWN_CASES: &[&str] = &[
        "", "hello pod", "a **bold** move", "*i* _j_ ***both*** ~~gone~~", "*a **b** c*",
        "snake_case_name", "2 * 3 * 4", "**unclosed", "a ** b ** c", "~5 min", "~single~",
        "file_*.rs", r"\*not\* italic", r"C:\path", "run `cargo *test*` now", "`` a ` b ``",
        "a ` b", "*a `*` b*", "see https://example.org/x_(y).", "[the docs](https://ex.org/d) ok",
        "[x](javascript:alert(1))", "xhttp://a.b", "https://a.b/_x_", "**see https://a.b/c**",
        "# Title\n> quoted *bit*\n- one\n  - two\n3. three\nplain #general\n#nothash", ">_<", ">",
        "```rust\nfn main() {}\n  x\n```\nafter", "```ls -la```", "```oops\nmore", "```\n**x**\n```",
        "```two words\nbody\n```", "1) first\n10. tenth\n1234. no", "+ plus\n\t- tab", "## h2 **b**\n### h3\n#### h4",
        "line one\r\nline two", "🧑‍🔬 *orcá* _salmón_ **日本**", "_a_b_", "a_b_ c", "__dunder__ x",
        "* item with *it*", "-not a list", "*", "**", "``", "[](https://a.b)", "[a](https://a.b c)",
    ];

    #[test]
    fn markdown_fixture_is_up_to_date() {
        let cases: Vec<serde_json::Value> = MARKDOWN_CASES
            .iter()
            .map(|input| {
                serde_json::json!({
                    "input": input,
                    "blocks": rainshadow_commands::markdown::parse(input),
                    "plain": rainshadow_commands::markdown::plain(input),
                })
            })
            .collect();
        generated("src/lib/markdown.fixture.json", pretty(&cases));
    }

    #[test]
    fn palette_fixtures_are_up_to_date() {
        use rainshadow_commands::palette;
        generated("src/lib/palette.catalog.json", pretty(&palette::CATALOG));
        let cases: Vec<serde_json::Value> = palette::FUZZY_CASES
            .iter()
            .map(|(q, t)| serde_json::json!({ "query": q, "target": t, "score": palette::fuzzy_score(q, t) }))
            .collect();
        generated("src/lib/fuzzy.fixture.json", pretty(&cases));
    }

    /// The command catalog's effect text (C19), for the mock backend and a vitest of the
    /// receipt's TS `fill`: the raw templates, and every effect filled with no arguments and
    /// with sample ones, as `command_effect` returns it.
    #[test]
    fn effects_fixture_is_up_to_date() {
        use rainshadow_commands::effects::EFFECTS;
        let sample = [("nick", "scarlet"), ("chan", "#offshore~n7edv4"), ("network", "jpod"), ("word", "orca"), ("emoji", "🌊")];
        let cases: Vec<serde_json::Value> = EFFECTS
            .iter()
            .map(|e| {
                serde_json::json!({
                    "template": e,
                    "empty": CommandEffectDto::new(e, &[]),
                    "sample": CommandEffectDto::new(e, &sample),
                })
            })
            .collect();
        generated("src/lib/effects.fixture.json", pretty(&serde_json::json!({ "sample_vars": sample, "effects": cases })));
    }

    #[test]
    fn command_effects_fill_and_label() {
        let k = CommandEffectDto::new(rainshadow_commands::effects::effect("kick").unwrap(), &[("nick", "scarlet")]);
        assert_eq!((k.name.as_str(), k.undo), ("kick", UndoKindDto::Irreversible));
        assert!(k.preview.starts_with("Removes scarlet from this channel"), "{}", k.preview);
        let labels: Vec<_> = k.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["what happens", "who sees what", "the person affected", "what the server sees", "undo"]);
        assert!(k.rows.iter().all(|r| !r.text.contains('{')));
    }

    #[test]
    fn remote_strings_are_stripped_of_spoofing_chars() {
        let mut l = line();
        l.nick = "mal\u{202e}lory".into();
        l.text = "pay \u{202e}0001\u{200b} now\u{7}".into();
        l.reactions = vec![Reaction { emoji: "🌊\u{202e}".into(), nicks: vec!["x\u{2066}y".into()] }];
        let d = ChatLineDto::from(&l);
        assert_eq!(d.nick, "mallory");
        assert_eq!(d.text, "pay 0001 now");
        l.text = "trips:\n\n- Whistler\u{202e}\r\n- Lake Como".into();
        assert_eq!(ChatLineDto::from(&l).text, "trips:\n\n- Whistler\n- Lake Como", "line breaks survive");
        assert_eq!(d.reactions[0].emoji, "🌊");
        assert_eq!(d.reactions[0].nicks, vec!["xy".to_string()]);
        let ev = EventDto::from(&Event::Topic {
            buffer: chan(),
            topic: "t\u{202e}opic".into(),
            by: Some("a\u{200f}b".into()),
        });
        let EventDto::Topic { topic, by, .. } = ev else { panic!() };
        assert_eq!((topic.as_str(), by.as_deref()), ("topic", Some("ab")));
        let ev = EventDto::from(&Event::Activity(rainshadow_core::BotActivity {
            buffer: chan(),
            member: MemberId([4; 16]),
            nick: "orca\u{202e}bot".into(),
            text: Some("search\u{2066}ing".into()),
            thread: None,
            expires_ms: 9,
        }));
        let EventDto::Activity { activity } = ev else { panic!() };
        assert_eq!((activity.nick.as_str(), activity.text.as_deref()), ("orcabot", Some("searching")));
        let mut n = net();
        n.name = "j\u{202e}pod".into();
        assert_eq!(NetworkDto::from(&n).name, "jpod");
    }

    fn net() -> NetworkInfo {
        NetworkInfo {
            id: NET,
            name: "jpod".into(),
            server_url: "http://127.0.0.1:7878".into(),
            my_member: MemberId([1; 16]),
            my_nick: "alice".into(),
            my_fingerprint: rainshadow_core::Fingerprint([0xab; 16]),
            i_am_op: true,
            member_count: 3,
            sort: 0,
        }
    }

    fn tag(e: &EventDto) -> String {
        serde_json::to_value(e).unwrap()["type"].as_str().unwrap().to_string()
    }

    /// Every core event variant has a real DTO (no catch-all to `resync`), with the right tag.
    #[test]
    fn every_core_event_converts() {
        let cases: Vec<(Event, &str)> = vec![
            (Event::Line(line()), "line"),
            (Event::LineUpdated(line()), "line_updated"),
            (Event::BufferOpened(info()), "buffer_opened"),
            (Event::BufferClosed(chan()), "buffer_closed"),
            (Event::BufferRenamed { from: chan(), to: info() }, "buffer_renamed"),
            (Event::Topic { buffer: chan(), topic: "t".into(), by: Some("alice".into()) }, "topic"),
            (Event::MembersChanged(chan()), "members_changed"),
            (Event::NetworkJoined(net()), "network_joined"),
            (Event::DirectoryChanged(NET), "directory_changed"),
            (Event::Status { buffer: BufferId::Status, text: "s".into() }, "status"),
            (Event::Error { buffer: None, text: "e".into() }, "error"),
            (Event::BufferUpdated(info()), "buffer_updated"),
            (Event::NetworkUpdated(net()), "network_updated"),
            (Event::NetworkLeft(NET), "network_left"),
            (
                Event::ServerStatus { url: "http://x".into(), reachable: false, last_ok_ms: Some(1) },
                "server_status",
            ),
            (Event::LineRemoved { buffer: chan(), id: MsgId([7; 32]) }, "line_removed"),
            (
                Event::Connectivity { server_url: "http://x".into(), online: false, since_ms: 1, queued: 2 },
                "connectivity",
            ),
            (Event::SeamUpdated(line()), "seam_updated"),
            (Event::ThreadUpdated(summary()), "thread_updated"),
            (
                Event::ComparedKeyChanged {
                    network: NET,
                    member: MemberId([3; 16]),
                    nick: "black\u{202e}berry".into(),
                    compared_ms: 4,
                },
                "compared_key_changed",
            ),
            (
                Event::Activity(rainshadow_core::BotActivity {
                    buffer: chan(),
                    member: MemberId([4; 16]),
                    nick: "orca\u{202e}bot".into(),
                    text: Some("searching\u{200b} email".into()),
                    thread: Some(MsgId([7; 32])),
                    expires_ms: 9,
                }),
                "activity",
            ),
        ];
        for (ev, want) in cases {
            assert_eq!(tag(&EventDto::from(&ev)), want, "{ev:?}");
        }
        assert_eq!(
            EventDto::from(&Event::NetworkLeft(NET)),
            EventDto::NetworkLeft { network: "07".repeat(16) }
        );
        assert_eq!(
            EventDto::from(&Event::ServerStatus { url: "u".into(), reachable: true, last_ok_ms: None }),
            EventDto::ServerStatus { url: "u".into(), reachable: true, last_ok_ms: None }
        );
        assert_eq!(
            EventDto::from(&Event::ComparedKeyChanged {
                network: NET,
                member: MemberId([3; 16]),
                nick: "black\u{202e}berry".into(),
                compared_ms: 4,
            }),
            EventDto::ComparedKeyChanged {
                network: "07".repeat(16),
                member: MemberId([3; 16]).to_b64(),
                nick: "blackberry".into(),
                compared_ms: 4,
            }
        );
    }

    #[test]
    fn line_and_buffer_fields_map() {
        let l = ChatLineDto::from(&line());
        assert_eq!(l.id.as_deref(), Some("09".repeat(32).as_str()));
        assert_eq!(l.reply_to.as_deref(), Some("08".repeat(32).as_str()));
        assert_eq!(l.kind, LineKindDto::Action);
        assert!(l.mentions_me && l.edited && !l.mine);
        assert_eq!((l.seq, l.reply_count, l.ts_ms), (42, 1, 5));
        assert_eq!(l.reactions, vec![ReactionDto { emoji: "🌊".into(), nicks: vec!["tahlequah".into()] }]);
        assert_eq!(l.for_you, Some(ForYouReasonDto::Mention));

        let b = BufferDto::from(&info());
        assert_eq!((b.unread, b.mentions, b.last_activity_ms), (4, 2, 1_700_000_000_000));
        assert_eq!(b.id, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });
        assert!(b.invite_only);
        assert_eq!(b.group.as_deref(), Some("Projects"), "group names are stripped like topics");

        let n = NetworkDto::from(&net());
        assert_eq!(n.my_fingerprint, rainshadow_core::Fingerprint([0xab; 16]).grouped());
        assert_eq!(n.id, "07".repeat(16));
    }

    #[test]
    fn offline_shapes_map() {
        let mut l = line();
        l.mine = true;
        l.state = LineState::Pending;
        let d = ChatLineDto::from(&l);
        assert_eq!((d.state, d.failure.as_deref()), (LineStateDto::Pending, None));
        l.state = LineState::Failed("server rejected it\u{202e}".into());
        let d = ChatLineDto::from(&l);
        assert_eq!((d.state, d.failure.as_deref()), (LineStateDto::Failed, Some("server rejected it")));
        assert_eq!(ChatLineDto::from(&line()).state, LineStateDto::Sent);

        let p = PendingDto::from(&PendingInfo {
            id: MsgId([9; 32]),
            buffer: chan(),
            preview: "hello".into(),
            created_ms: 3,
            attempts: 2,
            last_error: Some("timed out".into()),
        });
        assert_eq!((p.id, p.preview.as_str(), p.attempts), ("09".repeat(32), "hello", 2));
        assert_eq!(p.buffer, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });

        let c = ConnectivityDto::from(&ServerConnectivity {
            url: "http://mini:7878".into(),
            online: false,
            since_ms: 10,
            last_ok_ms: Some(5),
            queued: 3,
            next_retry_ms: Some(18),
        });
        assert_eq!((c.online, c.queued, c.next_retry_ms), (false, 3, Some(18)));
        assert_eq!(ErrorDto::from(ClientError::Offline("mini is offline".into())).kind, "offline");
    }

    #[test]
    fn paging_pending_and_invites_map() {
        let p = HistoryPageDto::from(&HistoryPage { lines: vec![line()], before: Some(41) });
        assert_eq!((p.lines.len(), p.before), (1, Some(41)));

        let j = PendingJoinDto::from(&PendingJoinInfo {
            id: "00112233aabbccdd".into(),
            server_url: "http://x".into(),
            inviter_fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            nick: "bob".into(),
            since_ms: 7,
            link_code: Some("123456".into()),
        });
        assert_eq!(j.link_code.as_deref(), Some("123456"));
        assert_eq!(j.inviter_fingerprint, rainshadow_core::Fingerprint([0xcd; 16]).grouped());
        assert_eq!((j.id.as_str(), j.nick.as_str(), j.since_ms), ("00112233aabbccdd", "bob", 7));

        let i = InviteDto::from(&InviteInfo {
            id: "ffeeddccbbaa9988".into(),
            created_ms: 3,
            used: true,
            note: Some("for gran\u{202e}ny".into()),
        });
        assert_eq!(
            i,
            InviteDto { id: "ffeeddccbbaa9988".into(), created_ms: 3, used: true, note: Some("for granny".into()) }
        );
    }

    fn summary() -> ThreadSummary {
        ThreadSummary {
            buffer: chan(),
            root: MsgId([8; 32]),
            replies: 3,
            repliers: vec!["ruffles".into(), "gran\u{200b}ny".into()],
            last_reply_ms: 51,
            new_replies: 1,
            following: true,
        }
    }

    #[test]
    fn phase_r_buffer_and_member_fields_map() {
        let b = BufferDto::from(&info());
        assert_eq!((b.for_you, b.notify), (3, NotifyLevelDto::ForYou));
        assert_eq!(b.read, ReadPositionDto { seq: 10, at_ms: 20, prev_seq: 5, prev_at_ms: 15 });
        for (core, dto, s) in [
            (NotifyLevel::All, NotifyLevelDto::All, "all"),
            (NotifyLevel::ForYou, NotifyLevelDto::ForYou, "for_you"),
            (NotifyLevel::Quiet, NotifyLevelDto::Quiet, "quiet"),
        ] {
            assert_eq!(NotifyLevelDto::from(core), dto);
            assert_eq!(NotifyLevel::from(dto), core);
            assert_eq!(serde_json::to_value(dto).unwrap(), s);
        }

        let mut m = Member {
            id: MemberId([3; 16]),
            nick: "blackberry".into(),
            op: false,
            fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            devices: vec![rainshadow_core::Fingerprint([0xcd; 16])],
            is_me: false,
            compared: Compared::Never,
            bot: None,
            avatar: None,
        };
        let json = |m: &Member| serde_json::to_value(MemberDto::from(m).compared).unwrap();
        assert_eq!(json(&m), serde_json::json!({ "state": "never" }));
        m.compared = Compared::Yes { at_ms: 9 };
        assert_eq!(json(&m), serde_json::json!({ "state": "yes", "at_ms": 9 }));
        m.compared = Compared::KeyChanged { at_ms: 9 };
        assert_eq!(json(&m), serde_json::json!({ "state": "key_changed", "at_ms": 9 }));

        let mark = ComparedMarkDto::from(&ComparedMark {
            network: NET,
            member: MemberId([3; 16]),
            nick: "black\u{202e}berry".into(),
            fingerprint: rainshadow_core::Fingerprint([0xcd; 16]),
            at_ms: 4,
        });
        assert_eq!((mark.network, mark.nick.as_str(), mark.at_ms), ("07".repeat(16), "blackberry", 4));
        assert_eq!(mark.fingerprint, rainshadow_core::Fingerprint([0xcd; 16]).grouped());
    }

    #[test]
    fn seams_map_every_kind() {
        use MemberChangeKind as K;
        let kinds = [
            (K::Created, "created", false),
            (K::Joined, "joined", false),
            (K::Added, "added", false),
            (K::Leaving, "leaving", true),
            (K::Left, "left", false),
            (K::Removing, "removing", true),
            (K::Removed, "removed", false),
        ];
        for (kind, name, in_progress) in kinds {
            let mut l = line();
            l.kind = LineKind::Notice;
            l.change = Some(MemberChange {
                kind,
                member: Some(MemberId([4; 16])),
                nick: "gr\u{202e}anny".into(),
                me: false,
                actor: Some(MemberId([3; 16])),
                actor_nick: Some("blackberry".into()),
                reason: Some("no longer on the network\u{200f}".into()),
                can_read: (!in_progress).then_some(5),
            });
            let d = ChatLineDto::from(&l).change.unwrap();
            assert_eq!(serde_json::to_value(d.kind).unwrap(), name);
            assert_eq!(d.in_progress, in_progress, "{name}");
            assert_eq!((d.nick.as_str(), d.reason.as_deref()), ("granny", Some("no longer on the network")));
            assert_eq!(d.member, Some(MemberId([4; 16]).to_b64()));
            assert_eq!(d.can_read, (!in_progress).then_some(5));
        }
        assert_eq!(ChatLineDto::from(&line()).change, None);
    }

    #[test]
    fn catch_up_threads_and_paths_map() {
        let reasons = [
            (ForYouReason::Direct, serde_json::json!({ "kind": "direct" })),
            (ForYouReason::Mention, serde_json::json!({ "kind": "mention" })),
            (ForYouReason::Highlight("or\u{200b}ca".into()), serde_json::json!({ "kind": "highlight", "word": "orca" })),
            (ForYouReason::ReplyToMe, serde_json::json!({ "kind": "reply_to_me" })),
            (
                ForYouReason::FollowedThread { root: MsgId([8; 32]) },
                serde_json::json!({ "kind": "followed_thread", "root": "08".repeat(32) }),
            ),
        ];
        for (r, want) in reasons {
            assert_eq!(serde_json::to_value(ForYouReasonDto::from(&r)).unwrap(), want);
        }

        let c = CatchUpDto::from(&CatchUp {
            buffers: vec![BufferCatchUp {
                buffer: info(),
                since_seq: 10,
                since_ms: 20,
                new_lines: 3,
                lines: vec![line()],
                more: true,
            }],
            for_you: vec![ForYouItem { line: line(), reason: ForYouReason::ReplyToMe }],
        });
        let b = &c.buffers[0];
        assert_eq!((b.since_seq, b.since_ms, b.new_lines, b.lines.len(), b.more), (10, 20, 3, 1, true));
        assert_eq!(b.buffer.title, "#general");
        assert_eq!((c.for_you[0].line.seq, &c.for_you[0].reason), (42, &ForYouReasonDto::ReplyToMe));

        let t = ThreadSummaryDto::from(&summary());
        assert_eq!(t.root, "08".repeat(32));
        assert_eq!(t.repliers, vec!["ruffles".to_string(), "granny".to_string()]);
        assert_eq!((t.replies, t.new_replies, t.last_reply_ms, t.following), (3, 1, 51, true));

        let mut p = MessagePath {
            id: MsgId([9; 32]),
            buffer: chan(),
            mine: true,
            state: LineState::Sent,
            written_ms: 1,
            sent_ms: Some(2),
            server_url: "http://jpod:7878".into(),
            ttl_secs: 14 * 86_400,
            held_until_ms: 2 + 14 * 86_400_000,
            sealed_for: SealedFor::Recorded(vec!["ruffles".into(), "black\u{202e}berry".into()]),
        };
        let d = MessagePathDto::from(&p);
        assert_eq!((d.state, d.failure.as_deref(), d.sent_ms), (LineStateDto::Sent, None, Some(2)));
        assert_eq!(d.sealed_for.how, SealedHowDto::Recorded);
        assert_eq!(d.sealed_for.names, vec!["ruffles".to_string(), "blackberry".to_string()]);
        assert_eq!((d.ttl_secs, d.held_until_ms), (14 * 86_400, 2 + 14 * 86_400_000));
        p.state = LineState::Failed("refused".into());
        p.sent_ms = None;
        let d = MessagePathDto::from(&p);
        assert_eq!((d.state, d.failure.as_deref(), d.sent_ms), (LineStateDto::Failed, Some("refused"), None));
        p.sealed_for = SealedFor::Estimated { names: vec!["granny".into()], changes: 2 };
        let e = MessagePathDto::from(&p).sealed_for;
        assert_eq!((e.how, e.names, e.changes), (SealedHowDto::Estimated, vec!["granny".to_string()], 2));
        p.sealed_for = SealedFor::Unknown;
        let u = MessagePathDto::from(&p).sealed_for;
        assert_eq!((u.how, u.names.len()), (SealedHowDto::Unknown, 0));
    }

    #[test]
    fn dev_info_maps_without_secrets() {
        let mb = |s: &str| DevMailbox { inner: format!("{s}-in"), stored: format!("{s}-st"), cursor: 3 };
        let d = DevNetworkDto::from(&DevNetworkInfo {
            network_id: "07".repeat(16),
            name: "j\u{202e}pod".into(),
            server_url: "http://x".into(),
            server_network: "c2VydmVy".into(),
            generation: 2,
            epoch: 9,
            my_member: "01".repeat(16),
            my_fingerprint: "abab abab".into(),
            write_key_id: "0011223344556677".into(),
            key_registered: true,
            network_mailbox: mb("net"),
            prev_network_mailbox: None,
            welcome_inbox: Some(mb("wel")),
            prev_welcome_inbox: None,
            kp_store: Some(mb("kp")),
            invites: vec![DevInvite { id: "aa".into(), mailbox: "inv".into(), created_ms: 1, expires_ms: 2 }],
            members: vec![DevMember {
                member: "01".repeat(16),
                nick: "al\u{200b}ice".into(),
                fingerprint: "abab".into(),
                op: true,
                me: true,
            }],
            groups: vec![DevGroup {
                buffer: chan(),
                title: "#general".into(),
                kind: "channel".into(),
                group_id: "03".repeat(16),
                epoch: 4,
                members: 2,
                mailbox: mb("g"),
                prev_mailbox: None,
                join_slot: Some(mb("slot")),
            }],
        });
        assert_eq!((d.name.as_str(), d.members[0].nick.as_str()), ("jpod", "alice"));
        assert_eq!((d.generation, d.epoch, d.write_key_id.as_str()), (2, 9, "0011223344556677"));
        assert_eq!(d.kp_store.as_ref().map(|m| m.stored.as_str()), Some("kp-st"));
        assert_eq!(d.groups[0].buffer, BufferRef::Channel { network: "07".repeat(16), id: "03".repeat(16) });
        assert_eq!(d.groups[0].join_slot.as_ref().map(|m| m.cursor), Some(3));
        let k = KeyStatusDto::from(&KeyStatus { valid: true, expires_in: Some(300) });
        assert_eq!(serde_json::to_string(&k).unwrap(), r#"{"valid":true,"expires_in":300}"#);
    }

    #[test]
    fn errors_have_stable_kinds() {
        assert_eq!(ErrorDto::from(ClientError::Locked("busy (pid 1)".into())).kind, "locked");
        assert_eq!(ErrorDto::from(ClientError::NoSuchNick("x".into())).kind, "no_such_nick");
        let e = ErrorDto::from(ClientError::Locked("already open by another rainshadow client".into()));
        assert_eq!(e.message, "already open by another rainshadow client");
    }

    #[test]
    fn app_events_serialize() {
        let m = AppEventDto::Menu { action: MenuAction::QuickSwitcher };
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"type":"menu","action":"quick_switcher"}"#);
        let o = AppEventDto::OpenBuffer { buffer: BufferRef::Status };
        assert_eq!(serde_json::to_string(&o).unwrap(), r#"{"type":"open_buffer","buffer":{"kind":"status"}}"#);
    }
}
