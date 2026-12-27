<?php
declare(strict_types=1);

namespace SciOracle;

use PhpParser\Node;
use PhpParser\Node\Expr;
use PHPStan\Analyser\Scope;
use PHPStan\Reflection\ExtendedMethodReflection;
use PHPStan\Reflection\ReflectionProvider;
use PHPStan\Rules\Rule;

/**
 * Writes the target PHPStan gives to each call: one JSON object per line.
 *
 * @implements Rule<Expr\CallLike>
 */
final class CallTargets implements Rule
{
    /** @var array<string, true> classes that have the method, the receivers' and above */
    private array $line = [];

    public function __construct(private ReflectionProvider $provider)
    {
    }

    public function getNodeType(): string
    {
        return Expr\CallLike::class;
    }

    public function processNode(Node $node, Scope $scope): array
    {
        // Code of a trait is analysed once per class that uses it.
        $file = $scope->isInTrait() ? $scope->getTraitReflection()->getFileName() : $scope->getFile();
        $this->line = [];
        $row = [
            'file' => $file,
            'start' => $node->getStartFilePos(),
            'end' => $node->getEndFilePos() + 1,
            'targets' => $this->targets($node, $scope),
        ];
        $row['line'] = array_keys($this->line);
        file_put_contents('/out/calls.jsonl', json_encode($row) . "\n", FILE_APPEND);

        return [];
    }

    /** @return list<string> */
    private function targets(Node $node, Scope $scope): array
    {
        if ($node instanceof Expr\FuncCall) {
            if ($node->name instanceof Node\Name) {
                return $this->provider->hasFunction($node->name, $scope)
                    ? [$this->provider->getFunction($node->name, $scope)->getName()]
                    : [];
            }

            return [];
        }
        if ($node instanceof Expr\MethodCall || $node instanceof Expr\NullsafeMethodCall) {
            return $node->name instanceof Node\Identifier
                ? $this->methods($scope->getType($node->var)->getObjectClassNames(), $node->name->toString(), $scope)
                : [];
        }
        if ($node instanceof Expr\StaticCall) {
            if (!$node->name instanceof Node\Identifier) {
                return [];
            }
            $classes = $node->class instanceof Node\Name
                ? [$scope->resolveName($node->class)]
                : $scope->getType($node->class)->getObjectTypeOrClassStringObjectType()->getObjectClassNames();

            return $this->methods($classes, $node->name->toString(), $scope);
        }
        if ($node instanceof Expr\New_) {
            $classes = match (true) {
                $node->class instanceof Node\Name => [$scope->resolveName($node->class)],
                $node->class instanceof Expr => $scope->getType($node)->getObjectClassNames(),
                default => [],
            };
            $out = [];
            foreach ($classes as $class) {
                if ($this->provider->hasClass($class)) {
                    $class = $this->provider->getClass($class);
                    $own = $class->hasConstructor() ? $this->methods([$class->getName()], '__construct', $scope) : [];
                    $out[] = 'new ' . $class->getName();
                    array_push($out, ...$own);
                }
            }

            return $out;
        }

        return [];
    }

    /**
     * @param list<string> $classes
     * @return list<string>
     */
    private function methods(array $classes, string $name, Scope $scope): array
    {
        $out = [];
        foreach ($classes as $class) {
            if (!$this->provider->hasClass($class)) {
                return [];
            }
            $class = $this->provider->getClass($class);
            if (!$class->hasMethod($name)) {
                continue;
            }
            $method = $class->getMethod($name, $scope);
            // The second for a method that comes from a mixin.
            foreach ([...$class->getAncestors(), ...$method->getDeclaringClass()->getAncestors()] as $above) {
                if ($above->hasNativeMethod($name)) {
                    $this->line[$above->getName()] = true;
                }
            }
            $trait = method_exists($method, 'getDeclaringTrait') ? $method->getDeclaringTrait() : null;
            $out[] = ($trait ?? $method->getDeclaringClass())->getName() . '::' . $method->getName();
        }

        return array_values(array_unique($out));
    }
}
