class A {
    /// doc first
    func a() {
        func b() {}
        /// doc local second
        func c() {}
        x = .foo(1)
        f(.bar(k(1)))
        foo[1] = 2
        $0[1]
        $0(1)
        self[2]
        foo!(1)
        foo?(1)
        foo?[1]
        a.b[1].c(2)
        "s".x()
        (a).y()
        a.b!.z()
        #file.w()
        switch x {
        case .c(k(1)): break
        case Foo.a(k(2)): break
        case k(3): break
        case foo.bar(4): break
        case let .d(x) where k(5): break
        case is Foo: break
        case .e(.f(1), "x"), .g(2): break
        case k(6)...k(7): break
        case (k(8), .h(1)): break
        case .some(let x)?: break
        }
        if case .a(k(11)) = k(12) { }
        for case .a(let x) in k(13) { }
        if x == foo { k(14) }
        if x, foo.bar { k(15) }
        while foo.bar { k(16) }
        switch foo.bar { default: k(17) }
        for x in foo.bar { k(18) }
        if foo.map({ k(19) }).x { }
        if foo.contains { $0 == k(20) } { }
        guard let x = y else { k(21) }
        let z = foo.bar { k(22) }
        var zz: Int { k(23) }
        var zzz: Foo = foo { didSet { k(24) } }
        let q = if x { k(25) } else { k(26) }
        return foo { k(27) }
    }
    var a: Foo { get { k(28) } set(x) { k(29) } }
    var b: Int { get async throws { k(30) } }
    var c = foo { willSet(v) { k(31) } }
    @Foo(bar: k(32)) var d: Int
    let e: (Int) -> Foo = foo
    enum E { case a(x: Int = k(33)), b = "x"; case c }
    @available(iOS 13, *)
    // plain
    func f() where T: X { }
    /// d1
    // d2
    func g(@Foo x: Int = 1, y: inout Int, z: @escaping (Int) -> Void, w: [Int: String] = [:], v: Int...) { }
    /// before if
    #if X
    func h() { }
    /// before endif
    #endif
    func i() -> some P & Q { }
    func j() -> (Int) async throws -> Int { }
    func k() -> Foo.Bar<Int>?
    { }
    func l() async { } /// trailing
    func m() { }
    static let shared: Foo = { k(34) }()
    override var n: Int { k(35) }
    subscript(x: Int) -> Int { k(36) }
    fileprivate(set) public var o: Int = k(37)
    open class func p() { }
    func + (l: A, r: A) -> A { }
    func `default`() { }
    init<T>(x: T) where T: X { }
    init!(y: Int) rethrows { }
}
extension [Int]: Foo { }
extension Array<Int> { }
class G<T: A & B>: H<T>.I, J & K, ~Copyable { }
struct V: View { var body: some View { VStack { Text("a").foo(1) } } }
prefix operator +++
infix operator >>>: Foo
precedencegroup Foo { higherThan: Bar }
func a() -> Foo { Foo { } }
let a: Int, b = 5
var c: Int = 5 { didSet { } }
private let d = foo
    .bar()
    ?? 5
let e = x
    ? 1
    : 2
let f = a +
    b; let g = 5
guard let h = 5 else { }
let (i, j): (Int, Int) = (1, 2)
let k = [
  1,
  2
]
let n = foo { x in
  x
}
@Foo var o = 5
let p = a
  && b
for q in 1...2 { let r = 1 }
foo { let s = 1 }
x = { let t = 1 }
_ = foo()
func f() {
    let a = Foo<Int>.bar(1)
    Foo<Int>.bar(2)
    return Foo<Int>.bar(3).baz(4)
}
func g() {
    Foo<Int>.bar(5)
}
func h() { x(Foo<Int>.bar(6), Foo<A, B>.c.d(7)); Foo<Int>.init(8); Foo<Int>(9).b(1) ; Foo<Int> { 1 } }
func j() { a.b<Int>.c(1) }
func k() { [Int].init(1); [Int]().c(2); [1].d(3) }
func l() { [Foo<Int>].e(1) }
actor Q { nonisolated(unsafe) var x = 1; func p() async { await actor.foo(); any(of: 1); let e: any Foo = x() } }
let s = Foo<A, B> { x in 1 }
open class O { public private(set) lazy var a = 1; open func z(any x: some P) -> any Q { } }
