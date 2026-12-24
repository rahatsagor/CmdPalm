import AppKit
import SwiftUI
import Testing
@testable import CmdPalm

@Suite @MainActor struct PointerLocatorTests {
    @Test func locatesThePointerAcrossScreensWithoutTakingFocusOrClicks() {
        let locator = PointerLocator()
        let panel = locator.panel
        #expect(panel.ignoresMouseEvents)
        #expect(panel.styleMask.contains(.nonactivatingPanel))
        #expect(panel.collectionBehavior.contains([.canJoinAllSpaces, .fullScreenAuxiliary]))
        #expect(!panel.isOpaque && panel.backgroundColor == .clear)
        for point in [NSPoint(x: -785, y: 120), NSPoint(x: 150, y: -295), NSPoint(x: 0, y: 0)] {
            locator.center(on: point)
            #expect(NSPoint(x: panel.frame.midX, y: panel.frame.midY) == point)
        }
    }
}

@Suite struct WindowManagementTests {
    @Test func positionsWindowsInTheUsableAreaOfAnExtendedDisplay() {
        let area = CGRect(x: -1280, y: 24, width: 1280, height: 980)
        #expect(WindowManagement.centeredPosition(for: CGSize(width: 800, height: 600), in: area) == CGPoint(x: -1040, y: 214))
        #expect(WindowManagement.centeredPosition(for: CGSize(width: 1600, height: 1200), in: area) == area.origin)
    }

    @Test func findsTheDisplayContainingMostOfTheWindow() {
        let displays = [
            CGRect(x: 0, y: 0, width: 1920, height: 1080),
            CGRect(x: -1280, y: 0, width: 1280, height: 720)
        ]
        #expect(WindowManagement.currentDisplayIndex(for: CGRect(x: -350, y: 100, width: 500, height: 400), in: displays) == 1)
        #expect(WindowManagement.currentDisplayIndex(for: CGRect(x: -350, y: 620, width: 500, height: 400), in: displays) == 0)
        #expect(WindowManagement.currentDisplayIndex(for: CGRect(x: 1920, y: 0, width: 500, height: 400), in: displays) == nil)
    }
}

@Suite struct BundleLicenseTests {
    @Test func shipsAppAndDependencyLicenses() throws {
        let url = try #require(Bundle.main.url(forResource: "ThirdPartyNotices", withExtension: "txt"))
        let notices = try String(contentsOf: url, encoding: .utf8)
        for component in ["GNU AFFERO GENERAL PUBLIC LICENSE", "Sparkle", "str0m", "uniffi", "@lucide/vue", "vue", "tailwindcss"] {
            #expect(notices.contains(component), "Missing bundled license: \(component)")
        }
        #expect(!notices.contains("/Users/"), "Build-machine paths must not enter shipped notices")
    }
}

@Suite struct AppCatalogTests {
    let catalog = AppCatalog()

    @Test func listsSystemAppsSortedByName() {
        let apps = catalog.list()
        #expect(apps.contains { $0.id == "com.apple.finder" })
        #expect(apps.contains { $0.id == "com.apple.Safari" })
        #expect(!apps.contains { $0.id == Bundle.main.bundleIdentifier })
        let names = apps.map(\.name)
        #expect(names == names.sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        #expect(apps.allSatisfy { !$0.name.hasSuffix(".app") })
    }

    @Test func finderIsAlwaysRunning() {
        let finder = catalog.list().first { $0.id == "com.apple.finder" }
        #expect(finder?.running == true)
    }

    @Test(arguments: [16, 64, 128, 700])
    func rendersSquarePNGIcons(size: Int) throws {
        let data = try #require(catalog.icon(id: "com.apple.Safari", size: UInt32(size)))
        let image = try #require(NSBitmapImageRep(data: data))
        let expected = min(max(size, 16), 512)
        #expect(image.pixelsWide == expected)
        #expect(image.pixelsHigh == expected)
    }

