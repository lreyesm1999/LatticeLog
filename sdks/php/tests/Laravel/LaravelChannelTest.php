<?php
declare(strict_types=1);

namespace LatticeLog\Tests\Laravel;

use Illuminate\Queue\Events\Looping;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Route;
use LatticeLog\Laravel\LatticeLogServiceProvider;
use LatticeLog\Laravel\RequestOperation;
use LatticeLog\Logger;
use LatticeLog\Monolog\LatticeLogHandler;
use LatticeLog\Tests\SpoolFixture;
use Orchestra\Testbench\TestCase;

/** A Laravel application (Orchestra Testbench) with the package auto-discovered as in a real app. */
final class LaravelChannelTest extends TestCase
{
    use SpoolFixture;

    protected function getPackageProviders($app): array
    {
        return [LatticeLogServiceProvider::class];
    }

    protected function defineEnvironment($app): void
    {
        $app['config']->set('app.name', 'orders-api');
        $app['config']->set('app.env', 'testing');
        $app['config']->set('latticelog.spool', $this->newSpoolDir());
        $app['config']->set('latticelog.ship_on_shutdown', 0);
        $app['config']->set('logging.default', 'latticelog');
    }

    protected function tearDown(): void
    {
        parent::tearDown();
        $this->removeSpoolDir();
    }

    public function testTheChannelIsRegisteredWithTheHandler(): void
    {
        $channel = config('logging.channels.latticelog');
        $this->assertSame('monolog', $channel['driver']);
        $this->assertSame(LatticeLogHandler::class, $channel['handler']);
        $this->assertSame([\Monolog\Processor\PsrLogMessageProcessor::class], $channel['processors']);
        $handlers = Log::channel('latticelog')->getLogger()->getHandlers();
        $this->assertInstanceOf(LatticeLogHandler::class, $handlers[0]);
        $this->assertSame($this->app->make(Logger::class), $handlers[0]->logger(), 'one Logger per process');
    }

    public function testLogFacadeWritesToTheSpool(): void
    {
        Log::info('order {order} placed', ['order' => 991, 'total' => 19.99]);
        Log::error('payment failed', ['exception' => new \RuntimeException('card declined')]);

        [$info, $error] = $this->spooled();
        $this->assertSame(9, $info['severity_number']);
        $this->assertSame('order 991 placed', $info['body']);
        $attributes = self::attributes($info);
        $this->assertSame(991, $attributes['order']);
        $this->assertSame(19.99, $attributes['total']);
        $this->assertSame('testing', $attributes['logger.name'], "Laravel names its Monolog channel after the environment");
        $this->assertSame(['service.name', 'orders-api'], $info['ctx']['attributes'][0]);
        $this->assertSame(['deployment.environment.name', 'testing'], $info['ctx']['attributes'][1]);

        $this->assertSame(17, $error['severity_number']);
        $this->assertSame('RuntimeException', $error['exception']['type']);
        $this->assertSame('card declined', $error['exception']['message']);
    }

    public function testContextSharedThroughLaravelReachesTheRecord(): void
    {
        Log::shareContext(['tenant' => 'acme']);
        Log::withContext(['user_id' => 7])->warning('quota near');
        $attributes = self::attributes($this->spooled()[0]);
        $this->assertSame('acme', $attributes['tenant']);
        $this->assertSame(7, $attributes['user_id']);
    }

    public function testChannelLevelFilters(): void
    {
        config(['logging.channels.latticelog.level' => 'warning']);
        Log::forgetChannel('latticelog');
        Log::info('dropped');
        Log::warning('kept');
        $this->assertSame(['kept'], array_column($this->spooled(), 'body'));
    }

    public function testAStackWithTheChannelKeepsTheOtherChannels(): void
    {
        $file = $this->spoolDir . '.log';
        config(['logging.channels.single.path' => $file, 'logging.channels.stack.channels' => ['single', 'latticelog']]);
        Log::channel('stack')->info('to both');
        $this->assertSame(['to both'], array_column($this->spooled(), 'body'));
        $this->assertStringContainsString('to both', (string)file_get_contents($file));
        @unlink($file);
    }

    public function testExceptionReportsGoThroughTheChannel(): void
    {
        report(new \LogicException('unexpected state'));
        $record = $this->spooled()[0];
        $this->assertSame(17, $record['severity_number']);
        $this->assertSame('LogicException', $record['exception']['type']);
    }

    public function testRequestOperationMiddlewareUsesTheRequestId(): void
    {
        Route::get('/orders', static function () {
            Log::info('listing orders');
            return 'ok';
        })->middleware(RequestOperation::class);

        $this->get('/orders', ['X-Request-Id' => 'req-123'])->assertOk();
        $this->get('/orders', ['X-Request-Id' => 'bad id with spaces'])->assertOk();

        [$first, $second] = $this->spooled();
        $this->assertSame('req-123', $first['operation_id']);
        $this->assertSame('http.request', $first['ctx']['name']);
        $this->assertSame(['url.path', '/orders'], $first['ctx']['attributes'][2]);
        $this->assertMatchesRegularExpression('/^[0-9a-f]{16}$/', $second['operation_id'], 'an invalid id is replaced');
    }

    public function testShipCommandNeedsAnEndpoint(): void
    {
        $this->assertSame(1, Artisan::call('latticelog:ship'));
        $this->assertStringContainsString('LATTICELOG_ENDPOINT', Artisan::output());
    }

    public function testWorkerEventsDoNotFailWithoutAServer(): void
    {
        Log::info('before the loop');
        event(new Looping('database', 'default'));
        $this->assertCount(1, $this->spooled(), 'nothing shipped, nothing lost');
    }

    public function testConfigIsPublishable(): void
    {
        $this->assertSame(0, Artisan::call('vendor:publish', ['--tag' => 'latticelog-config', '--force' => true]));
        $published = config_path('latticelog.php');
        $this->assertFileExists($published);
        $this->assertSame(file_get_contents(__DIR__ . '/../../config/latticelog.php'), file_get_contents($published));
        @unlink($published);
    }
}
