import SwiftUI

struct MenuBarIcon: View {
    @Environment(HostController.self) private var host
    @Environment(Permissions.self) private var permissions

    var body: some View {
        Image(systemName: symbol)
            .accessibilityLabel(accessibilityLabel)
    }

    private var symbol: String {
        if !host.approvals.isEmpty || !host.displayApprovals.isEmpty { return "bell.badge" }
        switch host.status {
        case .failed: return "exclamationmark.triangle"
        case .stopped: return "command.square"
        default: break
        }
        if host.paused { return "pause.circle" }
        if !permissions.canControl { return "exclamationmark.triangle" }
        return host.connected.isEmpty ? "command" : "command.circle.fill"
    }

    private var accessibilityLabel: String {
        if !host.approvals.isEmpty { return "CmdPalm, a device is asking to pair" }
        if !host.displayApprovals.isEmpty { return "CmdPalm, a device is asking to view the screen" }
        switch host.status {
        case .failed: return "CmdPalm, not running"
        case .stopped: return "CmdPalm, stopped"
        case .starting: return "CmdPalm, starting"
        case .running: break
        }
        if host.paused { return "CmdPalm, paused" }
        if !permissions.canControl { return "CmdPalm, needs Accessibility permission" }
        return host.connected.isEmpty ? "CmdPalm" : "CmdPalm, connected"
    }
}

struct MenuPanel: View {
    @Environment(HostController.self) private var host
    @Environment(Permissions.self) private var permissions
    @Environment(Updater.self) private var updater
    @State private var showPairing = false
    @State private var sectionLimit: CGFloat = 540

    var body: some View {
        VStack(spacing: 0) {
            header
                .padding(.horizontal, 16)
                .padding(.top, 14)
                .padding(.bottom, 12)
            Divider()
            MenuSections(limit: sectionLimit) {
                VStack(alignment: .leading, spacing: 12) {
                    alerts
                    ForEach(host.approvals, id: \.id) { request in
                        ApprovalRow(request: request)
                    }
                    ForEach(host.displayApprovals, id: \.id) { request in
                        DisplayApprovalRow(request: request, inMenu: true)
                    }
                    if !host.connected.isEmpty {
                        devices
                    }
                    if host.connected.isEmpty || showPairing {
                        pairing
                            .transition(.opacity)
                    }
                }
                .padding(12)
            }
            Divider()
            footer
                .padding(6)
        }
        .frame(width: 320)
        .animation(.snappy(duration: 0.2), value: showPairing)
        .animation(.snappy(duration: 0.2), value: host.connected)
        .onAppear {
            // The menu may be on a different display from the active window.
            let point = NSEvent.mouseLocation
            if let screen = NSScreen.screens.first(where: { $0.frame.contains(point) }) ?? NSScreen.main {
                sectionLimit = max(160, screen.visibleFrame.height - 180)
            }
            if host.isRunning { host.refreshPairing() }
            permissions.refresh()
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Image(nsImage: NSApp.applicationIconImage)
                .resizable()
                .frame(width: 36, height: 36)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("CmdPalm")
                    .font(.headline)
                HStack(spacing: 6) {
                    StatusDot(color: statusColor, size: 7)
                    Text(host.statusSummary)
                        .lineLimit(1)
                }
                .font(.subheadline)
                .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            if host.isRunning {
                Toggle(isOn: Binding(get: { !host.paused }, set: { host.setPaused(!$0) })) {
                    Text("Allow control")
                }
                .toggleStyle(.switch)
                .labelsHidden()
                .controlSize(.small)
                .help(host.paused ? "Resume control and viewing from devices" : "Pause control and viewing from all devices")
                .accessibilityLabel("Allow control and screen mirroring from devices")
            }
        }
    }