    @Test func rendersIconsConcurrentlyWithoutCorruption() async throws {
        let icons = try await withThrowingTaskGroup(of: (Int, Int).self) { group in
            for i in 0..<16 {
                let bundleID = i.isMultiple(of: 2) ? "com.apple.Safari" : "com.apple.finder"
                group.addTask {
                    let data = try #require(catalog.icon(id: bundleID, size: 64))
                    let image = try #require(NSBitmapImageRep(data: data))
                    return (image.pixelsWide, image.pixelsHigh)
                }
            }
            var dimensions: [(Int, Int)] = []
            for try await pair in group { dimensions.append(pair) }
            return dimensions
        }
        #expect(icons.count == 16)
        #expect(icons.allSatisfy { $0.0 == 64 && $0.1 == 64 })
    }

    @Test func scansCustomFoldersAndSkipsMissingOnes() throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cmdpalm-apps-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        // Two levels down, like "Drive/Apps/Games/Tool.app".
        let app = root.appending(path: "Games/Tools/Tool.app/Contents")
        try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
        let info: [String: Any] = ["CFBundleIdentifier": "app.cmdpalm.tests.tool", "CFBundleName": "Tool", "CFBundlePackageType": "APPL"]
        try (info as NSDictionary).write(to: app.appending(path: "Info.plist"))

        #expect(AppCatalog.apps(in: root) == ["Tool"])
        #expect(AppCatalog.apps(in: root.appending(path: "missing")) == nil)

        let custom = AppCatalog()
        custom.setCustomFolders([root.path, "/Volumes/cmdpalm-not-connected"])
        #expect(custom.list().contains { $0.id == "app.cmdpalm.tests.tool" && $0.name == "Tool" })
        custom.setCustomFolders([])
        #expect(!custom.list().contains { $0.id == "app.cmdpalm.tests.tool" })
    }

    @Test func unknownAppsHaveNoIconOrAction() {
        #expect(catalog.icon(id: "invalid.cmdpalm.nothing", size: 64) == nil)
        #expect(catalog.perform(id: "invalid.cmdpalm.nothing", op: .open) == false)
    }
}

@Suite struct AppActionCompletionTests {
    @Test func waitsForCompletionBeforeReturningSuccess() {
        let completion = AppActionCompletion()
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.05) { completion.finish(true) }
        #expect(completion.isPending)
        #expect(completion.wait(timeout: 1))
        #expect(!completion.isPending)
    }

    @Test func timedOutActionsCannotCompleteLater() {
        let completion = AppActionCompletion()
        #expect(!completion.wait(timeout: 0.01))
        completion.finish(true)
        #expect(!completion.isPending)
        #expect(!completion.wait(timeout: 0.01))
    }

    @Test func reportsAppKitFailures() {
        let completion = AppActionCompletion()
        completion.finish(false)
        #expect(!completion.wait(timeout: 1))
    }
}

@Suite struct AppActivationTests {
    let t0 = ContinuousClock.now

    private func check(
        terminated: Bool = false, frontmost: Bool = false, hidden: Bool = false, regular: Bool = false,
        finishedLaunching: Bool = true, since: ContinuousClock.Instant? = nil, at now: ContinuousClock.Instant
    ) -> AppCatalog.ActivationCheck {
        AppCatalog.activationCheck(
            terminated: terminated, frontmost: frontmost, hidden: hidden, regular: regular,
            finishedLaunching: finishedLaunching, menuBarSince: since, now: now
        )
    }

    @Test func terminatedAppsFail() {
        #expect(check(terminated: true, frontmost: true, at: t0) == .done(false))
    }

    @Test func visibleFrontmostAppsSucceed() {
        #expect(check(frontmost: true, regular: true, at: t0) == .done(true))
        #expect(check(frontmost: true, hidden: true, regular: true, at: t0) == .waiting(menuBarSince: nil))
    }

