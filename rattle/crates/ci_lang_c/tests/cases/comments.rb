class # a
  A # b
  def # c
    f1(a, # e
     b)
    g a, # f
      b
  end
  def self # g
    .f2; end
  def self. # h
    f3() end
  def \
    f4 a, b
    x = a \
      .b
    y = a # c
      # d
      .b 1, # z
      2
    a &.
      b
    a::
      b
    a::B # t
      .c
  end
  # doc
=begin
 doc2
=end
  def f5 = # i
    g(1)
  # doc of f6

  def f6 = begin # j
    g 1
  end
  alias # k
    f7 f6
  alias f8 \
    f6
  undef # l
    f7
  private # m
  def f9; end
  private \
  def f10; end
end
module \
  B::
  C
end
class # n
  << self # o
  def f11; end
end
class D < # p
  E
  def f12; end
end
def (a.b) # q
  .f13; end
if # r
  a b
  c
elsif # s
  d
  e
end
x = [ # t
  1, # u
  f(2) # v
]
f(# w
  1)
f x, # y
  y do # z
  g
end
return # a
f 1
x = # b
  y
x = \
  f 1
z = case # c
    f 1
    when # d
      2 then 3
    end
a.require(b.require(:c)).require(:d)
a.require(:a, b.require(:c))
require(:x).require(:y).load(:z)
a(require(:b)).require(:c)
a && b [1]
a && b -1
a && b *c
a && b &c
a && b::C
a + b [1]
a == b [1]
a = b [1]
a += b [1]
a ||= b [1]
a ? b [1] : 2
a ? 1 : b [1]
[b [1]]
[a, b [1]]
{a: b [1]}
{:a => b [1]}
f(b [1])
f(a, b [1])
f(b [1], a)
f b [1]
f a, b [1]
f a: b [1]
f :a => b [1]
!b [1]
not b [1]
return b [1]
return a, b [1]
a and b [1]
if b [1] then c end
if a && b [1] then c end
a.b [1]
x && a.b [1]
x && a.b(1) [1]
a if b [1]
a if x && b [1]
"#{b [1]}"
(b [1])
(a; b [1])
a..b [1]
f(*b [1])
f(&b [1])
a, c = b [1]
x = a && b [1]
p b [1] do 2 end
a && !b [1]
a && b.c [1]
a && b[1] [2]
a << b [1]
a && b ? c : d
a && b /1
a && b %w(1)
a && b <<X
yield b [1]
super b [1]
a rescue b [1]
a { |x| b [1] }
while b [1] do c end
case b [1] when c [1] then d [1] end
def f(a = b [1]) end
def f = b [1]
@a = b [1]
raise a unless x == b [1]
a <=> b -1
