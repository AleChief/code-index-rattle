<!DOCTYPE html>
<?php
/**
 * File doc
 */
declare(strict_types=1);
namespace App\Models;
use A\B;
use A\C as D, E;
use function F\g;
use G\{H, I as J};
use const X\Y;
require_once __DIR__ . '/x.php';
include('y.php');
$z = require k('z.php');
/** Doc class */
#[Attr(1)]
abstract class C extends Base implements I1, \N\I2
{
    use T1, T2 { T1::foo insteadof T2; }
    const A = k(1);
    public static ?int $x = 1;
    /** Doc method */
    public function __construct(private int $a = 1, protected ?string $b = null) { parent::__construct($a); }
    /** doc2 */
    #[Attr(k(2))]
    final protected static function sf(int ...$x): ?static { return static::make($x); }
    // plain
    abstract public function ab(array $x = [1, 2]): int|string;
    function &ref() { $this->a->b()->c(1); $this?->d(); self::$inst->e(); $f($x); ($g)($y); $o->$m(); $o->{$n}(); Foo::{$z}(); }
}
interface I extends A, B { const X = 1; public function m(); }
trait T { function tm() { k(3); } }
enum Suit: string implements HasLabel { case A = 'a'; public function label(): string { return k(4); } }
final class F1 { }
readonly class F2 { }
function gen(int $n, &$ref, callable $c = null): \Generator { yield k(5); yield from k(6); }
/** closure */
$fn = function (int $a) use ($x): int { return k(7); };
$arrow = fn($x) => k(8);
$obj = new class(k(9)) extends Base { public function anon() { return k(10); } };
$obj2 = new Foo(k(11));
$a['b'] = k(12);
$a->b = 1;
[$p, $q] = k(13);
list($p, $q) = k(14);
$c .= 'x';
$x = $y = 5;
echo "str {$a->b(1)} ${c} $d[1] {$e[k(15)]}";
echo 'single \' {$a->b(1)}';
echo <<<EOT
heredoc {$a->h(1)} k(16)
  EOT;
echo <<<'NOW'
nowdoc {$a->h(1)} k(16)
NOW;
if ($x) { $inner = 1; function cond() { } } elseif (k(17)) {}
isset($x); empty($y); unset($z); exit(1); die('x'); print(1); print k(18);
array(1, k(19));
$x instanceof Foo;
match(true) { k(20) => k(21), default => k(22) };
eval('x');
?>
<b><?= k(23) ?></b>
<?php foreach ($a as $k => $v): ?>
 text k(24)
<?php endforeach; ?>