    @Test func regularAppsWaitForFrontmost() {
        #expect(check(regular: true, at: t0) == .waiting(menuBarSince: nil))
    }

    @Test func menuBarAppsStillLaunchingKeepWaiting() {
        #expect(check(finishedLaunching: false, at: t0) == .waiting(menuBarSince: nil))
    }

    @Test func menuBarAppsSucceedOnceSettled() {
        #expect(check(at: t0) == .waiting(menuBarSince: t0))
        #expect(check(since: t0, at: t0 + .milliseconds(1900)) == .waiting(menuBarSince: t0))
        #expect(check(since: t0, at: t0 + AppCatalog.menuBarSettle) == .done(true))
    }

    @Test func appsThatTurnRegularKeepWaiting() {
        #expect(check(regular: true, since: t0, at: t0 + .seconds(1)) == .waiting(menuBarSince: nil))
        #expect(check(regular: true, since: nil, at: t0 + .seconds(3)) == .waiting(menuBarSince: nil))
    }
}

@Suite @MainActor struct KeyboardLayoutTests {
    @Test func readsTheActiveLayout() throws {
        let layout = try #require(KeyboardLayouts.current())
        #expect(!layout.id.isEmpty)
        #expect(layout.keys.count > 40)
        // Every layout has a space-free, printable base level for most keys.
        #expect(layout.keys.filter { !$0.base.isEmpty }.count > 40)
        #expect(layout.keys.allSatisfy { !$0.base.contains("\r") && !$0.base.contains("\t") })
        #expect(!layout.keys.contains { [0x24, 0x30, 0x31].contains($0.code) })
    }
}

@Suite @MainActor struct PreferencesTests {
    @Test func rejectsPrivilegedAndInvalidPorts() {
        #expect(Preferences.validPort(80) == nil)
        #expect(Preferences.validPort(0) == nil)
        #expect(Preferences.validPort(70_000) == nil)
        #expect(Preferences.validPort(1024) == 1024)
        #expect(Preferences.validPort(8790) == 8790)
    }

    @Test func storesChangesAndNotifies() throws {
        let suite = "app.cmdpalm.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let preferences = Preferences(defaults: defaults)
        #expect(preferences.port == Preferences.defaultPort)
        #expect(preferences.allowShell == false)
        var changes = 0
        preferences.onChange = { changes += 1 }
        preferences.port = 9000
        preferences.allowShell = true
        preferences.onboarded = true
        #expect(changes == 2)

        let reloaded = Preferences(defaults: defaults)
        #expect(reloaded.port == 9000)
        #expect(reloaded.allowShell)
        #expect(reloaded.onboarded)
    }

    @Test func keepsAppFoldersUniqueAndAbsolute() throws {
        let suite = "app.cmdpalm.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        #expect(Preferences.uniqueFolders(["/Volumes/A/", "relative", "/Volumes/A", "/Volumes/B/../C"]) == ["/Volumes/A", "/Volumes/C"])

        let preferences = Preferences(defaults: defaults)
        var changes = 0
        preferences.onAppFoldersChange = { changes += 1 }
        preferences.addAppFolder(URL(fileURLWithPath: "/Volumes/Apps"))
        preferences.addAppFolder(URL(fileURLWithPath: "/Volumes/Apps/"))
        #expect(preferences.appFolders == ["/Volumes/Apps"])
        #expect(Preferences(defaults: defaults).appFolders == ["/Volumes/Apps"])
        preferences.removeAppFolder("/Volumes/Apps")
        #expect(preferences.appFolders.isEmpty)
        #expect(changes == 3)
    }
}

