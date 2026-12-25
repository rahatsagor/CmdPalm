import AppKit
import Network
import Observation

/// Owns the core host and mirrors its state for the UI.
@MainActor
@Observable
final class HostController {
    enum Status: Equatable {
        case starting
        case running(port: UInt16)
        case stopped
        case failed(String)
    }

    private(set) var status: Status = .stopped
    private(set) var pairing: PairingInfo?
    private(set) var pairingExpiry = Date.distantPast
    private(set) var connected: [ConnectedDevice] = []
    private(set) var trusted: [TrustedDevice] = []
    /// Whether anything about devices is kept on this Mac. After the device
    /// list was damaged there can be, with no paired devices to show.
    private(set) var hasDeviceData = false
    /// Set while something about device data can't be read, saved or deleted. The core retries.
    private(set) var deviceDataIssue: DeviceDataIssue?
    private(set) var deckSummary = DeckSummary(pages: 0, buttons: 0)
    private(set) var approvals: [ApprovalRequest] = [] {
        didSet {
            if Self.shownKey(oldValue.first, displayApprovals.first) != Self.shownKey(approvals.first, displayApprovals.first) { refusedRemoteGrant = false }
        }
    }
    private(set) var displayApprovals: [DisplayApprovalRequest] = [] {
        didSet {
            if Self.shownKey(approvals.first, oldValue.first) != Self.shownKey(approvals.first, displayApprovals.first) { refusedRemoteGrant = false }
        }
    }
    /// A grant was just refused because CmdPalm itself generated the click or key.
    private(set) var refusedRemoteGrant = false
    private(set) var paused = false
    private(set) var preferredPortTaken = false
    private(set) var layoutName = ""
    /// The latest message for the person at the Mac, such as a missing permission.
    var notice: String?
    /// Name of the most recently paired device, for the welcome guide.
    private(set) var lastPaired: String?

    let preferences: Preferences
    let permissions: Permissions

    @ObservationIgnored private let reference = HostReference()
    @ObservationIgnored private var host: CoreHost!
    @ObservationIgnored private var bridge: HostBridge!
    @ObservationIgnored private var configuredPort: Int
    @ObservationIgnored private var couldView: Bool
    @ObservationIgnored private var observers: [NSObjectProtocol] = []
    @ObservationIgnored private var appsChanged: DispatchWorkItem?
    @ObservationIgnored private var pairingTimer: Timer?
    @ObservationIgnored private var pinViews = 0
    /// Starts, stops and restarts run one after another, so two quick
    /// restarts can't interleave and leave the server on an old setting.
    @ObservationIgnored private var lifecycle: Task<Void, Never>?
    /// Changes to paired devices run in order, off the main thread as they
    /// write to disk, and don't wait for a restart in `lifecycle`.
    @ObservationIgnored private let deviceChanges = DispatchQueue(label: "app.cmdpalm.device-changes", qos: .userInitiated)
    /// The stop half of a restart reports Stopped; the server isn't off.
    @ObservationIgnored private var pendingRestarts = 0
    @ObservationIgnored private let network = NWPathMonitor()
    @ObservationIgnored var onApprovalsChanged: (() -> Void)?

