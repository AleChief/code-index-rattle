<?php
$a = fn () => exit(1);
exit(1);
exit (2);
exit/* c */(3);
exit;
exit();
$b = $x or exit(4);
$b = $x ?? exit(5);
$b = $x ? exit(6) : die(7);
f(exit(8), die(9));
die(10); die; die(); $c || die("x" . f(1));
$c = fn () => die(1);
$c = fn () => print(1);
$m = match(1) { 1 => exit(1), default => exit };
return exit(5);
if (exit(1)) { }
[exit(1), exit(2)];
$x = exit(3);
{ exit(1); }
if ($a) exit(2);
if ($a) { exit(3); } else exit(4);
if ($a): exit(5); endif;
foreach ($a as $b) exit(6);
switch ($a) { case 1: exit(7); default: exit(8); }
while (1) exit(9);
do exit(10); while (1);
lab: exit(11);
exit(12) ?>
<?php exit(13) ?>
<?= exit(14) ?>
<?php
function f() { exit(15); }
$g = function () { exit(16); };
exit("a" . f(19));
@exit(20);
print exit(21);
echo exit(22);
throw exit(23);
!exit(24);
(exit(25));
$z[exit(26)] = 1;
Exit(27);
EXIT(28);
$c = fn () => Exit(29);
$a and exit(30);
$b = $x or f(4);
$b = $x and f(4);
$b = $x xor f(4);
$b = ($x or f(4));
$b = f($x or 2);
$b = $x || f(4);
$a->b = $x or die();
$a->b = include 'x' or die();
$b = $x ?: 1;
$b = $c = $x;
$b = $c = $x or 1;
$b .= $x;
$b = function () { $x = 1 or 2; };
!$b = 1;
@$b = 1;
$o->{A::B}();
$o->{A::class}();
$o->{$a::$b}();
$o->{A::b()}();
$o->{B}();
$o->{$b}();
$o->{"x"}();
$o->{$a->b}();
$o->{$a::B}();
$o::{A::B}();
$x = ( // c
string) (clone $v)
 ->x();
$x = (string /* d */ )
(clone $v)->x();
$x = ( int ) ($v)
 ->x();
$x = (string)
 $v->x();
$x = ! ($v)
 ->x();
$x = (object)
 ['a'];
$x = ( array /* f */ )
 ($v)->x();
$x = (T)
 ($v)->x();
$x = (T)($v);
$x = (binary)
 ($v)->x();
$x = (A::B)(1);
$x = (A::$b)(1);
$x = ($a->b)(1);
$x = (A::b())(1);
$x = [A::class, 'x'](1);
$x = $a['x'](1)->y();
$c // d
 /* e */ = /** f */ g(1);
class /* a */ A /* b */ extends # c
 B { /** doc */
 # e
 public /* s */ function // t
 f /* u */ (/* v */ int $x /* w */ = 1) : /* y */ int { return $this // z
 ->g /* q */ (1); } }
