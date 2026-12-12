import AppKit

/// A single click-through ring, even when several devices ask at once.
@MainActor
final class PointerLocator {
    static let shared = PointerLocator()
    let panel: NSPanel
    private let ring = PointerRing()
    private var pulse: Task<Void, Never>?

    init() {
        panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 176, height: 176),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle, .stationary]
        panel.animationBehavior = .none
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.contentView = ring
    }

    func show() {
        pulse?.cancel()
        let start = ContinuousClock.now
        let reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        center(on: NSEvent.mouseLocation)
        ring.radius = reduceMotion ? 36 : 78
        panel.alphaValue = 1
        panel.orderFrontRegardless()

        // Follow movement only while visible. No event monitor or screen capture.
        pulse = Task {
            while !Task.isCancelled {
                let elapsed = start.duration(to: .now) / .seconds(1)
                if elapsed >= 1.3 {
                    panel.orderOut(nil)
                    return
                }
                center(on: NSEvent.mouseLocation)
                if !reduceMotion {
                    let remaining = max(0, 1 - elapsed / 0.4)
                    ring.radius = 36 + 42 * remaining * remaining
                }
                if elapsed > 1 { panel.alphaValue = (1.3 - elapsed) / 0.3 }
                try? await Task.sleep(for: .milliseconds(16))
            }
        }
    }

    // NSEvent and NSPanel share global AppKit coordinates, including displays
    // to the left of or below the primary display.
    func center(on point: NSPoint) {
        let frame = panel.frame
        let origin = NSPoint(x: point.x - frame.width / 2, y: point.y - frame.height / 2)
        if origin != frame.origin { panel.setFrameOrigin(origin) }
    }
}

private final class PointerRing: NSView {
    var radius: CGFloat = 36 {
        didSet { if radius != oldValue { needsDisplay = true } }
    }

    override func draw(_ dirtyRect: NSRect) {
        NSGraphicsContext.current?.cgContext.clear(bounds)
        let circle = NSBezierPath(ovalIn: bounds.insetBy(dx: bounds.midX - radius, dy: bounds.midY - radius))
        // Contrasting edges keep the orange visible on both light and dark content.
        for (width, color) in [(12.0, NSColor.black.withAlphaComponent(0.75)), (9.0, NSColor.white), (6.0, NSColor.systemOrange)] {
            color.setStroke()
            circle.lineWidth = width
            circle.stroke()
        }
    }
}