    @ViewBuilder
    private var alerts: some View {
        if !permissions.canControl {
            Callout(symbol: "hand.raised.fill", tint: .orange,
                    title: "Allow CmdPalm to control this Mac",
                    message: "Turn on CmdPalm in Privacy & Security → Accessibility.") {
                Button("Open Settings") { permissions.requestControl() }
            }
        }
        if let issue = host.deviceDataIssue {
            Callout(symbol: "exclamationmark.triangle.fill", tint: .orange, title: issue.title, message: issue.message) {
                Button("Try Again") { host.retryDeviceData() }
            }
        }
        if let version = updater.pendingVersion {
            Callout(symbol: "arrow.down.circle.fill", tint: .accentColor,
                    title: "CmdPalm \(version) is available", message: nil) {
                Button("Update") { updater.checkForUpdates() }
            }
        }
        if let notice = host.notice, permissions.canControl {
            Callout(symbol: "info.circle.fill", tint: .secondary, title: notice, message: nil) {
                Button("Dismiss") { host.notice = nil }
            }
        }
        if host.preferredPortTaken, let port = host.port {
            Label("Port \(String(host.preferences.port)) is in use by another app, so CmdPalm is using \(String(port)).",
                  systemImage: "info.circle")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 4)
        }
    }

    private var devices: some View {
        VStack(alignment: .leading, spacing: 6) {
            MenuSectionHeader(host.connected.count == 1 ? "Connected Device" : "Connected Devices") {
                Button {
                    showPairing.toggle()
                } label: {
                    Label(showPairing ? "Hide QR Code" : "Pair Another", systemImage: showPairing ? "chevron.up" : "plus")
                        .labelStyle(.titleAndIcon)
                }
                .buttonStyle(.borderless)
                .font(.caption.weight(.medium))
                .foregroundStyle(.tint)
            }
            VStack(spacing: 0) {
                ForEach(host.connected, id: \.session) { device in
                    ConnectedDeviceRow(device: device)
                }
            }
            .padding(4)
            .cardBackground()
        }
    }

    private var pairing: some View {
        VStack(alignment: .leading, spacing: 8) {
            MenuSectionHeader(host.connected.isEmpty ? "Connect a Device" : "Pair Another Device")
            PairingCard()
        }
    }

    private var footer: some View {
        VStack(spacing: 0) {
            Button {
                SettingsWindowController.show()
            } label: {
                MenuRowLabel(title: "Settings…", symbol: "gearshape", shortcut: "⌘,")
            }
            .keyboardShortcut(",")
            Button {
                NSApp.terminate(nil)
            } label: {
                MenuRowLabel(title: "Quit CmdPalm", symbol: "power", shortcut: "⌘Q")
            }
            .keyboardShortcut("q")
        }
        .buttonStyle(MenuRowButtonStyle())
    }

    private var statusColor: Color {
        switch host.status {
        case .running: host.paused ? .orange : .green
        case .starting: .yellow
        case .stopped: .gray
        case .failed: .red
        }
    }
}

/// Keep Pause, Settings and Quit in place when the device list, approvals
/// and pairing code together would be taller than the available screen.
struct MenuSections<Content: View>: View {
    let limit: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        ViewThatFits(in: .vertical) {
            content.fixedSize(horizontal: false, vertical: true)
            ScrollView { content }.frame(height: limit)
        }
        .frame(maxHeight: limit)
        // MenuBarExtra offers the whole screen height. Ask the capped
        // container for its ideal height so short sections stay compact.
        .fixedSize(horizontal: false, vertical: true)
    }
}

extension DeviceDataIssue {
    var title: String {
        switch self {
        case .notSaved: "Device access changes couldn’t be saved"
        case .settingsUnread: "Some phone settings can’t be opened"
        case .filesLeft: "Some old device files couldn’t be cleaned up"
        }
    }

    var message: String {
        switch self {
        case .notSaved: "Access is blocked for now, but it could come back when CmdPalm reopens. Keep CmdPalm open and make sure this Mac has free disk space. CmdPalm keeps trying to save the change."
        case .settingsUnread: "CmdPalm can’t open settings it keeps for your devices in its folder in Library → Application Support. It won’t replace them, so changes made on those devices aren’t backed up here for now. Files of removed devices may also still be there. Fix the permissions of the folder and its files, and CmdPalm carries on by itself."
        case .filesLeft: "CmdPalm can’t fully read or change its folder in Library → Application Support, so files kept for removed devices may still be there. Those devices can’t reconnect. Fix the folder’s permissions and CmdPalm finishes on its own, even after you reopen it."
        }
    }
}

struct Callout<Actions: View>: View {
    let symbol: String
    let tint: Color
    let title: String
    let message: String?
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol)
                .symbolRenderingMode(.hierarchical)
                .font(.system(size: 17))
                .foregroundStyle(tint)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.callout.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
                if let message {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 8) { actions() }
                    .controlSize(.small)
                    .padding(.top, 2)
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .cardBackground(tint: tint)
    }
}
