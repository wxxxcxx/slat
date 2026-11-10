import SpoolKit
import AppKit

/// The two crash-safety flows: pull windows back from the previous run's parking spots, and put them
/// back on screen before quitting.
///
/// Both are "move a real window so the user can see it again", and neither needs the tree, the layer
/// or the focus owner: only window geometry. The collaborators are the managed-window set, because a
/// proxy existing is exactly the evidence that a window was parked offscreen — that is the state
/// graceful restore has to undo — and the read/write ports, because neither flow may touch a window
/// object directly.
///
/// Spec: `.scratch/space-isolation/spec.md` §5.5.
@MainActor
final class SafetyRestorer {

    private let managed: ManagedWindows
    private let desktop: DesktopReading
    private let writer: WindowWriting

    init(
        managed: ManagedWindows,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter()
    ) {
        self.managed = managed
        self.desktop = desktop
        self.writer = writer
    }

    /// Orphan Rescue: On startup, restores windows located offscreen from previous abnormal shutdowns.
    func orphanRescue() {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        let allWindows = desktop.windows(filter: .standardVisible, on: nil)

        for facts in allWindows {
            guard let frame = desktop.window(facts.id)?.frame else { continue }
            let isOffscreen = (frame.x >= screenBounds.maxX - 5) ||
                              (frame.y >= screenBounds.maxY - 5) ||
                              (frame.maxX <= screenBounds.minX + 5)

            if isOffscreen {
                // Restore onto center of screen
                let rescueRect = Rect(
                    x: screenBounds.midX - 300,
                    y: screenBounds.midY - 200,
                    width: 600,
                    height: 400
                )
                try? writer.place(facts.id, at: rescueRect, clamping: true)
            }
        }
    }

    /// Graceful Restore: Moves all parked offscreen windows back into visible screen bounds on shutdown.
    func gracefulRestore() {
        let screenBounds = ScreenGeometry.target(in: desktop.displays()).visibleFrame
        for winID in managed.proxiedWindowIDs {
            let restoreRect = Rect(
                x: screenBounds.midX - 350,
                y: screenBounds.midY - 250,
                width: 700,
                height: 500
            )
            try? writer.place(winID, at: restoreRect, clamping: true)
        }
    }
}
