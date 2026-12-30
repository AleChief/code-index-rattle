# frozen
require 'a'
require_relative "b/c"
load File.join("x", 'y')
# doc a
# doc b

class A::B < C::D.new(k(1)) # trailing
  def first(a, b = k(2), *c, d: 1, &e)
    a.b.c(1).d x, y
    foo bar.baz z do |q| q.r end.s
  end
  # second doc
  # more
  def self.second; k 3; end
  private def third(x) = k(4) + x
  def <=>(o) = 1
  def []=(a, b); end
  def name=(v); @v = v; end
  def +(o) end
  attr_reader :a, :b
  X = 1
  class << self
    def s1() super(1); super 2; super; end
  end
end
x = 5 # tr
# d
def top a, b = 1
  prepare
  prepare()
  prep?
  prep!
  @a.b = c.d
  @a.b += 1
  a::B
  a::b
  a::B(1)
  A::B::C
  a.()
  a&.b&.c
  a.+ 1
  a[1].b
  [1, 2].map { |x| x.y }.z
  { a: 1 }.each { }
  "str #{k(5)}".upcase
  %w[a b].join ','
  -> (x) { k(6) }.call
  lambda { k 7 }
  yield k(8)
  return k 9 if k 10
  foo -1
  foo - 1
  foo [1]
  foo[1]
  foo *x
  foo * x
  foo &blk
  foo & blk
  foo /re/
  foo / 2
  foo :sym
  foo ? 1 : 2
  foo ::Bar
  foo {}
  foo (1)
  foo !x
  @x -1
  not k(11)
  defined?(k(12))
end
p <<~EOS, 1
  heredoc #{k(13)} def x
EOS
if y = 1 then z = 2 end
a, b = 1, 2
q = foo { w = 1 }
r = -> { w = 1 }
*a, (b, c) = [1]
h ||= i = 1
puts j = 1
A = Struct.new(:a) do
  def m; end
end
x = foo rescue nil
x.y = 3
x[1] = 4
case k 14
when k(15) then k(16)
in Foo(x) then 1
end
case x
in {a: Foo(b)} if k(17) then k 18
in [Integer => c, *]
  1
end
while k 19 do k 20 end
until x do k 21 end
for i in k(22) do k 23 end
begin; k 24; rescue Foo => e; k 25; ensure k 26 end while k 27
module M; end
