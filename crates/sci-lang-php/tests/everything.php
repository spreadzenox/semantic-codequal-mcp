<!DOCTYPE html>
<h1><?= $title ?></h1>
<?php if ($user): ?>
  <p>Hello <?= htmlspecialchars($user->name) ?></p>
<?php elseif ($guest): ?>
  <p>Guest</p>
<?php else: ?>
  <p>Nobody</p>
<?php endif; ?>
<?php foreach ($rows as $row): ?>
  <li><?= $row['label'] ?? '' ?></li>
<?php endforeach ?>
<?php
declare(strict_types=1);

namespace App\Service;

use App\Model\User;
use App\Model\{Post, Comment as Remark, Tag\Label};
use Exception;
use function App\Util\slug;
use const App\Util\LIMIT;
use Closure as Fn_, ArrayAccess;

const ONE = 1, TWO = self::class;

require_once __DIR__ . '/bootstrap.php';
require 'config.php';
$config = include "conf/{$env}.php";
include_once dirname(__FILE__) . '/x.php';

#[Attribute(Attribute::TARGET_CLASS | Attribute::IS_REPEATABLE), Other]
#[\JetBrains\PhpStorm\Pure]
final readonly class Route
{
    public function __construct(
        #[SensitiveParameter] private string $path,
        protected readonly ?array $methods = null,
        public int|string|null $id = 0,
        final public string $hooked { get => strtolower($this->hooked); },
    ) {
    }
}

interface Shape extends Countable, \IteratorAggregate
{
    const SIDES = 0;
    public function area(float $scale = 1.0): float;
    public string $label { get; }
}

trait Loud
{
    protected static ?self $instance = null;
    abstract public function volume(): int;
    public static function make(mixed ...$args): static
    {
        return static::$instance ??= new static(...$args);
    }
    private function shout() {}
}

abstract class Base implements Shape, \Stringable
{
    use Loud, Quiet {
        Loud::shout insteadof Quiet;
        Quiet::shout as protected whisper;
        make as private;
        volume as level;
    }
    use Plain;

    final public const string NAME = 'base', OTHER = "o";
    private const array LIST = [1, 2, 3];
    public $a = 1, $b;
    var $old;
    private static int $count = 0;
    public readonly (A&B)|null $dnf;
    public string $full {
        get { return $this->first . ' ' . $this->last; }
        set(string $value) { [$this->first, $this->last] = explode(' ', $value); }
    }
    public int $n = 0 { set => $value * 2; }

    public function __construct() { parent::__construct(); self::$count++; }
    public function __toString(): string { return self::NAME . static::class; }
    protected function &byRef(array &$items, ?callable $f = null): iterable { return $items; }
    public function never(): never { throw new \RuntimeException('no', previous: $this->last); }
}

enum Suit: string implements HasLabel
{
    use Loud;
    case Hearts = 'H';
    #[Deprecated] case Spades = 'S';
    const Wild = self::Spades;
    public static function default(): self { return self::Hearts; }
}

enum Status { case On; case Off; }

function &gen(int $n, &$out, string ...$rest): \Generator
{
    global $db, $$dynamic;
    static $calls = 0, $cache;
    yield;
    yield $n;
    $got = yield 'key' => $n;
    yield from other();
    for ($i = 0, $j = 10; $i < $n, $j > 0; $i++, --$j) {
        if ($i % 2 === 0) continue;
        elseif ($i == 7) break;
        else if ($i <> 9) { continue 1; }
        else $x = 1;
    }
    for (;;) { break; }
    for ($k = 0; $k < 3; $k++): echo $k; endfor;
    while ($row = next($db)) $rows[] = $row;
    while (true): break; endwhile;
    do { $n--; } while ($n > 0);
    foreach ($rows as $key => &$value) { $value .= '!'; }
    foreach ($rows as [$a, [, $b]]) echo $a, $b;
    foreach ($rows as ['id' => $id, 'n' => list($p, $q)]) {}
    foreach ($rows as $row);
    switch ($n) {
        case 1:
        case 2:
            echo 'few';
            break;
        case THREE; print('three'); break;
        default:
            echo 'many';
    }
    switch ($n): case 1: echo 1; endswitch;
    try {
        risky();
    } catch (FooException | \Bar\BazException $e) {
        log_it($e?->getPrevious()?->message);
    } catch (Exception) {
    } finally {
        cleanup();
    }
    goto done;
    done:
    { nested(); }
    unset($a, $b['x'], $this->y);
    return $out;
}

