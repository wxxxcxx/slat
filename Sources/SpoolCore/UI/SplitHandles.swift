import SpoolOS
import AppKit
import SpoolSettings

/// One visible Space's inputs for reconciling its split handles.
struct SplitHandleSpaceLayout {
    let spaceID: SpaceID
    let root: ContainerNode?
    let layouts: [UUID: Rect]
    let geometry: ScreenGeometry
}

/// The always-visible split-handle table: one window per `(Space, split node, adjacent gap)`.
///
/// A split node owns one orientation but can have several adjacent boundaries. The child index is therefore
/// part of the identity; keying only by split ID makes every later gap move the first handle and leaves all
/// earlier gaps without one.
///
/// Handles for invisible Spaces are ordered out but retained so switching back reuses the same windows. A
/// visible Space is reconciled completely on every pass, including clearing its handles when its tree is nil.
///
/// Spec: `.scratch/layout-core/spec.md` §5, `.scratch/split-handle-bounds/spec.md`.
@MainActor
final class SplitHandles {

    private struct HandleKey: Hashable {
        let spaceID: SpaceID
        let splitNodeID: UUID
        let leftChildIndex: Int
    }

    private var handles: [HandleKey: SplitHandleOverlay] = [:]
    private let makeHandle: (UUID, Int, SplitOrientation) -> SplitHandleOverlay

    /// Called on a ratio drag: (Space, split node, left child index, ratio delta, split rect).
    var onRatioDelta: ((SpaceID, UUID, Int, Double, Rect) -> Void)?
    var onDragStateChange: ((SpaceID, Bool) -> Void)?
    var onDragEnded: ((SpaceID) -> Void)?

    var handleCount: Int { handles.count }
    var visibleHandleCount: Int { handles.values.lazy.filter(\.isVisible).count }

    init(
        makeHandle: @escaping (UUID, Int, SplitOrientation) -> SplitHandleOverlay = {
            SplitHandleOverlay(
                splitNodeID: $0,
                leftChildIndex: $1,
                orientation: $2
            )
        }
    ) {
        self.makeHandle = makeHandle
    }

    /// Places every handle for the currently visible Spaces and disposes stale handles in those Spaces.
    ///
    /// Handles belonging to Spaces absent from `spaces` are hidden instead of destroyed, because those Spaces
    /// will need the same windows when the user switches back.
    func update(spaces: [SplitHandleSpaceLayout], config: LayoutConfig) {
        let visibleSpaceIDs = Set(spaces.map(\.spaceID))
        var activeKeys = Set<HandleKey>()

        for space in spaces {
            reconcile(space: space, config: config, activeKeys: &activeKeys)
        }

        removeStaleHandles(
            keys: handles.keys.filter { visibleSpaceIDs.contains($0.spaceID) && !activeKeys.contains($0) }
        )

        // A Space outside the visible set keeps its handles for reuse but must not leave one ordered in.
        for (key, handle) in handles where !visibleSpaceIDs.contains(key.spaceID) {
            handle.orderOut(nil)
        }
    }

    /// Fast path for a live ratio drag: update this Space without hiding handles owned by other visible Spaces.
    func update(space: SplitHandleSpaceLayout, config: LayoutConfig) {
        var activeKeys = Set<HandleKey>()
        reconcile(space: space, config: config, activeKeys: &activeKeys)
        removeStaleHandles(
            keys: handles.keys.filter { $0.spaceID == space.spaceID && !activeKeys.contains($0) }
        )
    }

    private func reconcile(
        space: SplitHandleSpaceLayout,
        config: LayoutConfig,
        activeKeys: inout Set<HandleKey>
    ) {
        let spaceID = space.spaceID
        guard let root = space.root else { return }

        func inspectNode(_ node: ContainerNode) {
            guard case .split(let splitNodeID, let orientation, let children, _) = node,
                  children.count > 1,
                  let parentRect = space.layouts[splitNodeID] else {
                return
            }

            for leftChildIndex in 0..<(children.count - 1) {
                let leftChild = children[leftChildIndex]
                let rightChild = children[leftChildIndex + 1]
                guard let leftRect = space.layouts[leftChild.id],
                      let rightRect = space.layouts[rightChild.id] else {
                    continue
                }

                let key = HandleKey(
                    spaceID: spaceID,
                    splitNodeID: splitNodeID,
                    leftChildIndex: leftChildIndex
                )
                activeKeys.insert(key)

                let handle = handles[key] ?? makeHandle(splitNodeID, leftChildIndex, orientation)
                handle.updateOrientation(orientation)
                handle.onRatioDelta = { [weak self] splitID, index, delta in
                    self?.onRatioDelta?(spaceID, splitID, index, delta, parentRect)
                }
                handle.onDragStateChange = { [weak self] dragging in
                    self?.onDragStateChange?(spaceID, dragging)
                }
                handle.onDragEnded = { [weak self] in
                    self?.onDragEnded?(spaceID)
                }

                let handleBounds = SplitHandleMetrics.bounds(
                    left: leftRect,
                    right: rightRect,
                    orientation: orientation,
                    gap: config.gap
                )
                handle.update(handleBounds: handleBounds, geometry: space.geometry)
                handles[key] = handle
            }

            for child in children {
                inspectNode(child)
            }
        }

        inspectNode(root)
    }

    private func removeStaleHandles(keys: [HandleKey]) {
        for key in keys {
            if let handle = handles.removeValue(forKey: key) {
                handle.cancelDragging()
                handle.orderOut(nil)
            }
        }
    }

    /// Orders every handle out of the display but keeps it, which is what the paused path does:
    /// re-enabling reuses the same handle windows.
    func hideAll() {
        for handle in handles.values {
            handle.cancelDragging()
            handle.orderOut(nil)
        }
    }

    /// Orders out and forgets every handle, used by `stop()`.
    func removeAll() {
        for handle in handles.values {
            handle.cancelDragging()
            handle.orderOut(nil)
        }
        handles.removeAll()
    }
}
