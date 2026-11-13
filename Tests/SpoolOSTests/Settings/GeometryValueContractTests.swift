import Testing
import CoreGraphics
import SpoolSettings

/// Geometry lives in `SpoolSettings` so configuration values and system-port signatures
/// can share the same types. Its authoritative tests live here, beside that value contract.
@Suite("SpoolSettings geometry value contracts")
struct GeometryValueContractTests {

    @Test("Point, Size and Rect preserve their value and CoreGraphics bridge contract")
    func geometryValueContract() {
        let point = Point(x: 10, y: 20)
        let size = Size(width: 800, height: 600)
        let rect = Rect(origin: point, size: size)

        #expect(point.cgPoint == CGPoint(x: 10, y: 20))
        #expect(size.cgSize == CGSize(width: 800, height: 600))
        #expect(Rect(CGRect(x: 10, y: 20, width: 800, height: 600)) == rect)
        #expect(rect.minX == 10)
        #expect(rect.minY == 20)
        #expect(rect.midX == 410)
        #expect(rect.midY == 320)
        #expect(rect.maxX == 810)
        #expect(rect.maxY == 620)
        #expect(rect.contains(Point(x: 100, y: 100)))
        #expect(!rect.contains(Point(x: 5, y: 5)))
        #expect(rect.intersects(Rect(x: 500, y: 500, width: 400, height: 400)))
        #expect(!rect.intersects(Rect(x: 1000, y: 1000, width: 100, height: 100)))
        #expect(Size(width: -10, height: -20) == Size.zero)
    }
}
