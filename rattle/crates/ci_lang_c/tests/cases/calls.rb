def a = names.keys
def b = with(v: k(1))
def c = x.y[1]
def d = foo { k 2 }
def e = foo.bar(1).baz do |x| x.y end
def f = (foo.bar)
def g = a.b + 1
def h = a.b if c.d
class self.class::T < R; end
class ::X; end
alias :a? :b?
# doc
def i; end
alias a? b!
alias == eql?
undef x, y
q(<<~A).g { |r| r.z }
  body #{r.z}
A
  .tr do |x|
    1
  end
q(<<~A, <<~B)
 a
A
 b #{k 3}
B
# doc2
def j; end
z = <<~A
 a
A
x.y <<~A
 a
A
foo +1
foo ~1
foo ..2
x<<FOO
x << foo
x = [foo, *bar, **baz, &blk]
foo a: 1, "b": 2, if: 3
foo if: 3
puts foo ? bar : baz
puts(foo ? bar(1) : baz(2))
return if foo bar
return foo unless x
yield if x
a = if foo then bar 1 else 2 end
b = case x when 1 then 2 end
foo.each do |a, (b, c), d = k(4)| end
foo.each { |a, b| a b }
foo do |x|
  # doc3
  def k; end
  # doc4
  def l; end
end
if foo
  # doc5
  def m; end
else
  # doc6
  def n; end
end
begin
  # doc7
  def o; end
end
foo % 2
foo %w[a]
foo.bar /x/
@x / 2
x = y / z / 2
foo.bar = k 5
A::B x
A::B { }
A::B do end
A::B.new 1
super.foo
self.class.foo
foo [1].map
{ "a" => foo(1) }.each
->(a, b = k(6)) { a 1 }.()
-> x, y { x 1 }
-> x do x 1 end
p(-> { })
foo.()
foo::()
x ? 'a' : 'b'
%(a #{k 7} (b)) + %q(#{k 8})
:"a#{k 9}"
/a#{k 10}/i.x
`ls #{k 11}`
?a.x
foo&.bar = 1
raise Foo, "x" unless a and b
while a = foo do end
a = b = foo
a, b = b, a if x
foo; b = 1; c = 2
(d = 1)
e = 1 rescue 2
A::C = 1
$x = 1
@x, @y = 1, 2
f = foo a do k 12 end
__END__
def zz; end
