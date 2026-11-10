import Foundation
import ApplicationServices
import CoreGraphics

// Private SkyLight / ApplicationServices declaration to map AXUIElement to CGWindowID.
@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ wid: UnsafeMutablePointer<CGWindowID>) -> AXError

public enum AccessibilityBridge {
    /// Extracts the underlying `CGWindowID` from an `AXUIElement`.
    public static func getWindowID(from element: AXUIElement) -> CGWindowID? {
        var wid: CGWindowID = 0
        let status = _AXUIElementGetWindow(element, &wid)
        return status == .success && wid != 0 ? wid : nil
    }

    /// Reads a string attribute from an AX element.
    public static func getStringAttribute(_ attribute: CFString, from element: AXUIElement) -> String? {
        var value: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, attribute, &value)
        guard result == .success, let str = value as? String else {
            return nil
        }
        return str
    }

    /// Reads a boolean attribute from an AX element.
    public static func getBoolAttribute(_ attribute: CFString, from element: AXUIElement) -> Bool? {
        var value: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, attribute, &value)
        guard result == .success, let boolVal = value as? Bool else {
            return nil
        }
        return boolVal
    }

    /// Reads an array of AXUIElements from an AX element (e.g. `kAXWindowsAttribute`).
    public static func getElementsAttribute(_ attribute: CFString, from element: AXUIElement) -> [AXUIElement] {
        var value: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, attribute, &value)
        guard result == .success, let array = value as? [AXUIElement] else {
            return []
        }
        return array
    }

    /// Reads a CGPoint from an AXValue attribute (e.g., `kAXPositionAttribute`).
    public static func getPointAttribute(_ attribute: CFString, from element: AXUIElement) -> CGPoint? {
        var value: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, attribute, &value)
        guard result == .success, let val = value, CFGetTypeID(val) == AXValueGetTypeID() else {
            return nil
        }
        let axValue = val as! AXValue
        guard AXValueGetType(axValue) == .cgPoint else {
            return nil
        }
        var point = CGPoint.zero
        guard AXValueGetValue(axValue, .cgPoint, &point) else {
            return nil
        }
        return point
    }

    /// Reads a CGSize from an AXValue attribute (e.g., `kAXSizeAttribute`, `kAXMinSizeAttribute`, `kAXMaxSizeAttribute`).
    public static func getSizeAttribute(_ attribute: CFString, from element: AXUIElement) -> CGSize? {
        var value: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, attribute, &value)
        guard result == .success, let val = value, CFGetTypeID(val) == AXValueGetTypeID() else {
            return nil
        }
        let axValue = val as! AXValue
        guard AXValueGetType(axValue) == .cgSize else {
            return nil
        }
        var size = CGSize.zero
        guard AXValueGetValue(axValue, .cgSize, &size) else {
            return nil
        }
        return size
    }

    /// Sets a CGPoint attribute on an AX element (e.g. moving a window via `kAXPositionAttribute`).
    public static func setPointAttribute(_ attribute: CFString, value: CGPoint, on element: AXUIElement) throws {
        var point = value
        guard let axVal = AXValueCreate(.cgPoint, &point) else {
            throw SpoolError.invalidValueType
        }
        let error = AXUIElementSetAttributeValue(element, attribute, axVal)
        guard error == .success else {
            throw SpoolError.cannotSetAttribute(attribute: attribute as String, code: error.rawValue)
        }
    }

    /// Sets a CGSize attribute on an AX element (e.g. resizing a window via `kAXSizeAttribute`).
    public static func setSizeAttribute(_ attribute: CFString, value: CGSize, on element: AXUIElement) throws {
        var size = value
        guard let axVal = AXValueCreate(.cgSize, &size) else {
            throw SpoolError.invalidValueType
        }
        let error = AXUIElementSetAttributeValue(element, attribute, axVal)
        guard error == .success else {
            throw SpoolError.cannotSetAttribute(attribute: attribute as String, code: error.rawValue)
        }
    }

    /// Checks if an attribute is settable on an AX element.
    public static func isSettable(_ attribute: CFString, on element: AXUIElement) -> Bool {
        var settable: DarwinBoolean = false
        let error = AXUIElementIsAttributeSettable(element, attribute, &settable)
        return error == .success && settable.boolValue
    }

    /// Returns the list of all attribute names supported by an AX element.
    public static func getAttributeNames(from element: AXUIElement) -> [String] {
        var names: CFArray?
        let result = AXUIElementCopyAttributeNames(element, &names)
        guard result == .success, let array = names as? [String] else {
            return []
        }
        return array
    }

    /// Performs an action on an AX element (e.g., `kAXRaiseAction`).
    public static func performAction(_ action: CFString, on element: AXUIElement) throws {
        let error = AXUIElementPerformAction(element, action)
        guard error == .success else {
            throw SpoolError.axError(code: error.rawValue, message: "Failed to perform action '\(action)'")
        }
    }
}
