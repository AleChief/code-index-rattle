func f() {
    a.b.c(1).d(2)
    foo?.bar?(1)
    foo { x in k(1) }
    foo(1) { k(2) }
    foo(1) { k(3) } onError: { k(4) }
    foo.map { $0.x() }.filter { _ in true }
    if foo() { }
    if foo(1), let y = bar(2) { }
    guard let z = foo(3) else { return bar() }
    while foo(4) { }
    for i in foo(5) where bar(6) { }
    switch foo(7) { case .a(let x): k(5) case let .b(y) where k(6): k(7) case .c(1): break default: k(8) }
    try foo(8)
    try? foo(9)
    await foo(10)
    try await foo(11)
    [Int](1)
    [Int]()
    [String: Int]()
    Foo<Int>()
    Foo<Int>(1)
    Foo<Int>.bar(1)
    Array<Foo>.init()
    foo[1](2)
    foo[k(9)]
    (foo)(1)
    (a.b)(1)
    { k(10) }()
    foo()()
    .foo(1)
    .init(1)
    \.foo
    \Foo.bar
    #selector(foo(_:))
    #file
    #expect(k(11))
    foo as? Bar
    self.foo(1)
    self(1)
    super.foo(2)
    Self.foo(3)
    `default`(1)
    a.`default`(1)
    a.0(1)
    foo() ? bar() : baz()
    let v = foo() ? bar(1) : baz(2)
    x = k(12)
    x += k(13)
    a ?? k(18)
    k(19) ?? k(20)
    foo(bar: k(21), k(22))
    foo(bar(_:baz:))
    return foo(23)
    throw foo(24)
    defer { k(25) }
    do { try k(26) } catch let e as Foo { k(27) } catch { k(28) }
    repeat { k(29) } while k(30)
    foo
        .bar()
        .baz { k(31) }
    print("a \(k(32)) \("n \(k(33))")")
    print("""
      a \(k(34))
      """)
    print(#"a \#(k(35)) \(k(36))"#)
    let c: (Int) -> Void = { a in k(37) }
    if #available(iOS 13, *) { k(38) }
    #if DEBUG
    k(39)
    #elseif os(Linux)
    k(40)
    #else
    k(41)
    #endif
    foo (1)
    foo
    (1)
    type(of: x)
    x.y = z.w()
    get { }
    foo.init()
    f(&x)
    f(x: 1).y
    f/x/2
    if case .a(let x) = foo(42) { }
    foo { (a: Int) -> Int in k(43) }
    foo { [weak self] a, b in k(44) }
    a.b { }
    Foo { }
    Foo.Bar()
    x is Foo
}
