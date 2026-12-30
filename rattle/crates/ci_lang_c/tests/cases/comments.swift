// Комментарии и переводы строк в неудобных местах.

public
/// c
enum A { case a }
public /* c */ func f() {}
package /** c */ func g() {}
open /** c */ class H {}
final
/// d
class I {}
@objc
/// d
class J {
  @available(iOS 1, *) /// e
  public func k() {}
  static
  /** f */
  func l() {}
}
func a() {
  for (v, e)

  in cases {
    f(v)
  }
  for x
  in cases { f(x) }
  for x in
  cases { f(x) }
  for x in cases
  { f(x) }
  for case let (a, b)?
  in items() { f(a) }
}
func t() throws {
  try // c
  client.close().wait()
  try client
    .close().wait()
  try await
  X(1).connect(2)
  try await X(1)
   .connect(2)
  try
  foo(1)
  try? // c
  foo.bar(1)
  try!
  foo.bar(1)
  await
  foo.bar(1).z()
  let x = try // c
  client.close().wait()
}
func u() {
  try
  (a).b()
  try
  [a].b()
  try
  "s".b()
  try
  (a, b).c().d()
  try
  a!.b()
  try
  a?.b!.c()
  try
  a + b.c().d()
  try await
  a.b().c().d().e()
  try
  { 1 }().f()
  try
  a.b[1].c()
  try
  a.b { 1 }.c()
  try
  a.0.b()
  try
  .a().b()
  try
  A<Int>().b()
  try
  A<Int>.b().c()
  try
  a().b.c.d()
  try
  a()
    .b()
  try
  -a().b()
  try
  !a.b().c()
  x == try
  a().b()
  x = try
  a().b()
  try
  a() + b().c()
  try
  a() == b().c()
}
func b() {
  x == try b() { 1 }
  x ?? (try b().d()) { 1 }
  if x == (try b().c { 1 }) { d() }
  guard let x = try b().c({ e() }) else { d() }
  return try b().c { d() }
}
func w() {
  let y = b
   & c.d(1)
  if let z = b
   , c.d {
    e(1)
  }
  if b
   < c {
    e(2)
  }
  if b
   ^ c {
    e(3)
  }
  if b is X
   , c { e(4) }
  while b
   % 2 == c { e(5) }
  if b
   is X { e(6) }
  if b
   | c { e(7) }
  if b
   > c { e(8) }
}
class N: A
 , B {
  func h() {}
}
