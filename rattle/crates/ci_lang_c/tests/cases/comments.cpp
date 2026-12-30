typedef /* a */ struct A { int x; } T;
/* n */ typedef struct B { int x; } T;
static /* b */ struct C { int x; } c;
const /* c */ /* d */ enum E { X } e;
static const // e
struct D { int x; } d;
int f(/* p */ struct P { int x; } p) { }
struct /* q */ Q { int x; };
void g(void) { static /* s */ struct S { int x; } s; /* t */ struct T1 { int x; } t; }
static /* w */ inline int h(void) { }
extern "C" /* x */ int k(void) { }
struct Out { /* i */ struct In { int x; } i; const /* j */ struct In2 { int x; } i2; };
sizeof(/* z */ struct Z { int x; });
__attribute__((x)) /* y */ struct Y { int x; } y;
template/* c */<class T>
// c1
T* L<T>::a() { }
template <class T> // c2
struct TA { int x; };
template <class T> /* c3 */ template <class U> /* c4 */ void f1() { }
extern "C" /* c5 */ { /* c6 */ int k1(void) { } }
namespace /* c7 */ a /* c8 */ { /* c9 */ class B1 { public: /* c10 */ int m() { } /* c11 */ }; }
template <> /* c14 */ class B4<int> { };
template <class T> requires A<T> /* c15 */ void f2() { }
class B5 { template <class T> /* c16 */ void f3() { } explicit /* c17 */ B5(int) { } virtual /* c18 */ ~B5() { } };
void f1() { long(a); }
void f2() { int(a); }
void f3() { unsigned(b) = 1; }
void f4() { int(b) = 1; }
void f5() { short(c), d; }
void f6() { int(c), d; }
void f7() { long (*p)(int); }
void f8() { int (*p)(int); }
void f9() { unsigned (*q)(long(z)); }
long (*p2)(int);
long (*p2)(int) = 0, x;
typedef long (*T3)(short);
using T4 = long (*)(short);
using T5 = long(short);
using T5 = int(short);
std::function<long(short)> fn;
void f17() { std::function<long(short)> fn; }
void f(long (*a)(int), short (&b)[3]) { }
struct A { long (*a)(int); short (b)(int); };
void f20() { return static_cast<long (*)(int)>(x); }
void f21() { x = (long (*)(int))y; }
void f22() { T t(short(a), long(b)); }
void f23() { T t(int(a), int(b)); }
void f24() { long(a)(1); long((b)); }
void f25() { long long(a); }
void f26() { long(*a) = 1; }
void f27() { long(&a) = b; }
void f28() { for (long(i) = 0; i < 1;) { } }
template <long(*F)(int)> void f29() { }
void f30() { new long(1); new (x) short(2); new unsigned long(3); }
void f31() { x = y ? long(1) : short(2), long(3); }
void h39() { explicit B(int) = default; }
void h41() { virtual ~B() = default; }
void h42() { int B() = default; }
void h48() { a.b() = 0; }
void h49() { if (x) b() = 0; }
void h52() { *b() = 0; }
void h53() { b() = 0, c = 1; }
void h54() { b(1) = 0; }
b() = 0;
B() = default;
B(int) = default;
A::B() = default;
A::B(const B&) = delete;
struct A { B() = 0; B(int) = 0; };
struct A { int operator "" /* c */ _x(int) { } };
int operator "" /* c */ _x(int) { }
int operator ""/* c */_x(int) { }
int operator "" _x(int) { }
int operator ""_x(int) { }
int operator /* c */ ""_x(int) { }
void h69() { new struct S4(1); new /* q */ struct S5 { }; }
int f() = 0;
void h71() { int f() = 0; }
~A() = 0;
void h76() { b(1) = 0; }
void h77() { b(k(1)) = 0; }
void h78() { b(x.y) = 0; }
void h80() { b() = 00; }
void h81() { b() = 0x0; }
void h82() { b() = 0u; }
b(x) = 0;
void h86() { b(*x) = 0; }
void h87() { b(&x) = 0; }
void h90() { switch (a) { case 1: b() = 0; } }
void h91() { l: b() = 0; }
