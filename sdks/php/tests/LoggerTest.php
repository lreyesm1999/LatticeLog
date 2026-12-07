<?php
declare(strict_types=1);

namespace LatticeLog\Tests;

use LatticeLog\Logger;
use PHPUnit\Framework\TestCase;

final class LoggerTest extends TestCase
{
    use SpoolFixture;

    private Logger $log;

    protected function setUp(): void
    {
        $this->log = new Logger($this->newSpoolDir(), ['min_level' => 'trace', 'ship_on_shutdown' => 0]);
    }

    protected function tearDown(): void
    {
        $this->removeSpoolDir();
    }

    public function testEveryPsrLevelHasAMethodAndASeverity(): void
    {
        foreach (['debug', 'info', 'notice', 'warning', 'error', 'critical', 'alert', 'emergency'] as $level) {
            $this->log->$level("at $level");
        }
        $this->assertSame([5, 9, 9, 13, 17, 21, 21, 21], array_column($this->spooled(), 'severity_number'));
    }

    public function testExistingCallersKeepTheSequenceNumber(): void
    {
        $this->assertSame(1, $this->log->info('first'));
        $this->assertSame(2, $this->log->log('warn', 'second'));
        $this->assertNull((new Logger($this->spoolDir, ['ship_on_shutdown' => 0]))->debug('below info'));
    }

    public function testStringableMessage(): void
    {
        $this->log->info(new class implements \Stringable {
            public function __toString(): string { return 'from an object'; }
        });
        $this->assertSame('from an object', $this->spooled()[0]['body']);
    }

    public function testTimeArgumentWinsAndTheTimeAttributeThenStaysAnAttribute(): void
    {
        $this->log->log('info', 'm', ['time' => new \DateTimeImmutable('2020-01-01T00:00:00Z')], new \DateTimeImmutable('2026-01-02T03:04:05.123456Z'));
        $r = $this->spooled()[0];
        $this->assertSame('2026-01-02T03:04:05.123456000Z', $r['time']);
        $this->assertSame(['$ts' => '2020-01-01T00:00:00.000000000Z'], self::attributes($r)['time']);
    }

    public function testSpecialKeysOfAnotherTypeStayAttributes(): void
    {
        $this->log->error('m', ['exception' => 'RuntimeException', 'time' => 'yesterday', 'trace_id' => 'not-a-trace-id',
            'span_id' => 42, 'event' => ['not', 'a', 'name']]);
        $r = $this->spooled()[0];
        $this->assertArrayNotHasKey('exception', $r);
        $this->assertArrayNotHasKey('trace_id', $r);
        $this->assertArrayNotHasKey('event', $r);
        $a = self::attributes($r);
        $this->assertSame('RuntimeException', $a['exception']);
        $this->assertSame('yesterday', $a['time']);
        $this->assertSame('not-a-trace-id', $a['trace_id']);
        $this->assertSame(42, $a['span_id']);
        $this->assertSame(['not', 'a', 'name'], $a['event']);
    }

    public function testSpecialKeysOfTheRightShape(): void
    {
        $this->log->error('m', ['exception' => new \LogicException('boom'), 'event' => 'payment_failed',
            'trace_id' => '4BF92F3577B34DA6A3CE929D0E0E4736', 'span_id' => '00f067aa0ba902b7']);
        $r = $this->spooled()[0];
        $this->assertSame('LogicException', $r['exception']['type']);
        $this->assertSame('payment_failed', $r['event']);
        $this->assertSame('4bf92f3577b34da6a3ce929d0e0e4736', $r['trace_id']);
        $this->assertSame('00f067aa0ba902b7', $r['span_id']);
        $this->assertArrayNotHasKey('attributes', $r);
    }
}
