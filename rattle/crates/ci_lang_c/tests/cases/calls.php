<?php
$this->{$m->getName()}();
$this->{$this->rel}();
$this->{Str::camel($k)}();
$this->{'a' . $b}();
$this->{f($x)}();
f($x)($y);
defer()->first()();
$this->u->bindTo($t, static::class)($z);
(static::$q)();
static::$q();
($this->f::failed())($r);
if ($a) { b(); }
(new Foo)->handle(1);
(new Foo(k(1)))->handle(2);
new Foo(3)->bar(1);
$x = new Foo;
$z = new class { use T1; function f() { $g = function () use ($q) { }; } };
class A { use T2; }
if ($a): $b = k(1); else: $c = 1; endif;
if ($a) $d = 1; else $e = 1;
foreach ($x as $y) $f = 1;
$arr[] = [1];
A::$b = 1;
@$g = 1;
$h ??= 1;
$i = &$j;
{ $k = 1; }
switch ($x) { case 1: $l = 1; }
echo $m = 1;
($n = 1);
return $o = 1;
lbl: $p = 1;
$q = 1 ?> x <?php $r = 2; $s = include 'a.php';
#[A(k(2))] function at() {}
fn&($x) => k(3);
static fn() => k(4);
static function() { k(5); };
abstract class AA { abstract function x(); }
if (!function_exists('q')) { /** d */ function q() { static $a = 1; return array_map(function ($x) { return z($x); }, []); } }
goto lbl;
$a = <<<"X"
 a {$b->c(1)} $d->e(1) ${f}
 X . k(7);
$q = "a" . 'b\\' . "\"" . "{$a['x']->y()}";
$s = `ls {$a->b()}`;
