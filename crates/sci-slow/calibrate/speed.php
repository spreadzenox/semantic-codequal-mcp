<?php
function ns($f, $units) { $b = 1e18; for ($i = 0; $i < 5; $i++) { $t = hrtime(true); $f(); $b = min($b, hrtime(true) - $t); } return round($b / $units, 2); }
const N = 20000;
$xs = []; for ($i = 0; $i < N; $i++) $xs[] = sprintf('k%05d', $i);
echo 'step ', ns(function () use ($xs) { $s = 0; foreach ($xs as $x) { $s = $s + strlen($x) * 2; } }, N * 7),
  ' scan ', ns(function () use ($xs) { for ($i = 0; $i < 50; $i++) in_array('absent', $xs); }, 50 * N),
  ' copy ', ns(function () { $a = []; for ($i = 0; $i < 2000; $i++) $a = array_merge($a, [$i]); }, 2000 * 1000),
  ' shift ', ns(function () use ($xs) { $a = $xs; for ($i = 0; $i < 500; $i++) array_shift($a); }, 500 * N),
  ' hash ', ns(function () use ($xs) { for ($i = 0; $i < 5; $i++) array_flip($xs); }, 5 * N), "\n";