    init(preferences: Preferences, permissions: Permissions) {
        self.preferences = preferences
        self.permissions = permissions
        configuredPort = preferences.port
        couldView = permissions.canView

        let reference = reference
        let volume = AudioVolume { state in
            if let state {
                reference.host?.setVolumeState(value: state.value, muted: state.muted)
            } else {
                reference.host?.clearVolumeState()
            }
        }
        let speech = SpeechService { session, update in
            reference.host?.voiceUpdate(session: session, update: update)
        }
        bridge = HostBridge(
            apps: AppCatalog(),
            volume: volume,
            pasteboard: Pasteboard(),
            speech: speech,
            display: DisplayService(reference: reference),
            windows: WindowManagement(reference: reference)
        ) { [weak self] event in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(event) }
            }
        }
        bridge.setAllowsShell(preferences.allowShell)
        try? FileManager.default.createDirectory(at: SystemInfo.dataDirectory, withIntermediateDirectories: true)
        host = CoreHost(config: makeConfig(), delegate: bridge)
        reference.host = host

        bridge.apps.setCustomFolders(preferences.appFolders)
        preferences.onChange = { [weak self] in self?.preferencesChanged() }
        preferences.onAppFoldersChange = { [weak self] in
            guard let self else { return }
            bridge.apps.setCustomFolders(self.preferences.appFolders)
            appsDidChange(rescan: true)
        }
        permissions.onChange = { [weak self] in self?.permissionsChanged() }
        observeSystem()
        volume.start()
        devicesDidChange()
        deckSummary = host.deckSummary()
    }

    var isRunning: Bool {
        if case .running = status { return true }
        return false
    }

    private var hasFailed: Bool {
        if case .failed = status { return true }
        return false
    }

    var port: UInt16? {
        if case let .running(port) = status { return port }
        return nil
    }

    // MARK: Lifecycle

    func start() {
        guard !host.isRunning() else { return }
        launch { host in _ = try host.start() }
    }

    func stop() {
        enqueue { host in host.stop() }
    }

    func restart() {
        configuredPort = preferences.port
        // Applied now, not by the queued task: the port only takes effect at
        // start, and a config captured for later would undo settings changed
        // while the server restarts, such as turning shell commands off.
        host.updateConfig(config: makeConfig())
        pendingRestarts += 1
        launch(restart: true) { host in
            host.stop()
            _ = try host.start()
        }
    }

    private func launch(restart: Bool = false, _ work: @escaping @Sendable (CoreHost) throws -> Void) {
        status = .starting
        enqueue(restart: restart, work)
    }

    private func enqueue(restart: Bool = false, _ work: @escaping @Sendable (CoreHost) throws -> Void) {
        let host = host!
        let previous = lifecycle
        lifecycle = Task.detached {
            await previous?.value
            do {
                try work(host)
            } catch {
                let message = (error as? HostError).map { if case let .Failed(message) = $0 { message } else { "\($0)" } }
                    ?? error.localizedDescription
                await MainActor.run { [weak self] in
                    // The Stopped event from a restart can land before this.
                    if let self, !self.isRunning { self.status = .failed(message) }
                }
            }
            // Events are delivered on the main queue, so the restart's own
            // Stopped event has been handled by the time this runs.
            if restart { await MainActor.run { [weak self] in self?.pendingRestarts -= 1 } }
        }
    }

    /// Views showing the PIN report here; the core only accepts the PIN while
    /// one is on screen, and for a few minutes after.
    func pinShown(_ shown: Bool) {
        pinViews = max(0, pinViews + (shown ? 1 : -1))
        host.setPinShown(shown: pinViews > 0)
    }

    /// Stops serving and releases anything the phone was holding down, before
    /// the app quits.
    func shutdown() {
        network.cancel()
        // A device removed right before quitting must not come back. This
        // can't deadlock: device changes only reach the main thread async.
        deviceChanges.sync {}
        host.stop()
        bridge.pasteboard.endPendingPastes()
    }

    // MARK: Actions

    func setPaused(_ paused: Bool) {
        host.setPaused(paused: paused)
        self.paused = host.isPaused()
    }

    func refreshPairing() {
        let info = host.pairingInfo()
        pairing = info
        pairingExpiry = Date().addingTimeInterval(TimeInterval(info.expiresInSecs))
        schedulePairingRefresh(after: TimeInterval(info.expiresInSecs))
    }

    func renewPairing() {
        host.renewPairing()
        refreshPairing()
    }

    private static func shownKey(_ pairing: ApprovalRequest?, _ display: DisplayApprovalRequest?) -> String? {
        pairing.map { "p\($0.id)" } ?? display.map { "d\($0.id)" }
    }

    /// Whether the input being handled may turn something on. Clicks and keys
    /// CmdPalm generates for a phone must not be able to approve that phone.
    func allowsGrant() -> Bool {
        guard !InputOrigin.mayGrant(devicesMayApprove: preferences.allowDeviceApprovals) else { return true }
        NSSound.beep()
        refusedRemoteGrant = true
        return false
    }

    func respond(to request: ApprovalRequest, allow: Bool) {
        if allow, !allowsGrant() { return }
        host.respondApproval(id: request.id, allow: allow)
        removeApproval(request.id)
    }

    func respond(to request: DisplayApprovalRequest, allow: Bool) {
        if allow, !allowsGrant() { return }
        let valid = host.respondDisplayApproval(id: request.id, allow: allow)
        displayApprovals.removeAll { $0.id == request.id }
        onApprovalsChanged?()
        if valid && allow {
            preferences.displayEnabled = true
            if !permissions.canView { permissions.requestViewing() }
        }
    }

    func disconnect(_ device: ConnectedDevice) {
        host.disconnect(session: device.session)
    }

    private func changeDevices(_ change: @escaping @Sendable (CoreHost) -> Void) {
        let host = host!
        deviceChanges.async { change(host) }
    }

    func forget(_ device: TrustedDevice) {
        changeDevices { host in host.forgetDevice(id: device.id) }
    }

    func forgetAllDevices() {
        changeDevices { host in host.forgetAllDevices() }
    }

    func retryDeviceData() {
        changeDevices { host in host.retryUnsaved() }
    }

    func setDisplayAllowed(_ id: String, allowed: Bool) {
        guard !allowed || allowsGrant() else { return }
        changeDevices { host in host.setDisplayAllowed(id: id, allowed: allowed) }
    }

    func setTemporaryDisplayAllowed(_ session: UInt64, allowed: Bool) {
        guard !allowed || allowsGrant() else { return }
        changeDevices { host in host.setSessionDisplayAllowed(session: session, allowed: allowed) }
    }

    func rename(_ device: TrustedDevice, to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != device.name else { return }
        changeDevices { host in host.renameDevice(id: device.id, name: name) }
    }

    func deckJSON() -> String { host.deckJson() }

    func importDeck(_ json: String) async throws {
        let host = host!
        try await Task.detached { try host.setDeckJson(json: json) }.value
    }

    func resetDeck() async throws {
        let host = host!
        try await Task.detached { try host.resetDeck() }.value
    }

    func certificate() -> Data { host.caCertificate() }

    // MARK: Events

    private func handle(_ event: HostEvent) {
        switch event {
        case let .started(port, taken):
            status = .running(port: port)
            preferredPortTaken = taken
            paused = host.isPaused()
            host.setPinShown(shown: pinViews > 0)
            refreshPairing()
            sendSystemState()
        case .stopped:
            status = pendingRestarts > 0 ? .starting : .stopped
            connected = []
            displayApprovals = []
            onApprovalsChanged?()
            if !approvals.isEmpty {
                approvals = []
                onApprovalsChanged?()
            }
        case let .failed(message):
            status = .failed(message)
        case .sessionsChanged:
            connected = host.connectedDevices()
            permissions.refresh()
            // People change key repeat in System Settings while connected.
            sendInputTiming()
        case .devicesChanged:
            devicesDidChange()
            connected = host.connectedDevices()
        case .deckChanged:
            deckSummary = host.deckSummary()
        case .pairingChanged:
            refreshPairing()
        case let .approvalRequested(request):
            approvals.removeAll { $0.id == request.id }
            approvals.append(request)
            onApprovalsChanged?()
        case let .approvalEnded(id):
            removeApproval(id)
        case .displayApprovalRequested, .displayApprovalEnded:
            // Cross-thread notifications can arrive after cancellation. Never
            // recreate a prompt from an event whose request is already gone.
            displayApprovals = host.pendingDisplayApprovals()
            onApprovalsChanged?()
        case let .paired(name):
            lastPaired = name
            devicesDidChange()
            refreshPairing()
        case let .notice(message):
            notice = message
        case let .deviceDataIssueChanged(issue):
            deviceDataIssue = issue
            devicesDidChange()
        }
    }

    private func devicesDidChange() {
        trusted = host.trustedDevices()
        hasDeviceData = host.hasDeviceData()
        // The list could be read after all, or was reset by removing everything.
        if !trusted.isEmpty || !hasDeviceData, notice?.contains("paired devices") == true { notice = nil }
    }

    private func removeApproval(_ id: UInt64) {
        let before = approvals.count
        approvals.removeAll { $0.id == id }
        if approvals.count != before { onApprovalsChanged?() }
    }

    private func preferencesChanged() {
        bridge.setAllowsShell(preferences.allowShell)
        if preferences.port != configuredPort, isRunning || status == .starting || hasFailed {
            restart()
        } else {
            configuredPort = preferences.port
            host.updateConfig(config: makeConfig())
            refreshPairing()
        }
    }

    private func permissionsChanged() {
        host.permissionChanged()
        host.updateConfig(config: makeConfig())
        // Only losing Screen Recording ends viewing. Other permission changes
        // must not cancel an access request that is waiting for an answer.
        if couldView, !permissions.canView { host.suspendDisplay() }
        couldView = permissions.canView
        if permissions.canControl, notice?.contains("Accessibility") == true { notice = nil }
    }

    private func makeConfig() -> HostConfig {
        HostConfig(
            port: UInt16(preferences.port),
            dataDir: SystemInfo.dataDirectory.path,
            webRoot: SystemInfo.webRoot?.path ?? "",
            hostName: SystemInfo.bonjourHostName,
            computerName: SystemInfo.computerName,
            appVersion: SystemInfo.appVersion,
            linkHost: preferences.linkHost,
            allowLocalProxy: preferences.allowLocalProxy,
            allowPin: preferences.allowPin,
            allowApproval: preferences.allowApproval,
            allowShell: preferences.allowShell,
            voiceAvailable: preferences.voiceEnabled && SpeechService.mayBeAvailable,
            displayEnabled: preferences.displayEnabled
        )
    }

    // MARK: System state

    private func sendSystemState() {
        sendLayout()
        sendInputTiming()
        if let state = bridge.volume.current() {
            host.setVolumeState(value: state.value, muted: state.muted)
        }
    }

    private func sendLayout() {
        guard let layout = KeyboardLayouts.current() else { return }
        layoutName = layout.name
        host.setLayout(layout: layout)
    }

    private func sendInputTiming() {
        let timing = SystemInfo.inputTiming
        host.setInputTiming(repeatDelayMs: timing.repeatDelay, repeatIntervalMs: timing.repeatInterval, doubleClickMs: timing.doubleClick)
    }

    private func schedulePairingRefresh(after seconds: TimeInterval) {
        pairingTimer?.invalidate()
        // Whole seconds round down, so 0 means the code expires within a second.
        let timer = Timer(timeInterval: max(seconds, 1) + 0.25, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshPairing() }
        }
        RunLoop.main.add(timer, forMode: .common)
        pairingTimer = timer
    }

    private func observeSystem() {
        observers.append(KeyboardLayouts.observe { [weak self] in self?.sendLayout() })

        let workspace = NSWorkspace.shared.notificationCenter
        let display = bridge.display
        let availability: [(Notification.Name, Bool, String)] = [
            (NSWorkspace.willSleepNotification, true, "sleep"), (NSWorkspace.didWakeNotification, false, "sleep"),
            (NSWorkspace.screensDidSleepNotification, true, "screens"), (NSWorkspace.screensDidWakeNotification, false, "screens"),
            (NSWorkspace.sessionDidResignActiveNotification, true, "session"), (NSWorkspace.sessionDidBecomeActiveNotification, false, "session"),
        ]
        for (name, unavailable, reason) in availability {
            observers.append(workspace.addObserver(forName: name, object: nil, queue: .main) { _ in display.suspend(unavailable, reason: reason) })
        }
        for (name, locked) in [("com.apple.screenIsLocked", true), ("com.apple.screenIsUnlocked", false)] {
            observers.append(DistributedNotificationCenter.default().addObserver(forName: Notification.Name(name), object: nil, queue: .main) { _ in display.suspend(locked, reason: "lock") })
        }
        // Notifications only report changes. Start from the current state in
        // case CmdPalm opens while the screen is locked or switched out.
        if let session = CGSessionCopyCurrentDictionary() as? [String: Any] {
            if session["CGSSessionScreenIsLocked"] as? Bool == true { display.suspend(true, reason: "lock") }
            if session[kCGSessionOnConsoleKey as String] as? Bool == false { display.suspend(true, reason: "session") }
        }
        observers.append(NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { _ in display.displaysChanged() })
        let appNotifications: [Notification.Name] = [
            NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didTerminateApplicationNotification,
            NSWorkspace.didActivateApplicationNotification, NSWorkspace.didHideApplicationNotification,
            NSWorkspace.didUnhideApplicationNotification,
        ]
        // Connecting or ejecting a drive adds or removes the apps on it.
        let mountNotifications: Set<Notification.Name> = [
            NSWorkspace.didMountNotification, NSWorkspace.didUnmountNotification,
        ]
        for name in appNotifications + [NSWorkspace.didMountNotification, NSWorkspace.didUnmountNotification] {
            observers.append(workspace.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                let launchedID = note.name == NSWorkspace.didLaunchApplicationNotification
                    ? (note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.bundleIdentifier
                    : nil
                let isMount = mountNotifications.contains(note.name)
                MainActor.assumeIsolated {
                    guard let self else { return }
                    let rescan = isMount || (launchedID != nil && !self.bridge.apps.contains(bundleID: launchedID!))
                    if !isMount { self.sendActiveApp() }
                    self.appsDidChange(rescan: rescan)
                }
            })
        }
        sendActiveApp()

        // Host and computer names can change in System Settings → Sharing.
        observers.append(NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshNames() }
        })

        // Joining a network can also change the Bonjour name, such as to
        // Studio-2.local when another Mac already uses Studio.local.
        network.pathUpdateHandler = { [weak self] _ in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.refreshNames() }
            }
        }
        network.start(queue: DispatchQueue(label: "app.cmdpalm.network"))
    }

    private func sendActiveApp() {
        let bundleID = NSWorkspace.shared.frontmostApplication?.bundleIdentifier
        host.setActiveApp(id: bundleID == Bundle.main.bundleIdentifier ? nil : bundleID)
    }

    private func refreshNames() {
        host.updateConfig(config: makeConfig())
        if isRunning { refreshPairing() }
    }

    private func appsDidChange(rescan: Bool) {
        if rescan { bridge.apps.invalidate() }
        guard !connected.isEmpty else { return }
        appsChanged?.cancel()
        let work = DispatchWorkItem { [weak self] in self?.host.appsChanged() }
        appsChanged = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25, execute: work)
    }
}

extension HostController {
    /// The one-line state shown in the menu panel and the quick menu.
    var statusSummary: String {
        switch status {
        case .starting: return "Starting…"
        case .stopped: return "Off"
        case .failed: return "Couldn’t start"
        case .running:
            if paused { return "Paused" }
            switch connected.count {
            case 0: return "Ready to connect"
            case 1: return "\(connected[0].name) connected"
            case let count: return "\(count) devices connected"
            }
        }
    }
}