@Suite @MainActor struct LinkAddressTests {
    @Test func picksTheHostForEachChoice() {
        let addresses = ["192.168.1.5", "10.0.0.2"]
        #expect(Preferences.LinkAddress.hostName.host(hostName: "Studio.local.", addresses: addresses) == "Studio.local")
        #expect(Preferences.LinkAddress.hostName.host(hostName: "  ", addresses: addresses) == nil)
        #expect(Preferences.LinkAddress.ipAddress.host(hostName: "Studio.local", addresses: addresses) == "192.168.1.5")
        #expect(Preferences.LinkAddress.ipAddress.host(hostName: "Studio.local", addresses: []) == nil)
        #expect(Preferences.LinkAddress.custom.host(hostName: "Studio.local", addresses: addresses, custom: " https://mac.example.com ") == "https://mac.example.com")
        #expect(Preferences.LinkAddress.custom.host(hostName: "Studio.local", addresses: addresses, custom: "  ") == nil)
    }

    @Test func customAddressReachesTheCore() throws {
        let suite = "app.cmdpalm.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = Preferences(defaults: defaults)
        preferences.linkAddress = .custom
        preferences.customLinkAddress = "https://mac.example.com"
        #expect(preferences.linkHost == .custom(address: "https://mac.example.com"))
        #expect(!preferences.allowLocalProxy, "proxies are trusted only when turned on")
        preferences.allowLocalProxy = true
        let reloaded = Preferences(defaults: defaults)
        #expect(reloaded.linkAddress == .custom)
        #expect(reloaded.customLinkAddress == "https://mac.example.com")
        #expect(reloaded.allowLocalProxy)
    }

    @Test func labelsIncludeTheHostWhenKnown() {
        #expect(Preferences.LinkAddress.hostName.label(hostName: "Studio.local", addresses: []) == "Mac Name (Studio.local)")
        #expect(Preferences.LinkAddress.ipAddress.label(hostName: "Studio.local", addresses: ["192.168.1.5"]) == "IP Address (192.168.1.5)")
        #expect(Preferences.LinkAddress.ipAddress.label(hostName: "Studio.local", addresses: []) == "IP Address")
    }

    @Test func defaultsToTheMacName() throws {
        let suite = "app.cmdpalm.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        #expect(Preferences(defaults: defaults).linkAddress == .hostName)
    }
}

@Suite @MainActor struct MenuLayoutTests {
    @Test func tallMenuBarWindowDoesNotStretchShortContent() {
        let proposal = CGSize(width: 320, height: 1400)
        func panel(_ height: CGFloat) -> some View {
            VStack(spacing: 0) {
                Color.clear.frame(height: 64)
                MenuSections(limit: 1148) {
                    Color.clear.frame(height: height)
                }
                Color.clear.frame(height: 64)
            }
            .frame(width: 320)
        }
        // Reuse the window as pairing gives way to a connected device and back.
        let host = NSHostingController(rootView: panel(410))
        for height: CGFloat in [410, 96, 506, 96, 1148, 1600, 410] {
            host.rootView = panel(height)
            #expect(host.sizeThatFits(in: proposal).height == 128 + min(height, 1148))
        }
    }

    @Test func menuFitsAShortListAndCapsAnOverflowingList() {
        func height(rows: Int) -> CGFloat {
            let view = MenuSections(limit: 430) {
                VStack(spacing: 0) {
                    ForEach(0 ..< rows, id: \.self) { _ in Color.clear.frame(height: 48) }
                }
            }
            return NSHostingView(rootView: view.frame(width: 320)).fittingSize.height
        }
        #expect(height(rows: 2) == 96)
        #expect(height(rows: 16) == 430)
    }
}

@Suite struct DeviceTextTests {
    @Test func showsTheTimeTodayAndTheDateBefore() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try #require(TimeZone(identifier: "UTC"))
        let now = Date(timeIntervalSince1970: 1_767_268_800)
        let earlier = now.addingTimeInterval(-60)
        let lastWeek = now.addingTimeInterval(-7 * 86_400)
        #expect(DeviceText.connectedSince(earlier, now: now, calendar: calendar).hasPrefix("Since "))
        #expect(DeviceText.connectedSince(earlier, now: now, calendar: calendar) == "Since \(earlier.formatted(date: .omitted, time: .shortened))")
        #expect(DeviceText.connectedSince(lastWeek, now: now, calendar: calendar) == "Since \(lastWeek.formatted(.dateTime.month(.abbreviated).day()))")
    }
}

