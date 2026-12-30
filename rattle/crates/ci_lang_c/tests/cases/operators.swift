func f() {
    a + k(1)
    a - k(6)
    x = -k(7)
    x = !k(8)
    !k(9)
    -k(10)
    foo(k(11) + k(12))
    let x = k(13) + k(14)
    if k(15) == k(16) && k(17) { }
    return k(18) ?? k(19)
}
func f() {
    let a = x + k1(1)
    let b = x + k2(1).y2(2)
    let c = x + p.k3(1)
    let d = x + p.k4 { 1 }
    let e = x + k5 { 1 }
    let h = m1(1) + m2(2) + m3(3)
}
func g() {
    let a = x == k1(1)
    let d = x == p.k4(1) { 2 }
    let j = x ... k11(3)
    let j = x ..< k12(3)
    let k = x as? k13(3)
    let l = x == y + k14(3)
    let m = x == y + p.k15(3)
    let n = x || k16(3)
}
func h() {
    let a = !k1(1)
    let b = !p.k2(1)
    let c = !p.k3 { 1 }
    let d = !k4 { 1 }
    let e = -k5(1)
    let f = -k6(1).y(2)
    let g = ~k7(1)
    foo(&k8[1])
    foo(&p.k9[1])
    foo(&k10[1].z)
    let i = !k11[1].isEmpty
    let i = try !k12(1)
    let i = try k13(1)
    let i = await k14(1)
    let i = !(k15(1))
    let i = x + (k16(1))
    let i = x + [k17(1)]
    let i = x + "\(k18(1))"
    x += k19(1)
    x = k20(1) - 1
    x = 2 & k23(1)
    x = 2 | k24(1)
    x = 2 << k25(1)
    x = 2 &+ k26(1)
}
func i() {
    return x
        + p.k1(1)
        .k2(2)
    foo(a: 1
        + p.k3(1), p.k4(2) +
        p.k5(3))
    let a = p.k6(1) +
        p.k7(2).k8(3)
        + p.k9(4)
    let b = p == 1 +
        p.k10(2)
    let c = p &&
        p.k11(2)
    let d = [1] +
        k12(1)
    let e = "a" + p.k13(1) { 1 }
    let g = x +
        p[1]
    let h = x +
        k14[1].z(1)
    let h = q ? x : y +
        p.k15(1)
}
func f() {
}
func g() {
    let a = 1 + await k1(1)
    let a = 1 + try k2(1)
    let a = x - -k3(1)
    let a = x - (-k4(1).y(1))
    let a = x ==
       p.k5(1)
    let a = x ==
       p.k6(1) { 1 }
    let a = x <
       p.k7(1).z(2)
    let a = x +
       -p.k8(1)
    let a = x +
       [1].k9(1)
    let a = x +
       "a".k10(1)
    let a = x +
       (y).k11(1)
    let a = x +
       self.k12(1)
    let a = x +
       y![1].k13(1)
    let a = x.y() * z +
       p.k15(1)
    let a = x is k16(1)
    let a = x as k17(1)
    let a = x as! k18(1).y(1)
    foo(a: -1, b: k19(1), -k20(1))
    let a = [-k21(1), -p.k22(1)]
    let a = x + y ? k23(1) : k24(2)
    let a = x &&
       y + p.k25(1)
    let a = x +
       Foo<Int>(1).k26(1)
    let a = -1.k27(1)
    let a = x + { 1 }()
    let a = x -
       .k28(1)
    let a = x ??
       p.k29(1)
}
func h() {
    if !k1(1) { }
    if x, !k2(1) { }
    if x + k3(1) == 2 { }
    if x == p.k4 { }
    guard !p.k5(1) else { }
    return !k6(1)
}
