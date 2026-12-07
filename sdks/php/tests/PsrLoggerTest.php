<?php
declare(strict_types=1);

namespace LatticeLog\Tests;

use LatticeLog\Logger;
use LatticeLog\PsrLogger;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;
use Psr\Log\InvalidArgumentException;
use Psr\Log\LoggerInterface;
use Psr\Log\LogLevel;

final class PsrLoggerTest extends TestCase
{
    use SpoolFixture;

    private PsrLogger $psr;

    protected function setUp(): void
    {
        $this->psr = new PsrLogger(new Logger($this->newSpoolDir(), ['min_level' => 'trace', 'ship_on_shutdown' => 0]));
    }

    protected function tearDown(): void
    {
        $this->removeSpoolDir();
    }

    public function testIsAPsr3Logger(): void
    {
        $this->assertInstanceOf(LoggerInterface::class, $this->psr);
    }

    /** @return iterable<string,array{string,int}> */
    public static function levels(): iterable
    {
        yield 'emergency' => [LogLevel::EMERGENCY, 21];
        yield 'alert' => [LogLevel::ALERT, 21];
        yield 'critical' => [LogLevel::CRITICAL, 21];
        yield 'error' => [LogLevel::ERROR, 17];
        yield 'warning' => [LogLevel::WARNING, 13];
        yield 'notice' => [LogLevel::NOTICE, 9];
        yield 'info' => [LogLevel::INFO, 9];
        yield 'debug' => [LogLevel::DEBUG, 5];
    }

    #[DataProvider('levels')]
    public function testLevelsThroughLogAndTheirMethods(string $level, int $severity): void
    {
        $this->psr->log($level, 'via log');
        $this->psr->$level('via method');
        $this->assertSame([$severity, $severity], array_column($this->spooled(), 'severity_number'));
    }

    public function testUnknownLevelThrowsThePsrException(): void
    {
        $this->expectException(InvalidArgumentException::class);
        $this->psr->log('verbose', 'x');
    }

    public function testNonStringLevelThrowsThePsrException(): void
    {
        $this->expectException(InvalidArgumentException::class);
        $this->psr->log(3, 'x');
    }

    public function testPlaceholdersAreReplacedAndTheValuesStayTyped(): void
    {
        $when = new \DateTimeImmutable('2026-01-02T03:04:05.123Z');
        $this->psr->info('order {order} of {user.id} paid {ok} at {when}; {missing} {items} {nothing}', [
            'order' => 991, 'user.id' => 'u-7', 'ok' => true, 'when' => $when, 'items' => [1, 2], 'nothing' => null,
        ]);
        $r = $this->spooled()[0];
        $this->assertSame('order 991 of u-7 paid true at 2026-01-02T03:04:05.123+00:00; {missing} {items} null', $r['body']);
        $a = self::attributes($r);
        $this->assertSame(991, $a['order']);
        $this->assertTrue($a['ok']);
        $this->assertSame([1, 2], $a['items']);
        $this->assertSame(['$ts' => '2026-01-02T03:04:05.123000000Z'], $a['when']);
    }

    public function testStringableMessageAndException(): void
    {
        $message = new class implements \Stringable {
            public function __toString(): string { return 'charge {id} failed'; }
        };
        $this->psr->error($message, ['id' => 'ch_1', 'exception' => new \RuntimeException('declined', 0, new \LogicException('cause'))]);
        $r = $this->spooled()[0];
        $this->assertSame('charge ch_1 failed', $r['body']);
        $this->assertSame('RuntimeException', $r['exception']['type']);
        $this->assertSame('declined', $r['exception']['message']);
        $this->assertSame('LogicException', $r['exception']['inner'][0]['type']);
        $this->assertSame(['id' => 'ch_1'], self::attributes($r));
    }
}