@Suite struct SystemActionsTests {
    @Test func refusesLocalAndScriptURLs() {
        #expect(SystemActions.open("file:///etc/passwd") == false)
        #expect(SystemActions.open("ssh://example.com") == false)
        #expect(SystemActions.open("SMB://example.com/share") == false)
        #expect(SystemActions.open("x-man-page://ls") == false)
        #expect(SystemActions.open("sftp://example.com/file") == false)
        #expect(SystemActions.open("webdavs://example.com/dav") == false)
        #expect(SystemActions.open("vnc://mac.local") == false)
        #expect(SystemActions.open("javascript:alert(1)") == false)
        #expect(SystemActions.open("javascript:alert(1)", allowShellLike: true) == false)
        #expect(SystemActions.open("data:text/html,hi", allowShellLike: true) == false)
        #expect(SystemActions.open("not a url") == false)
        #expect(SystemActions.runShortcut("   ") == false)
    }
}

@Suite struct LoginItemTests {
    @Test func refusesCopiesThatAreGoneAfterARestart() {
        // A mounted disk image is a read-only volume.
        #expect(LoginItem.locationProblem(path: "/Volumes/CmdPalm 0.5.2/CmdPalm.app", onReadOnlyVolume: true) != nil)
        let translocated = "/private/var/folders/ab/T/AppTranslocation/1234/d/CmdPalm.app"
        #expect(LoginItem.locationProblem(path: translocated, onReadOnlyVolume: false) != nil)
        #expect(LoginItem.locationProblem(path: "/Applications/CmdPalm.app", onReadOnlyVolume: false) == nil)
        #expect(LoginItem.locationProblem(FileManager.default.temporaryDirectory) == nil)
    }
}

@Suite @MainActor struct QRCodeTests {
    @Test func encodesPairingLinks() throws {
        let image = try #require(QRCodeView.image(for: "http://Studio.local:8790/#pair=abcdefghijklmnop"))
        #expect(image.width == image.height)
        #expect(QRCodeView.image(for: "") == nil)
    }
}

@Suite struct PasteboardTests {
    private func withBoard(_ body: (NSPasteboard, CmdPalm.Pasteboard) throws -> Void) rethrows {
        let name = NSPasteboard.Name("app.cmdpalm.tests.\(UUID().uuidString)")
        let board = NSPasteboard(name: name)
        defer { board.releaseGlobally() }
        try body(board, CmdPalm.Pasteboard(name: name))
    }

    private func copy(_ text: String, to board: NSPasteboard) {
        board.clearContents()
        board.setString(text, forType: .string)
    }

    @Test func restoresTheClipboardAfterAPaste() {
        withBoard { board, pasteboard in
            copy("mine", to: board)
            #expect(pasteboard.beginPaste("typed"))
            #expect(board.string(forType: .string) == "typed")
            #expect(pasteboard.text() == nil, "pasted text is marked transient")
            pasteboard.endPaste()
            #expect(board.string(forType: .string) == "mine")
        }
    }

    @Test func restoresAPendingPasteOnQuit() {
        withBoard { board, pasteboard in
            copy("mine", to: board)
            #expect(pasteboard.beginPaste("first"))
            #expect(pasteboard.beginPaste("second"))
            pasteboard.endPendingPastes()
            #expect(board.string(forType: .string) == "mine")
            // The core's late restore must not undo anything copied since.
            copy("later", to: board)
            pasteboard.endPaste()
            pasteboard.endPaste()
            #expect(board.string(forType: .string) == "later")
        }
    }

    @Test func keepsWhatWasCopiedDuringAPendingPaste() {
        withBoard { board, pasteboard in
            copy("mine", to: board)
            #expect(pasteboard.beginPaste("typed"))
            copy("newer", to: board)
            pasteboard.endPendingPastes()
            #expect(board.string(forType: .string) == "newer")
        }
    }
}


