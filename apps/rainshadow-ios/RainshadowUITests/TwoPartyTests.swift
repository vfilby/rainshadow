// End to end on a simulator: the real app (Rust core inside) against a real rainshadow-server,
// with a headless second user (crates/rainshadow-ffi/examples/peer.rs). Run with
// scripts/e2e.sh, which starts both and passes:
//   CREATE_LINK  a fresh creation link from the server
//   INVITE_OUT   where to write the invite link for the peer
//   SHOTS_DIR    where to save screenshots (optional)

import XCTest

final class TwoPartyTests: XCTestCase {
    let passcode = "salish sea after dark"
    var app: XCUIApplication!
    var env: [String: String] { ProcessInfo.processInfo.environment }

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
    }

    func shot(_ name: String) {
        let s = XCUIScreen.main.screenshot()
        let a = XCTAttachment(screenshot: s)
        a.name = name
        a.lifetime = .keepAlways
        add(a)
        if let dir = env["SHOTS_DIR"] {
            try? s.pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    func wait(_ e: XCUIElement, _ t: TimeInterval = 20, file: StaticString = #filePath, line: UInt = #line) {
        if !e.waitForExistence(timeout: t) { shot("failure") }
        XCTAssertTrue(e.exists, "missing \(e)", file: file, line: line)
    }

    func type(_ id: String, _ text: String) {
        let f = app.descendants(matching: .any)[id]
        wait(f)
        f.tap()
        f.typeText(text)
    }

    /// Leaving the app must lock it, with no server involved.
    func testBackgroundLocks() throws {
        app.launch()
        if app.buttons["get-started"].waitForExistence(timeout: 10) {
            app.buttons["get-started"].tap()
            type("new-passcode", passcode)
            type("confirm-passcode", passcode)
            app.buttons["encrypt"].tap()
        } else {
            let f = app.secureTextFields["passcode"]
            wait(f)
            f.tap()
            f.typeText(passcode + "\n")
        }
        wait(app.buttons["Settings"], 30)
        XCUIDevice.shared.press(.home)
        sleep(3)
        app.activate()
        wait(app.secureTextFields["passcode"], 20)
    }

    func testSetupCreateInviteAndTalk() throws {
        let createLink = try XCTUnwrap(env["CREATE_LINK"], "run through scripts/e2e.sh")
        let inviteOut = try XCTUnwrap(env["INVITE_OUT"])
        app.launch()

        // First run: choose the passcode (the data dir is encrypted before anything is written).
        wait(app.buttons["get-started"])
        shot("01-welcome")
        app.buttons["get-started"].tap()
        type("new-passcode", passcode)
        type("confirm-passcode", passcode)
        shot("02-passcode")
        app.buttons["encrypt"].tap()

        // No networks yet: create one from the server owner's link.
        wait(app.buttons["welcome-create"], 30)
        shot("03-empty-home")
        app.buttons["welcome-create"].tap()
        type("link-field", createLink)
        type("network-name", "jpod")
        type("nick", "tahlequah")
        shot("04-create-network")
        app.buttons["create-network"].tap()

        // Invite blackberry: read the link off the invite sheet, hand it to the peer.
        let actions = app.buttons["jpod actions"]
        wait(actions, 30)
        actions.tap()
        app.buttons["Invite someone"].tap()
        wait(app.buttons["make-invite"])
        app.buttons["make-invite"].tap()
        let link = app.staticTexts["invite-link"]
        wait(link)
        shot("05-invite")
        try link.label.write(toFile: inviteOut, atomically: true, encoding: .utf8)
        app.buttons["Close"].firstMatch.tap()

        // #general, then wait for blackberry to be let in and join it.
        wait(app.buttons["start-channel"])
        app.buttons["start-channel"].tap()
        type("channel-name", "general")
        app.buttons["create-channel"].tap()
        let composer = app.descendants(matching: .any)["composer"]
        wait(composer, 30)
        let peerJoined = app.staticTexts.containing(NSPredicate(format: "label CONTAINS[c] 'blackberry'")).firstMatch
        wait(peerJoined, 90)
        shot("06-peer-joined")

        composer.tap()
        composer.typeText("hello from the shallows")
        app.buttons["send"].tap()

        // blackberry answers and reacts.
        wait(app.staticTexts["hello from blackberry"], 60)
        sleep(2)
        shot("07-conversation")

        // An image pasted into a thread's composer goes up as a file reply.
        app.staticTexts["hello from blackberry"].press(forDuration: 1)
        let replyInThread = app.buttons["Reply in thread"]
        wait(replyInThread)
        replyInThread.tap()
        let threadComposer = app.descendants(matching: .any)["composer"].firstMatch
        wait(threadComposer)
        UIPasteboard.general.image = UIGraphicsImageRenderer(size: CGSize(width: 64, height: 64)).image { c in
            UIColor.systemTeal.setFill()
            c.fill(CGRect(x: 0, y: 0, width: 64, height: 64))
        }
        threadComposer.tap()
        sleep(1)
        shot("07c-thread-keyboard")
        threadComposer.press(forDuration: 1.2)
        let paste = app.menuItems["Paste"].exists ? app.menuItems["Paste"] : app.buttons["Paste"]
        wait(paste, 10)
        paste.tap()
        wait(app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Image Pasted image'")).firstMatch, 60)
        shot("07d-pasted-in-thread")
        app.buttons["Close"].firstMatch.tap()

        // The network buffer: blackberry's arrival is a notice there; plain text is refused.
        app.navigationBars.buttons.element(boundBy: 0).tap()
        let netRow = app.cells.containing(NSPredicate(format: "label CONTAINS 'Network'")).firstMatch
        wait(netRow)
        netRow.tap()
        wait(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'invite accepted'")).firstMatch, 20)
        let netComposer = app.descendants(matching: .any)["composer"]
        wait(netComposer)
        netComposer.tap()
        netComposer.typeText("not a command")
        app.buttons["send"].tap()
        wait(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'This is the network buffer'")).firstMatch, 10)
        shot("07a-network-buffer")

        // Back to the list and in again by tapping the channel's row.
        app.navigationBars.buttons.element(boundBy: 0).tap()
        let row = app.cells.containing(NSPredicate(format: "label CONTAINS 'general'")).firstMatch
        wait(row)
        row.tap()
        wait(app.staticTexts["hello from blackberry"], 20)
        shot("07b-reopened-from-list")

        // Leaving the app locks it; coming back needs the passcode (no Face ID on the simulator).
        XCUIDevice.shared.press(.home)
        sleep(2)
        app.activate()
        let field = app.secureTextFields["passcode"]
        wait(field, 20)
        shot("08-locked")
        field.tap()
        field.typeText("wrong passcode\n")
        wait(app.staticTexts["That passcode isn't right."], 20)
        field.tap()
        field.typeText(passcode + "\n")
        wait(app.buttons["jpod actions"], 30)
        shot("09-unlocked")
    }
}
