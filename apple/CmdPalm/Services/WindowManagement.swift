import AppKit
import ApplicationServices
import Synchronization

/// Moves a normal app window using the Accessibility permission for control.
final class WindowManagement: Sendable {
    private struct Screen {
        let info: DisplayInfo
        let bounds: CGRect
        let usable: CGRect
    }

    private let reference: HostReference
    private let moves = Mutex(())

    init(reference: HostReference) { self.reference = reference }

    func displays(appID: String?) -> WindowDisplayList {
        let screens = DispatchQueue.main.sync { Self.screens() }
        var currentDisplayID: String?
        if screens.count > 1, let appID, let app = Self.application(id: appID), !app.isHidden,
           let window = Self.frontWindow(of: app), let frame = Self.frame(of: window),
           let index = Self.currentDisplayIndex(for: frame, in: screens.map(\.bounds)) {
            currentDisplayID = screens[index].info.id
        }
        return WindowDisplayList(displays: screens.map(\.info), currentDisplayId: currentDisplayID)
    }

    func move(session: UInt64, appID: String, displayID: String) -> String? {
        moves.withLock { _ in
            guard reference.host?.canMoveWindow(session: session) == true else {
                return "Control was paused or Accessibility is unavailable."
            }
            guard let app = Self.application(id: appID) else {
                return "Open the app on the Mac, then try again."
            }
            guard !app.isHidden else { return "Bring the app to the front, then try again." }
            guard let window = Self.frontWindow(of: app) else { return "This app has no standard window to move." }
            guard (Self.attribute(window, kAXMinimizedAttribute) as? Bool) != true,
                  (Self.attribute(window, "AXFullScreen") as? Bool) != true else {
                return "Restore the window or exit full screen, then try again."
            }
            var settable = DarwinBoolean(false)
            guard AXUIElementIsAttributeSettable(window, kAXPositionAttribute as CFString, &settable) == .success,
                  settable.boolValue, let frame = Self.frame(of: window) else {
                return "This window can’t be moved by CmdPalm."
            }
            let screens = DispatchQueue.main.sync { Self.screens() }
            guard let target = screens.first(where: { $0.info.id == displayID }) else {
                return "That display is no longer connected. Choose an available display."
            }
            if let index = Self.currentDisplayIndex(for: frame, in: screens.map(\.bounds)),
               screens[index].info.id == displayID {
                return "The window is already on that display."
            }
            var position = Self.centeredPosition(for: frame.size, in: target.usable)
            guard let value = AXValueCreate(.cgPoint, &position) else { return "Couldn’t calculate the window position." }
            guard reference.host?.canMoveWindow(session: session) == true else {
                return "Control was paused or Accessibility is unavailable."
            }
            guard AXUIElementSetAttributeValue(window, kAXPositionAttribute as CFString, value) == .success else {
                return "The app couldn’t move this window. Bring it to the front and try again."
            }
            return nil
        }
    }

    static func centeredPosition(for size: CGSize, in area: CGRect) -> CGPoint {
        CGPoint(x: area.minX + max(0, (area.width - size.width) / 2), y: area.minY + max(0, (area.height - size.height) / 2))
    }

    static func currentDisplayIndex(for frame: CGRect, in bounds: [CGRect]) -> Int? {
        bounds.enumerated().compactMap { index, display -> (index: Int, area: CGFloat)? in
            let overlap = frame.intersection(display)
            guard !overlap.isEmpty else { return nil }
            return (index, overlap.width * overlap.height)
        }.max { $0.area < $1.area }?.index
    }

    @MainActor private static func screens() -> [Screen] {
        NSScreen.screens.compactMap { screen in
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return nil }
            let display = number.uint32Value
            guard CGDisplayMirrorsDisplay(display) == kCGNullDirectDisplay,
                  let id = DisplayService.identifier(display) else { return nil }
            let bounds = CGDisplayBounds(display)
            let visible = screen.visibleFrame
            // Accessibility and Core Graphics use the top-left corner.
            let usable = CGRect(
                x: bounds.minX + visible.minX - screen.frame.minX,
                y: bounds.minY + screen.frame.maxY - visible.maxY,
                width: visible.width,
                height: visible.height
            )
            let info = DisplayInfo(
                id: id, name: screen.localizedName, width: UInt32(clamping: CGDisplayPixelsWide(display)),
                height: UInt32(clamping: CGDisplayPixelsHigh(display)), main: display == CGMainDisplayID()
            )
            return Screen(info: info, bounds: bounds, usable: usable)
        }
    }

    private static func application(id: String) -> NSRunningApplication? {
        guard id != Bundle.main.bundleIdentifier else { return nil }
        let apps = NSRunningApplication.runningApplications(withBundleIdentifier: id).filter { !$0.isTerminated }
        return apps.first(where: \.isActive) ?? apps.first
    }

    private static func frontWindow(of application: NSRunningApplication) -> AXUIElement? {
        let app = AXUIElementCreateApplication(application.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.5)
        for key in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
            if let value = attribute(app, key), CFGetTypeID(value) == AXUIElementGetTypeID() {
                let window = value as! AXUIElement
                if isStandard(window) { return window }
            }
        }
        let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
        return windows.first { isStandard($0) && (attribute($0, kAXMinimizedAttribute) as? Bool) != true }
    }

    private static func isStandard(_ window: AXUIElement) -> Bool {
        guard (attribute(window, kAXRoleAttribute) as? String) == kAXWindowRole else { return false }
        let subrole = attribute(window, kAXSubroleAttribute) as? String
        return subrole == nil || subrole == kAXStandardWindowSubrole
    }

    private static func frame(of window: AXUIElement) -> CGRect? {
        guard let origin = attribute(window, kAXPositionAttribute), CFGetTypeID(origin) == AXValueGetTypeID(),
              let extent = attribute(window, kAXSizeAttribute), CFGetTypeID(extent) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(origin as! AXValue, .cgPoint, &point), AXValueGetValue(extent as! AXValue, .cgSize, &size),
              point.x.isFinite, point.y.isFinite, size.width.isFinite, size.height.isFinite,
              size.width > 0, size.height > 0 else { return nil }
        return CGRect(origin: point, size: size)
    }

    private static func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
        return value
    }
}