list($a, , $b) = [1, 2, 3];
[$a, $b] = [$b, $a];
['x' => $x, 'y' => [$y]] = $point;
[$only] = one();
$a = $b = $c = 0;
$ref = &$a;
$x += 1; $x -= 1; $x *= 2; $x /= 2; $x %= 2; $x **= 2; $x .= 's';
$x <<= 1; $x >>= 1; $x &= 1; $x |= 1; $x ^= 1; $x ??= 1;
$v = $a ? $b : $c;
$v = $a ?: $c;
$v = !$a && ($b || $c) and $d or $e xor $f;
$v = $a <=> $b; $v = $a !== $b; $v = $a != $b; $v = $a <= $b; $v = $a >= $b;
$v = ~$a & $b | $c ^ $d << 1 >> 2; $v = -$a + +$b ** 2 % 3 / 4 - 5 * 6;
$v = $a instanceof Foo && $b instanceof $class && !$c instanceof \A\B;
$v = @file('x') or die('no');
$v = $x or exit;
$v = (int) $a . (string) $b . (array) $c;
$v = clone $a; $v = clone($a, ['x' => 1]);
$v = $s |> trim(...) |> $obj->method(...) |> Foo::bar(...);
$v = match (true) {
    $a > 1, $a < 0 => 'out',
    $a === 1 => throw new LogicException,
    default => null,
};
$f = function (int $x) use ($a, &$b): int { return $x + $a; };
$g = static fn (int ...$xs): int => array_sum($xs);
$h = static function () {};
$h = #[Pure] fn&(&$x) => $x;
$o = new class($a) extends Base implements Shape { public $z; use Loud; };
$o = new $class; $o = new ($a . 'x')(1); $o = new \A\B(1); $o = new self;
$f(1); $obj->$name(2); $obj->{'a' . $b}(3); $obj->run(...$xs); Foo::$static(); $class::make();
[$obj, 'm'](); (fn () => 1)(); 'strlen'('x'); (new Foo)->bar(); $f()()[0]->x;
$v = $obj->$name; $v = $obj->{$name}; $v = Foo::$bar; $v = Foo::BAR; $v = $obj::BAR; $v = Foo::{$name};
$v = $$name; $v = ${'a' . 'b'}; $v = $arr[0]['k']; $v = $arr[]; $v = $obj?->a?->b();
$v = namespace\foo(); $v = \strlen('x'); $v = A\B\c(); $v = A\B\CONST_;
$v = ['a' => 1, 'b' => [2], 3, ...$rest]; $v = array(1, 'k' => &$x); $v = [];
$v = 0x1F + 0b11 + 0o17 + 017 + 1_000 + 1.5e3 + .5;
$v = true || FALSE || NULL;
$v = "plain"; $v = 'it\'s'; $v = b'bytes'; $v = __CLASS__ . PHP_EOL;
$v = "a $x b {$y->z['k']} $arr[key] $arr[0] $arr[-1] $arr[$i] $obj->prop ${old} ${old['k']} {$f(1)} \x41 \u{1F600}\n";
$v = <<<EOT
  Hello $name and {$user->name()}
  EOT;
$v = <<<"EOT"
plain
EOT;
$v = <<<'RAW'
  nothing $here
  RAW;
$v = <<<E
E;
$v = `ls -l $dir`; `pwd`;
declare(ticks=1) { tick(); }
declare(ticks=1): tick(); enddeclare;
if ($a): one(); elseif ($b): two(); else: three(); endif;
if ($a) one(); else two();
print 'x'; echo 'a', 'b';
exit(1); exit;
?>
<footer><?php foot() ?></footer>
