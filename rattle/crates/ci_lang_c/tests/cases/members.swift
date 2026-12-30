// swift-tools-version:5.5
import Foundation
import struct Foundation.URL
@testable import A.B
@_exported import C

/// Doc a
// plain
/// Doc b
@available(iOS 13, *)
public final class Foo<T: X>: Base<T>, P1, @unchecked Sendable where T: Y {
    /// first doc
    @objc private weak var a: Int? = k(1)
    let b = k(2), c = k(3)
    static let shared = Foo()
    lazy var d: Int = { k(4) }()
    var e: Int { k(5) }
    var f: Int { get { return k(6) } set { k(7) } }
    var g: Int = 1 { didSet { k(8) } }
    /** doc multi */
    init?(a: Int, _ b: String = k(9), c d: Int...) throws { super.init(a: k(10)) }
    /* plain multi */
    convenience init() { self.init(a: 1) }
    deinit { k(11) }
    /// f doc

    /// f doc2
    func bar<U>(_ x: U, y: Int = 1) async throws -> [String: Int]? where U: Z { return k(12) }
    class func cf() {}
    static func == (l: Foo, r: Foo) -> Bool { l.x == r.x }
    subscript(i: Int) -> Int { get { k(13) } }
    enum E: String, Codable { case a = "x", b; case c(Int); func m() {} }
    struct S { }
    func nested() { func inner() { k(14) }; class L { func lf() {} } }
    @discardableResult func attr() -> some View { V() }
    func tup() -> (Int, String) { }
    func clo() -> (Int) -> Void { }
}
protocol Pr: A, B { associatedtype T; var x: Int { get }; func pf(a: Int) -> Int; init(x: Int); static func sf() }
extension Foo.Bar: Q where T == Int { func ext() {} }
extension Array where Element: X { }
actor Act { func af() {} }
indirect enum I { }
func top(_ a: Int) { }
let x = 5, xx = 6
var y: Int = k(15)
let (p, q) = k(16)
var z: Int { k(17) }
let cl = { (a: Int) in k(18) }
let str = "a \(k(19)) b"
if true { let w = 1 }
typealias TA = Int
struct St { var a = 1 }