@Suite struct SystemActionProcessTests {
    @Test func waitsForTheToolAndReportsItsExitStatus() async {
        let result = await Task.detached {
            let started = Date()
            let succeeded = SystemActions.launch("/bin/sh", ["-c", "sleep 0.05; exit 0"], timeout: 2)
            let waited = Date().timeIntervalSince(started)
            let failed = SystemActions.launch("/bin/sh", ["-c", "exit 7"], timeout: 2)
            return (succeeded, waited, failed)
        }.value
        #expect(result.0)
        #expect(result.1 >= 0.04)
        #expect(!result.2)
    }

    @Test func stopsAToolThatOutlivesItsDeadline() async {
        let result = await Task.detached {
            SystemActions.launch("/bin/sh", ["-c", "exec sleep 10"], timeout: 0.05)
        }.value
        #expect(!result)
    }
}

@Suite struct SpeechMessageTests {
    @Test func namesTheLanguageAndOffersTheKeyboardMicrophone() {
        let language = Locale.current.localizedString(forIdentifier: "fr-FR") ?? "fr-FR"
        let message = SpeechService.onDeviceMessage(for: Locale(identifier: "fr-FR"))
        #expect(message.contains(language))
        #expect(message.contains("phone’s keyboard"))
    }
}

@MainActor @Suite struct StatusMenuTests {
    private func menu(paused: Bool? = false, updates: Bool = true, pause: @escaping () -> Void = {}) -> NSMenu {
        StatusMenu.makeMenu(status: "Ready to connect", paused: paused, updatesEnabled: updates, pause: pause, settings: {}, updates: {}, quit: {})
    }

    @Test func listsTheQuickActionsInOrder() {
        let items = menu().items
        #expect(items.map { $0.isSeparatorItem ? "-" : $0.title } == ["Ready to connect", "Pause Control and Viewing", "-", "Settings…", "Check for Updates…", "-", "Quit CmdPalm"])
        #expect(!items[0].isEnabled)
        #expect(items[3].keyEquivalent == "," && items[6].keyEquivalent == "q")
        #expect(menu(paused: true).items[1].title == "Resume Control and Viewing")
    }

    @Test func omitsPauseWhenNotRunning() {
        #expect(!menu(paused: nil).items.contains { $0.title.contains("Control and Viewing") })
    }

    @Test func disablesUpdatesWhenTheyCannotRunNow() {
        #expect(!menu(updates: false).items[4].isEnabled)
        #expect(menu().items[4].isEnabled)
    }

    @Test func choosingPauseRunsItsAction() {
        var paused = 0
        let menu = menu(pause: { paused += 1 })
        menu.performActionForItem(at: 1)
        #expect(paused == 1)
    }
}

@Suite(.serialized) @MainActor struct QuittingTests {
    /// Removing a device runs in the background, and quitting can't overtake it.
    @Test(arguments: [false, true]) func quittingFinishesRemovingDevices(all: Bool) throws {
        let folder = SystemInfo.dataDirectory
        let list = folder.appending(path: "devices.json")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: list) }
        let devices = ["phone", "tablet"].map { id in
            ["id": id, "name": id, "model": "", "pairedAt": 1, "lastSeen": 1, "lastAddress": "", "tokenHash": "00"] as [String: Any]
        }
        try JSONSerialization.data(withJSONObject: ["version": 1, "devices": devices]).write(to: list)

        let name = "CmdPalm-quitting-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let host = HostController(preferences: Preferences(defaults: defaults), permissions: Permissions())
        #expect(host.trusted.count == 2 && host.hasDeviceData)
        if all {
            host.forgetAllDevices()
        } else {
            host.trusted.forEach(host.forget)
        }
        host.shutdown()
        #expect(try !String(contentsOf: list, encoding: .utf8).contains("tokenHash"))
    }
}
