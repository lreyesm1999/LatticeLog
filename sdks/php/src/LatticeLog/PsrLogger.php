<?php
declare(strict_types=1);

namespace LatticeLog;

use Psr\Log\InvalidArgumentException;
use Psr\Log\LoggerInterface;
use Psr\Log\LoggerTrait;

/**
 * PSR-3 face of a Logger, for code and libraries that take a Psr\Log\LoggerInterface:
 *
 *   $psr = new \LatticeLog\PsrLogger($log);
 *   $psr->warning('payment {order} retried', ['order' => 991, 'exception' => $e]);
 *
 * As PSR-3 describes, {placeholders} in the message are replaced with the context values of the same name when those
 * are scalars, null, Stringable objects or dates; every context value also stays a typed attribute of the record, so
 * nothing is lost. 'exception' (a Throwable) becomes the record's exception. Levels are PSR-3's (LogLevel constants);
 * LatticeLog's own trace, warn and fatal are accepted too. Unknown levels throw Psr\Log\InvalidArgumentException.
 *
 * Severities: debug 5, info and notice 9, warning 13, error 17, critical, alert and emergency 21 (the Logger's table).
 */
final class PsrLogger implements LoggerInterface
{
    use LoggerTrait;

    public function __construct(private readonly Logger $logger)
    {
    }

    public function logger(): Logger
    {
        return $this->logger;
    }

    /** @param array<string,mixed> $context */
    public function log($level, string|\Stringable $message, array $context = []): void
    {
        if (!is_string($level) && !$level instanceof \Stringable) {
            throw new InvalidArgumentException('LatticeLog: the level must be a string, ' . get_debug_type($level) . ' given');
        }
        $level = strtolower((string)$level);
        if (!isset(Values::SEVERITY[$level])) {
            throw new InvalidArgumentException("LatticeLog: unknown log level \"$level\"");
        }
        $this->logger->log($level, self::interpolate((string)$message, $context), $context);
    }

    /**
     * Replaces {name} with $context['name'] when that value has an obvious text form (PSR-3 section 1.2); other
     * placeholders are left as they are.
     * @param array<string,mixed> $context
     */
    public static function interpolate(string $message, array $context): string
    {
        if (!str_contains($message, '{')) {
            return $message;
        }
        return (string)preg_replace_callback('/\{([A-Za-z0-9_.]+)\}/', static function (array $m) use ($context): string {
            if (!array_key_exists($m[1], $context)) {
                return $m[0];
            }
            $v = $context[$m[1]];
            return match (true) {
                $v === null => 'null',
                is_bool($v) => $v ? 'true' : 'false',
                is_scalar($v), $v instanceof \Stringable => (string)$v,
                $v instanceof \DateTimeInterface => $v->format(\DateTimeInterface::RFC3339_EXTENDED),
                default => $m[0],
            };
        }, $message);
    }
}
