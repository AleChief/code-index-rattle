#include <a.h> /* c */ 
struct A { int x; };
#include <b.h> 
/* d1 */
struct B { int x; };
#include <b.h> /* c */ 
/* d2 */
struct C { int x; };
#define X 1 /* c */ 


/* d3 */ 
/* d4 */
struct D { int x; };
#define X /* c */ 
/* d5 */
int f(void) { }
#define X 1 /* c */
/* d6 */
int g(void) { }
#undef X /* c */ 
/* d7 */
int h(void) { }
#pragma a /* c */ 
/* d8 */
int i(void) { }
#define X(a) a /* c */ 
// d9
int j(void) { }
#include <b.h> // c
/* d10 */
int k(void) { }
#include <b.h> /* c */ // c 
/* d11 */
int l(void) { }
#if A /* c */ 
// d13
int n(void) { }
#elif B /* c */ 
// d14
int o(void) { }
#endif /* c */ 
// d15
int p(void) { }
#error x /* c */ 
// d16
int q(void) { }
#include <b.h> /* c */ 
/* d17 */ int r(void) { }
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
#define A1 
#include <a1>
#define A2 /* c */ 

#include <a2>
#define A3 /* c */
#include <a3>
#define A4(x) 
#include <a4>
#define A5(x) /* c */ 
int f5(void) { k(1); }
#define A6 1 
#include <a6>
#define A7 1 /* c */ 
#include <a7>
#undef A8 /* c */ 
#include <a8>
#pragma 
#include <a9>
#pragma once /* c */ 
#include <a10>
#define A11 

// c
#include <a11>
#define A12 
// c 
// d

#include <a12>
#define A13 
#include <a13> /* c */ 
// e
int g_(void) { }
#define A14 

int h_(void) { return k(2); }
int i_(void) { return k(3); }

#include <a16> 

#include <a17>
#include <a18> 

int l_(void) { }
#define A19 	
#define A20 
#include <a20>
void z() {
  g10((f.d)()); g11((f->d)(1)); g12((d)()); g13((a.b)(1, 2)); g14((*d)()); g15((a[1])()); (f.d)(); (f.d)(1); x = (f.d)(2); if ((f.d)()) { }
  (f->d)(3); ((f->d))(3); ((d))(4); (f()->d)(5); (f->a[1])(6); (a + b.c)(7); (a, b.c)(8); (&d)(9); (*f->d)(10); (f->a.b)(x)(11); (int)(12); (f.d)(13)->e(14); (a[1].d)(15);
  !(f.d)(16); return (f.d)(17);
}
int x = (f.d)(18);
void h() { a = (W)(unsigned char)b[i]; a = (W)(int)b; a = (W)(char *)b; a = (W)(T)b; a = (W)(T)(b); a = (W)(const T *)b; a = (W)(struct S *)b; }
