<?php
declare(strict_types=1);

namespace LatticeLog\Tests\Monolog;

use LatticeLog\Logger;
use LatticeLog\Monolog\LatticeLogHandler;
use LatticeLog\Tests\SpoolFixture;
use Monolog\Level;
use Monolog\Logger as Monolog;
use Monolog\Processor\PsrLogMessageProcessor;
use PHPUnit\Framework\TestCase;

final class LatticeLogHandlerTest extends TestCase
{
    use SpoolFixture;

    private Monolog $monolog;

    protected function setUp(): void
    {
        $logger = new Logger($this->newSpoolDir(), ['min_level' => 'trace', 'ship_on_shutdown' => 0]);
        $this->monolog = new Monolog('orders', [new LatticeLogHandler($logger)]);
    }

    protected function tearDown(): void
    {
        $this->removeSpoolDir();
    }

    public function testLevelsMapToSeverities(): void
    {
        foreach (Level::cases() as $level) {
            $this->monolog->log($level, $level->getName());
        }
        // debug, info, notice, warning, error, critical, alert, emergency
        $this->assertSame([5, 9, 9, 13, 17, 21, 21, 21], array_column($this->spooled(), 'severity_number'));
    }

    public function testRecordTimeMessageContextAndChannel(): void
    {
        $this->monolog->warning('stock low for {sku}', ['sku' => 'A-1', 'left' => 2, 'ratio' => 0.5, 'tags' => ['x', 'y']]);
        $r = $this->spooled()[0];
        $this->assertSame('stock low for {sku}', $r['body'], 'without PsrLogMessageProcessor the message is kept as written');
        $this->assertMatchesRegularExpression('/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{9}Z$/', $r['time']);
        $this->assertSame(['sku' => 'A-1', 'left' => 2, 'ratio' => 0.5, 'tags' => ['x', 'y'], 'logger.name' => 'orders'], self::attributes($r));
    }

    public function testRecordTimeIsMonologsOwn(): void
    {
        $handler = $this->monolog->getHandlers()[0];
        $handler->handle(new \Monolog\LogRecord(new \DateTimeImmutable('2026-03-04T05:06:07.890123Z'), 'orders', Level::Info, 'replayed'));
        $this->assertSame('2026-03-04T05:06:07.890123000Z', $this->spooled()[0]['time']);
    }

    public function testPlaceholdersWithPsrLogMessageProcessor(): void
    {
        $this->monolog->pushProcessor(new PsrLogMessageProcessor());
        $this->monolog->info('order {order} paid', ['order' => 991]);
        $r = $this->spooled()[0];
        $this->assertSame('order 991 paid', $r['body']);
        $this->assertSame(991, self::attributes($r)['order']);
    }

    public function testExceptionInContextBecomesTheRecordException(): void
    {
        $e = new \RuntimeException('payment failed', 7, new \InvalidArgumentException('card expired'));
        $this->monolog->error('checkout failed', ['exception' => $e, 'order' => 991]);
        $r = $this->spooled()[0];
        $this->assertSame('RuntimeException', $r['exception']['type']);
        $this->assertSame('payment failed', $r['exception']['message']);
        $this->assertStringContainsString('LatticeLogHandlerTest', $r['exception']['stack']);
        $this->assertSame('InvalidArgumentException', $r['exception']['inner'][0]['type']);
        $this->assertSame(['order' => 991, 'logger.name' => 'orders'], self::attributes($r));
    }

    public function testExtraBecomesAttributesWithoutOverwritingContext(): void
    {
        $this->monolog->pushProcessor(static function (\Monolog\LogRecord $r) {
            return $r->with(extra: ['request_id' => 'req-1', 'user' => 'from-extra']);
        });
        $this->monolog->info('hello', ['user' => 'from-context', 'logger.name' => 'mine']);
        $this->assertSame(['user' => 'from-context', 'logger.name' => 'mine', 'request_id' => 'req-1', 'extra.user' => 'from-extra'],
            self::attributes($this->spooled()[0]));
    }

    public function testHandlerLevelFilters(): void
    {
        $logger = new Logger($this->spoolDir, ['min_level' => 'trace', 'ship_on_shutdown' => 0]);
        $monolog = new Monolog('app', [new LatticeLogHandler($logger, Level::Warning)]);
        $monolog->info('dropped');
        $monolog->error('kept');
        $this->assertSame(['kept'], array_column($this->spooled(), 'body'));
    }

    public function testAFailedWriteDoesNotReachTheApplication(): void
    {
        $errorLog = $this->spoolDir . '.err';
        $previous = ini_set('error_log', $errorLog);
        try {
            $broken = new class implements \Stringable {
                public function __toString(): string { throw new \RuntimeException('cannot render'); }
            };
            $this->monolog->info('first', ['value' => $broken]);
            $this->monolog->info('second', ['value' => $broken]);
            $this->monolog->info('third');
        } finally {
            ini_set('error_log', (string)$previous);
        }
        $this->assertSame(['third'], array_column($this->spooled(), 'body'));
        $report = (string)file_get_contents($errorLog);
        @unlink($errorLog);
        $this->assertSame(1, substr_count($report, 'LatticeLog: a log record could not be written'), $report);
        $this->assertStringContainsString('cannot render', $report);
    }
}
